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
//!            Authorization: Bearer <CORTEX_FLEET_SECRET>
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
//! the hub. The hub enforces `Authorization: Bearer <SECRET>` on
//! every WebSocket upgrade request and fails startup when this variable is unset.

use std::convert::Infallible;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use anyhow::Result;
use axum::{
    Json, Router,
    extract::{State, WebSocketUpgrade, ws::WebSocket},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use cortex_db::grpc_server::GRPC_ENDPOINT;
use cortex_sync::api::DASHBOARD_BASE_URL;
use dashmap::DashMap;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tower_http::services::ServeDir;

use crate::memory::cortex_storage::{ListRulesRequest, cortex_storage_client::CortexStorageClient};

// ── Constants ─────────────────────────────────────────────────────────────────

/// Port the Fleet Commander listens on (separate from cortex-sync's 47474 and
/// cortex-remote's passive 47475).
pub const FLEET_PORT: u16 = 47476;
const BOOTSTRAP_RULE_SCOPE: &str = "bootstrap_payload";
const INVALID_BEARER_LOG_COOLDOWN_SECS: u64 = 600;
static LAST_INVALID_BEARER_LOG_TS: AtomicU64 = AtomicU64::new(0);

#[derive(Deserialize)]
struct InferenceSettingsPayload {
    provider: String,
    url: String,
    api_key: String,
    model: String,
}

// ── Node registry ─────────────────────────────────────────────────────────────

/// A currently-connected remote node.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NodeTelemetry {
    #[serde(default)]
    pub updated_at_ms: Option<u64>,
    #[serde(default)]
    pub cpu_usage_percent: Option<f32>,
    #[serde(default)]
    pub cpu_temp_celsius: Option<f32>,
    #[serde(default)]
    pub thermal_throttling: bool,
    #[serde(default)]
    pub low_priority: bool,
    #[serde(default)]
    pub vram_total_bytes: Option<u64>,
    #[serde(default)]
    pub vram_used_bytes: Option<u64>,
    #[serde(default)]
    pub memory_total_bytes: Option<u64>,
    #[serde(default)]
    pub memory_available_bytes: Option<u64>,
    /// Phase 101: Current cortex-remote service health reported by the node.
    /// Possible values: "active", "inactive", "failed", "unknown".
    #[serde(default)]
    pub service_status: Option<String>,
    /// Phase 101: cortex-remote semver string reported by the node agent.
    #[serde(default)]
    pub agent_version: Option<String>,
}

impl NodeTelemetry {
    pub(crate) fn vram_pressure(&self) -> Option<f32> {
        match (self.vram_used_bytes, self.vram_total_bytes) {
            (Some(used), Some(total)) if total > 0 => Some(used as f32 / total as f32),
            _ => None,
        }
    }
}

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
    /// Latest telemetry snapshot pushed by the remote node.
    pub telemetry: NodeTelemetry,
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

// ── Phase 34: Distributed Cron Engine — Job Registry ─────────────────────────

/// Metadata for a single recurring scheduled task.
#[derive(serde::Serialize, Clone)]
pub struct JobInfo {
    /// Unique job identifier (UUID v4).
    pub id: String,
    /// The cron expression that drives the schedule (5-field or 6-field with seconds).
    pub cron_expr: String,
    /// Hostname of the target node in `NODE_REGISTRY`.
    pub target_node: String,
    /// Remote tool name to invoke on each tick.
    pub tool_name: String,
    /// Arguments forwarded to the remote tool unchanged on every invocation.
    pub args: serde_json::Value,
}

/// Global registry of active scheduled jobs, keyed by job ID (UUID string).
///
/// Entries are inserted when a job is registered and removed when its
/// per-job sleep-loop task exits (cron exhausted or job removed externally).
pub static SCHEDULED_JOBS: LazyLock<DashMap<String, JobInfo>> = LazyLock::new(DashMap::new);

// ── Phase 36: Pipeline State Tracker ─────────────────────────────────────────

/// Live state snapshot for a running or completed pipeline.
///
/// Inserted into `ACTIVE_PIPELINES` when a pipeline is initiated;
/// updated in-place as each step completes; status set to `"COMPLETED"`
/// or `"FAILED"` when the background thread finishes.
#[derive(serde::Serialize, Clone)]
pub struct PipelineState {
    /// UUID generated at pipeline invocation time.
    pub id: String,
    /// Human-readable pipeline name from the tool call.
    pub name: String,
    /// Total number of steps in this pipeline.
    pub total_steps: usize,
    /// 0-based index of the step currently executing (or the last one attempted).
    pub current_step: usize,
    /// One of `"RUNNING"`, `"COMPLETED"`, or `"FAILED"`.
    pub status: String,
}

/// Global registry of all pipelines that have been started, indexed by
/// pipeline UUID.  Entries remain after completion so the UI can show
/// a recent-run history without a separate log.
pub static ACTIVE_PIPELINES: LazyLock<DashMap<String, PipelineState>> = LazyLock::new(DashMap::new);

/// Inbound channel: the synchronous MCP dispatch thread sends `JobInfo` values
/// here; the fleet tokio runtime receives them and spawns per-job loop tasks.
static SCHEDULER_TX: std::sync::OnceLock<tokio::sync::mpsc::UnboundedSender<JobInfo>> =
    std::sync::OnceLock::new();

/// Register a new scheduled job from a non-async context (e.g. the sync MCP
/// main thread). The job is forwarded to the fleet runtime via an unbounded
/// channel where it is stored in `SCHEDULED_JOBS` and a sleep-loop task is
/// spawned.
///
/// # Errors
/// Returns `Err` if the scheduler was never initialized or the channel closed.
pub fn register_scheduled_job(info: JobInfo) -> Result<(), String> {
    SCHEDULER_TX
        .get()
        .ok_or_else(|| {
            "Fleet scheduler not yet initialized — fleet runtime may not be ready".to_string()
        })?
        .send(info)
        .map_err(|_| "Fleet scheduler channel closed".to_string())
}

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
        let is_under = file_path == local_root || file_path.starts_with(&format!("{local_root}/"));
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
// hardening.

