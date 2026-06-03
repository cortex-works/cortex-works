//! # client — cortex-remote reverse WebSocket tunnel
//!
//! Dials out to a central cortex-sync Fleet Commander, receives JSON-RPC
//! requests over the WebSocket, dispatches them through the shared MCP
//! handler (`server::dispatch`), and streams responses back.
//!
//! The connection is held indefinitely.  Any failure (handshake error,
//! protocol error, unexpected close) triggers an automatic 5-second sleep
//! followed by a clean reconnect — no manual intervention required.
//!
//! ## Auth
//!
//! Set `CORTEX_FLEET_SECRET` to the same pre-shared key as the hub.
//! Startup fails fast when the variable is missing or empty.
//!
//! ## Message framing
//!
//! Messages are plain JSON-RPC 2.0 text frames — same schema as the HTTP
//! `/message` endpoint in passive mode.  No envelope wrapper is applied.

use std::net::UdpSocket;
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use futures_util::{SinkExt, StreamExt};
use mdns_sd::{ServiceDaemon, ServiceInfo};
#[cfg(target_os = "windows")]
use std::ffi::OsStr;
use sysinfo::System;
#[cfg(target_os = "windows")]
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate};
use tokio_tungstenite::tungstenite::{
    Error as WsError, Message,
    client::IntoClientRequest,
    http::{HeaderName, HeaderValue, header::AUTHORIZATION},
};

use crate::fleet_config::FleetConfigPayload;
use crate::server;

// ── Constants ─────────────────────────────────────────────────────────────────

const RECONNECT_DELAY: Duration = Duration::from_secs(5);
const TELEMETRY_INTERVAL: Duration = Duration::from_secs(15);
const AUTH_REJECT_MAX_ATTEMPTS: u32 = 3;
const ORPHAN_MAX_ATTEMPTS: u32 = 10;
const MAX_IDLE_SECS: u64 = 3600;

#[derive(Clone, Copy, Debug)]
enum FailureKind {
    AuthRejected,
    HubUnreachable,
    Other,
}

#[derive(Debug)]
struct SessionFailure {
    kind: FailureKind,
    message: String,
}

impl SessionFailure {
    fn auth(message: impl Into<String>) -> Self {
        Self {
            kind: FailureKind::AuthRejected,
            message: message.into(),
        }
    }

    fn orphan(message: impl Into<String>) -> Self {
        Self {
            kind: FailureKind::HubUnreachable,
            message: message.into(),
        }
    }

    fn other(message: impl Into<String>) -> Self {
        Self {
            kind: FailureKind::Other,
            message: message.into(),
        }
    }
}

// ── Token resolution ──────────────────────────────────────────────────────────

/// Returns the bearer token for outbound authentication.
fn auth_token() -> Result<String> {
    if let Ok(token) = std::env::var("CORTEX_FLEET_SECRET") {
        let token = token.trim();
        if token.is_empty() {
            anyhow::bail!("CORTEX_FLEET_SECRET is set but empty; provide a non-empty PSK");
        }
        return Ok(token.to_string());
    }

    let secret_path = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .ok_or_else(|| anyhow::anyhow!("Could not resolve home directory for fleet secret"))?
        .join(".cortex")
        .join("fleet_secret");
    let token = std::fs::read_to_string(&secret_path)
        .map_err(|_| anyhow::anyhow!("CORTEX_FLEET_SECRET is not set and ~/.cortex/fleet_secret was not found for reverse-tunnel mode"))?;
    let token = token.trim();
    if token.is_empty() {
        anyhow::bail!("~/.cortex/fleet_secret is empty; provide a non-empty PSK");
    }
    tracing::info!(
        path = %secret_path.display(),
        "Using persisted fleet secret from ~/.cortex/fleet_secret"
    );
    Ok(token.to_string())
}

// ── Single-session logic ──────────────────────────────────────────────────────

