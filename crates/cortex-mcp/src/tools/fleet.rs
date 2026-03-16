//! Fleet Commander tools exposed to the AI agent via MCP.
//!
//! | Tool                          | What it does                                             |
//! |-------------------------------|----------------------------------------------------------|
//! | `cortex_fleet_list_nodes`     | Lists all currently connected remote nodes.            |
//! | `cortex_fleet_execute`        | Executes a tool on a specific remote node.             |
//! | `cortex_fleet_batch_execute`  | Runs operations across multiple nodes in one round-trip.|
//!
//! # Synchronous/async bridge
//!
//! The MCP main loop runs on a non-async thread (no tokio runtime context).
//! `cortex_fleet_execute` bridges into the fleet's async tokio runtime by:
//!
//! 1. Inserting a `std::sync::mpsc::Sender` into `fleet::PENDING_REQUESTS`
//!    (keyed by the JSON-RPC request id).
//! 2. Forwarding the serialised request via `fleet::send_to_node` (uses
//!    `tokio::sync::mpsc::Sender::blocking_send` — safe from non-async context).
//! 3. Blocking on `Receiver::recv_timeout` until the fleet's async
//!    `drive_socket` task completes the channel with the response frame.

use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value, json};

use crate::fleet;
use super::registry::{CortexTool, ToolHandler};

// ── Constants ─────────────────────────────────────────────────────────────────

/// How long each fleet operation waits for a node response before giving up.
const EXECUTE_TIMEOUT: Duration = Duration::from_secs(60);

// ── Handler ───────────────────────────────────────────────────────────────────

pub fn fleet_handler(
    name: &str,
    args: &Value,
    _workspace_roots: &[PathBuf],
    _workspace_names: &[String],
) -> Result<String, String> {
    match name {
        "cortex_fleet_list_nodes"    => list_nodes(),
        "cortex_fleet_execute"       => fleet_execute(args),
        "cortex_fleet_batch_execute" => fleet_batch_execute(args),
        _                            => Err(format!("unknown fleet tool: {name}")),
    }
}

// ── cortex_fleet_list_nodes ───────────────────────────────────────────────────

fn list_nodes() -> Result<String, String> {
    let nodes: Vec<Value> = fleet::NODE_REGISTRY
        .iter()
        .map(|entry| {
            json!({
                "hostname": entry.hostname,
                "os":       entry.os,
                "arch":     entry.arch,
            })
        })
        .collect();

    let count = nodes.len();
    serde_json::to_string_pretty(&json!({ "count": count, "nodes": nodes }))
        .map_err(|e| e.to_string())
}

// ── cortex_fleet_execute ──────────────────────────────────────────────────────

fn fleet_execute(args: &Value) -> Result<String, String> {
    let target = args["target_node"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("'target_node' is required")?;
    let tool_name = args["tool_name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("'tool_name' is required")?;
    let parameters = args
        .get("parameters")
        .cloned()
        .unwrap_or_else(|| json!({}));

    let request_id = uuid::Uuid::new_v4().to_string();

    let payload = json!({
        "jsonrpc": "2.0",
        "id":      request_id,
        "method":  "tools/call",
        "params": {
            "name":      tool_name,
            "arguments": parameters,
        }
    });

    let payload_str =
        serde_json::to_string(&payload).map_err(|e| format!("serialisation error: {e}"))?;

    let rx = fleet::send_to_node(target, &request_id, &payload_str)
        .map_err(|e| e)?;

    tracing::debug!(
        target_node = target,
        tool        = tool_name,
        request_id  = %request_id,
        "cortex_fleet_execute: awaiting remote response"
    );

    match rx.recv_timeout(EXECUTE_TIMEOUT) {
        Ok(response) => Ok(response),

        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            // Remove the stale pending entry so drive_socket doesn't try to
            // deliver the response after the tool call has already timed out.
            fleet::PENDING_REQUESTS.remove(&request_id);
            Err(format!(
                "timeout: node '{target}' did not respond within {}s",
                EXECUTE_TIMEOUT.as_secs()
            ))
        }

        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            fleet::PENDING_REQUESTS.remove(&request_id);
            Err(format!("node '{target}' disconnected before responding"))
        }
    }
}

