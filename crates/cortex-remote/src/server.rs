//! # server — cortex-remote MCP HTTP/SSE gateway
//!
//! ## Transport
//!
//! Implements the standard MCP HTTP + SSE transport:
//!
//! | Endpoint         | Method | Purpose                                              |
//! |------------------|--------|------------------------------------------------------|
//! | `/sse`           | GET    | SSE stream — sends `endpoint` event on connect.      |
//! | `/message`       | POST   | JSON-RPC 2.0 request/response over HTTP.             |
//! | `/health`        | GET    | Liveness probe — public, no auth required.           |
//!
//! ## Authentication
//!
//! All routes **except `/health`** require an `Authorization: Bearer <token>`
//! header. The expected token is read from `CORTEX_FLEET_SECRET`.
//! Startup fails fast when this variable is missing or empty.
//!
//! ## JSON-RPC methods handled
//!
//! | Method                     | Description                              |
//! |----------------------------|------------------------------------------|
//! | `initialize`               | Handshake — returns server capabilities. |
//! | `notifications/initialized`| Ack from client (no response body).      |
//! | `tools/list`               | Returns the registered tool schemas.     |
//! | `tools/call`               | Invokes a tool and returns its output.   |

use std::convert::Infallible;

use anyhow::Result;
use axum::{
    Json, Router,
    body::Body,
    extract::Request,
    http::{StatusCode, header},
    middleware::Next,
    response::{
        IntoResponse, Response,
        sse::{Event, KeepAlive, Sse},
    },
    routing::{get, post},
};
use futures_util::stream;
use serde_json::{Value, json};
use tower_http::cors::CorsLayer;

use crate::tools;

// ── Public entry point ────────────────────────────────────────────────────────

/// Resolves the auth token from `CORTEX_FLEET_SECRET`.
fn resolve_auth_token() -> Result<String> {
    if let Ok(token) = std::env::var("CORTEX_FLEET_SECRET") {
        let token = token.trim();
        if token.is_empty() {
            anyhow::bail!("CORTEX_FLEET_SECRET is set but empty; provide a non-empty PSK");
        }
        tracing::info!("Using auth token from CORTEX_FLEET_SECRET env var");
        return Ok(token.to_string());
    }

    let secret_path = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .ok_or_else(|| anyhow::anyhow!("Could not resolve home directory for fleet secret"))?
        .join(".cortex")
        .join("fleet_secret");
    let token = std::fs::read_to_string(&secret_path)
        .map_err(|_| anyhow::anyhow!("CORTEX_FLEET_SECRET is not set and ~/.cortex/fleet_secret was not found for passive server mode"))?;
    let token = token.trim();
    if token.is_empty() {
        anyhow::bail!("~/.cortex/fleet_secret is empty; provide a non-empty PSK");
    }
    tracing::info!(
        path = %secret_path.display(),
        "Using auth token from persisted ~/.cortex/fleet_secret"
    );
    Ok(token.to_string())
}

/// Builds and runs the Axum SSE server (passive listen mode).
/// `addr` should be a `"host:port"` string, e.g. `"0.0.0.0:47475"`.
pub async fn run_passive_server(addr: &str) -> Result<()> {
    let auth_token = resolve_auth_token()?;

    // Get system information for mDNS broadcast.
    // Prefer fallible hostname API to avoid deprecated whoami::hostname().
    let hostname = whoami::fallible::hostname().unwrap_or_else(|_| "unknown-host".to_string());
    let os = std::env::consts::OS;
    let arch = std::env::consts::ARCH;
    let version = env!("CARGO_PKG_VERSION");
    let username = whoami::username();

    // Publish on mDNS before starting the server
    let _mdns = crate::mdns_publisher::MdnsPublisher::publish(
        addr,
        &hostname,
        Some(os),
        Some(arch),
        Some(version),
        Some(&username),
    )
    .await
    .map_err(|e| {
        tracing::warn!("Failed to publish on mDNS (discovery disabled): {e}");
        // Don't fail the entire server if mDNS publish fails — the server can still work
        // but won't be auto-discoverable
        e
    })
    .ok();

    // Capture the token for the middleware closure.
    let token_cap = auth_token.clone();
    let auth_layer = axum::middleware::from_fn(move |req: Request<Body>, next: Next| {
        let expected = token_cap.clone();
        async move { require_bearer(expected, req, next).await }
    });

    // Protected routes — auth_layer applied via route_layer (only these routes).
    // Public routes added AFTER route_layer are not wrapped by the middleware.
    let app = Router::new()
        .route("/sse", get(sse_handler))
        .route("/message", post(message_handler))
        .route_layer(auth_layer)
        .route("/health", get(health_handler))
        .layer(CorsLayer::permissive());

    tracing::info!("cortex-remote MCP server listening on {addr} (passive SSE mode)");

    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}

