use anyhow::Result;
use serde_json::{Value, json};
use std::io::{BufRead, Write};

mod tools;

fn main() -> Result<()> {
    let mut server = McpServer::default();
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::new(stdout.lock());

    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }

        let msg: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(_) => continue,
        };

        let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
        let id = msg.get("id").cloned().unwrap_or(Value::Null);
        let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));

        let response = match method {
            "initialize" => server.initialize(id, &params),
            "tools/list" => server.tools_list(id),
            "tools/call" => server.tool_call(id, &params),
            "notifications/initialized" | "notifications/cancelled" => continue,
            _ => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("Method not found: {}", method) }
            }),
        };

        let mut s = serde_json::to_string(&response)?;
        s.push('\n');
        out.write_all(s.as_bytes())?;
        out.flush()?;
    }
    Ok(())
}

// ─── Helpers ──────────────────────────────────────────────────────────────────

fn ok_id(id: Value, text: String) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": { "content": [{ "type": "text", "text": text }] }
    })
}

fn err_id(id: Value, msg: String) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": {
            "content": [{ "type": "text", "text": format!("Error: {}", msg) }],
            "isError": true
        }
    })
}

// ─── MCP Server ───────────────────────────────────────────────────────────────

#[derive(Default)]
struct McpServer;

impl McpServer {
    fn initialize(&self, id: Value, _params: &Value) -> Value {
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "protocolVersion": "2024-11-05",
                "capabilities": { "tools": {} },
                "serverInfo": {
                    "name":    "cortex-mesh",
                    "version": env!("CARGO_PKG_VERSION")
                }
            }
        })
    }

    fn tools_list(&self, id: Value) -> Value {
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "tools": [
                    // ── Global Project Locator ───────────────────────────────
                    {
                        "name": "cortex_mesh_manage_map",
                        "description": "Manage the Cortex Mesh project map with one tool. Actions: discover (scan projects), track (manually register one project), refresh (prune + re-scan).",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "action": {
                                    "type": "string",
                                    "enum": ["discover", "track", "refresh"],
                                    "description": "discover: scan and return projects. track: register a single project path. refresh: prune stale entries then re-scan."
                                },
                                "base_dir": {
                                    "type": "string",
                                    "description": "(discover/refresh) Absolute path to scan for projects (e.g., /Users/hero/Documents/GitHub)."
                                },
                                "max_depth": {
                                    "type": "integer",
                                    "description": "(discover/refresh) Maximum recursion depth (default 3, max 5).",
                                    "default": 3
                                },
                                "path": {
                                    "type": "string",
                                    "description": "(track) Absolute path to the project root directory to register."
                                }
                            },
                            "required": ["action"]
                        }
                    },
                    // ── Cross-Project Interface Reader ───────────────────────
                    {
                        "name": "cortex_mesh_cross_read_interface",
                        "description": "Peek into another project's public API without opening it in the IDE. Extracts only public signatures (pub fn, pub struct, pub enum, pub trait, pub type, pub const) from a Rust source file — strips all internal logic to save tokens. Returns a structural hologram of the file's interface.",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "target_project_path": {
                                    "type": "string",
                                    "description": "Absolute path to the root of the target project."
                                },
                                "file_path": {
                                    "type": "string",
                                    "description": "Relative path to the Rust source file within the project (e.g., src/main.rs or src/act/editor.rs)."
                                }
                            },
                            "required": ["target_project_path", "file_path"]
                        }
                    }
                ]
            }
        })
    }

    fn tool_call(&mut self, id: Value, params: &Value) -> Value {
        let name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");

        let args = params
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));

        let result = match name {
            "cortex_mesh_manage_map" => tools::manage_map::run(&args),
            "cortex_mesh_cross_read_interface" => tools::cross_read::run(&args),
            other => Err(format!("Unknown tool: {other}")),
        };

        match result {
            Ok(text) => ok_id(id, text),
            Err(e) => err_id(id, e),
        }
    }
}