// ── cortex_fleet_batch_execute ────────────────────────────────────────────────

fn fleet_batch_execute(args: &Value) -> Result<String, String> {
    let operations = args
        .get("operations")
        .and_then(|v| v.as_array())
        .filter(|a| !a.is_empty())
        .ok_or("'operations' must be a non-empty array")?
        .clone();

    let total = operations.len();

    // Pre-build (index, target, tool_name, payload_str) for every op before
    // spawning threads so we can return errors for malformed ops immediately.
    struct OpSpec {
        idx:       usize,
        target:    String,
        tool_name: String,
        request_id: String,
        payload_str: String,
    }

    let mut specs: Vec<Result<OpSpec, String>> = Vec::with_capacity(total);
    for (idx, op) in operations.iter().enumerate() {
        let target = match op["target_node"].as_str().filter(|s| !s.is_empty()) {
            Some(t) => t.to_string(),
            None => {
                specs.push(Err(format!("operations[{idx}]: 'target_node' is required")));
                continue;
            }
        };
        let tool_name = match op["tool_name"].as_str().filter(|s| !s.is_empty()) {
            Some(n) => n.to_string(),
            None => {
                specs.push(Err(format!("operations[{idx}]: 'tool_name' is required")));
                continue;
            }
        };
        let parameters = op.get("parameters").cloned().unwrap_or_else(|| json!({}));
        let request_id  = uuid::Uuid::new_v4().to_string();
        let payload = json!({
            "jsonrpc": "2.0",
            "id":      request_id,
            "method":  "tools/call",
            "params": { "name": tool_name, "arguments": parameters }
        });
        match serde_json::to_string(&payload) {
            Ok(s)  => specs.push(Ok(OpSpec { idx, target, tool_name, request_id, payload_str: s })),
            Err(e) => specs.push(Err(format!("operations[{idx}]: serialisation error: {e}"))),
        }
    }

    // Spawn one blocking thread per valid op so all operations run concurrently.
    // Each call to `send_to_node` blocks the calling thread for up to EXECUTE_TIMEOUT.
    let mut handles: Vec<(usize, std::thread::JoinHandle<Value>)> = Vec::with_capacity(total);

    // Collect any pre-validation errors as indexed results.
    let mut results: Vec<(usize, Value)> = Vec::new();

    for spec_result in specs {
        match spec_result {
            Err(err_msg) => {
                // Extract idx from the error message prefix — stored as positional.
                // We use a sentinel index derived from results.len() to avoid
                // needing a separate counter.
                let idx = results.len();
                results.push((idx, json!({
                    "index": idx, "ok": false, "error": err_msg
                })));
            }
            Ok(spec) => {
                let idx        = spec.idx;
                let target     = spec.target.clone();
                let tool_name  = spec.tool_name.clone();
                let request_id = spec.request_id.clone();
                let payload_str = spec.payload_str.clone();

                let handle = std::thread::spawn(move || {
                    match fleet::send_to_node(&target, &request_id, &payload_str) {
                        Err(e) => json!({
                            "index":       idx,
                            "target_node": target,
                            "tool_name":   tool_name,
                            "ok":          false,
                            "error":       e,
                        }),
                        Ok(rx) => {
                            tracing::debug!(
                                target_node = %target,
                                tool = %tool_name,
                                request_id = %request_id,
                                "fleet_batch_execute: awaiting op[{idx}]"
                            );
                            match rx.recv_timeout(EXECUTE_TIMEOUT) {
                                Ok(response) => json!({
                                    "index":       idx,
                                    "target_node": target,
                                    "tool_name":   tool_name,
                                    "ok":          true,
                                    "response":    response,
                                }),
                                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                                    fleet::PENDING_REQUESTS.remove(&request_id);
                                    json!({
                                        "index":       idx,
                                        "target_node": target,
                                        "tool_name":   tool_name,
                                        "ok":          false,
                                        "error":       format!("timeout after {}s", EXECUTE_TIMEOUT.as_secs()),
                                    })
                                }
                                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                                    fleet::PENDING_REQUESTS.remove(&request_id);
                                    json!({
                                        "index":       idx,
                                        "target_node": target,
                                        "tool_name":   tool_name,
                                        "ok":          false,
                                        "error":       "node disconnected before responding",
                                    })
                                }
                            }
                        }
                    }
                });

                handles.push((idx, handle));
            }
        }
    }

    // Join all threads, preserving original order in the output array.
    for (idx, handle) in handles {
        let op_result = match handle.join() {
            Ok(v)  => v,
            Err(_) => json!({
                "index": idx, "ok": false,
                "error": "operation thread panicked",
            }),
        };
        results.push((idx, op_result));
    }

    // Sort by original index so output order matches input order.
    results.sort_by_key(|(idx, _)| *idx);
    let ordered: Vec<Value> = results.into_iter().map(|(_, v)| v).collect();

    serde_json::to_string_pretty(&json!({
        "total":   total,
        "results": ordered,
    }))
    .map_err(|e| e.to_string())
}

