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

use std::{
    collections::{HashMap, VecDeque},
    hash::{Hash, Hasher},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use axum::{
    extract::State,
    http::{HeaderMap, HeaderName, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use reqwest::Client;
use serde_json::{json, Value};
use tokio::{sync::Mutex as AsyncMutex, time::timeout};
use tracing::{info, warn};

mod engine;
mod db_rules;

use cortex_scout::core::llm_config::{
    load_config, load_profile, load_proxy_config, ProxyConfig, ResolvedProfile,
};
use engine::EmbeddedEngine;

// ── System prompt fallbacks ───────────────────────────────────────────────────
// Strict DB-driven prompt policy: no fallback rule strings in code.

const FORWARD_FALLBACK_NOTICE: &str =
    "> ⚠️ **Cortex Proxy Notice:** Local Robot Language engine timed out/failed. Falling back to raw prompt.\n\n";

fn compose_stream_text(
    fallback_warning: bool,
    additional_notice: Option<&str>,
    payload: &str,
) -> String {
    let mut out = String::new();
    if fallback_warning {
        out.push_str(FORWARD_FALLBACK_NOTICE);
    }
    if let Some(n) = additional_notice {
        out.push_str(n);
    }
    out.push_str(payload);
    out
}

fn enforce_cloud_robot_message(body: &mut Value) -> Result<(), String> {
    let Some(messages) = body.get_mut("messages").and_then(|m| m.as_array_mut()) else {
        return Ok(());
    };

    let prompt_text = db_rules::load_system_prompt("cloud_enforce")?;
    let inject = json!({
        "role": "system",
        "content": prompt_text,
    });

    if let Some(pos) = messages
        .iter()
        .rposition(|m| m.get("role").and_then(|r| r.as_str()) == Some("user"))
    {
        messages.insert(pos, inject);
    } else {
        messages.push(inject);
    }
    Ok(())
}

// ── Bound-port registry ─────────────────────────────────────────────────────
// Set once after the listener is successfully bound.  `cortex-mcp` reads this
// from the boot-notifier thread to include the real URL in its IDE ping.
static BOUND_PORT: OnceLock<u16> = OnceLock::new();

/// Returns the port the embedded proxy bound to, if started in this process.
/// May return `None` when called from a separate process (e.g. cortex-mcp when
/// CortexDaemon's standalone proxy already owns the port).
pub fn bound_port() -> Option<u16> {
    BOUND_PORT.get().copied()
}

/// Finds a running cortex-proxy on localhost.
///
/// Resolution order:
/// 1. `bound_port()` — embedded proxy is in this process (fastest path).
/// 2. TCP probe on ports 8080–8089 — standalone proxy started by CortexDaemon.
///
/// Returns `None` only when no proxy is reachable at all.
pub fn probe_local_port() -> Option<u16> {
    if let Some(p) = bound_port() {
        return Some(p);
    }
    for port in 8080u16..=8089 {
        if std::net::TcpStream::connect_timeout(
            &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
            std::time::Duration::from_millis(150),
        )
        .is_ok()
        {
            return Some(port);
        }
    }
    None
}

// ── Application state (shared across handlers via Arc) ───────────────────────

struct AppState {
    /// Single embedded llama-cpp-2 engine for all prompt transforms.
    /// Wrapped in Arc<AsyncMutex> so the model can be hot-swapped at runtime
    /// via POST /v1/local/reload-model without restarting the server.
    engine: Arc<AsyncMutex<Option<EmbeddedEngine>>>,
    /// Deterministic output cache so identical prompts skip re-inference.
    local_cache: LocalTransformCache,
    /// Primary / cloud LLM that receives the (possibly compressed) request.
    primary: ResolvedProfile,
    /// Shared HTTP client (connection-pooled, used only for primary/cloud forwarding).
    client: Client,
    /// Proxy middleware runtime limits/timeouts.
    proxy: ProxyConfig,
    /// Runtime counters/latency accumulators for middleware health.
    metrics: ProxyMetrics,
}

#[derive(Default)]
struct ProxyMetrics {
    cloud_buffer_ms: AtomicU64,
    local_decompress_ms: AtomicU64,
    fallback_forward_count: AtomicU64,
    fallback_decompress_count: AtomicU64,
}

#[derive(serde::Serialize)]
struct ProxyMetricsSnapshot {
    cloud_buffer_ms: u64,
    local_decompress_ms: u64,
    fallback_forward_count: u64,
    fallback_decompress_count: u64,
}

fn snapshot_metrics(metrics: &ProxyMetrics) -> ProxyMetricsSnapshot {
    ProxyMetricsSnapshot {
        cloud_buffer_ms: metrics.cloud_buffer_ms.load(Ordering::Relaxed),
        local_decompress_ms: metrics.local_decompress_ms.load(Ordering::Relaxed),
        fallback_forward_count: metrics.fallback_forward_count.load(Ordering::Relaxed),
        fallback_decompress_count: metrics.fallback_decompress_count.load(Ordering::Relaxed),
    }
}

struct LocalTransformCache {
    inner: AsyncMutex<LocalTransformCacheInner>,
    capacity: usize,
}

#[derive(Default)]
struct LocalTransformCacheInner {
    order: VecDeque<u64>,
    values: HashMap<u64, String>,
}

impl LocalTransformCache {
    fn new(capacity: usize) -> Self {
        Self {
            inner: AsyncMutex::new(LocalTransformCacheInner::default()),
            capacity: capacity.max(1),
        }
    }

    async fn get(&self, key: u64) -> Option<String> {
        let inner = self.inner.lock().await;
        inner.values.get(&key).cloned()
    }

    async fn put(&self, key: u64, value: String) {
        let mut inner = self.inner.lock().await;

        if !inner.values.contains_key(&key) {
            inner.order.push_back(key);
        }
        inner.values.insert(key, value);

        while inner.values.len() > self.capacity {
            if let Some(oldest) = inner.order.pop_front() {
                inner.values.remove(&oldest);
            } else {
                break;
            }
        }
    }
}

fn transform_cache_key(system_prompt: &str, text: &str, max_tokens: u32) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    system_prompt.hash(&mut hasher);
    text.hash(&mut hasher);
    max_tokens.hash(&mut hasher);
    hasher.finish()
}

fn local_cache_capacity() -> usize {
    std::env::var("CORTEX_PROXY_LOCAL_CACHE_SIZE")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|v| *v > 0)
        .unwrap_or(256)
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
    let proxy   = load_proxy_config();

    info!("cortex-proxy | local  LLM → {} ({})", local.base_url, local.model);
    info!("cortex-proxy | primary LLM → {} ({})", primary.base_url, primary.model);
    info!(
        "cortex-proxy | limits timeout={}s max_local_tokens={} reverse_enabled={} max_cloud_buffer_chars={}",
        proxy.proxy_timeout_secs,
        proxy.proxy_max_local_tokens,
        proxy.proxy_reverse_decompression_enabled,
        proxy.proxy_max_cloud_buffer_chars
    );

    // ── Build shared HTTP client ──────────────────────────────────────────
    let client = Client::builder()
        .timeout(Duration::from_secs(120))
        .build()?;

    let engine = Arc::new(AsyncMutex::new(match EmbeddedEngine::initialize(Some(&local.model), None).await {
        Ok(e) => {
            info!("cortex-proxy | embedded engine ready");
            Some(e)
        }
        Err(e) => {
            warn!(
                "cortex-proxy | embedded engine offline ({e}) — compression disabled. \
                 Proxy will forward user prompts to cloud LLM unchanged until restarted \
                 with a valid GGUF model at ~/.cortex/models/."
            );
            None
        }
    }));
    let local_cache = LocalTransformCache::new(local_cache_capacity());

    let state = Arc::new(AppState {
        engine,
        local_cache,
        primary,
        client,
        proxy,
        metrics: ProxyMetrics::default(),
    });

    // ── Router ────────────────────────────────────────────────────────────
    let app = Router::new()
        .route("/v1/chat/completions", post(handle_completion))
        // Direct local inference — no cloud forwarding.  Used by cortex_prompt_compressor
        // and cortex_respond MCP tools so they can run without an external LLM.
        .route("/v1/local/chat/completions", post(handle_local_completion))
        .route("/v1/local/reload-model", post(handle_reload_model))
        .route("/v1/local/models", get(handle_list_models))
        .route("/v1/proxy/metrics", get(handle_proxy_metrics))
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

async fn handle_proxy_metrics(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    Json(snapshot_metrics(&state.metrics))
}

// ── POST /v1/local/chat/completions ──────────────────────────────────────────

/// Direct local inference via the embedded llama-cpp model.
/// Accepts OpenAI-format messages (system + user), runs the embedded model,
/// and returns a standard (non-streaming) completions response.
///
/// **No cloud forwarding.** Intended for `cortex_prompt_compressor` and
/// `cortex_respond` MCP tools which need local inference without a cloud hop.
async fn handle_local_completion(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Response {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();

    let system_prompt: String = messages
        .iter()
        .filter(|m| m["role"].as_str() == Some("system"))
        .filter_map(|m| m["content"].as_str())
        .collect::<Vec<_>>()
        .join("\n");

    let user_text = messages
        .iter()
        .rfind(|m| m["role"].as_str() == Some("user"))
        .and_then(|m| m["content"].as_str())
        .unwrap_or("")
        .to_string();

    if user_text.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "error": {
                    "message": "no user message found in messages array",
                    "type": "invalid_request_error"
                }
            })),
        )
            .into_response();
    }

    let max_tokens = body["max_tokens"].as_u64().unwrap_or(512) as u32;

    // Clone engine handle under brief lock, then release before inference.
    let engine_opt = state.engine.lock().await.clone();

    let Some(engine) = engine_opt else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({
                "error": {
                    "message": "embedded engine not ready — GGUF model still downloading or failed. Retry after restart.",
                    "type": "engine_unavailable"
                }
            })),
        )
            .into_response();
    };

    match engine.infer(&system_prompt, &user_text, max_tokens).await {
        Ok(content) => Json(json!({
            "object": "chat.completion",
            "model": "embedded",
            "choices": [{
                "index": 0,
                "message": { "role": "assistant", "content": content },
                "finish_reason": "stop"
            }]
        }))
        .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({
                "error": { "message": e, "type": "engine_error" }
            })),
        )
            .into_response(),
    }
}


