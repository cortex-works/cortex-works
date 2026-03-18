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
//! `CORTEX_REMOTE_AUTH_TOKEN` is retained as a legacy fallback so existing
//! deployments keep working while migrating to the new variable name.
//! If neither variable is set the connection proceeds without a credential;
//! the hub will either accept it (insecure mode) or reject it with 401.
//!
//! ## Message framing
//!
//! Messages are plain JSON-RPC 2.0 text frames — same schema as the HTTP
//! `/message` endpoint in passive mode.  No envelope wrapper is applied.

use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use futures_util::{SinkExt, StreamExt};
use sysinfo::System;
use tokio_tungstenite::tungstenite::{
    Message,
    client::IntoClientRequest,
    http::{HeaderName, HeaderValue, header::AUTHORIZATION},
};

use crate::fleet_config::FleetConfigPayload;
use crate::server;

// ── Constants ─────────────────────────────────────────────────────────────────

const RECONNECT_DELAY: Duration = Duration::from_secs(5);
const TELEMETRY_INTERVAL: Duration = Duration::from_secs(15);

// ── Token resolution ──────────────────────────────────────────────────────────

/// Returns the bearer token for outbound authentication.
///
/// Priority:
///   1. `CORTEX_FLEET_SECRET`       — new unified PSK variable
///   2. `CORTEX_REMOTE_AUTH_TOKEN`  — legacy fallback
///
/// Returns an empty string when neither is set; the hub will either accept
/// the connection (insecure mode) or reject it with 401 + reconnect.
fn auth_token() -> String {
    // New canonical variable.
    if let Ok(s) = std::env::var("CORTEX_FLEET_SECRET") {
        if !s.trim().is_empty() {
            return s.trim().to_string();
        }
    }
    // Legacy fallback.
    if let Ok(s) = std::env::var("CORTEX_REMOTE_AUTH_TOKEN") {
        if !s.trim().is_empty() {
            tracing::warn!(
                "CORTEX_REMOTE_AUTH_TOKEN is set but CORTEX_FLEET_SECRET is not; \
                 consider migrating to CORTEX_FLEET_SECRET for Phase 33 Zero-Trust auth."
            );
            return s.trim().to_string();
        }
    }
    tracing::warn!(
        "Neither CORTEX_FLEET_SECRET nor CORTEX_REMOTE_AUTH_TOKEN is set; \
         the Fleet Commander may reject the connection (401) if it has a PSK configured."
    );
    String::new()
}

// ── Single-session logic ──────────────────────────────────────────────────────

/// Performs one complete WebSocket session.
///
/// Returns `Ok(())` when the server closes the connection cleanly; returns
/// `Err` on any I/O, protocol, or serialization failure.
async fn connect_once(url: &str, token: &str) -> Result<()> {
    // Build the HTTP upgrade request with the Authorization header attached.
    let mut req = url.into_client_request().context("invalid WebSocket URL")?;

    {
        let hdrs = req.headers_mut();

        if !token.is_empty() {
            let v = HeaderValue::from_str(&format!("Bearer {token}"))
                .context("auth token contains characters not valid in an HTTP header")?;
            hdrs.insert(AUTHORIZATION, v);
        }

        // ── Node identity — lets the Fleet Commander register capabilities
        //    on connect with no extra round-trip.
        let hostname = whoami::fallible::hostname().unwrap_or_else(|_| "unknown".to_string());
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
    }

    let (mut ws_stream, _response) = tokio_tungstenite::connect_async(req)
        .await
        .context("WebSocket handshake failed")?;

    tracing::info!(url, "reverse WS tunnel established");

    if let Err(error) = request_fleet_config(&mut ws_stream).await {
        tracing::warn!(url, error = %error, "failed to refresh central fleet config; continuing with cached/local state");
    }

    let (mut sink, mut stream) = ws_stream.split();
    let mut telemetry_tick = tokio::time::interval(TELEMETRY_INTERVAL);
    let mut system = System::new_all();

    loop {
        tokio::select! {
            _ = telemetry_tick.tick() => {
                let notification = telemetry_notification(&mut system);
                let encoded = serde_json::to_string(&notification)
                    .context("failed to serialize fleet telemetry notification")?;

                sink.send(Message::Text(encoded.into()))
                    .await
                    .context("WS telemetry send error")?;
            }
            msg_result = stream.next() => {
                let Some(msg_result) = msg_result else {
                    break;
                };
                let msg = msg_result.context("WS receive error")?;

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

                        let response = server::dispatch(payload).await;

                        // Notifications (e.g. `notifications/initialized`) produce a
                        // null response — nothing to send back.
                        if response.is_null() {
                            continue;
                        }

                        let response_str = serde_json::to_string(&response)
                            .context("failed to serialize JSON-RPC response")?;

                        sink.send(Message::Text(response_str.into()))
                            .await
                            .context("WS send error")?;
                    }

                    // ── Keepalive: reply to Ping with Pong ────────────────────────
                    Message::Ping(data) => {
                        sink.send(Message::Pong(data))
                            .await
                            .context("WS pong send failed")?;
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

fn telemetry_notification(system: &mut System) -> serde_json::Value {
    system.refresh_cpu_usage();

    let cpu_usage_percent = {
        let usage = system.global_cpu_usage();
        if usage.is_finite() {
            Some((usage * 10.0).round() / 10.0)
        } else {
            None
        }
    };

    let (vram_total_bytes, vram_used_bytes) = read_vram_bytes();
    let vram_pressure = match (vram_used_bytes, vram_total_bytes) {
        (Some(used), Some(total)) if total > 0 => Some(used as f32 / total as f32),
        _ => None,
    };
    let low_priority = cpu_usage_percent.map(|value| value >= 85.0).unwrap_or(false)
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
    let request_text = serde_json::to_string(&request).context("serialize fleet/get_config request")?;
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
                let payload: serde_json::Value = serde_json::from_str(text.as_ref())
                    .with_context(|| "failed to parse JSON-RPC frame while awaiting fleet config")?;

                let response_id = payload.get("id");
                let matches_request = response_id
                    .and_then(serde_json::Value::as_str)
                    .map(|id| id == request_id)
                    .unwrap_or(false);

                if matches_request {
                    if let Some(error) = payload.get("error") {
                        anyhow::bail!("fleet/get_config failed: {error}");
                    }
                    let result = payload
                        .get("result")
                        .cloned()
                        .ok_or_else(|| anyhow::anyhow!("fleet/get_config response missing result"))?;
                    let config: FleetConfigPayload = serde_json::from_value(result)
                        .context("decode fleet config payload")?;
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
                    frame.as_ref().map(|value| u16::from(value.code)).unwrap_or(0),
                    frame.as_ref().map(|value| value.reason.as_ref()).unwrap_or("")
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
    let token = auth_token();

    loop {
        tracing::info!(url, "dialing Fleet Commander (reverse WS tunnel)");

        match connect_once(url, &token).await {
            Ok(()) => {
                tracing::warn!(
                    url,
                    delay_secs = RECONNECT_DELAY.as_secs(),
                    "WS session closed cleanly; will reconnect"
                );
            }
            Err(e) => {
                tracing::warn!(
                    url,
                    error      = %e,
                    delay_secs = RECONNECT_DELAY.as_secs(),
                    "WS connection failed; will reconnect"
                );
            }
        }

        tokio::time::sleep(RECONNECT_DELAY).await;
    }
}
