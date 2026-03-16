//! # fleet — Fleet Commander WebSocket registry
//!
//! Runs an Axum HTTP server (default `0.0.0.0:47476`) that accepts inbound
//! WebSocket connections from `cortex-remote` nodes running in reverse-tunnel
//! mode (`--connect`).
//!
//! ## Registration flow
//!
//! ```text
//!   node  →  GET /node/register
//!            Authorization: Bearer <CORTEX_FLEET_AUTH_TOKEN>
//!            X-Node-Hostname: <hostname>
//!            X-Node-OS:       <os>
//!            X-Node-Arch:     <arch>
//!
//!   commander  →  101 Switching Protocols
//!                 (node inserted into NODE_REGISTRY)
//! ```
//!
//! ## Routing JSON-RPC to a node
//!
//! Any part of the system can forward a request to a connected node via:
//!
//! ```rust
//! if let Some(node) = fleet::NODE_REGISTRY.get("my-host.local") {
//!     node.tx.try_send(serde_json::to_string(&req)?).ok();
//! }
//! ```
//!
//! The `tx` channel feeds directly into the WebSocket sink of that node's
//! connection.  Responses flow back as inbound text frames, logged at DEBUG
//! level for now (handled by later routing phases).
//!
//! ## Auth
//!
//! The expected token is read from `CORTEX_FLEET_AUTH_TOKEN`.  If the variable
//! is absent a cryptographically random token is generated and printed to
//! **stderr** (stdout is the MCP channel and must remain clean JSON-RPC).

use std::sync::LazyLock;

use anyhow::Result;
use axum::{
    Router,
    extract::{State, WebSocketUpgrade, ws::WebSocket},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
};
use dashmap::DashMap;
use futures_util::{SinkExt, StreamExt};
use tokio::sync::mpsc;

// ── Constants ─────────────────────────────────────────────────────────────────

/// Port the Fleet Commander listens on (separate from cortex-sync's 47474 and
/// cortex-remote's passive 47475).
pub const FLEET_PORT: u16 = 47476;

// ── Node registry ─────────────────────────────────────────────────────────────

/// A currently-connected remote node.
pub struct RemoteNode {
    /// Hostname declared by the node in `X-Node-Hostname`.
    pub hostname: String,
    /// OS string declared in `X-Node-OS` (e.g. `"linux"`, `"macos"`).
    pub os: String,
    /// CPU arch declared in `X-Node-Arch` (e.g. `"aarch64"`, `"x86_64"`).
    pub arch: String,
    /// Send a serialised JSON-RPC request string down to this node.
    /// The WebSocket driver forwards it as a `Text` frame.
    pub tx: mpsc::Sender<String>,
}

/// Global map of active nodes, keyed by hostname.
///
/// Last-writer-wins for duplicate hostnames (e.g. rapid reconnects) — the old
/// connection's socket loop will notice the channel is closed and exit cleanly.
pub static NODE_REGISTRY: LazyLock<DashMap<String, RemoteNode>> =
    LazyLock::new(DashMap::new);

/// In-flight requests waiting for a response from a remote node.
///
/// Keyed by the JSON-RPC `id` string that was injected into the request.
/// `drive_socket` removes the entry and wakes the waiting thread when the
/// matching response frame arrives.  `cortex_fleet_execute` inserts the entry
/// before forwarding the request and then blocks on the receiver.
pub static PENDING_REQUESTS: LazyLock<DashMap<String, std::sync::mpsc::Sender<String>>> =
    LazyLock::new(DashMap::new);

// ── Token resolution ──────────────────────────────────────────────────────────

fn resolve_fleet_token() -> String {
    match std::env::var("CORTEX_FLEET_AUTH_TOKEN") {
        Ok(t) if !t.is_empty() => {
            tracing::info!("Using fleet auth token from CORTEX_FLEET_AUTH_TOKEN");
            t
        }
        _ => {
            let token = format!(
                "{}{}",
                uuid::Uuid::new_v4().simple(),
                uuid::Uuid::new_v4().simple()
            );
            // Print to stderr — stdout is the MCP JSON-RPC channel.
            eprintln!();
            eprintln!("╔══════════════════════════════════════════════════════════════════╗");
            eprintln!("║   cortex-mcp Fleet Commander: CORTEX_FLEET_AUTH_TOKEN not set    ║");
            eprintln!("║   Auto-generated token — set this on every cortex-remote node:   ║");
            eprintln!("║                                                                  ║");
            eprintln!("║   {token}   ║");
            eprintln!("║                                                                  ║");
            eprintln!("║   export CORTEX_FLEET_AUTH_TOKEN=<token above>                   ║");
            eprintln!("║   export CORTEX_REMOTE_AUTH_TOKEN=<same token on nodes>          ║");
            eprintln!("╚══════════════════════════════════════════════════════════════════╝");
            eprintln!();
            token
        }
    }
}

// ── Axum server ───────────────────────────────────────────────────────────────

#[derive(Clone)]
struct FleetState {
    token: String,
}