async fn handle_reload_model(
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Response {
    let model_hint = body["model"].as_str().unwrap_or("").to_string();
    let repo_hint  = body["repo"].as_str().unwrap_or("").to_string();
    let hint = if model_hint.is_empty() { None } else { Some(model_hint.as_str()) };
    let repo = if repo_hint.is_empty()  { None } else { Some(repo_hint.as_str()) };

    info!("cortex-proxy | reload-model requested: model={:?} repo={:?}", hint, repo);

    match EmbeddedEngine::initialize(hint, repo).await {
        Ok(new_engine) => {
            *state.engine.lock().await = Some(new_engine);
            info!("cortex-proxy | model hot-swap complete");
            Json(json!({ "status": "ok", "model": model_hint })).into_response()
        }
        Err(e) => {
            warn!("cortex-proxy | reload-model failed: {e}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": e })),
            )
                .into_response()
        }
    }
}

async fn handle_list_models() -> Response {
    let model_dir = match dirs::home_dir() {
        Some(h) => h.join(".cortex").join("models"),
        None => return Json(json!({ "models": Vec::<String>::new() })).into_response(),
    };

    let mut models: Vec<String> = Vec::new();
    if let Ok(mut entries) = tokio::fs::read_dir(&model_dir).await {
        while let Ok(Some(entry)) = entries.next_entry().await {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.ends_with(".gguf") {
                models.push(name);
            }
        }
    }
    models.sort();
    Json(json!({ "models": models })).into_response()
}