/// Performs one complete WebSocket session.
///
/// Returns `Ok(())` when the server closes the connection cleanly; returns
/// `Err` on any I/O, protocol, or serialization failure.
async fn connect_once(url: &str, token: &str) -> Result<(), SessionFailure> {
    // Build the HTTP upgrade request with the Authorization header attached.
    let mut req = url
        .into_client_request()
        .map_err(|e| SessionFailure::other(format!("invalid WebSocket URL: {e}")))?;

    {
        let hdrs = req.headers_mut();

        if !token.is_empty() {
            let v = HeaderValue::from_str(&format!("Bearer {token}")).map_err(|e| {
                SessionFailure::other(format!(
                    "auth token contains characters not valid in an HTTP header: {e}"
                ))
            })?;
            hdrs.insert(AUTHORIZATION, v);
        }

        // ── Node identity — lets Fleet pin a stable profile/node_name.
        //    Falls back to the host machine name if override is not provided.
        let hostname = std::env::var("CORTEX_NODE_NAME")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| {
                whoami::fallible::hostname().unwrap_or_else(|_| "unknown".to_string())
            });
        if let Ok(v) = HeaderValue::from_str(&hostname) {
            hdrs.insert(HeaderName::from_static("x-node-hostname"), v);
        }
        // OS and arch are &'static str so HeaderValue::from_static never panics.
        hdrs.insert(
            HeaderName::from_static("x-node-os"),
            HeaderValue::from_static(std::env::consts::OS),
        );
        hdrs.insert(
            HeaderName::from_static("x-node-arch"),
            HeaderValue::from_static(std::env::consts::ARCH),
        );
        hdrs.insert(
            HeaderName::from_static("x-node-version"),
            HeaderValue::from_static(env!("CARGO_PKG_VERSION")),
        );
    }

    let (mut ws_stream, _response) = tokio_tungstenite::connect_async(req)
        .await
        .map_err(classify_connect_error)?;

    tracing::info!(url, "reverse WS tunnel established");

    if let Err(error) = request_fleet_config(&mut ws_stream).await {
        tracing::warn!(url, error = %error, "failed to refresh central fleet config; continuing with cached/local state");
    }

    let (mut sink, mut stream) = ws_stream.split();
    let mut telemetry_tick = tokio::time::interval(TELEMETRY_INTERVAL);
    let mut system = System::new_all();
    let mut last_tool_call_at = std::time::Instant::now();
    let mut sent_static_telemetry = false;

    loop {
        tokio::select! {
            _ = telemetry_tick.tick() => {
                if last_tool_call_at.elapsed().as_secs() >= MAX_IDLE_SECS {
                    tracing::info!(
                        max_idle_secs = MAX_IDLE_SECS,
                        "No tools/call activity for too long. Graceful idle shutdown."
                    );
                    std::process::exit(0);
                }

                // Phase 102: send static telemetry fields only once per WS
                // session to reduce recurring heartbeat payload size.
                let notification = telemetry_notification(&mut system, !sent_static_telemetry);
                let encoded = serde_json::to_string(&notification)
                    .map_err(|e| {
                        SessionFailure::other(format!(
                            "failed to serialize fleet telemetry notification: {e}"
                        ))
                    })?;

                sink.send(Message::Text(encoded.into()))
                    .await
                    .map_err(classify_connect_error)?;
                sent_static_telemetry = true;
            }
            msg_result = stream.next() => {
                let Some(msg_result) = msg_result else {
                    return Err(SessionFailure::orphan("hub stream closed unexpectedly"));
                };
                let msg = msg_result.map_err(classify_connect_error)?;

                match msg {
                    // ── Incoming JSON-RPC request from the commander ──────────────
                    Message::Text(text) => {
                        let payload: serde_json::Value = match serde_json::from_str(text.as_ref()) {
                            Ok(v) => v,
                            Err(e) => {
                                tracing::warn!(
                                    error = %e,
                                    raw   = %text,
                                    "received non-JSON text frame; skipping"
                                );
                                continue;
                            }
                        };

                        if server::is_tool_call_request(&payload) {
                            last_tool_call_at = std::time::Instant::now();
                        }

                        let response = server::dispatch(payload).await;

                        // Notifications (e.g. `notifications/initialized`) produce a
                        // null response — nothing to send back.
                        if response.is_null() {
                            continue;
                        }

                        let response_str = serde_json::to_string(&response)
                            .map_err(|e| {
                                SessionFailure::other(format!(
                                    "failed to serialize JSON-RPC response: {e}"
                                ))
                            })?;

                        sink.send(Message::Text(response_str.into()))
                            .await
                            .map_err(classify_connect_error)?;
                    }

                    // ── Keepalive: reply to Ping with Pong ────────────────────────
                    Message::Ping(data) => {
                        sink.send(Message::Pong(data))
                            .await
                            .map_err(classify_connect_error)?;
                    }

                    // ── Graceful close from server ────────────────────────────────
                    Message::Close(frame) => {
                        tracing::info!(
                            code = frame.as_ref().map(|f| f.code.into()).unwrap_or(0u16),
                            reason = frame.as_ref().map(|f| f.reason.as_ref()).unwrap_or(""),
                            "WS server sent Close frame"
                        );
                        break;
                    }

                    // Binary / Pong / raw Frame — not expected on this channel; ignore.
                    _ => {}
                }
            }
        }
    }

    Ok(())
}

