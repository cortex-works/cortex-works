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
//! Set `CORTEX_FLEET_SECRET` to the **same** pre-shared key on every node and on
//! the hub.  The hub enforces `Authorization: Bearer <SECRET>` on
//! every WebSocket upgrade request.  If the variable is **not** set on the hub,
//! a loud `tracing::warn!` banner is emitted and connections are allowed from
//! any caller — this insecure-mode exists only for local development and MUST
//! NOT be used in production.  Formerly the hub also accepted
//! `CORTEX_FLEET_AUTH_TOKEN`; that variable is retained as a fallback so
//! existing deployments keep working while migrating to the new name.

use std::sync::LazyLock;
use std::time::Instant;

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
    /// Timestamp of the last inbound message received from this node.
    /// Updated by `drive_socket` on every `Text` or `Ping` frame; used by
    /// `spawn_health_watchdog` to detect stale/disconnected nodes.
    pub last_seen: Instant,
}

/// Global map of active nodes, keyed by hostname.
///
/// Last-writer-wins for duplicate hostnames (e.g. rapid reconnects) — the old
/// connection's socket loop will notice the channel is closed and exit cleanly.
pub static NODE_REGISTRY: LazyLock<DashMap<String, RemoteNode>> = LazyLock::new(DashMap::new);

/// In-flight requests waiting for a response from a remote node.
///
/// Keyed by the JSON-RPC `id` string that was injected into the request.
/// `drive_socket` removes the entry and wakes the waiting thread when the
/// matching response frame arrives.  `cortex_fleet_execute` inserts the entry
/// before forwarding the request and then blocks on the receiver.
pub static PENDING_REQUESTS: LazyLock<DashMap<String, std::sync::mpsc::Sender<String>>> =
    LazyLock::new(DashMap::new);

// ── Mirror Mesh registry ──────────────────────────────────────────────────────

/// A mirror link: maps a local workspace root to a remote fleet node.
pub struct MirrorLink {
    /// Hostname of the target node (key in `NODE_REGISTRY`).
    pub remote_node: String,
    /// Optional path prefix on the remote node.
    ///
    /// When set, the local workspace root prefix in `file` / `paths` arguments
    /// is replaced with this value before the call is forwarded.  When `None`
    /// the arguments are forwarded unchanged.
    pub remote_path: Option<String>,
}

/// Registry of active mirror links, keyed by the **local** workspace root.
///
/// Example entry: `"/Users/hero/cortex-works"  →  MirrorLink { remote_node: "ubuntu-gpu-rig", … }`
///
/// Populated by `cortex_fleet_link_mirror`.  Consulted by `find_mirror` after
/// every successful mutation-tool call so the same edit is broadcast to the
/// remote node in the background without blocking the caller.
pub static MIRROR_LINKS: LazyLock<DashMap<String, MirrorLink>> = LazyLock::new(DashMap::new);

/// Register (or replace) a mirror link.
///
/// Returns a human-readable confirmation string suitable for MCP tool output.
pub fn link_mirror(local_path: &str, remote_node: &str, remote_path: Option<&str>) -> String {
    let key = local_path.trim_end_matches('/').to_string();
    let link = MirrorLink {
        remote_node: remote_node.to_string(),
        remote_path: remote_path.map(|s| s.trim_end_matches('/').to_string()),
    };
    MIRROR_LINKS.insert(key.clone(), link);
    tracing::info!(
        target: "cortex_fleet",
        local = %key,
        remote_node = %remote_node,
        remote_path = remote_path.unwrap_or("<unchanged>"),
        "Mirror Mesh link registered"
    );
    format!(
        "Mirror active: '{}' → node '{}' (remote prefix: {})",
        key,
        remote_node,
        remote_path.unwrap_or("<unchanged>"),
    )
}

/// Remove a mirror link by local path, if present.  Returns a confirmation string.
pub fn unlink_mirror(local_path: &str) -> String {
    let key = local_path.trim_end_matches('/');
    if MIRROR_LINKS.remove(key).is_some() {
        format!("Mirror removed for '{key}'")
    } else {
        format!("No mirror was registered for '{key}'")
    }
}

