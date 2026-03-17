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

use std::time::Duration;

use anyhow::{Context, Result};
use futures_util::{SinkExt, StreamExt};
use tokio_tungstenite::tungstenite::{
    Message,
    client::IntoClientRequest,
    http::{HeaderName, HeaderValue, header::AUTHORIZATION},
};

use crate::server;

// ── Constants ─────────────────────────────────────────────────────────────────

const RECONNECT_DELAY: Duration = Duration::from_secs(5);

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

    let (ws_stream, _response) = tokio_tungstenite::connect_async(req)
        .await
        .context("WebSocket handshake failed")?;

    tracing::info!(url, "reverse WS tunnel established");

    let (mut sink, mut stream) = ws_stream.split();

    while let Some(msg_result) = stream.next().await {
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

    Ok(())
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