fn classify_connect_error(err: WsError) -> SessionFailure {
    match err {
        WsError::Http(response) => {
            let status = response.status();
            if status.as_u16() == 401 || status.as_u16() == 403 {
                return SessionFailure::auth(format!(
                    "hub rejected websocket handshake with HTTP {}",
                    status
                ));
            }
            SessionFailure::other(format!("websocket handshake failed with HTTP {status}"))
        }
        WsError::Io(ioe) => {
            if is_unreachable_io(&ioe) {
                SessionFailure::orphan(format!("hub unreachable: {ioe}"))
            } else {
                SessionFailure::other(format!("socket I/O error: {ioe}"))
            }
        }
        other => {
            let text = other.to_string();
            if looks_unreachable_text(&text) {
                SessionFailure::orphan(format!("hub unreachable: {text}"))
            } else {
                SessionFailure::other(format!("websocket error: {text}"))
            }
        }
    }
}

fn is_unreachable_io(ioe: &std::io::Error) -> bool {
    use std::io::ErrorKind;
    matches!(
        ioe.kind(),
        ErrorKind::ConnectionRefused
            | ErrorKind::TimedOut
            | ErrorKind::ConnectionReset
            | ErrorKind::ConnectionAborted
            | ErrorKind::NotConnected
            | ErrorKind::AddrNotAvailable
            | ErrorKind::HostUnreachable
            | ErrorKind::NetworkUnreachable
            | ErrorKind::BrokenPipe
            | ErrorKind::UnexpectedEof
    )
}

