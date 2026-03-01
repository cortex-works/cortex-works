//! # cortex-scout — Standalone MCP binary
//!
//! A minimal `stdio` MCP server that exposes only the 7 Scout web-research tools.
//! Useful for agents that only need the fetch/search/research surface and
//! don't want the full cortex-mcp monolith.
//!
//! ## Usage
//!
//! ```text
//! # Build
//! cargo build --release -p cortex-scout
//!
//! # Run (from VS Code MCP config)
//! {
//!   "command": "/path/to/target/release/scout",
//!   "args": [],
//!   "env": { "RUST_LOG": "info" }
//! }
//! ```

use std::io::{BufRead, Write};
use serde_json::{Value, json};

fn main() -> anyhow::Result<()> {
    // Accept MCP STDIO JSON-RPC 2.0
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::new(stdout.lock());

    for line in stdin.lock().lines() {
        let line = line?;
        let line = line.trim();
        if line.is_empty() {
            continue;
        }

        let req: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => {
                let err = json!({
                    "jsonrpc": "2.0",
                    "id": null,
                    "error": { "code": -32700, "message": format!("Parse error: {e}") }
                });
                writeln!(out, "{}", serde_json::to_string(&err)?)?;
                out.flush()?;
                continue;
            }
        };

        let id = req.get("id").cloned().unwrap_or(Value::Null);
        let method = req.get("method").and_then(|v| v.as_str()).unwrap_or("");

        let response = match method {
            "initialize" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "cortex-scout", "version": "3.0.0" }
                }
            }),

            "tools/list" => {
                let tools = cortex_scout::scout::tools();
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": { "tools": tools }
                })
            }

            "tools/call" => {
                let params = req.get("params").cloned().unwrap_or_default();
                let tool_name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or(json!({}));

                match cortex_scout::scout::dispatch(tool_name, &args) {
                    Ok(text) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{ "type": "text", "text": text }],
                            "isError": false
                        }
                    }),
                    Err(e) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{ "type": "text", "text": e.to_string() }],
                            "isError": true
                        }
                    }),
                }
            }

            "notifications/initialized" => continue, // no response for notifications

            _ => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("Method not found: {method}") }
            }),
        };

        writeln!(out, "{}", serde_json::to_string(&response)?)?;
        out.flush()?;
    }

    Ok(())
}