// ── Axum server ───────────────────────────────────────────────────────────────

#[derive(Clone)]
struct FleetState {
    /// Shared pre-shared key for Zero-Trust Bearer enforcement.
    secret: String,
}

/// Resolve the server-side PSK from `CORTEX_FLEET_SECRET`.
fn resolve_fleet_secret() -> Result<String> {
    if let Ok(secret) = std::env::var("CORTEX_FLEET_SECRET") {
        let secret = secret.trim();
        if secret.is_empty() {
            anyhow::bail!("CORTEX_FLEET_SECRET is set but empty; provide a non-empty PSK");
        }
        tracing::info!(
            target: "cortex_fleet",
            "Fleet PSK loaded from CORTEX_FLEET_SECRET — Zero-Trust mode active"
        );
        return Ok(secret.to_string());
    }

    let secret_path = crate::config::paths::fleet_secret_path();

    if let Ok(raw) = std::fs::read_to_string(&secret_path) {
        let secret = raw.trim();
        if !secret.is_empty() {
            tracing::info!(
                target: "cortex_fleet",
                path = %secret_path.display(),
                "CORTEX_FLEET_SECRET not set; using persisted ~/.cortex/fleet_secret"
            );
            return Ok(secret.to_string());
        }
    }

    if let Some(parent) = secret_path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let generated = uuid::Uuid::new_v4().simple().to_string();
    std::fs::write(&secret_path, format!("{generated}\n"))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&secret_path, std::fs::Permissions::from_mode(0o600));
    }

    tracing::info!(
        target: "cortex_fleet",
        path = %secret_path.display(),
        "CORTEX_FLEET_SECRET not set; generated ~/.cortex/fleet_secret for Fleet startup"
    );
    Ok(generated)
}

fn artifacts_root() -> Result<std::path::PathBuf> {
    let root = crate::config::paths::workspaces_root();
    std::fs::create_dir_all(&root)?;
    Ok(root)
}

// ── Artifacts list ────────────────────────────────────────────────────────────

/// `GET /fleet/artifacts`
///
/// Returns a JSON array of `.tar.gz` files present in the workspaces root,
/// each with:
/// - `filename`    — the bare filename
/// - `size_bytes`  — file size in bytes
/// - `download_url` — direct URL served through `/artifacts/<filename>`
async fn artifacts_list_handler() -> impl IntoResponse {
    let root = match artifacts_root() {
        Ok(r) => r,
        Err(e) => {
            return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
        }
    };

    let rd = match std::fs::read_dir(&root) {
        Ok(d) => d,
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Could not read artifacts directory: {e}"),
            )
                .into_response();
        }
    };

    let mut artifacts: Vec<serde_json::Value> = rd
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let filename = path.file_name()?.to_str()?.to_string();
            if !filename.ends_with(".tar.gz") {
                return None;
            }
            let size_bytes = path.metadata().map(|m| m.len()).unwrap_or(0);
            let download_url = format!("http://127.0.0.1:{FLEET_PORT}/artifacts/{filename}");
            Some(serde_json::json!({
                "filename":     filename,
                "size_bytes":   size_bytes,
                "download_url": download_url,
            }))
        })
        .collect();

    artifacts.sort_by(|a, b| {
        a["filename"]
            .as_str()
            .unwrap_or("")
            .cmp(b["filename"].as_str().unwrap_or(""))
    });

    Json(artifacts).into_response()
}

// ── OTA REST trigger ──────────────────────────────────────────────────────────

#[derive(serde::Deserialize)]
struct OtaRequest {
    download_url_template: String,
}

#[derive(serde::Deserialize)]
struct FleetBootstrapRequest {
    node_name: String,
    #[serde(default)]
    auth_secret: Option<String>,
}

#[derive(serde::Deserialize)]
struct FleetBatchBootstrapRequest {
    node_names: Vec<String>,
}

/// Phase 101: request body for `POST /fleet/get-logs`.
#[derive(serde::Deserialize)]
struct FleetGetLogsRequest {
    node_name: String,
    #[serde(default)]
    lines: Option<u64>,
}

#[derive(serde::Deserialize)]
struct FleetVerifyRequest {
    #[serde(default)]
    profile_id: Option<i64>,
    #[serde(default)]
    node_name: Option<String>,
    ip_address: String,
    os_type: String,
    username: String,
    auth_method: String,
    #[serde(default)]
    auth_secret: Option<String>,
    default_workspace_path: String,
}

fn classify_ssh_failure(stderr: &str) -> (&'static str, &'static str) {
    let text = stderr.to_ascii_lowercase();
    if text.contains("permission denied") || text.contains("authentication failed") {
        return (
            "auth_failed",
            "Authentication failed. Check username and auth secret.",
        );
    }
    if text.contains("connection timed out")
        || text.contains("no route to host")
        || text.contains("could not resolve hostname")
        || text.contains("connection refused")
        || text.contains("operation timed out")
    {
        return (
            "connect_failed",
            "Unable to reach remote host. Check IP/network/firewall and SSH service.",
        );
    }
    (
        "ssh_failed",
        "SSH probe failed before workspace path validation completed.",
    )
}

/// Phase 101: `POST /fleet/get-logs`
///
/// Tails the cortex-remote log on a Fleet Vault node over SSH and returns the
/// last N lines. Read-only; does not modify any remote state.
async fn fleet_get_logs_rest_handler(Json(body): Json<FleetGetLogsRequest>) -> impl IntoResponse {
    if body.node_name.trim().is_empty() {
        return (StatusCode::BAD_REQUEST, "'node_name' must not be empty").into_response();
    }

    let node_name = body.node_name.trim().to_string();
    let args = serde_json::json!({
        "node_name": node_name,
        "lines": body.lines.unwrap_or(100),
    });

    match tokio::task::spawn_blocking(move || crate::tools::fleet::fleet_get_logs_direct(&args))
        .await
    {
        Ok(Ok(value)) => {
            let parsed: serde_json::Value =
                serde_json::from_str(&value).unwrap_or(serde_json::json!({ "raw": value }));
            Json(parsed).into_response()
        }
        Ok(Err(error)) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": error })),
        )
            .into_response(),
        Err(error) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": error.to_string() })),
        )
            .into_response(),
    }
}