// ── Schemas ───────────────────────────────────────────────────────────────────

/// All fleet tool schemas, returned by `tools/list`.
pub fn register_tools() -> Vec<CortexTool> {
    vec![
        // ── cortex_fleet_list_nodes ──────────────────────────────────────
        CortexTool {
            name: "cortex_fleet_list_nodes".to_string(),
            schema: json!({
                "name": "cortex_fleet_list_nodes",
                "description": "List all currently connected remote nodes in the fleet, including their hostname, OS, and CPU architecture. Use this before cortex_fleet_execute to discover available targets.",
                "inputSchema": {
                    "type": "object",
                    "properties": {},
                    "required": []
                }
            }),
            handler:        ToolHandler::Sync(fleet_handler),
            is_rules_reader: false,
            is_mutation:     false,
        },

        // ── cortex_fleet_execute ─────────────────────────────────────────
        CortexTool {
            name: "cortex_fleet_execute".to_string(),
            schema: json!({
                "name": "cortex_fleet_execute",
                "description": "Execute a cortex-remote tool on a specific remote node in the fleet. The node must appear in cortex_fleet_list_nodes. Returns the raw JSON-RPC response from the node.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "target_node": {
                            "type":        "string",
                            "description": "The exact hostname of the target remote node (from cortex_fleet_list_nodes)."
                        },
                        "tool_name": {
                            "type":        "string",
                            "description": "The remote tool to execute, e.g. 'execute_command', 'cortex_remote_take_screenshot', 'cortex_remote_fs_read'."
                        },
                        "parameters": {
                            "type":        "object",
                            "description": "Arguments to pass to the remote tool. Must match the tool's own input schema.",
                            "default":     {}
                        }
                    },
                    "required": ["target_node", "tool_name"]
                }
            }),
            handler:        ToolHandler::Sync(fleet_handler),
            is_rules_reader: false,
            is_mutation:     true,
        },

        // ── cortex_fleet_batch_execute ───────────────────────────────────
        CortexTool {
            name: "cortex_fleet_batch_execute".to_string(),
            schema: json!({
                "name": "cortex_fleet_batch_execute",
                "description": "Execute multiple tool calls across one or more remote nodes in a single round-trip. Operations run sequentially; each result (success or error) is collected and returned as a consolidated JSON array. Use this for distributed pipelines, e.g. query DB on Node A while editing code on Node B.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "operations": {
                            "type": "array",
                            "description": "Ordered list of operations to execute. Each operation is dispatched to its target_node in sequence.",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "target_node": {
                                        "type": "string",
                                        "description": "Hostname of the remote node to run this operation on (from cortex_fleet_list_nodes)."
                                    },
                                    "tool_name": {
                                        "type": "string",
                                        "description": "The remote tool name to invoke on that node."
                                    },
                                    "parameters": {
                                        "type": "object",
                                        "description": "Arguments for the tool call.",
                                        "default": {}
                                    }
                                },
                                "required": ["target_node", "tool_name"]
                            },
                            "minItems": 1
                        }
                    },
                    "required": ["operations"]
                }
            }),
            handler:        ToolHandler::Sync(fleet_handler),
            is_rules_reader: false,
            is_mutation:     true,
        },
    ]
}