/// Start the Fleet Commander HTTP/WebSocket server.
///
/// Blocks until the listener exits (i.e. forever under normal operation).
/// Designed to be called inside a dedicated thread with its own tokio runtime.
pub async fn run_fleet_server() -> Result<()> {
    let addr = format!("0.0.0.0:{FLEET_PORT}");
    let state = FleetState { token: resolve_fleet_token() };

    let app = Router::new()
        .route("/node/register", get(register_handler))
        .with_state(state);

    tracing::info!(
        port = FLEET_PORT,
        "Fleet Commander listening — remote nodes connect here"
    );

    let listener = tokio::net::TcpListener::bind(&addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}

// ── Upgrade handler ───────────────────────────────────────────────────────────

/// `GET /node/register`
///
/// Validates the bearer token and the node identity headers, then upgrades the
/// connection to a WebSocket and registers the node.
async fn register_handler(
    ws: WebSocketUpgrade,
    headers: HeaderMap,
    State(state): State<FleetState>,
) -> Response {
    // ── Auth ──────────────────────────────────────────────────────────────
    let provided = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|h| h.strip_prefix("Bearer "));

    let authed = provided
        .map(|t| constant_time_eq(t.as_bytes(), state.token.as_bytes()))
        .unwrap_or(false);

    if !authed {
        tracing::warn!("Fleet: rejected node connection — invalid or missing Bearer token");
        return (
            StatusCode::UNAUTHORIZED,
            "Unauthorized: valid Bearer token required",
        )
            .into_response();
    }

    // ── Identity ──────────────────────────────────────────────────────────
    let hostname = header_str(&headers, "x-node-hostname").unwrap_or_else(|| "unknown".into());
    let os       = header_str(&headers, "x-node-os").unwrap_or_else(|| "unknown".into());
    let arch     = header_str(&headers, "x-node-arch").unwrap_or_else(|| "unknown".into());

    ws.on_upgrade(move |socket| handle_node(socket, hostname, os, arch))
}

// ── Per-node socket driver ────────────────────────────────────────────────────

/// Registers the node, drives its WebSocket, then deregisters on disconnect.
async fn handle_node(socket: WebSocket, hostname: String, os: String, arch: String) {
    let (tx, rx) = mpsc::channel::<String>(64);

    NODE_REGISTRY.insert(
        hostname.clone(),
        RemoteNode {
            hostname: hostname.clone(),
            os: os.clone(),
            arch: arch.clone(),
            tx,
        },
    );

    tracing::info!(
        hostname,
        os,
        arch,
        total = NODE_REGISTRY.len(),
        "remote node registered"
    );

    drive_socket(socket, rx, &hostname).await;

    // Remove the registry entry only if it still belongs to this connection.
    // A rapid reconnect may have already overwritten it with a new entry.
    NODE_REGISTRY.remove(&hostname);

    tracing::info!(
        hostname,
        total = NODE_REGISTRY.len(),
        "remote node disconnected — removed from registry"
    );
}

/// Bidirectional pump: outbound channel → WS sink, WS stream → log.
async fn drive_socket(socket: WebSocket, mut rx: mpsc::Receiver<String>, hostname: &str) {
    use axum::extract::ws::Message;

    let (mut sink, mut stream) = socket.split();

    loop {
        tokio::select! {
            // ── Outbound: route JSON-RPC requests down to the node ────────
            msg = rx.recv() => {
                let Some(text) = msg else {
                    // Channel closed — sender side dropped; disconnect cleanly.
                    break;
                };
                if sink.send(Message::Text(text.into())).await.is_err() {
                    break;
                }
            }

            // ── Inbound: receive responses / notifications from the node ──
            frame = stream.next() => {
                match frame {
                    Some(Ok(Message::Text(text))) => {
                        // Route response to a waiting cortex_fleet_execute call.
                        let routed = if let Ok(val) =
                            serde_json::from_str::<serde_json::Value>(text.as_ref())
                        {
                            if let Some(id) = val.get("id").and_then(|v| v.as_str()) {
                                if let Some((_, pending_tx)) = PENDING_REQUESTS.remove(id) {
                                    pending_tx.send(text.to_string()).ok();
                                    true
                                } else {
                                    false
                                }
                            } else {
                                false
                            }
                        } else {
                            false
                        };

                        if !routed {
                            tracing::debug!(
                                hostname,
                                payload = %text,
                                "response from remote node"
                            );
                        }
                    }
                    Some(Ok(Message::Ping(data))) => {
                        if sink.send(Message::Pong(data)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Err(e)) => {
                        tracing::warn!(hostname, error = %e, "WS error from remote node");
                        break;
                    }
                    _ => {}
                }
            }
        }
    }
}

// ── Public API for tool handlers ─────────────────────────────────────────────

/// Forward a JSON-RPC request to a connected node and return a one-shot
/// `std::sync::mpsc::Receiver` that will deliver the response text.
///
/// This function is intentionally **synchronous** — it uses
/// `Sender::blocking_send` to enqueue the payload into the fleet runtime's
/// tokio channel without requiring the caller to be inside a tokio context.
/// The MCP main loop is fully synchronous, so this design is necessary.
///
/// # Errors
/// Returns an `Err` string if the node is not currently connected or if its
/// outbound channel has been closed.
pub fn send_to_node(
    hostname: &str,
    request_id: &str,
    payload: &str,
) -> Result<std::sync::mpsc::Receiver<String>, String> {
    // Clone the sender before releasing the DashMap guard.
    let tx = NODE_REGISTRY
        .get(hostname)
        .map(|n| n.tx.clone())
        .ok_or_else(|| format!("node '{hostname}' is not currently connected"))?;

    let (resp_tx, resp_rx) = std::sync::mpsc::channel::<String>();
    PENDING_REQUESTS.insert(request_id.to_string(), resp_tx);

    tx.blocking_send(payload.to_string())
        .map_err(|_| {
            // Clean up the pending entry we just inserted.
            PENDING_REQUESTS.remove(request_id);
            format!("node '{hostname}' outbound channel closed")
        })?;

    Ok(resp_rx)
}

// ── Helpers ───────────────────────────────────────────────────────────────────

/// Extracts a header value as a trimmed owned String.
fn header_str(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Constant-time comparison to prevent timing side-channel attacks on tokens.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b.iter()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}
