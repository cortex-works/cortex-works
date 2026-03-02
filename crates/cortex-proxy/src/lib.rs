//! # cortex-proxy — True Middleware LLM Gateway (library core)
//!
//! Exposes `start_proxy_server()` so that `cortex-mcp` can embed the proxy
//! as a background thread rather than requiring a separate process.
//!
//! ## What it does
//! 1. Receives a `/v1/chat/completions` request (OpenAI-compatible format).
//! 2. **Smart-filters** the last message: if `role=user`, `content` is a
//!    plain string, and no `tool_call_id` is present, the text is compressed
//!    via a **local LLM** using the Robot Language system prompt.
//! 3. A **3-second timeout** wraps compression — original text is forwarded
//!    unchanged on timeout or local-LLM error (fail-safe).
//! 4. The (possibly mutated) body is **streamed** to the primary cloud LLM
//!    and the response is piped back to the caller byte-for-byte.
//! 5. SSE responses are fully bulletproofed: `Content-Type: text/event-stream`,
//!    `Cache-Control: no-cache`, `Connection: keep-alive`, and (for nginx)
//!    `X-Accel-Buffering: no` are explicitly set so IDE SSE parsers never stall.
//!
//! ## Configuration
//! LLM endpoints resolve from the standard cascade config:
//!   `.cortex_llm_config.json` (CWD) → `~/.cortex/llm_config.json` → env vars
//!
//! Profile `"local"` → compression LLM
//! Active profile   → primary / cloud LLM

use std::{sync::{Arc, OnceLock}, time::Duration};