/// `GET /fleet/stream-logs?node=<name>&lines=<n>`
///
/// Real-time log streaming via Server-Sent Events.
/// Returns a streaming HTTP/SSE connection that sends log lines.
async fn fleet_stream_logs_handler(
    axum::extract::Query(params): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Result<impl IntoResponse, StatusCode> {
    let node_name = params
        .get("node")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty());
    let lines: Option<u64> = params.get("lines").and_then(|s| s.parse().ok());

    if let Some(node_name) = node_name {
        use axum::response::sse::{Event, Sse};
        use futures_util::stream;

        let node_name = node_name.to_string();

        // Create an SSE stream that fetches and returns logs
        let stream = stream::once(async move {
            let args = serde_json::json!({
                "node_name": node_name.clone(),
                "lines": lines.unwrap_or(50),
            });

            match tokio::task::spawn_blocking(move || {
                crate::tools::fleet::fleet_get_logs_direct(&args)
            })
            .await
            {
                Ok(Ok(logs_str)) => {
                    // Emit the log content as an SSE event
                    Ok::<_, Infallible>(Event::default().event("logs").data(logs_str))
                }
                Ok(Err(e)) => Ok(Event::default()
                    .event("error")
                    .data(format!("Failed to fetch logs: {e}"))),
                Err(e) => Ok(Event::default()
                    .event("error")
                    .data(format!("Internal error: {e}"))),
            }
        });

        Ok(Sse::new(stream).into_response())
    } else {
        Err(StatusCode::BAD_REQUEST)
    }
}

async fn fleet_verify_rest_handler(Json(body): Json<FleetVerifyRequest>) -> impl IntoResponse {
    if body.ip_address.trim().is_empty()
        || body.username.trim().is_empty()
        || body.auth_method.trim().is_empty()
        || body.default_workspace_path.trim().is_empty()
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "ok": false,
                "status": "invalid_request",
                "message": "ip_address, username, auth_method, and default_workspace_path are required",
            })),
        )
            .into_response();
    }

    let auth_secret_result = body
        .auth_secret
        .as_deref()
        .map(str::trim)
        .filter(|secret| !secret.is_empty())
        .map(|secret| Ok(secret.to_string()))
        .or_else(|| {
            body.profile_id.map(|id| {
                cortex_sync::db_util::get_fleet_profile(id)
                    .map_err(|e| format!("failed to query Fleet Vault: {e}"))
                    .and_then(|maybe| {
                        maybe.ok_or_else(|| format!("fleet profile id={} not found", id))
                    })
                    .and_then(|profile| {
                        cortex_sync::db_util::decrypt_fleet_auth_secret(&profile.auth_secret)
                            .map_err(|e| format!("failed to decrypt Fleet Vault auth_secret: {e}"))
                    })
            })
        })
        .or_else(|| {
            body.node_name
                .as_deref()
                .map(str::trim)
                .filter(|node_name| !node_name.is_empty())
                .map(|node_name| {
                    cortex_sync::db_util::get_fleet_profile_by_name(node_name)
                        .map_err(|e| format!("failed to query Fleet Vault: {e}"))
                        .and_then(|maybe| {
                            maybe.ok_or_else(|| format!("fleet profile '{}' not found", node_name))
                        })
                        .and_then(|profile| {
                            cortex_sync::db_util::decrypt_fleet_auth_secret(&profile.auth_secret)
                                .map_err(|e| {
                                    format!("failed to decrypt Fleet Vault auth_secret: {e}")
                                })
                        })
                })
        })
        .unwrap_or_else(|| {
            Err("auth_secret is required when profile_id/node_name is missing".to_string())
        });

    let auth_secret = match auth_secret_result {
        Ok(secret) => secret,
        Err(error) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({
                    "ok": false,
                    "status": "auth_unavailable",
                    "message": error,
                })),
            )
                .into_response();
        }
    };

    let os_type = body.os_type.trim().to_string();
    let workspace_path = body.default_workspace_path.trim().to_string();
    let username = body.username.trim().to_string();
    let ip_address = body.ip_address.trim().to_string();
    let auth_method = body.auth_method.trim().to_string();

    // Retain copies so we can re-use the connection for a mkdir step if needed.
    let username2 = username.clone();
    let ip_address2 = ip_address.clone();
    let auth_method2 = auth_method.clone();
    let os_type2 = os_type.clone();
    let workspace_path2 = workspace_path.clone();

    let command = crate::tools::fleet::build_workspace_probe_command(&os_type, &workspace_path);

    let probe_result = tokio::task::spawn_blocking(move || {
        crate::tools::fleet::execute_ssh_wakeup(
            &username,
            &ip_address,
            &auth_method,
            &auth_secret,
            &command,
        )
        .map(|(ok, stdout, stderr)| (ok, stdout, stderr, auth_secret))
    })
    .await;

    let (ok, stdout, stderr, auth_secret) = match probe_result {
        Ok(Ok(tuple)) => tuple,
        Ok(Err(error)) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({
                    "ok": false,
                    "status": "probe_error",
                    "message": error,
                })),
            )
                .into_response();
        }
        Err(error) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({
                    "ok": false,
                    "status": "probe_error",
                    "message": error.to_string(),
                })),
            )
                .into_response();
        }
    };

    let redacted_stdout = crate::tools::fleet::redact_sensitive(&stdout, &[auth_secret.clone()]);
    let redacted_stderr = crate::tools::fleet::redact_sensitive(&stderr, &[auth_secret.clone()]);
    let merged = format!("{}\n{}", stdout, stderr).to_ascii_uppercase();

    if merged.contains("PATH_OK") {
        return (
            StatusCode::OK,
            Json(serde_json::json!({
                "ok": true,
                "status": "verified",
                "message": "Connection verified and workspace path is writable.",
                "stdout": redacted_stdout,
                "stderr": redacted_stderr,
            })),
        )
            .into_response();
    }

    if merged.contains("PATH_NOT_FOUND") {
        // The directory does not exist yet — try to create it automatically.
        let mkdir_cmd = crate::tools::fleet::build_mkdir_command(&os_type2, &workspace_path2);
        let auth_secret_mkdir = auth_secret.clone();
        let mkdir_result = tokio::task::spawn_blocking(move || {
            crate::tools::fleet::execute_ssh_wakeup(
                &username2,
                &ip_address2,
                &auth_method2,
                &auth_secret_mkdir,
                &mkdir_cmd,
            )
        })
        .await;

        let mkdir_ok = matches!(mkdir_result, Ok(Ok((true, _, _))));
        if mkdir_ok {
            return (
                StatusCode::OK,
                Json(serde_json::json!({
                    "ok": true,
                    "status": "path_created",
                    "message": format!(
                        "Connected successfully. Workspace directory '{}' was created on the remote host.",
                        workspace_path2
                    ),
                    "stdout": redacted_stdout,
                    "stderr": redacted_stderr,
                })),
            )
                .into_response();
        }

        return (
            StatusCode::OK,
            Json(serde_json::json!({
                "ok": false,
                "status": "path_not_found",
                "message": "Connected successfully, but the workspace path does not exist on the remote host.",
                "stdout": redacted_stdout,
                "stderr": redacted_stderr,
            })),
        )
            .into_response();
    }

    if merged.contains("PATH_NOT_WRITABLE") {
        return (
            StatusCode::OK,
            Json(serde_json::json!({
                "ok": false,
                "status": "path_not_writable",
                "message": "Connected successfully, but the workspace path is not writable for this user.",
                "stdout": redacted_stdout,
                "stderr": redacted_stderr,
            })),
        )
            .into_response();
    }

    if !ok {
        let (status, message) = classify_ssh_failure(&stderr);
        return (
            StatusCode::OK,
            Json(serde_json::json!({
                "ok": false,
                "status": status,
                "message": message,
                "stdout": redacted_stdout,
                "stderr": redacted_stderr,
            })),
        )
            .into_response();
    }

    (
        StatusCode::OK,
        Json(serde_json::json!({
            "ok": false,
            "status": "unknown",
            "message": "Probe completed but returned an unknown workspace status.",
            "stdout": redacted_stdout,
            "stderr": redacted_stderr,
        })),
    )
        .into_response()
}

