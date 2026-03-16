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
//! | `/health`        | GET    | Liveness probe (returns `{"status":"ok"}`).          |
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
    response::sse::{Event, KeepAlive, Sse},
    routing::{get, post},
};
use futures_util::stream;
use serde_json::{Value, json};
use tower_http::cors::CorsLayer;

use crate::tools;

// ── Public entry point ────────────────────────────────────────────────────────

/// Builds and runs the Axum server.  Blocks until the process is killed.
pub async fn run() -> Result<()> {
    let app = Router::new()
        .route("/sse", get(sse_handler))
        .route("/message", post(message_handler))
        .route("/health", get(health_handler))
        .layer(CorsLayer::permissive());

    let addr = "0.0.0.0:47475";
    tracing::info!("cortex-remote MCP server listening on {addr}");

    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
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

async fn dispatch(req: Value) -> Value {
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

    match tools::dispatch(&name, &arguments).await {
        Ok(output) => rpc_ok(
            id,
            json!({
                "content": [{ "type": "text", "text": output }]
            }),
        ),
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