use axum::{
    extract::State,
    http::{HeaderMap, HeaderName, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use reqwest::Client;
use serde_json::{json, Value};
use tokio::time::timeout;
use tracing::{info, warn};

use cortex_scout::core::llm_config::{load_config, load_profile, ResolvedProfile};

// ── System prompt (mirrors compressor.rs) ────────────────────────────────────

const SYSTEM_PROMPT: &str = "\
You are an aggressive prompt compressor for a developer AI agent. \
Your ONLY job is to translate the user's request — which may be in Thai, \
Japanese, Chinese, Spanish, or any other language — into minimal, \
telegraphic developer shorthand. \
\n\nOUTPUT FORMAT (strict):\n\
[FILE]: <relative paths or 'N/A'>\n\
[ACT]: <imperative verb phrase — what to do>\n\
[LOGIC]: <constraints, edge-cases, acceptance criteria>\n\
[CONTEXT]: <any extra facts needed>\n\
\n\nRULES:\n\
- Strip ALL politeness, pronouns, introductions, and filler words.\n\
- Use English only in the output.\n\
- Maximize technical density. Every word must carry information.\n\
- If the input is already telegraphic English, return it unchanged.\n\
- Output ONLY the compressed payload — no preamble, no explanation.";

// ── Bound-port registry ─────────────────────────────────────────────────────
// Set once after the listener is successfully bound.  `cortex-mcp` reads this
// from the boot-notifier thread to include the real URL in its IDE ping.
static BOUND_PORT: OnceLock<u16> = OnceLock::new();

/// Returns the port the proxy successfully bound to, if it has started.
/// May return `None` if called before `start_proxy_server()` has bound.
pub fn bound_port() -> Option<u16> {
    BOUND_PORT.get().copied()
}

// ── Application state (shared across handlers via Arc) ───────────────────────

struct AppState {
    /// Local / fast LLM used for prompt compression.
    local: ResolvedProfile,
    /// Primary / cloud LLM that receives the (possibly compressed) request.
    primary: ResolvedProfile,
    /// Shared HTTP client (connection-pooled).
    client: Client,
}

// ── Public entry point (called by cortex-mcp's background thread) ─────────────

/// Start the proxy HTTP server.
///
/// Resolves LLM profiles from the project-local / global cascade config,
/// builds a shared `reqwest::Client`, and binds axum on `127.0.0.1:<port>`.
///
/// **Port selection rules:**
/// 1. If `CORTEX_PROXY_PORT` is set → bind to that exact port (hard override).
/// 2. Otherwise, attempt ports 8080–8089 in order; use the first free one.
/// 3. If all 10 attempts fail, return an error.
///
///
/// This function runs forever unless the listener fails.  Call it from a
/// dedicated OS thread with its own tokio runtime:
///
/// ```rust,no_run
/// std::thread::spawn(|| {
///     tokio::runtime::Builder::new_multi_thread()
///         .enable_all()
///         .build()
///         .unwrap()
///         .block_on(cortex_proxy::start_proxy_server())
///         .ok();
/// });
/// ```
pub async fn start_proxy_server() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    // ── Resolve LLM profiles ──────────────────────────────────────────────
    let local   = load_profile(Some("local"));
    let primary = load_config();

    info!("cortex-proxy | local  LLM → {} ({})", local.base_url, local.model);
    info!("cortex-proxy | primary LLM → {} ({})", primary.base_url, primary.model);

    // ── Build shared HTTP client ──────────────────────────────────────────
    let client = Client::builder()
        .timeout(Duration::from_secs(120))
        .build()?;

    let state = Arc::new(AppState { local, primary, client });

    // ── Router ────────────────────────────────────────────────────────────
    let app = Router::new()
        .route("/v1/chat/completions", post(handle_completion))
        .with_state(state);

    // ── Dynamic port binding ───────────────────────────────────────────────
    // Honour an explicit override; otherwise walk 8080→8089 until a port is
    // free.  This prevents a hard panic when a dev server is on 8080.
    let listener = if let Ok(explicit) = std::env::var("CORTEX_PROXY_PORT") {
        let addr = format!("127.0.0.1:{explicit}");
        tokio::net::TcpListener::bind(&addr)
            .await
            .map_err(|e| format!("CORTEX_PROXY_PORT={explicit} bind failed: {e}"))?
    } else {
        const BASE: u16 = 8080;
        const MAX_ATTEMPTS: u16 = 10;
        let mut last_err = String::new();
        let mut found: Option<tokio::net::TcpListener> = None;
        for offset in 0..MAX_ATTEMPTS {
            let port = BASE + offset;
            let addr = format!("127.0.0.1:{port}");
            match tokio::net::TcpListener::bind(&addr).await {
                Ok(l) => { found = Some(l); break; }
                Err(e) => {
                    tracing::debug!("Port {port} in use ({e}), trying next…");
                    last_err = e.to_string();
                }
            }
        }
        found.ok_or_else(|| {
            format!("cortex-proxy: all ports {BASE}–{} in use: {last_err}", BASE + MAX_ATTEMPTS - 1)
        })?
    };

    // Record the actual bound port so `cortex-mcp` can surface it to the IDE.
    let actual_port = listener.local_addr()?.port();
    let _ = BOUND_PORT.set(actual_port); // ignore if already set (shouldn't happen)

    info!(
        "cortex True Middleware proxy listening on http://127.0.0.1:{actual_port}/v1"
    );
    axum::serve(listener, app).await?;
    Ok(())
}

// ── POST /v1/chat/completions ─────────────────────────────────────────────────

async fn handle_completion(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(mut body): Json<Value>,
) -> Response {
    // ── Smart-filter: only compress plain last-user messages ──────────────
    if let Some(messages) = body.get_mut("messages").and_then(|m| m.as_array_mut()) {
        if let Some(last) = messages.last_mut() {
            let is_plain_user =
                last.get("role").and_then(|r| r.as_str()) == Some("user")
                && last.get("content").and_then(|c| c.as_str()).is_some()
                && last.get("tool_call_id").is_none();

            if is_plain_user {
                let original = last["content"].as_str().unwrap().to_string();

                let result = timeout(
                    Duration::from_secs(3),
                    compress_message(&state.client, &state.local, &original),
                )
                .await;

                match result {
                    Ok(Ok(compressed)) => {
                        info!(
                            "Prompt compressed {} → {} chars",
                            original.len(),
                            compressed.len()
                        );
                        last["content"] = Value::String(compressed);
                    }
                    Ok(Err(e)) => {
                        warn!("Compression error (forwarding original): {e}");
                    }
                    Err(_) => {
                        warn!("Compression timed out after 3 s (forwarding original)");
                    }
                }
            }
        }
    }

    // ── Forward mutated body to primary LLM ───────────────────────────────
    let primary = &state.primary;
    let url = format!("{}/chat/completions", primary.base_url.trim_end_matches('/'));

    let mut req = state.client.post(&url).json(&body);

    if let Some(key) = primary.api_key.as_deref().filter(|k| !k.is_empty()) {
        req = req.header("Authorization", format!("Bearer {key}"));
    }

    // Forward caller's `x-*` headers (e.g. custom routing headers).
    for (name, value) in &headers {
        if name.as_str().starts_with("x-") {
            req = req.header(name.clone(), value.clone());
        }
    }

    match req.send().await {
        Ok(resp) => {
            let status = StatusCode::from_u16(resp.status().as_u16())
                .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);

            // ── Harvest upstream headers ──────────────────────────────────
            // Collect before consuming `resp` (bytes_stream() moves it).
            let upstream_headers = resp.headers().clone();

            // Decide whether the upstream is an SSE stream.
            let is_sse = upstream_headers
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .map(|v| v.contains("text/event-stream"))
                .unwrap_or(false);

            // Stream bytes without buffering.
            let stream      = resp.bytes_stream();
            let stream_body = axum::body::Body::from_stream(stream);
            let mut response = Response::new(stream_body);
            *response.status_mut() = status;

            // ── Copy upstream headers (safe subset) ───────────────────────
            // Skip hop-by-hop headers that either axum or reqwest handles
            // internally; forwarding them verbatim would confuse the client.
            const HOP_BY_HOP: &[&str] = &[
                "transfer-encoding",
                "connection",
                "keep-alive",
                "proxy-authenticate",
                "proxy-authorization",
                "te",
                "trailers",
                "upgrade",
            ];

            for (k, v) in &upstream_headers {
                let name_lower = k.as_str().to_ascii_lowercase();
                if !HOP_BY_HOP.contains(&name_lower.as_str()) {
                    response.headers_mut().insert(k.clone(), v.clone());
                }
            }

            // ── Bulletproof SSE headers ───────────────────────────────────
            // When the upstream signals an event-stream, we MUST explicitly
            // set these headers so the IDE's SSE parser doesn't stall:
            //
            //  Content-Type: text/event-stream   — parser activation
            //  Cache-Control: no-cache           — prevents buffering proxies
            //  Connection: keep-alive            — keep the socket open
            //  X-Accel-Buffering: no             — nginx pass-through
            if is_sse {
                let hdrs = response.headers_mut();
                hdrs.insert(
                    HeaderName::from_static("content-type"),
                    HeaderValue::from_static("text/event-stream"),
                );
                hdrs.insert(
                    HeaderName::from_static("cache-control"),
                    HeaderValue::from_static("no-cache"),
                );
                hdrs.insert(
                    HeaderName::from_static("connection"),
                    HeaderValue::from_static("keep-alive"),
                );
                hdrs.insert(
                    HeaderName::from_static("x-accel-buffering"),
                    HeaderValue::from_static("no"),
                );
            }

            response
        }
        Err(e) => {
            warn!("Primary LLM request failed: {e}");
            (
                StatusCode::BAD_GATEWAY,
                Json(json!({ "error": format!("upstream error: {e}") })),
            )
                .into_response()
        }
    }
}

// ── Compression helper ────────────────────────────────────────────────────────

/// Calls the local LLM to compress `text` into telegraphic developer shorthand.
/// Returns `Err` on network failure or unexpected response shape.
async fn compress_message(
    client: &Client,
    profile: &ResolvedProfile,
    text: &str,
) -> Result<String, String> {
    let url = format!("{}/chat/completions", profile.base_url.trim_end_matches('/'));

    let payload = json!({
        "model": profile.model,
        "messages": [
            { "role": "system", "content": SYSTEM_PROMPT },
            { "role": "user",   "content": text }
        ],
        "temperature": 0.0,
        "stream": false
    });

    let mut req = client.post(&url).json(&payload);
    if let Some(key) = profile.api_key.as_deref().filter(|k| !k.is_empty()) {
        req = req.header("Authorization", format!("Bearer {key}"));
    }

    let resp = req.send().await.map_err(|e| e.to_string())?;
    let json: Value = resp.json().await.map_err(|e| e.to_string())?;

    json.pointer("/choices/0/message/content")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .ok_or_else(|| format!("unexpected local LLM response shape: {json}"))
}