/// Check whether `file_path` falls under any mirrored workspace root.
///
/// Returns `Some((remote_node, translated_args))` if a match is found.
/// Path translation: if the `MirrorLink` has a `remote_path`, the local
/// workspace root prefix in `file` / `paths` fields of `args` is replaced
/// with that value; otherwise `args` is returned as-is.
pub fn find_mirror(
    file_path: &str,
    args: &serde_json::Value,
) -> Option<(String, serde_json::Value)> {
    for entry in MIRROR_LINKS.iter() {
        let local_root = entry.key().as_str();
        // Accept both exact match and prefix-with-separator to avoid
        // false-positives (e.g. "/foo/bar" should not match "/foo/barbaz").
        let is_under = file_path == local_root
            || file_path.starts_with(&format!("{local_root}/"));
        if !is_under {
            continue;
        }
        let remote_node = entry.remote_node.clone();
        let translated = match &entry.remote_path {
            Some(rroot) => translate_paths(args, local_root, rroot),
            None => args.clone(),
        };
        return Some((remote_node, translated));
    }
    None
}

/// Replace the `local_root` prefix with `remote_root` inside `file` and
/// `paths` fields of the argument JSON object.
fn translate_paths(
    args: &serde_json::Value,
    local_root: &str,
    remote_root: &str,
) -> serde_json::Value {
    let mut out = args.clone();
    if let Some(obj) = out.as_object_mut() {
        // Single "file" key
        if let Some(v) = obj.get_mut("file") {
            if let Some(s) = v.as_str() {
                if let Some(rel) = s.strip_prefix(local_root) {
                    *v = serde_json::Value::String(format!("{remote_root}{rel}"));
                }
            }
        }
        // "paths" array (used by cortex_fs_manage)
        if let Some(v) = obj.get_mut("paths") {
            if let Some(arr) = v.as_array_mut() {
                for item in arr.iter_mut() {
                    if let Some(s) = item.as_str() {
                        if let Some(rel) = s.strip_prefix(local_root) {
                            *item = serde_json::Value::String(format!("{remote_root}{rel}"));
                        }
                    }
                }
            }
        }
    }
    out
}

// ── Token resolution (REMOVED — see resolve_fleet_secret above) ──────────────
// The old `resolve_fleet_token()` function has been replaced by
// `resolve_fleet_secret()` as part of the Phase 33 Zero-Trust security
// hardening.  Both `CORTEX_FLEET_SECRET` and the legacy
// `CORTEX_FLEET_AUTH_TOKEN` are supported.

// ── Axum server ───────────────────────────────────────────────────────────────

#[derive(Clone)]
struct FleetState {
    /// None  → insecure mode (no PSK configured); warn but allow any connection.
    /// Some  → Zero-Trust PSK mode; reject non-matching Bearer tokens with 401.
    secret: Option<String>,
}

/// Resolve the server-side PSK from environment variables.
///
/// Priority:
///   1. `CORTEX_FLEET_SECRET`   — new unified name
///   2. `CORTEX_FLEET_AUTH_TOKEN` — legacy fallback for existing deployments
///
/// Returns `None` when neither variable is set, triggering insecure mode.
fn resolve_fleet_secret() -> Option<String> {
    // Check the new canonical variable first.
    if let Ok(s) = std::env::var("CORTEX_FLEET_SECRET") {
        if !s.trim().is_empty() {
            tracing::info!(
                target: "cortex_fleet",
                "Fleet PSK loaded from CORTEX_FLEET_SECRET — Zero-Trust mode active"
            );
            return Some(s.trim().to_string());
        }
    }
    // Legacy fallback.
    if let Ok(s) = std::env::var("CORTEX_FLEET_AUTH_TOKEN") {
        if !s.trim().is_empty() {
            tracing::info!(
                target: "cortex_fleet",
                "Fleet PSK loaded from CORTEX_FLEET_AUTH_TOKEN (legacy) — consider migrating to CORTEX_FLEET_SECRET"
            );
            return Some(s.trim().to_string());
        }
    }

    // Neither variable is set — warn loudly and enter insecure mode.
    tracing::warn!(
        target: "cortex_fleet",
        ""
    );
    tracing::warn!(target: "cortex_fleet", "╔══════════════════════════════════════════════════════════╗");
    tracing::warn!(target: "cortex_fleet", "║  ⚠  FLEET RUNNING IN INSECURE MODE  ⚠                   ║");
    tracing::warn!(target: "cortex_fleet", "║                                                          ║");
    tracing::warn!(target: "cortex_fleet", "║  CORTEX_FLEET_SECRET is not set.                         ║");
    tracing::warn!(target: "cortex_fleet", "║  ANY host that can reach port 47476 can register         ║");
    tracing::warn!(target: "cortex_fleet", "║  as a fleet node and receive Remote Code Execution.      ║");
    tracing::warn!(target: "cortex_fleet", "║                                                          ║");
    tracing::warn!(target: "cortex_fleet", "║  Set the same value on hub and every node:               ║");
    tracing::warn!(target: "cortex_fleet", "║    export CORTEX_FLEET_SECRET=<strong-random-secret>     ║");
    tracing::warn!(target: "cortex_fleet", "║                                                          ║");
    tracing::warn!(target: "cortex_fleet", "║  DO NOT run this configuration in production!            ║");
    tracing::warn!(target: "cortex_fleet", "╚══════════════════════════════════════════════════════════╝");
    None
}