// ── Auth middleware ───────────────────────────────────────────────────────────

/// Rejects requests that do not carry the correct `Authorization: Bearer <token>`
/// header.  Uses a constant-time comparison to prevent timing-based token leaks.
async fn require_bearer(expected: String, request: Request<Body>, next: Next) -> Response {
    let provided = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|h| h.strip_prefix("Bearer "));

    let is_valid = provided
        .map(|t| constant_time_eq(t.as_bytes(), expected.as_bytes()))
        .unwrap_or(false);

    if !is_valid {
        tracing::warn!("Rejected request: invalid or missing Bearer token");
        return (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, "Bearer realm=\"cortex-remote\"")],
            Json(json!({ "error": "Unauthorized: valid Bearer token required" })),
        )
            .into_response();
    }

    next.run(request).await
}

/// Constant-time bytes comparison — prevents timing side-channel attacks.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter()
        .zip(b.iter())
        .fold(0u8, |acc, (x, y)| acc | (x ^ y))
        == 0
}

// ── Route handlers ────────────────────────────────────────────────────────────

/// `GET /sse`
///
/// Opens an SSE stream and immediately sends a single `endpoint` event that
/// tells MCP clients where to POST messages.  A keep-alive ping is sent every
/// 15 s so TCP connections are not dropped by idle timeouts.
async fn sse_handler() -> Sse<impl futures_util::Stream<Item = Result<Event, Infallible>>> {
    let event_stream = stream::once(async {
        Ok::<Event, Infallible>(Event::default().event("endpoint").data("/message"))
    });

    Sse::new(event_stream).keep_alive(KeepAlive::default())
}

/// `POST /message`
///
/// Accepts a JSON-RPC 2.0 request body and returns the JSON-RPC response
/// directly in the HTTP response body.
async fn message_handler(Json(payload): Json<Value>) -> Json<Value> {
    Json(dispatch(payload).await)
}

/// `GET /health`
async fn health_handler() -> Json<Value> {
    Json(json!({ "status": "ok", "server": "cortex-remote" }))
}

// ── JSON-RPC dispatcher ───────────────────────────────────────────────────────

/// Dispatches a JSON-RPC request to the correct MCP handler and returns the
/// response `Value`.  `pub(crate)` so the reverse-tunnel client can re-use it
/// without duplicating protocol logic.
pub(crate) async fn dispatch(req: Value) -> Value {
    let id = req.get("id").cloned().unwrap_or(Value::Null);
    let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");
    let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

    tracing::debug!(method, "MCP request");

    match method {
        "initialize" => rpc_ok(id, initialize_result()),

        // Notifications are fire-and-forget — clients don't expect a response.
        // Return null so axum has something to serialize; clients ignore it.
        "notifications/initialized" => Value::Null,

        "tools/list" => rpc_ok(id, json!({ "tools": tools::list() })),

        "tools/call" => tools_call(id, params).await,

        other => {
            tracing::warn!(method = other, "unrecognized MCP method");
            rpc_error(id, -32601, format!("Method not found: {other}"))
        }
    }
}

/// Returns true when an inbound JSON-RPC payload is a tool execution request.
/// Reverse-tunnel mode uses this to drive idle-suicide logic.
pub(crate) fn is_tool_call_request(req: &Value) -> bool {
    req.get("method")
        .and_then(|m| m.as_str())
        .map(|m| m == "tools/call")
        .unwrap_or(false)
}

// ── MCP method implementations ────────────────────────────────────────────────

fn initialize_result() -> Value {
    json!({
        "protocolVersion": "2024-11-05",
        "capabilities": {
            "tools": {}
        },
        "serverInfo": {
            "name": "cortex-remote",
            "version": env!("CARGO_PKG_VERSION")
        }
    })
}

async fn tools_call(id: Value, params: Value) -> Value {
    let name = match params.get("name").and_then(Value::as_str) {
        Some(n) => n.to_owned(),
        None => {
            return rpc_error(id, -32602, "tools/call requires a 'name' field".into());
        }
    };

    let arguments = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));

    tracing::info!(tool = %name, "tool/call");

    // tools::dispatch returns Vec<Value> — each entry is an MCP content item
    // (type: "text" | "image"), ready to embed directly into the response.
    match tools::dispatch(&name, &arguments).await {
        Ok(content) => rpc_ok(id, json!({ "content": content })),
        Err(e) => {
            tracing::error!(tool = %name, error = %e, "tool execution failed");
            rpc_ok(
                id,
                json!({
                    "content": [{ "type": "text", "text": format!("Error: {e}") }],
                    "isError": true
                }),
            )
        }
    }
}

// ── JSON-RPC helpers ──────────────────────────────────────────────────────────

fn rpc_ok(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn rpc_error(id: Value, code: i32, message: String) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message }
    })
}