fn looks_unreachable_text(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "connection refused",
        "timed out",
        "timeout",
        "network unreachable",
        "host unreachable",
        "connection reset",
        "broken pipe",
        "eof",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn telemetry_notification(system: &mut System, include_static: bool) -> serde_json::Value {
    system.refresh_cpu_usage();
    system.refresh_memory();

    let cpu_usage_percent = {
        let usage = system.global_cpu_usage();
        if usage.is_finite() {
            Some((usage * 10.0).round() / 10.0)
        } else {
            None
        }
    };

    let memory_total_bytes = if include_static {
        let v = system.total_memory();
        if v > 0 { Some(v) } else { None }
    } else {
        None
    };
    let memory_available_bytes = {
        let v = system.available_memory();
        if v > 0 { Some(v) } else { None }
    };

    let (vram_total_bytes, vram_used_bytes) = read_vram_bytes();
    let vram_pressure = match (vram_used_bytes, vram_total_bytes) {
        (Some(used), Some(total)) if total > 0 => Some(used as f32 / total as f32),
        _ => None,
    };
    let low_priority = cpu_usage_percent
        .map(|value| value >= 85.0)
        .unwrap_or(false)
        || vram_pressure.map(|value| value >= 0.9).unwrap_or(false);

    serde_json::json!({
        "jsonrpc": "2.0",
        "method": "fleet/telemetry",
        "params": {
            "updated_at_ms": unix_ms_now(),
            "cpu_usage_percent": cpu_usage_percent,
            "cpu_temp_celsius": serde_json::Value::Null,
            "thermal_throttling": false,
            "low_priority": low_priority,
            "vram_total_bytes": vram_total_bytes,
            "vram_used_bytes": vram_used_bytes,
            "memory_total_bytes": memory_total_bytes,
            "memory_available_bytes": memory_available_bytes,
            "service_status": get_service_status(system),
            "agent_version": if include_static { Some(env!("CARGO_PKG_VERSION")) } else { None },
        }
    })
}

fn unix_ms_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u128::from(u64::MAX)) as u64
}

/// Phase 101: Query the native service manager to determine whether
/// cortex-remote is registered as a persistent background service and,
/// if so, whether it is currently running.
///
/// Returns one of: "active", "inactive", "failed", "unknown".
fn get_service_status(system: &mut System) -> &'static str {
    #[cfg(not(target_os = "windows"))]
    let _ = system;

    #[cfg(target_os = "linux")]
    {
        // systemd --user unit installed by cortex_fleet_install_service
        let ok = Command::new("systemctl")
            .args(["--user", "is-active", "--quiet", "cortex-remote.service"])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ok {
            return "active";
        }
        // Distinguish "service not installed" from an explicit failure state
        let output = Command::new("systemctl")
            .args(["--user", "is-active", "cortex-remote.service"])
            .output();
        if let Ok(out) = output {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            match s.as_str() {
                "failed" => return "failed",
                "inactive" => return "inactive",
                _ => {}
            }
        }
        return "unknown";
    }

    #[cfg(target_os = "macos")]
    {
        let output = Command::new("launchctl")
            .args(["list", "com.cortex.remote"])
            .output();
        if let Ok(out) = output {
            if out.status.success() {
                // "PID" present => running
                let text = String::from_utf8_lossy(&out.stdout);
                return if text.contains("\"PID\"") {
                    "active"
                } else {
                    "inactive"
                };
            }
        }
        return "unknown";
    }

    #[cfg(target_os = "windows")]
    {
        // Phase 103: native process detection (no PowerShell shell-out).
        // Check running process list for cortex-remote(.exe) with low overhead.
        system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing(),
        );

        if system
            .processes_by_name(OsStr::new("cortex-remote"))
            .next()
            .is_some()
            || system
                .processes_by_name(OsStr::new("cortex-remote.exe"))
                .next()
                .is_some()
        {
            return "active";
        }
        return "inactive";
    }

    #[allow(unreachable_code)]
    "unknown"
}

