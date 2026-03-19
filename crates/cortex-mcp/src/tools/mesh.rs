//! cortex-mesh tool schemas for the unified tool registry.
//!
//! Schemas and handlers co-located in [`register_tools`] — no separate
//! `TOOL_NAMES` const array.

use super::registry::{CortexTool, ToolHandler};
use serde_json::{Value, json};

/// Synchronous handler shared by all cortex-mesh tools.
fn mesh_handler(
    name: &str,
    args: &Value,
    _workspace_roots: &[std::path::PathBuf],
    _workspace_names: &[String],
) -> Result<String, String> {
    cortex_mesh::dispatch(name, args)
}

/// Router for consolidated mesh operations (Phase 74).
fn cortex_mesh_coordinator_handler(
    _name: &str,
    args: &Value,
    _workspace_roots: &[std::path::PathBuf],
    _workspace_names: &[String],
) -> Result<String, String> {
    let action = args
        .get("action")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            "'action' is required. Must be one of: manage_map, read_interface, remote_call".to_string()
        })?;

    match action {
        "manage_map" => {
            let map_action = args
                .get("map_action")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    "Error: Action 'manage_map' requires 'map_action' (discover | track | refresh).".to_string()
                })?;
            let mut mapped = serde_json::Map::new();
            mapped.insert("action".to_string(), json!(map_action));
            for key in ["base_dir", "max_depth", "path"] {
                if let Some(v) = args.get(key) {
                    mapped.insert(key.to_string(), v.clone());
                }
            }
            cortex_mesh::dispatch("cortex_mesh_manage_map", &Value::Object(mapped))
        }
        "read_interface" => {
            if args.get("target_project_path").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).is_none() {
                return Err("Error: Action 'read_interface' requires 'target_project_path' and 'file_path'.".to_string());
            }
            if args.get("file_path").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).is_none() {
                return Err("Error: Action 'read_interface' requires 'target_project_path' and 'file_path'.".to_string());
            }
            cortex_mesh::dispatch("cortex_mesh_cross_read_interface", args)
        }
        "remote_call" => {
            Err("Error: Action 'remote_call' is intercepted internally by cortex-mcp. Provide 'target_project_path' and 'tool_name'.".to_string())
        }
        _ => Err(format!(
            "Unsupported mesh_coordinator action '{action}'. Must be one of: manage_map, read_interface, remote_call."
        )),
    }
}

/// Return all cortex-mesh tool registry entries (schema + handler + gate flags).
///
/// Replaces the old `pub const TOOL_NAMES` + `pub fn tools()` split.
pub fn register_tools() -> Vec<CortexTool> {
    mesh_schemas()
        .into_iter()
        .map(|schema| {
            let name = schema["name"].as_str().unwrap_or("").to_string();
            CortexTool {
                is_rules_reader: false,
                is_mutation: false,
                handler: match name.as_str() {
                    "cortex_mesh_coordinator" => ToolHandler::Sync(cortex_mesh_coordinator_handler),
                    _ => ToolHandler::Sync(mesh_handler),
                },
                schema,
                name,
            }
        })
        .collect()
}

/// Full MCP tool schema for all cortex-mesh tools (private; consumed by [`register_tools`]).
fn mesh_schemas() -> Vec<Value> {
    vec![
        json!({
            "name": "cortex_mesh_coordinator",
            "description": "Unified cross-project mesh router. Three actions:\n• manage_map — discover/track/refresh the multi-repo project map. Requires 'map_action' (discover|track|refresh).\n• read_interface — read public API signatures from a file in another project. Requires 'target_project_path' + 'file_path'.\n• remote_call — execute any Cortex tool against a remote project. Requires 'target_project_path' + 'tool_name' + optional 'arguments'.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["manage_map", "read_interface", "remote_call"],
                        "description": "Required. Which mesh operation to perform."
                    },
                    "map_action": {
                        "type": "string",
                        "enum": ["discover", "track", "refresh"],
                        "description": "(manage_map) Required. discover: scan dir for projects. track: register single path. refresh: prune stale + re-scan."
                    },
                    "base_dir": {
                        "type": "string",
                        "description": "(manage_map / discover|refresh) Absolute path to scan for projects."
                    },
                    "max_depth": {
                        "type": "integer",
                        "description": "(manage_map / discover|refresh) Max recursion depth (default 3).",
                        "default": 3
                    },
                    "path": {
                        "type": "string",
                        "description": "(manage_map / track) Absolute path to the project root to register."
                    },
                    "target_project_path": {
                        "type": "string",
                        "description": "(read_interface | remote_call) Absolute path to the root of the target project."
                    },
                    "file_path": {
                        "type": "string",
                        "description": "(read_interface) Relative path to a .rs or .go source file within the target project."
                    },
                    "tool_name": {
                        "type": "string",
                        "description": "(remote_call) Any Cortex tool name to invoke against the remote project."
                    },
                    "arguments": {
                        "type": "object",
                        "description": "(remote_call) Arguments for the target tool.",
                        "default": {}
                    }
                },
                "required": ["action"]
            }
        }),
    ]
}