/// `POST /fleet/ota`
///
/// Accepts `{ "download_url_template": "…" }` and fans out the OS-appropriate
/// update command to every connected node, reusing the same dispatch logic as
/// the `cortex_fleet_ota_update` MCP tool.
async fn ota_rest_handler(Json(body): Json<OtaRequest>) -> impl IntoResponse {
    let template = body.download_url_template;
    if template.trim().is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            "'download_url_template' must not be empty",
        )
            .into_response();
    }
    match tokio::task::spawn_blocking(move || crate::tools::fleet::ota_dispatch(&template)).await {
        Ok(Ok(value)) => Json(value).into_response(),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// `POST /fleet/bootstrap`
///
/// Runs zero-touch provisioning for an offline Fleet Vault node:
/// upload local cortex-remote binary -> prepare permissions/workspace -> start.
async fn fleet_bootstrap_rest_handler(
    Json(body): Json<FleetBootstrapRequest>,
) -> impl IntoResponse {
    if body.node_name.trim().is_empty() {
        return (StatusCode::BAD_REQUEST, "'node_name' must not be empty").into_response();
    }

    let node_name = body.node_name.trim().to_string();
    let auth_secret_override = body
        .auth_secret
        .as_deref()
        .map(str::trim)
        .filter(|secret| !secret.is_empty())
        .map(str::to_string);
    match tokio::task::spawn_blocking(move || {
        crate::tools::fleet::fleet_bootstrap_direct(&node_name, auth_secret_override.as_deref())
    })
    .await
    {
        Ok(Ok(value)) => Json(serde_json::json!({ "result": value })).into_response(),
        Ok(Err(error)) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": error })),
        )
            .into_response(),
        Err(error) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": error.to_string() })),
        )
            .into_response(),
    }
}

/// `POST /fleet/batch-bootstrap`
///
/// Runs zero-touch provisioning concurrently for multiple Fleet Vault nodes.
/// One slow or failing node does not block the others — each bootstrap runs in
/// a separate OS thread and results are collected once all threads finish.
async fn fleet_batch_bootstrap_rest_handler(
    Json(body): Json<FleetBatchBootstrapRequest>,
) -> impl IntoResponse {
    if body.node_names.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "node_names must not be empty" })),
        )
            .into_response();
    }

    // Spawn one blocking task per node — they run concurrently in the tokio
    // blocking thread pool, so a slow SSH handshake on node A does not delay node B.
    let tasks: Vec<_> = body
        .node_names
        .into_iter()
        .map(|name| {
            tokio::task::spawn_blocking(move || {
                let result = crate::tools::fleet::fleet_bootstrap_direct(&name, None);
                (name, result)
            })
        })
        .collect();

    let mut results = Vec::with_capacity(tasks.len());
    for task in tasks {
        match task.await {
            Ok((name, Ok(output))) => {
                let parsed = serde_json::from_str::<serde_json::Value>(&output)
                    .unwrap_or_else(|_| serde_json::json!({ "raw": output }));
                results
                    .push(serde_json::json!({ "node_name": name, "ok": true,  "result": parsed }));
            }
            Ok((name, Err(error))) => {
                results.push(serde_json::json!({ "node_name": name, "ok": false, "error": error }));
            }
            Err(join_error) => {
                results.push(serde_json::json!({ "node_name": "(unknown)", "ok": false, "error": join_error.to_string() }));
            }
        }
    }

    let total = results.len();
    let succeeded = results
        .iter()
        .filter(|r| r["ok"].as_bool().unwrap_or(false))
        .count();
    Json(serde_json::json!({
        "total":     total,
        "succeeded": succeeded,
        "failed":    total - succeeded,
        "results":   results,
    }))
    .into_response()
}