async fn handle_completion(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(mut body): Json<Value>,
) -> Response {
    let timeout_window = Duration::from_secs(state.proxy.proxy_timeout_secs);
    let max_local_tokens = state.proxy.proxy_max_local_tokens;
    let reverse_enabled = state.proxy.proxy_reverse_decompression_enabled;
    let max_cloud_buffer_chars = state.proxy.proxy_max_cloud_buffer_chars;
    let wants_stream = body
        .get("stream")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let mut fallback_warning = false;

    // ── Smart-filter: only compress plain last-user messages ──────────────
    if let Some(messages) = body.get_mut("messages").and_then(|m| m.as_array_mut()) {
        if let Some(last) = messages.last_mut() {
            let is_plain_user =
                last.get("role").and_then(|r| r.as_str()) == Some("user")
                && last.get("content").and_then(|c| c.as_str()).is_some()
                && last.get("tool_call_id").is_none();

            if is_plain_user {
                let original = last["content"].as_str().unwrap().to_string();
                let engine_snap = state.engine.lock().await.clone();

                let result = timeout(
                    timeout_window,
                    compress_message(
                        engine_snap.as_ref(),
                        &state.local_cache,
                        &original,
                        max_local_tokens,
                    ),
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
                        fallback_warning = true;
                        state
                            .metrics
                            .fallback_forward_count
                            .fetch_add(1, Ordering::Relaxed);
                    }
                    Err(_) => {
                        warn!(
                            "Compression timed out after {} s (forwarding original)",
                            state.proxy.proxy_timeout_secs
                        );
                        fallback_warning = true;
                        state
                            .metrics
                            .fallback_forward_count
                            .fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
        }
    }

    // ── Forward mutated body to primary LLM ───────────────────────────────
    let primary = &state.primary;
    if let Err(e) = enforce_cloud_robot_message(&mut body) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e })),
        )
            .into_response();
    }
    body["model"] = Value::String(primary.model.clone());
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
            let upstream_headers = resp.headers().clone();
            let is_sse = upstream_headers
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .map(|v| v.contains("text/event-stream"))
                .unwrap_or(false);

            // Non-stream requests keep existing transparent pass-through.
            if !wants_stream {
                let stream = resp.bytes_stream();
                let stream_body = axum::body::Body::from_stream(stream);
                let mut response = Response::new(stream_body);
                *response.status_mut() = status;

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
                return response;
            }

            // Stream-mode: capture cloud response first so we can decompress.
            let cloud_buffer_started = Instant::now();
            let raw_upstream = match resp.text().await {
                Ok(t) => t,
                Err(e) => {
                    warn!("Failed to read upstream body: {e}");
                    return (
                        StatusCode::BAD_GATEWAY,
                        Json(json!({ "error": format!("upstream read error: {e}") })),
                    )
                        .into_response();
                }
            };
            let cloud_buffer_ms = cloud_buffer_started.elapsed().as_millis() as u64;
            state
                .metrics
                .cloud_buffer_ms
                .fetch_add(cloud_buffer_ms, Ordering::Relaxed);

            let robot_text = if is_sse {
                extract_text_from_sse(&raw_upstream)
            } else {
                extract_text_from_openai_json(&raw_upstream)
                    .unwrap_or_else(|| raw_upstream.clone())
            };

            if !reverse_enabled {
                let final_text = compose_stream_text(fallback_warning, None, &robot_text);
                return sse_text_response(final_text, status);
            }

            let robot_len = robot_text.chars().count();
            if robot_len > max_cloud_buffer_chars {
                warn!(
                    "Skipping decompression: robot output {} chars exceeds cap {}",
                    robot_len,
                    max_cloud_buffer_chars
                );
                state
                    .metrics
                    .fallback_decompress_count
                    .fetch_add(1, Ordering::Relaxed);

                let extra_notice = format!(
                    "> ⚠️ **Cortex Proxy Notice:** Cloud response too long for local decompression ({} chars > limit {}). Streaming Robot Language directly.\n\n",
                    robot_len,
                    max_cloud_buffer_chars
                );
                let final_text = compose_stream_text(
                    fallback_warning,
                    Some(extra_notice.as_str()),
                    &robot_text,
                );
                return sse_text_response(final_text, status);
            }

            let local_decomp_started = Instant::now();
            let engine_snap = state.engine.lock().await.clone();
            let decomp = timeout(
                timeout_window,
                decompress_message(
                    engine_snap.as_ref(),
                    &state.local_cache,
                    &robot_text,
                    max_local_tokens,
                ),
            )
            .await;
            let local_decompress_ms = local_decomp_started.elapsed().as_millis() as u64;
            state
                .metrics
                .local_decompress_ms
                .fetch_add(local_decompress_ms, Ordering::Relaxed);

            let final_text = match decomp {
                Ok(Ok(natural_text)) => compose_stream_text(fallback_warning, None, &natural_text),
                Ok(Err(e)) => {
                    warn!("Decompression error (returning raw Robot Language): {e}");
                    state
                        .metrics
                        .fallback_decompress_count
                        .fetch_add(1, Ordering::Relaxed);
                    compose_stream_text(fallback_warning, None, &robot_text)
                }
                Err(_) => {
                    warn!(
                        "Decompression timed out after {} s (returning raw Robot Language)",
                        state.proxy.proxy_timeout_secs
                    );
                    state
                        .metrics
                        .fallback_decompress_count
                        .fetch_add(1, Ordering::Relaxed);
                    compose_stream_text(fallback_warning, None, &robot_text)
                }
            };

            info!(
                "proxy metrics | cloud_buffer_ms={} local_decompress_ms={} fallback_forward_count={} fallback_decompress_count={}",
                cloud_buffer_ms,
                local_decompress_ms,
                state
                    .metrics
                    .fallback_forward_count
                    .load(Ordering::Relaxed),
                state
                    .metrics
                    .fallback_decompress_count
                    .load(Ordering::Relaxed)
            );

            sse_text_response(final_text, status)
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

