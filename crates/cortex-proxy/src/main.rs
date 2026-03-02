//! # cortex-proxy — True Middleware LLM Gateway
//!
//! Transparent HTTP proxy that sits between the IDE/client and the cloud LLM.
//!
//! ## What it does
//! 1. Receives a `/v1/chat/completions` request (OpenAI-compatible format).
//! 2. **Smart-filters** the message list: if the last message is a plain user
//!    text (no `tool_call_id`, no structured `content`), it is compressed via
//!    a **local LLM** using the Robot Language system prompt.
//! 3. A **3-second timeout** wraps the compression call — if the local LLM is
//!    unreachable or slow, the original message is forwarded unchanged.
//! 4. The (possibly mutated) body is **streamed** to the primary cloud LLM and
//!    the response is piped back to the caller byte-for-byte.
//!
//! ## Configuration
//! LLM endpoints are resolved from the standard cascade config:
//!   `.cortex_llm_config.json` (CWD) → `~/.cortex/llm_config.json` → env vars
//!
//! Profile `"local"` → compression LLM
//! Active profile   → primary / cloud LLM
//!
//! ## Usage
//! ```bash
//! cortex-proxy            # listens on 127.0.0.1:8080
//! CORTEX_PROXY_PORT=9090 cortex-proxy
//! ```

use std::{sync::Arc, time::Duration};

use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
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

// ── Application state (shared across handlers via Arc) ───────────────────────

struct AppState {
    /// Local / fast LLM used for prompt compression.
    local: ResolvedProfile,
    /// Primary / cloud LLM that receives the (possibly compressed) request.
    primary: ResolvedProfile,
    /// Shared HTTP client (connection-pooled).
    client: Client,
}

// ── Entry point ───────────────────────────────────────────────────────────────

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "cortex_proxy=info".into()),
        )
        .init();

    // ── Resolve LLM profiles ──────────────────────────────────────────────
    let local = load_profile(Some("local"));
    let primary = load_config();

    info!(
        "Local  LLM  → {} ({})",
        local.base_url, local.model
    );
    info!(
        "Primary LLM → {} ({})",
        primary.base_url, primary.model
    );

    // ── Build shared HTTP client ──────────────────────────────────────────
    let client = Client::builder()
        .timeout(Duration::from_secs(120))
        .build()
        .expect("failed to build reqwest client");

    let state = Arc::new(AppState { local, primary, client });

    // ── Router ────────────────────────────────────────────────────────────
    let app = Router::new()
        .route("/v1/chat/completions", post(handle_completion))
        .with_state(state);

    // ── Bind & serve ──────────────────────────────────────────────────────
    let port = std::env::var("CORTEX_PROXY_PORT").unwrap_or_else(|_| "8080".into());
    let addr = format!("127.0.0.1:{port}");
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .unwrap_or_else(|e| panic!("cannot bind {addr}: {e}"));

    info!("cortex-proxy listening on http://{addr}");
    axum::serve(listener, app).await.expect("server error");
}

// ── POST /v1/chat/completions ─────────────────────────────────────────────────

async fn handle_completion(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(mut body): Json<Value>,
) -> Response {
    // ── Smart-filter: only compress plain last-user messages ──────────────
    if let Some(messages) = body
        .get_mut("messages")
        .and_then(|m| m.as_array_mut())
    {
        if let Some(last) = messages.last_mut() {
            let is_plain_user = last.get("role").and_then(|r| r.as_str()) == Some("user")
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
            let resp_headers = resp.headers().clone();

            // Stream bytes back to caller without buffering the full body.
            let stream = resp.bytes_stream();
            let stream_body = axum::body::Body::from_stream(stream);
            let mut response = Response::new(stream_body);
            *response.status_mut() = status;
            for (k, v) in resp_headers {
                if let Some(k) = k {
                    response.headers_mut().insert(k, v);
                }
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