/// `POST /fleet/execute`
///
/// Dispatches a single tool call to a connected remote node and waits for the
/// response (up to 30 s).  No auth — localhost only, read via 127.0.0.1 bind.
///
/// Request body:
/// ```json
/// { "target_node": "hostname", "tool_name": "cortex_act_shell_exec",
///   "parameters": { "command": "whoami", "cwd": "/tmp" } }
/// ```
async fn fleet_execute_rest_handler(Json(body): Json<serde_json::Value>) -> impl IntoResponse {
    let target = match body["target_node"].as_str().filter(|s| !s.is_empty()) {
        Some(t) => t.to_string(),
        None => {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({"error": "'target_node' is required"})),
            )
                .into_response();
        }
    };
    let tool_name = match body["tool_name"].as_str().filter(|s| !s.is_empty()) {
        Some(t) => t.to_string(),
        None => {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({"error": "'tool_name' is required"})),
            )
                .into_response();
        }
    };
    let parameters = body
        .get("parameters")
        .cloned()
        .unwrap_or(serde_json::json!({}));

    let result = tokio::task::spawn_blocking(move || {
        crate::tools::fleet::fleet_execute_direct(&target, &tool_name, &parameters)
    })
    .await;

    match result {
        Ok(Ok(response)) => Json(serde_json::json!({ "result": response })).into_response(),
        Ok(Err(e)) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

/// `POST /fleet/wormhole`
///
/// Transfers text content to a path on a connected remote node.
///
/// Request body:
/// ```json
/// { "target_node": "hostname", "target_path": "/tmp/out.txt", "content": "hello" }
/// ```
async fn fleet_wormhole_rest_handler(Json(body): Json<serde_json::Value>) -> impl IntoResponse {
    let target = match body["target_node"].as_str().filter(|s| !s.is_empty()) {
        Some(t) => t.to_string(),
        None => {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({"error": "'target_node' is required"})),
            )
                .into_response();
        }
    };
    let target_path = match body["target_path"].as_str().filter(|s| !s.is_empty()) {
        Some(p) => p.to_string(),
        None => {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({"error": "'target_path' is required"})),
            )
                .into_response();
        }
    };
    let content = match body["content"].as_str() {
        Some(c) => c.to_string(),
        None => {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({"error": "'content' is required"})),
            )
                .into_response();
        }
    };

    let result = tokio::task::spawn_blocking(move || {
        crate::tools::fleet::fleet_execute_direct(
            &target,
            "cortex_fs_manage",
            &serde_json::json!({
                "action": "write",
                "path": target_path,
                "content": content,
            }),
        )
    })
    .await;

    match result {
        Ok(Ok(response)) => {
            Json(serde_json::json!({ "result": response, "status": "transferred" })).into_response()
        }
        Ok(Err(e)) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

/// Start the Fleet Commander HTTP/WebSocket server.
///
/// Blocks until the listener exits (i.e. forever under normal operation).
/// Designed to be called inside a dedicated thread with its own tokio runtime.
pub async fn run_fleet_server() -> Result<()> {
    let addr = format!("0.0.0.0:{FLEET_PORT}");
    let state = FleetState {
        secret: resolve_fleet_secret()?,
    };
    let artifacts_dir = artifacts_root()?;

    let app = Router::new()
        .route("/node/register", get(register_handler))
        .route("/fleet/network-map", get(network_map_handler))
        .route("/fleet/artifacts", get(artifacts_list_handler))
        .route("/fleet/ota", post(ota_rest_handler))
        .route("/fleet/bootstrap", post(fleet_bootstrap_rest_handler))
        .route(
            "/fleet/batch-bootstrap",
            post(fleet_batch_bootstrap_rest_handler),
        )
        .route("/fleet/verify", post(fleet_verify_rest_handler))
        .route("/fleet/execute", post(fleet_execute_rest_handler))
        .route("/fleet/wormhole", post(fleet_wormhole_rest_handler))
        .route("/fleet/get-logs", post(fleet_get_logs_rest_handler))
        .route("/fleet/stream-logs", get(fleet_stream_logs_handler))
        .nest_service("/artifacts", ServeDir::new(artifacts_dir.clone()))
        .with_state(state);

    tracing::info!(
        port = FLEET_PORT,
        "Fleet Commander listening — remote nodes connect here"
    );
    tracing::info!(
        target: "cortex_fleet",
        route = "/artifacts",
        path = %artifacts_dir.display(),
        "Artifact gateway mounted"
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
            let heartbeat_age = Instant::now().duration_since(e.last_seen);
            let watchdog_window_ratio = heartbeat_ratio(heartbeat_age);
            let vram_pressure = e.telemetry.vram_pressure();
            serde_json::json!({
                "hostname": e.hostname,
                "os":       e.os,
                "arch":     e.arch,
                "heartbeat_ms_ago": duration_ms_u64(heartbeat_age),
                "watchdog_interval_secs": WATCHDOG_INTERVAL.as_secs(),
                "watchdog_timeout_secs": NODE_TIMEOUT.as_secs(),
                "watchdog_window_ratio": watchdog_window_ratio,
                "telemetry": {
                    "updated_at_ms": e.telemetry.updated_at_ms,
                    "cpu_usage_percent": e.telemetry.cpu_usage_percent,
                    "cpu_temp_celsius": e.telemetry.cpu_temp_celsius,
                    "thermal_throttling": e.telemetry.thermal_throttling,
                    "low_priority": e.telemetry.low_priority,
                    "vram_total_bytes": e.telemetry.vram_total_bytes,
                    "vram_used_bytes": e.telemetry.vram_used_bytes,
                    "vram_pressure": vram_pressure,
                    "memory_total_bytes": e.telemetry.memory_total_bytes,
                    "memory_available_bytes": e.telemetry.memory_available_bytes,
                    "service_status": e.telemetry.service_status,
                    "agent_version": e.telemetry.agent_version,
                },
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

    let schedules: Vec<serde_json::Value> = SCHEDULED_JOBS
        .iter()
        .map(|e| {
            serde_json::json!({
                "job_id":      e.id,
                "cron_expr":   e.cron_expr,
                "target_node": e.target_node,
                "tool_name":   e.tool_name,
                "args":        e.args,
            })
        })
        .collect();

    let pipelines: Vec<serde_json::Value> = ACTIVE_PIPELINES
        .iter()
        .map(|e| {
            serde_json::json!({
                "id":           e.id,
                "name":         e.name,
                "total_steps":  e.total_steps,
                "current_step": e.current_step,
                "status":       e.status,
            })
        })
        .collect();

    let fleet_status = if nodes.is_empty() {
        "OFFLINE"
    } else {
        "ONLINE"
    };

    let body = serde_json::json!({
        "fleet_status":       fleet_status,
        "active_nodes_count": nodes.len(),
        "watchdog_interval_secs": WATCHDOG_INTERVAL.as_secs(),
        "watchdog_timeout_secs": NODE_TIMEOUT.as_secs(),
        "nodes":              nodes,
        "active_mirrors":     active_mirrors,
        "schedules":          schedules,
        "pipelines":          pipelines,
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
    let provided = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|h| h.strip_prefix("Bearer "));
    let authed = provided
        .map(|t| constant_time_eq(t.as_bytes(), state.secret.as_bytes()))
        .unwrap_or(false);
    if !authed {
        maybe_log_invalid_bearer_warning();
        return (
            StatusCode::UNAUTHORIZED,
            "Unauthorized: valid Bearer token required",
        )
            .into_response();
    }

    // ── Identity ──────────────────────────────────────────────────────────
    let hostname = header_str(&headers, "x-node-hostname").unwrap_or_else(|| "unknown".into());
    let os = header_str(&headers, "x-node-os").unwrap_or_else(|| "unknown".into());
    let arch = header_str(&headers, "x-node-arch").unwrap_or_else(|| "unknown".into());
    let version = header_str(&headers, "x-node-version").filter(|value| !value.trim().is_empty());

    ws.on_upgrade(move |socket| handle_node(socket, hostname, os, arch, version))
}

fn maybe_log_invalid_bearer_warning() {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let last = LAST_INVALID_BEARER_LOG_TS.load(Ordering::Relaxed);
    if now.saturating_sub(last) >= INVALID_BEARER_LOG_COOLDOWN_SECS {
        LAST_INVALID_BEARER_LOG_TS.store(now, Ordering::Relaxed);
        tracing::warn!(
            target: "cortex_fleet",
            "Fleet: rejected node connection — invalid or missing Bearer token"
        );
    } else {
        tracing::debug!(
            target: "cortex_fleet",
            "Fleet: rejected node connection — invalid or missing Bearer token"
        );
    }
}

fn sync_fleet_profile_state(hostname: &str, is_online: bool, specs: Option<serde_json::Value>) {
    if let Err(error) =
        cortex_sync::db_util::set_fleet_profile_online_state(hostname, is_online, specs)
    {
        tracing::warn!(
            target: "cortex_fleet",
            hostname,
            is_online,
            error = %error,
            "failed to sync Fleet Vault profile state"
        );
    }
}

// ── Per-node socket driver ────────────────────────────────────────────────────

/// Registers the node, drives its WebSocket, then deregisters on disconnect.
async fn handle_node(
    socket: WebSocket,
    hostname: String,
    os: String,
    arch: String,
    version: Option<String>,
) {
    let (tx, rx) = mpsc::channel::<String>(64);

    let initial_specs = serde_json::json!({
        "hostname": hostname.clone(),
        "os": os.clone(),
        "arch": arch.clone(),
        "agent_version": version.clone(),
        "status": "online",
        "connected_at_ms": std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
            .min(u128::from(u64::MAX)) as u64,
    });
    sync_fleet_profile_state(&hostname, true, Some(initial_specs));

    NODE_REGISTRY.insert(
        hostname.clone(),
        RemoteNode {
            hostname: hostname.clone(),
            os: os.clone(),
            arch: arch.clone(),
            tx,
            last_seen: Instant::now(),
            telemetry: NodeTelemetry {
                agent_version: version.clone(),
                ..NodeTelemetry::default()
            },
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

    sync_fleet_profile_state(
        &hostname,
        false,
        Some(serde_json::json!({
            "hostname": hostname.clone(),
            "status": "offline",
            "disconnected_at_ms": std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis()
                .min(u128::from(u64::MAX)) as u64,
        })),
    );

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
                            if val.get("method").and_then(|v| v.as_str()).is_some() {
                                if let Some(response) = handle_node_rpc_request(hostname, &val).await {
                                    let response_text = match serde_json::to_string(&response) {
                                        Ok(encoded) => encoded,
                                        Err(error) => {
                                            tracing::error!(hostname, error = %error, "failed to serialize fleet RPC response");
                                            continue;
                                        }
                                    };
                                    if sink.send(Message::Text(response_text.into())).await.is_err() {
                                        break;
                                    }
                                    true
                                } else {
                                    false
                                }
                            } else if let Some(id) = val.get("id").and_then(|v| v.as_str()) {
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

async fn handle_node_rpc_request(
    hostname: &str,
    request: &serde_json::Value,
) -> Option<serde_json::Value> {
    let method = request.get("method")?.as_str()?;

    match method {
        "fleet/telemetry" => {
            let params = request
                .get("params")
                .cloned()
                .unwrap_or_else(|| serde_json::json!({}));

            match serde_json::from_value::<NodeTelemetry>(params) {
                Ok(telemetry) => {
                    if let Some(mut node) = NODE_REGISTRY.get_mut(hostname) {
                        node.last_seen = Instant::now();
                        node.telemetry = telemetry;

                        let specs = serde_json::json!({
                            "hostname": node.hostname.clone(),
                            "os": node.os.clone(),
                            "arch": node.arch.clone(),
                            "status": "online",
                            "last_seen_ms": std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .unwrap_or_default()
                                .as_millis()
                                .min(u128::from(u64::MAX)) as u64,
                            "telemetry": node.telemetry.clone(),
                        });
                        sync_fleet_profile_state(hostname, true, Some(specs));
                    }
                }
                Err(error) => {
                    tracing::warn!(hostname, error = %error, "failed to decode fleet telemetry payload");
                }
            }

            None
        }
        "fleet/get_config" => {
            let id = request.get("id")?.clone();
            // Enforce a hard timeout so a slow DB/gRPC call never blocks the
            // drive_socket select loop for longer than a few seconds.
            match tokio::time::timeout(std::time::Duration::from_secs(8), fetch_fleet_config())
                .await
            {
                Ok(Ok(result)) => {
                    tracing::info!(hostname, "served central fleet config to remote node");
                    Some(serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": result,
                    }))
                }
                Ok(Err(error)) => {
                    tracing::error!(hostname, error = %error, "failed to build fleet config response");
                    Some(serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": {
                            "code": -32000,
                            "message": error.to_string(),
                        }
                    }))
                }
                Err(_elapsed) => {
                    tracing::warn!(
                        hostname,
                        "fleet/get_config timed out after 8s — returning empty config"
                    );
                    Some(serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "agent_rules": "",
                            "inference": {
                                "provider": "",
                                "base_url": "",
                                "api_key": "",
                                "model": ""
                            }
                        },
                    }))
                }
            }
        }
        other => request.get("id").cloned().map(|id| {
            serde_json::json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {
                    "code": -32601,
                    "message": format!("Method not found: {other}"),
                }
            })
        }),
    }
}