// ── Compression helpers ───────────────────────────────────────────────────────
//
// All transforms run through the single shared llama-cpp-2 engine embedded in
// the proxy process.  There is intentionally NO secondary/HTTP fallback —
// if the engine is unavailable the caller receives Err() and the upstream
// handler forwards the original text unchanged (fail-safe).

async fn compress_message(
    engine: Option<&EmbeddedEngine>,
    cache: &LocalTransformCache,
    text: &str,
    max_tokens: u32,
) -> Result<String, String> {
    let eng = engine.ok_or_else(|| "embedded engine unavailable".to_string())?;
    let prompt = db_rules::load_system_prompt("compressor")?;
    call_local_transform(eng, cache, &prompt, text, max_tokens).await
}

async fn decompress_message(
    engine: Option<&EmbeddedEngine>,
    cache: &LocalTransformCache,
    text: &str,
    max_tokens: u32,
) -> Result<String, String> {
    let eng = engine.ok_or_else(|| "embedded engine unavailable".to_string())?;
    let prompt = db_rules::load_system_prompt("responder")?;
    call_local_transform(eng, cache, &prompt, text, max_tokens).await
}

async fn call_local_transform(
    engine: &EmbeddedEngine,
    cache: &LocalTransformCache,
    system_prompt: &str,
    text: &str,
    max_tokens: u32,
) -> Result<String, String> {
    let cache_key = transform_cache_key(system_prompt, text, max_tokens);
    if let Some(hit) = cache.get(cache_key).await {
        return Ok(hit);
    }

    let result = engine.infer(system_prompt, text, max_tokens).await?;
    cache.put(cache_key, result.clone()).await;
    Ok(result)
}


