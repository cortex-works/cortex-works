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

/// How long `cortex_fleet_execute` waits for a node response before giving up.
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

    let mut results: Vec<Value> = Vec::with_capacity(operations.len());

    for (idx, op) in operations.iter().enumerate() {
        let target = op["target_node"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("operations[{idx}]: 'target_node' is required"))?;
        let tool_name = op["tool_name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("operations[{idx}]: 'tool_name' is required"))?;
        let parameters = op
            .get("parameters")
            .cloned()
            .unwrap_or_else(|| serde_json::json!({}));

        let request_id = uuid::Uuid::new_v4().to_string();

        let payload = serde_json::json!({
            "jsonrpc": "2.0",
            "id":      request_id,
            "method":  "tools/call",
            "params": {
                "name":      tool_name,
                "arguments": parameters,
            }
        });

        let payload_str = serde_json::to_string(&payload)
            .map_err(|e| format!("operations[{idx}]: serialisation error: {e}"))?;

        let op_result = match fleet::send_to_node(target, &request_id, &payload_str) {
            Err(e) => {
                // Node not found or send failed — record error and continue.
                serde_json::json!({
                    "index":       idx,
                    "target_node": target,
                    "tool_name":   tool_name,
                    "ok":          false,
                    "error":       e,
                })
            }
            Ok(rx) => {
                tracing::debug!(
                    target_node = target,
                    tool = tool_name,
                    request_id = %request_id,
                    "cortex_fleet_batch_execute: awaiting op[{idx}]"
                );
                match rx.recv_timeout(EXECUTE_TIMEOUT) {
                    Ok(response) => serde_json::json!({
                        "index":       idx,
                        "target_node": target,
                        "tool_name":   tool_name,
                        "ok":          true,
                        "response":    response,
                    }),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                        fleet::PENDING_REQUESTS.remove(&request_id);
                        serde_json::json!({
                            "index":       idx,
                            "target_node": target,
                            "tool_name":   tool_name,
                            "ok":          false,
                            "error":       format!("timeout after {}s", EXECUTE_TIMEOUT.as_secs()),
                        })
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                        fleet::PENDING_REQUESTS.remove(&request_id);
                        serde_json::json!({
                            "index":       idx,
                            "target_node": target,
                            "tool_name":   tool_name,
                            "ok":          false,
                            "error":       "node disconnected before responding",
                        })
                    }
                }
            }
        };

        results.push(op_result);
    }

    serde_json::to_string_pretty(&serde_json::json!({
        "total":   operations.len(),
        "results": results,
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