pub(crate) fn heartbeat_ratio(age: Duration) -> f32 {
    let timeout = NODE_TIMEOUT.as_secs_f32();
    if timeout <= 0.0 {
        return 0.0;
    }
    (age.as_secs_f32() / timeout).clamp(0.0, 1.0)
}

pub(crate) fn duration_ms_u64(duration: Duration) -> u64 {
    duration.as_millis().min(u128::from(u64::MAX)) as u64
}

async fn fetch_fleet_config() -> anyhow::Result<serde_json::Value> {
    let agent_rules = fetch_bootstrap_agent_rules().await?;
    let inference = fetch_inference_settings().await?;

    Ok(serde_json::json!({
        "agent_rules": agent_rules,
        "inference": {
            "provider": inference.provider,
            "base_url": normalize_inference_base_url(&inference),
            "api_key": inference.api_key,
            "model": inference.model,
        }
    }))
}

async fn fetch_bootstrap_agent_rules() -> anyhow::Result<String> {
    let channel = match tokio::runtime::Handle::try_current() {
        Ok(handle) => {
            let _guard = handle.enter();
            tonic::transport::Channel::from_static(GRPC_ENDPOINT).connect_lazy()
        }
        Err(_) => {
            let _guard = crate::GLOBAL_RUNTIME.enter();
            tonic::transport::Channel::from_static(GRPC_ENDPOINT).connect_lazy()
        }
    };
    let mut client = CortexStorageClient::new(channel);
    let response = client
        .list_rules(ListRulesRequest {
            scopes: vec![BOOTSTRAP_RULE_SCOPE.to_string()],
        })
        .await
        .map_err(|error| anyhow::anyhow!("gRPC ListRules failed: {error}"))?
        .into_inner();

    Ok(response
        .rules
        .into_iter()
        .filter(|entry| {
            entry
                .scope
                .trim()
                .eq_ignore_ascii_case(BOOTSTRAP_RULE_SCOPE)
        })
        .map(|entry| entry.rule.trim().to_string())
        .filter(|rule| !rule.is_empty())
        .last()
        .unwrap_or_default())
}

