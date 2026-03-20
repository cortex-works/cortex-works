//! # cortex-scout — Standalone MCP Server
//!
//! A lightweight JSON-RPC 2.0 STDIO server dedicated to Web Automation,
//! Deep Research, and E2E Testing.
//!
//! ## Protocol
//! | Method                   | Behaviour                                     |
//! |--------------------------|-----------------------------------------------|
//! | `initialize`             | Return capabilities + server info.            |
//! | `notifications/initialized` | Emit `notifications/tools/list_changed`.   |
//! | `tools/list`             | Return schemas for all 7 scout tools.         |
//! | `tools/call`             | Dispatch to `cortex_scout::scout::dispatch`. |
//! | `ping`                   | Echo `{}`.                                    |
//!
//! ## Tool surface (7 tools)
//! `cortex_scout_fetch`, `cortex_scout_web_search`, `cortex_scout_visual`,
//! `cortex_scout_human_auth`, `cortex_scout_proxy`, `cortex_scout_crawl`,
//! `cortex_scout_deep_research`.
//!
//! ## Running
//! ```
//! cargo run --release -p cortex-scout --bin cortex-scout
//! ```

use std::io::{BufRead, Write};

fn main() -> anyhow::Result<()> {
    let default_filter = if cfg!(debug_assertions) {
        tracing_subscriber::EnvFilter::new("info")
    } else {
        tracing_subscriber::EnvFilter::new("warn")
    };

    // Structured logs → stderr (never stdout — that's the MCP channel).
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or(default_filter),
        )
        .with_writer(std::io::stderr)
        .with_target(true)
        .init();

    tracing::info!(
        "cortex-scout v{} MCP server starting",
        env!("CARGO_PKG_VERSION")
    );

    let stdin = std::io::stdin();
    // BufWriter<Stdout> — mutex released on each flush() so a background thread
    // (e.g. the Tokio runtime inside dispatch) can write to stderr concurrently.
    let mut out = std::io::BufWriter::new(std::io::stdout());

    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }

        let msg: serde_json::Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                tracing::warn!("JSON parse error: {e}");
                continue;
            }
        };

        let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
        let id = msg.get("id").cloned().unwrap_or(serde_json::Value::Null);
        let params = msg
            .get("params")
            .cloned()
            .unwrap_or_else(|| serde_json::json!({}));

        // ── Notifications (no response expected) ─────────────────────────
        match method {
            "notifications/initialized" => {
                // Emit tools/list_changed so the IDE discovers our tool set.
                let notif = serde_json::json!({
                    "jsonrpc": "2.0",
                    "method":  "notifications/tools/list_changed"
                });
                let mut s = serde_json::to_string(&notif)?;
                s.push('\n');
                out.write_all(s.as_bytes())?;
                out.flush()?;
                continue;
            }
            "notifications/cancelled" => continue,
            _ => {}
        }

        let response = match method {
            // ── initialize ────────────────────────────────────────────────
            "initialize" => serde_json::json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": {
                        "tools": { "listChanged": true }
                    },
                    "serverInfo": {
                        "name":    "cortex-scout",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }
            }),

            // ── tools/list ────────────────────────────────────────────────
            "tools/list" => {
                let tools = cortex_scout::scout::tools();
                serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": { "tools": tools }
                })
            }

            // ── tools/call ────────────────────────────────────────────────
            "tools/call" => {
                let name = params
                    .get("name")
                    .and_then(|n| n.as_str())
                    .unwrap_or("unknown");
                let args = params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| serde_json::json!({}));

                tracing::debug!(tool = name, "tools/call");

                match cortex_scout::scout::dispatch(name, &args) {
                    Ok(text) => serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{ "type": "text", "text": text }],
                            "isError": false
                        }
                    }),
                    Err(e) => serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{ "type": "text", "text": format!("Error: {e}") }],
                            "isError": true
                        }
                    }),
                }
            }

            // ── ping ──────────────────────────────────────────────────────
            "ping" => serde_json::json!({ "jsonrpc": "2.0", "id": id, "result": {} }),

            // ── unknown method ────────────────────────────────────────────
            other => {
                tracing::debug!(method = other, "unknown method — ignoring");
                serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": {
                        "code":    -32601,
                        "message": format!("Method not found: {other}")
                    }
                })
            }
        };

        let mut s = serde_json::to_string(&response)?;
        s.push('\n');
        out.write_all(s.as_bytes())?;
        out.flush()?;
    }

    tracing::info!("cortex-scout MCP server exiting (stdin closed)");
    Ok(())
}