fn extract_text_from_openai_json(raw: &str) -> Option<String> {
    let v: Value = serde_json::from_str(raw).ok()?;
    v.pointer("/choices/0/message/content")
        .and_then(|x| x.as_str())
        .map(|s| s.to_string())
}

fn extract_text_from_sse(raw_sse: &str) -> String {
    let mut out = String::new();
    for line in raw_sse.lines() {
        let line = line.trim();
        if !line.starts_with("data:") {
            continue;
        }
        let payload = line.trim_start_matches("data:").trim();
        if payload == "[DONE]" || payload.is_empty() {
            continue;
        }
        if let Ok(v) = serde_json::from_str::<Value>(payload) {
            if let Some(delta) = v
                .pointer("/choices/0/delta/content")
                .and_then(|x| x.as_str())
            {
                out.push_str(delta);
                continue;
            }
            if let Some(msg) = v
                .pointer("/choices/0/message/content")
                .and_then(|x| x.as_str())
            {
                out.push_str(msg);
            }
        }
    }
    out
}

fn sse_text_response(content: String, status: StatusCode) -> Response {
    let chunk_payload = json!({
        "id": "chatcmpl-cortex-proxy",
        "object": "chat.completion.chunk",
        "choices": [
            {
                "index": 0,
                "delta": { "content": content },
                "finish_reason": serde_json::Value::Null
            }
        ]
    });

    let stop_payload = json!({
        "id": "chatcmpl-cortex-proxy",
        "object": "chat.completion.chunk",
        "choices": [
            {
                "index": 0,
                "delta": {},
                "finish_reason": "stop"
            }
        ]
    });

    let body = format!(
        "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
        chunk_payload,
        stop_payload
    );

    let mut response = Response::new(axum::body::Body::from(body));
    *response.status_mut() = status;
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
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_happy_path_without_notices() {
        let payload = "Operation completed successfully";
        let actual = compose_stream_text(false, None, payload);
        assert_eq!(actual, payload);
    }

    #[test]
    fn stream_forward_fallback_injects_warning_first() {
        let payload = "Robot payload";
        let actual = compose_stream_text(true, None, payload);
        assert!(actual.starts_with(FORWARD_FALLBACK_NOTICE));
        assert!(actual.ends_with(payload));
    }

    #[test]
    fn stream_reverse_fallback_keeps_robot_payload() {
        let payload = "[ACT]: IMPLEMENTED [FILE]: dashboard.tsx [LOGIC]: ...";
        let extra_notice = "> ⚠️ **Cortex Proxy Notice:** Cloud response too long for local decompression.\n\n";
        let actual = compose_stream_text(false, Some(extra_notice), payload);
        assert!(actual.starts_with(extra_notice));
        assert!(actual.contains("[ACT]: IMPLEMENTED"));
        assert!(actual.ends_with(payload));
    }

    #[test]
    fn metrics_snapshot_reads_atomic_counters() {
        let m = ProxyMetrics::default();
        m.cloud_buffer_ms.store(10, Ordering::Relaxed);
        m.local_decompress_ms.store(20, Ordering::Relaxed);
        m.fallback_forward_count.store(2, Ordering::Relaxed);
        m.fallback_decompress_count.store(3, Ordering::Relaxed);

        let snap = snapshot_metrics(&m);
        assert_eq!(snap.cloud_buffer_ms, 10);
        assert_eq!(snap.local_decompress_ms, 20);
        assert_eq!(snap.fallback_forward_count, 2);
        assert_eq!(snap.fallback_decompress_count, 3);
    }
}