fn read_vram_bytes() -> (Option<u64>, Option<u64>) {
    let output = Command::new("nvidia-smi")
        .args([
            "--query-gpu=memory.total,memory.used",
            "--format=csv,noheader,nounits",
        ])
        .output();

    let Ok(output) = output else {
        return (None, None);
    };
    if !output.status.success() {
        return (None, None);
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut total_mib = 0u64;
    let mut used_mib = 0u64;

    for line in stdout.lines() {
        let mut parts = line.split(',').map(str::trim);
        let Some(total) = parts.next().and_then(|value| value.parse::<u64>().ok()) else {
            continue;
        };
        let Some(used) = parts.next().and_then(|value| value.parse::<u64>().ok()) else {
            continue;
        };

        total_mib = total_mib.saturating_add(total);
        used_mib = used_mib.saturating_add(used);
    }

    if total_mib == 0 {
        return (None, None);
    }

    (
        Some(total_mib.saturating_mul(1024 * 1024)),
        Some(used_mib.saturating_mul(1024 * 1024)),
    )
}

async fn request_fleet_config(
    ws_stream: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
) -> Result<()> {
    let request_id = uuid::Uuid::new_v4().to_string();
    let request = serde_json::json!({
        "jsonrpc": "2.0",
        "id": request_id,
        "method": "fleet/get_config",
        "params": {}
    });
    let request_text =
        serde_json::to_string(&request).context("serialize fleet/get_config request")?;
    ws_stream
        .send(Message::Text(request_text.into()))
        .await
        .context("send fleet/get_config request")?;

    loop {
        let Some(msg_result) = ws_stream.next().await else {
            anyhow::bail!("connection closed before fleet config response arrived");
        };
        match msg_result.context("WS receive error while awaiting fleet config")? {
            Message::Text(text) => {
                let payload: serde_json::Value = serde_json::from_str(text.as_ref()).with_context(
                    || "failed to parse JSON-RPC frame while awaiting fleet config",
                )?;

                let response_id = payload.get("id");
                let matches_request = response_id
                    .and_then(serde_json::Value::as_str)
                    .map(|id| id == request_id)
                    .unwrap_or(false);

                if matches_request {
                    if let Some(error) = payload.get("error") {
                        anyhow::bail!("fleet/get_config failed: {error}");
                    }
                    let result = payload.get("result").cloned().ok_or_else(|| {
                        anyhow::anyhow!("fleet/get_config response missing result")
                    })?;
                    let config: FleetConfigPayload =
                        serde_json::from_value(result).context("decode fleet config payload")?;
                    crate::fleet_config::cache(config)?;
                    tracing::info!("central fleet config synchronized");
                    return Ok(());
                }

                if payload.get("method").is_some() {
                    let response = server::dispatch(payload).await;
                    if !response.is_null() {
                        let response_text = serde_json::to_string(&response)
                            .context("serialize JSON-RPC response while awaiting fleet config")?;
                        ws_stream
                            .send(Message::Text(response_text.into()))
                            .await
                            .context("send JSON-RPC response while awaiting fleet config")?;
                    }
                } else {
                    tracing::debug!(payload = %text, "ignoring unrelated JSON-RPC frame while awaiting fleet config");
                }
            }
            Message::Ping(data) => {
                ws_stream
                    .send(Message::Pong(data))
                    .await
                    .context("WS pong send failed while awaiting fleet config")?;
            }
            Message::Close(frame) => {
                anyhow::bail!(
                    "WS server closed connection before fleet config sync: code={} reason={}",
                    frame
                        .as_ref()
                        .map(|value| u16::from(value.code))
                        .unwrap_or(0),
                    frame
                        .as_ref()
                        .map(|value| value.reason.as_ref())
                        .unwrap_or("")
                );
            }
            _ => {}
        }
    }
}

// ── Public entry point ────────────────────────────────────────────────────────

/// Runs the reverse WS tunnel forever, reconnecting on any failure.
///
/// This function only returns if the process is killed; it is designed to be
/// the sole task running when the agent is started with `--connect`.
pub async fn run(url: &str) -> anyhow::Result<()> {
    let _mdns = start_mdns_advertisement(url);
    let token = auth_token()?;
    let mut auth_reject_count: u32 = 0;
    let mut orphan_count: u32 = 0;

    loop {
        tracing::info!(url, "dialing Fleet Commander (reverse WS tunnel)");

        match connect_once(url, &token).await {
            Ok(()) => {
                auth_reject_count = 0;
                orphan_count = 0;
                tracing::warn!(
                    url,
                    delay_secs = RECONNECT_DELAY.as_secs(),
                    "WS session closed cleanly; will reconnect"
                );
            }
            Err(failure) => match failure.kind {
                FailureKind::AuthRejected => {
                    auth_reject_count = auth_reject_count.saturating_add(1);
                    orphan_count = 0;
                    tracing::warn!(
                        url,
                        attempt = auth_reject_count,
                        max_attempts = AUTH_REJECT_MAX_ATTEMPTS,
                        error = %failure.message,
                        "WS auth rejected by hub"
                    );
                    if auth_reject_count >= AUTH_REJECT_MAX_ATTEMPTS {
                        tracing::error!(
                            url,
                            "Fatal: Fleet Hub rejected connection. Invalid secret."
                        );
                        std::process::exit(1);
                    }
                }
                FailureKind::HubUnreachable => {
                    orphan_count = orphan_count.saturating_add(1);
                    auth_reject_count = 0;
                    tracing::warn!(
                        url,
                        attempt = orphan_count,
                        max_attempts = ORPHAN_MAX_ATTEMPTS,
                        error = %failure.message,
                        delay_secs = RECONNECT_DELAY.as_secs(),
                        "Hub unreachable; will retry"
                    );
                    if orphan_count >= ORPHAN_MAX_ATTEMPTS {
                        tracing::info!(
                            url,
                            "Hub unreachable for too long. Assuming orphan state. Shutting down."
                        );
                        std::process::exit(0);
                    }
                }
                FailureKind::Other => {
                    auth_reject_count = 0;
                    orphan_count = 0;
                    tracing::warn!(
                        url,
                        error = %failure.message,
                        delay_secs = RECONNECT_DELAY.as_secs(),
                        "WS connection failed; will reconnect"
                    );
                }
            },
        }

        tokio::time::sleep(RECONNECT_DELAY).await;
    }
}

fn start_mdns_advertisement(connect_url: &str) -> Option<ServiceDaemon> {
    let service_type = "_cortex-remote._tcp.local.";
    let hostname = std::env::var("CORTEX_NODE_NAME")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| {
            whoami::fallible::hostname().unwrap_or_else(|_| "cortex-remote".to_string())
        });
    let instance_name = hostname.clone();
    let host_label = hostname
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect::<String>();
    let host_name = format!("{host_label}.local.");
    let username = whoami::username();
    let service_port: u16 = std::env::var("CORTEX_REMOTE_MDNS_PORT")
        .ok()
        .and_then(|v| v.parse::<u16>().ok())
        .unwrap_or(47475);

    let ip = local_ipv4_guess().unwrap_or_else(|| "127.0.0.1".to_string());
    let props = vec![
        ("node", hostname.as_str()),
        ("user", username.as_str()),
        ("os", std::env::consts::OS),
        ("arch", std::env::consts::ARCH),
        ("version", env!("CARGO_PKG_VERSION")),
        ("connect", connect_url),
    ];

    let daemon = match ServiceDaemon::new() {
        Ok(value) => value,
        Err(error) => {
            tracing::warn!(error = %error, "mDNS init failed; continuing without discovery broadcast");
            return None;
        }
    };

    let info = match ServiceInfo::new(
        service_type,
        &instance_name,
        &host_name,
        &ip,
        service_port,
        props.as_slice(),
    ) {
        Ok(value) => value,
        Err(error) => {
            tracing::warn!(error = %error, "mDNS service registration payload invalid");
            return None;
        }
    };

    if let Err(error) = daemon.register(info) {
        tracing::warn!(error = %error, "mDNS register failed; continuing without discovery broadcast");
        return None;
    }

    tracing::info!(service = service_type, host = %host_name, ip = %ip, port = service_port, "mDNS discovery broadcast enabled");
    Some(daemon)
}

fn local_ipv4_guess() -> Option<String> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    let _ = socket.connect("8.8.8.8:80");
    socket.local_addr().ok().map(|addr| addr.ip().to_string())
}