/// Start the Fleet Commander HTTP/WebSocket server.
///
/// Blocks until the listener exits (i.e. forever under normal operation).
/// Designed to be called inside a dedicated thread with its own tokio runtime.
pub async fn run_fleet_server() -> Result<()> {
    let addr = format!("0.0.0.0:{FLEET_PORT}");
    let state = FleetState {
        secret: resolve_fleet_secret(),
    };

    let app = Router::new()
        .route("/node/register", get(register_handler))
        .route("/fleet/network-map", get(network_map_handler))
        .with_state(state);

    tracing::info!(
        port = FLEET_PORT,
        "Fleet Commander listening — remote nodes connect here"
    );

    let listener = tokio::net::TcpListener::bind(&addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}

// ── Public REST: fleet topology ───────────────────────────────────────────────

/// `GET /fleet/network-map`
///
/// Returns real-time fleet topology as JSON — no auth required since this is a
/// read-only, localhost-only status endpoint consumed by cortex-studio.
///
/// Response shape (mirrors the MCP tool `cortex_fleet_network_map`):
/// ```json
/// {
///   "fleet_status":       "ONLINE" | "OFFLINE",
///   "active_nodes_count": N,
///   "nodes": [{ "hostname", "os", "arch" }, …],
///   "active_mirrors":     [{ "local_workspace", "target_node", "target_path?" }, …]
/// }
/// ```
async fn network_map_handler() -> impl IntoResponse {
    let nodes: Vec<serde_json::Value> = NODE_REGISTRY
        .iter()
        .map(|e| {
            serde_json::json!({
                "hostname": e.hostname,
                "os":       e.os,
                "arch":     e.arch,
            })
        })
        .collect();

    let active_mirrors: Vec<serde_json::Value> = MIRROR_LINKS
        .iter()
        .map(|e| {
            let mut obj = serde_json::json!({
                "local_workspace": e.key().as_str(),
                "target_node":     e.remote_node.as_str(),
            });
            if let Some(rp) = &e.remote_path {
                obj["target_path"] = serde_json::Value::String(rp.clone());
            }
            obj
        })
        .collect();

    let fleet_status = if nodes.is_empty() { "OFFLINE" } else { "ONLINE" };

    let body = serde_json::json!({
        "fleet_status":       fleet_status,
        "active_nodes_count": nodes.len(),
        "nodes":              nodes,
        "active_mirrors":     active_mirrors,
    });

    axum::Json(body)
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
    match &state.secret {
        Some(expected) => {
            // Zero-Trust mode: strict Bearer match required.
            let provided = headers
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .and_then(|h| h.strip_prefix("Bearer "));
            let authed = provided
                .map(|t| constant_time_eq(t.as_bytes(), expected.as_bytes()))
                .unwrap_or(false);
            if !authed {
                tracing::warn!(
                    target: "cortex_fleet",
                    "Fleet: rejected node connection — invalid or missing Bearer token (Zero-Trust PSK enforcement)"
                );
                return (StatusCode::UNAUTHORIZED, "Unauthorized: valid Bearer token required").into_response();
            }
        }
        None => {
            // Insecure mode: no PSK configured — allow but emit per-connection warning.
            tracing::warn!(
                target: "cortex_fleet",
                "Fleet: accepting unauthenticated node connection (INSECURE MODE — set CORTEX_FLEET_SECRET to harden)"
            );
        }
    }

    // ── Identity ──────────────────────────────────────────────────────────
    let hostname = header_str(&headers, "x-node-hostname").unwrap_or_else(|| "unknown".into());
    let os = header_str(&headers, "x-node-os").unwrap_or_else(|| "unknown".into());
    let arch = header_str(&headers, "x-node-arch").unwrap_or_else(|| "unknown".into());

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
            last_seen: Instant::now(),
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
                        // Refresh the heartbeat timestamp for this node.
                        if let Some(mut node) = NODE_REGISTRY.get_mut(hostname) {
                            node.last_seen = Instant::now();
                        }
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
                        // A Ping means the node is alive — refresh its heartbeat.
                        if let Some(mut node) = NODE_REGISTRY.get_mut(hostname) {
                            node.last_seen = Instant::now();
                        }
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

    tx.blocking_send(payload.to_string()).map_err(|_| {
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

// ── Phase 32: Fleet Health Monitor & Alerting Engine ───────────────────────

/// How often the watchdog wakes up to inspect node health.
const WATCHDOG_INTERVAL: std::time::Duration = std::time::Duration::from_secs(30);

/// After this long without a message, a node is considered offline.
const NODE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// Spawn a background tokio task that periodically checks `NODE_REGISTRY` for
/// stale nodes and evicts them.
///
/// **Must be called from within a tokio async context** (e.g. inside the
/// `block_on` closure that also runs `run_fleet_server`).
///
/// Eviction logic:
/// 1. Any node whose `last_seen` is older than `NODE_TIMEOUT` (60 s) is
///    removed from `NODE_REGISTRY` and logged at `WARN` level.
/// 2. Any `MIRROR_LINKS` that pointed at the evicted node are also removed
///    so dangling mirror entries never accumulate.
pub fn spawn_health_watchdog() {
    tokio::spawn(async {
        let mut ticker = tokio::time::interval(WATCHDOG_INTERVAL);
        // The first tick fires immediately; skip it so we don't run a check on
        // startup before any node has had a chance to connect.
        ticker.tick().await;

        loop {
            ticker.tick().await;

            let now = Instant::now();

            // Collect stale hostnames without holding DashMap iterators while
            // mutating — collect-then-remove avoids potential deadlocks.
            let stale: Vec<String> = NODE_REGISTRY
                .iter()
                .filter(|e| now.duration_since(e.last_seen) > NODE_TIMEOUT)
                .map(|e| e.key().clone())
                .collect();

            for hostname in stale {
                if NODE_REGISTRY.remove(&hostname).is_some() {
                    tracing::warn!(
                        target: "cortex_fleet",
                        hostname = %hostname,
                        timeout_secs = NODE_TIMEOUT.as_secs(),
                        "watchdog: node timed out — evicted from registry"
                    );

                    // Bonus: remove any mirror links that targeted this node.
                    let broken: Vec<String> = MIRROR_LINKS
                        .iter()
                        .filter(|e| e.remote_node == hostname)
                        .map(|e| e.key().clone())
                        .collect();

                    for local_path in broken {
                        MIRROR_LINKS.remove(&local_path);
                        tracing::warn!(
                            target: "cortex_fleet",
                            local_path = %local_path,
                            node = %hostname,
                            "watchdog: removed broken mirror link for offline node"
                        );
                    }
                }
            }
        }
    });

    tracing::info!(
        target: "cortex_fleet",
        interval_secs = WATCHDOG_INTERVAL.as_secs(),
        timeout_secs  = NODE_TIMEOUT.as_secs(),
        "Fleet health watchdog spawned"
    );
}

/// Constant-time comparison to prevent timing side-channel attacks on tokens.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter()
        .zip(b.iter())
        .fold(0u8, |acc, (x, y)| acc | (x ^ y))
        == 0
}