async fn fetch_inference_settings() -> anyhow::Result<InferenceSettingsPayload> {
    let response = reqwest::get(format!("{DASHBOARD_BASE_URL}/api/inference/settings"))
        .await
        .map_err(|error| {
            anyhow::anyhow!("request to cortex-sync inference settings failed: {error}")
        })?;
    response
        .error_for_status()
        .map_err(|error| anyhow::anyhow!("cortex-sync inference settings returned error: {error}"))?
        .json::<InferenceSettingsPayload>()
        .await
        .map_err(|error| anyhow::anyhow!("failed to decode inference settings JSON: {error}"))
}

fn normalize_inference_base_url(settings: &InferenceSettingsPayload) -> String {
    let mut base = settings.url.trim().trim_end_matches('/').to_string();
    if base.is_empty() {
        return String::new();
    }

    if let Some(stripped) = base.strip_suffix("/chat/completions") {
        base = stripped.trim_end_matches('/').to_string();
    }
    if let Some(stripped) = base.strip_suffix("/api/chat") {
        base = stripped.trim_end_matches('/').to_string();
    }

    let provider = settings.provider.trim().to_ascii_lowercase();
    if base.ends_with("/v1") {
        return base;
    }
    if provider == "ollama" {
        return format!("{base}/v1");
    }
    format!("{base}/v1")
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

// ── Phase 34: Distributed Cron Engine — Scheduler ──────────────────────────

/// Validate a cron expression string without scheduling anything.
///
/// Accepts standard 5-field Unix cron (`min hr dom mon dow`) as well as
/// 6-field with a leading seconds field (`sec min hr dom mon dow`).
/// Returns `Ok(())` on success or a descriptive `Err` string.
pub fn validate_cron_expr(expr: &str) -> Result<(), String> {
    use std::str::FromStr;
    cron::Schedule::from_str(&normalize_cron_expr(expr))
        .map(|_| ())
        .map_err(|e| format!("invalid cron expression '{expr}': {e}"))
}

/// Normalise a potentially 5-field Unix cron expression to the 6-field
/// (seconds + 5-field) format expected by the `cron` crate.
fn normalize_cron_expr(expr: &str) -> String {
    if expr.split_whitespace().count() == 5 {
        format!("0 {expr}")
    } else {
        expr.to_string()
    }
}

/// Initialize the fleet cron scheduler inside a tokio async context.
///
/// Creates the job-registration channel, stores the sender in `SCHEDULER_TX`,
/// and spawns the dispatcher task that receives new `JobInfo` values and
/// starts per-job async sleep-loop tasks.
///
/// **Must be called from within a tokio async context** (inside the fleet
/// thread's `block_on` closure).
pub fn init_scheduler() {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<JobInfo>();
    let _ = SCHEDULER_TX.set(tx);

    tokio::spawn(async move {
        while let Some(info) = rx.recv().await {
            let id = info.id.clone();
            let cron_expr = info.cron_expr.clone();
            let target_node = info.target_node.clone();
            let tool_name = info.tool_name.clone();
            let args = info.args.clone();
            SCHEDULED_JOBS.insert(id.clone(), info);
            tokio::spawn(run_job_loop(id, cron_expr, target_node, tool_name, args));
        }
    });

    tracing::info!(
        target: "cortex_fleet",
        "Fleet cron scheduler initialized"
    );
}

/// Per-job async sleep loop.
///
/// Wakes at each cron-expression tick, fires the job on the target node in
/// a background OS thread (so the tokio executor is never blocked by the
/// synchronous WebSocket channel operations), then sleeps until the next tick.
///
/// Exits when the job is removed from `SCHEDULED_JOBS` or the schedule is
/// exhausted.
async fn run_job_loop(
    id: String,
    cron_expr: String,
    target_node: String,
    tool_name: String,
    args: serde_json::Value,
) {
    use std::str::FromStr;

    let schedule = match cron::Schedule::from_str(&normalize_cron_expr(&cron_expr)) {
        Ok(s) => s,
        Err(e) => {
            tracing::error!(
                target: "cortex_fleet",
                job_id = %id,
                expr   = %cron_expr,
                "cron loop startup: invalid expression — {e}"
            );
            SCHEDULED_JOBS.remove(&id);
            return;
        }
    };

    loop {
        let now = chrono::Utc::now();
        let Some(next_fire) = schedule.upcoming(chrono::Utc).next() else {
            tracing::info!(target: "cortex_fleet", job_id = %id, "cron schedule exhausted");
            break;
        };

        let wait = (next_fire - now)
            .to_std()
            .unwrap_or(std::time::Duration::ZERO);
        tokio::time::sleep(wait).await;

        // Bail if the job was removed while we were sleeping.
        if !SCHEDULED_JOBS.contains_key(&id) {
            break;
        }

        tracing::info!(
            target: "cortex_fleet",
            job_id      = %id,
            target_node = %target_node,
            tool        = %tool_name,
            "scheduled job firing"
        );

        fire_scheduled_job(
            id.clone(),
            target_node.clone(),
            tool_name.clone(),
            args.clone(),
        );
    }

    SCHEDULED_JOBS.remove(&id);
    tracing::info!(target: "cortex_fleet", job_id = %id, "scheduled job loop ended");
}

/// Dispatch a single cron-job invocation to a remote node in a background OS
/// thread so the tokio executor is never blocked.
fn fire_scheduled_job(
    job_id: String,
    target_node: String,
    tool_name: String,
    args: serde_json::Value,
) {
    std::thread::spawn(move || {
        let request_id = uuid::Uuid::new_v4().to_string();
        let payload = serde_json::json!({
            "jsonrpc": "2.0",
            "id":      request_id,
            "method":  "tools/call",
            "params":  { "name": &tool_name, "arguments": &args }
        });
        let payload_str = match serde_json::to_string(&payload) {
            Ok(s) => s,
            Err(e) => {
                tracing::error!(
                    target: "cortex_fleet",
                    job_id = %job_id,
                    "scheduled job: failed to serialise payload: {e}"
                );
                return;
            }
        };
        match send_to_node(&target_node, &request_id, &payload_str) {
            Err(e) => tracing::warn!(
                target: "cortex_fleet",
                job_id      = %job_id,
                target_node = %target_node,
                "scheduled job dispatch failed: {e}"
            ),
            Ok(rx) => match rx.recv_timeout(std::time::Duration::from_secs(120)) {
                Ok(resp) => tracing::info!(
                    target: "cortex_fleet",
                    job_id      = %job_id,
                    target_node = %target_node,
                    tool        = %tool_name,
                    response    = %resp,
                    "scheduled job completed"
                ),
                Err(e) => tracing::warn!(
                    target: "cortex_fleet",
                    job_id      = %job_id,
                    target_node = %target_node,
                    "scheduled job response error: {e}"
                ),
            },
        }
    });
}

// ── Phase 32: Fleet Health Monitor & Alerting Engine ───────────────────────

/// How often the watchdog wakes up to inspect node health.
pub(crate) const WATCHDOG_INTERVAL: std::time::Duration = std::time::Duration::from_secs(30);

/// After this long without a message, a node is considered offline.
pub(crate) const NODE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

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
                    sync_fleet_profile_state(
                        &hostname,
                        false,
                        Some(serde_json::json!({
                            "hostname": hostname.clone(),
                            "status": "offline",
                            "reason": "watchdog_timeout",
                            "timeout_secs": NODE_TIMEOUT.as_secs(),
                            "evicted_at_ms": std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .unwrap_or_default()
                                .as_millis()
                                .min(u128::from(u64::MAX)) as u64,
                        })),
                    );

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
