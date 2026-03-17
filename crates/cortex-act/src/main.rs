use crate::act::batch_executor::DEFAULT_MAX_OUTPUT_CHARS;
use anyhow::Result;
use serde_json::{Value, json};
use std::io::{BufRead, Write};

mod act;

// ─── Standalone callbacks required by act::fs_manage ─────────────────────────
// In standalone mode these remain no-ops; cortex-mcp registers real callbacks.
#[inline]
pub fn fire_tombstone(_project: String, _file: String) {}
#[inline]
pub fn fire_index_modified(_project: String, _file: String) {}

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
        let params = msg.get("params").cloned().unwrap_or(json!({}));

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

// ─── Server ───────────────────────────────────────────────────────────────────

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
                    "name":    "cortex-act",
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
                    // ── AST Semantic Patcher ──────────────────────────────────
                    {
                        "name": "cortex_act_edit_ast",
                        "description": "Replace or delete a named symbol (function/class/struct) in any source file. Targets by name, not line number. Auto-heals broken AST via local LLM if validation fails. Use cortexast map_overview to discover symbol names first.",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "file": { "type": "string", "description": "Abs path to source file." },
                                "edits": {
                                    "type": "array",
                                    "description": "Edits to apply (bottom-up order enforced automatically).",
                                    "items": {
                                        "type": "object",
                                        "properties": {
                                            "target": { "type": "string", "description": "Symbol name or 'kind:name' (e.g. 'login' or 'function:login')." },
                                            "action": { "type": "string", "enum": ["replace", "delete"], "description": "replace: swap entire symbol body. delete: remove symbol." },
                                            "code":   { "type": "string", "description": "Full replacement source (required for replace)." }
                                        },
                                        "required": ["target", "action"]
                                    }
                                },
                                "llm_url": { "type": "string", "description": "Auto-Healer LLM endpoint override. Default: http://127.0.0.1:1234/v1/chat/completions." }
                            },
                            "required": ["file", "edits"]
                        }
                    },
                    // ── File Patcher (legacy shim — prefer cortex_fs_manage action=patch) ──
                    {
                        "name": "cortex_patch_file",
                        "description": "[DEPRECATED SHIM] Patch .env/.ini/kv files by key. Use cortex_fs_manage(action=patch) instead.",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "file":          { "type": "string", "description": "Abs path to target file." },
                                "type":          { "type": "string", "enum": ["env", "ini", "kv"], "description": "Key-value file format to patch." },
                                "action":        { "type": "string", "enum": ["set", "delete"], "description": "set: upsert key/value. delete: remove key." },
                                "target":        { "type": "string", "description": "Key name to modify (e.g. API_KEY)." },
                                "value":         { "description": "New value (required for set)." }
                            },
                            "required": ["file", "type", "action", "target"]
                        }
                    },
                    // ── Job Manager (unified: start / poll / kill) ────────────
                    {
                        "name": "cortex_job_manager",
                        "description": "Manage long-running background jobs. action=start: run a shell command asynchronously. action=poll: check status/output. action=logs: read full log. action=list: enumerate all jobs. action=kill: terminate a job.",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "action":       { "type": "string",  "enum": ["start", "poll", "kill", "list", "logs"], "description": "start: launch. poll: check status + tail. logs: read log. list: all jobs. kill: terminate." },
                                "command":      { "type": "string",  "description": "Shell command to execute (required for start)." },
                                "job_id":       { "type": "string",  "description": "Job ID returned by start (required for poll/kill/logs)." },
                                "cwd":          { "type": "string",  "description": "Working directory (start only). Default: cwd." },
                                "timeout_secs": { "type": "integer", "description": "Hard timeout seconds (start only). Default 300.", "default": 300 },
                                "tail_n":       { "type": "integer", "description": "Lines to return from log end (poll/logs). 0 = full log. Default 50.", "default": 50 }
                            },
                            "required": ["action"]
                        }
                    },
                    // ── Data Graph Editor (JSON/YAML/TOML) ───────────────────
                    {
                        "name": "cortex_act_edit_data_graph",
                        "description": "Surgical, comment-preserving edits for JSON and YAML using Tree-sitter and JSONPath. For TOML use cortex_fs_manage(action=write).",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "file": { "type": "string", "description": "Abs path to data file." },
                                "edits": {
                                    "type": "array",
                                    "items": {
                                        "type": "object",
                                        "properties": {
                                            "target": { "type": "string", "description": "JSONPath-like target (e.g. '$.key[0].nested')." },
                                            "action": { "type": "string", "enum": ["set", "delete", "replace"], "description": "set/replace: update value. delete: remove entry." },
                                            "value":  { "type": "string", "description": "New value (required for set/replace)." }
                                        },
                                        "required": ["target", "action"]
                                    }
                                }
                            },
                            "required": ["file", "edits"]
                        }
                    },
                    // ── Markup Editor (Markdown/HTML/XML) ────────────────────
                    {
                        "name": "cortex_act_edit_markup",
                        "description": "Surgical, structural edits for Markdown, HTML, and XML. Targeted by heading name, element index, or tag/id.",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "file": { "type": "string", "description": "Abs path to markup file." },
                                "edits": {
                                    "type": "array",
                                    "items": {
                                        "type": "object",
                                        "properties": {
                                            "target": { "type": "string", "description": "Type:Value target (e.g. 'heading:Setup', 'table:0', 'tag:div', 'id:app')." },
                                            "action": { "type": "string", "enum": ["replace", "delete"], "description": "replace: update element. delete: remove element." },
                                            "code":   { "type": "string", "description": "Full replacement content (required for replace)." }
                                        },
                                        "required": ["target", "action"]
                                    }
                                }
                            },
                            "required": ["file", "edits"]
                        }
                    },
                    // ── SQL Surgery (DDL Patcher) ───────────────────────────
                    {
                        "name": "cortex_act_sql_surgery",
                        "description": "Edit DDL (CREATE TABLE etc.) in massive SQL dumps without loading the full file. Targeted by statement type and name.",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "file": { "type": "string", "description": "Abs path to SQL file." },
                                "edits": {
                                    "type": "array",
                                    "items": {
                                        "type": "object",
                                        "properties": {
                                            "target": { "type": "string", "description": "Type:Name (e.g. 'create_table:users')." },
                                            "action": { "type": "string", "enum": ["replace", "delete"], "description": "replace: update statement. delete: remove it." },
                                            "code":   { "type": "string", "description": "Full replacement statement (required for replace)." }
                                        },
                                        "required": ["target", "action"]
                                    }
                                }
                            },
                            "required": ["file", "edits"]
                        }
                    },
                    // ── Synchronous Shell Exec + optional Diagnostics ─────────
                    {
                        "name": "cortex_act_shell_exec",
                        "description": "Run a shell command synchronously and return stdout/stderr. Hard timeout default 10 s. Set run_diagnostics=true to ignore command and auto-run the correct compiler check (cargo check / tsc / go build etc.) based on the workspace manifest. For long-running builds use cortex_job_manager instead.",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "command":         { "type": "string",  "description": "Shell command to run (required unless run_diagnostics=true)." },
                                "cwd":             { "type": "string",  "description": "Working directory (optional)." },
                                "timeout_secs":    { "type": "integer", "description": "Hard timeout in seconds. Default 30 (60 when run_diagnostics=true).", "default": 30 },
                                "run_diagnostics": { "type": "boolean", "description": "When true, auto-detect manifest and run the correct compiler check. Ignores command field.", "default": false },
                                "problem_matcher": { "type": "string", "description": "Optional matcher name (e.g. tsc, cargo, nextjs, flutter, python, generic) used to extract minimal diagnostics." }
                            }
                        }
                    },
                    // ── Batch Execute (Meta-Tool) ─────────────────────────────
                    {
                        "name": "cortex_act_batch_execute",
                        "description": "Execute an array of Cortex tool operations in a single call. Results include per-operation `output_chars` and `truncated` flag so agents know whether to re-call a tool individually for the full output.",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "operations": {
                                    "type": "array",
                                    "description": "Ordered list of operations to execute.",
                                    "items": {
                                        "type": "object",
                                        "properties": {
                                            "tool_name":  { "type": "string", "description": "Any Cortex tool name, e.g. 'cortex_act_edit_ast', 'cortex_fs_manage', 'cortex_act_shell_exec'." },
                                            "parameters": { "type": "object", "description": "Parameters for the tool (same schema as calling it directly)." }
                                        },
                                        "required": ["tool_name", "parameters"]
                                    }
                                },
                                "fail_fast": {
                                    "type": "boolean",
                                    "description": "Stop after the first failure. Remaining ops appear in `skipped` count. Default: false."
                                },
                                "max_chars_per_op": {
                                    "type": "integer",
                                    "description": "Truncate each operation's output to this many characters (default: 4000). Reduce when ops return large files; set higher when you need full content."
                                }
                            },
                            "required": ["operations"]
                        }
                    },
                    // ── Seamless Rebirth: MCP Worker Hot Reload ────────────
                    {
                        "name": "cortex_mcp_hot_reload",
                        "description": "Trigger the Seamless Rebirth protocol: exits worker with code 42 so supervisor restarts with new binary; new binary auto-emits notifications/tools/list_changed on boot.",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "reason": { "type": "string", "description": "Optional reason string for tracing logs." }
                            }
                        }
                    }
                ]
            }
        })
    }

    fn tool_call(&mut self, id: Value, params: &Value) -> Value {
        let name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");
        let args = params.get("arguments").cloned().unwrap_or(json!({}));

        let ok = |text: String| json!({ "jsonrpc": "2.0", "id": id, "result": { "content": [{"type":"text","text": text}], "isError": false } });
        let err = |msg: String| json!({ "jsonrpc": "2.0", "id": id, "result": { "content": [{"type":"text","text": msg}],  "isError": true  } });

        // ── Batch execute: run multiple tools in one call ──────────────────
        if name == "cortex_act_batch_execute" {
            let ops_val = match args.get("operations").and_then(|v| v.as_array()) {
                Some(a) => a.clone(),
                None => return err("'operations' array required".to_string()),
            };
            let fail_fast = args
                .get("fail_fast")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let max_chars = args
                .get("max_chars_per_op")
                .and_then(|v| v.as_u64())
                .map(|n| n as usize)
                .unwrap_or(DEFAULT_MAX_OUTPUT_CHARS);
            let mut operations = Vec::new();
            for op in &ops_val {
                let tool_name = op
                    .get("tool_name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let parameters = op.get("parameters").cloned().unwrap_or_else(|| json!({}));
                if tool_name.is_empty() {
                    return err("Each operation must have a 'tool_name'".to_string());
                }
                operations.push(crate::act::batch_executor::BatchOp {
                    tool_name,
                    parameters,
                });
            }
            let summary = crate::act::batch_executor::execute_batch(
                operations,
                &[],
                &[],
                fail_fast,
                max_chars,
            );
            return ok(serde_json::to_string(&summary).unwrap_or_default());
        }

        // ── All other tools: unified single-tool dispatch ──────────────────
        match crate::act::dispatch::execute_single(name, &args, &[], &[]) {
            Ok(text) => ok(text),
            Err(e) => err(e),
        }
    }
}
