//! cortex-mesh tool schemas for the unified tool registry.
//!
//! Schemas and handlers co-located in [`register_tools`] — no separate
//! `TOOL_NAMES` const array.

use serde_json::{Value, json};
use super::registry::{CortexTool, ToolHandler};

/// Synchronous handler shared by all cortex-mesh tools.
fn mesh_handler(
    name: &str,
    args: &Value,
    _workspace_roots: &[std::path::PathBuf],
    _workspace_names: &[String],
) -> Result<String, String> {
    cortex_mesh::dispatch(name, args)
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
                handler: ToolHandler::Sync(mesh_handler),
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
            "name": "cortex_mesh_manage_map",
            "description": "Discover, register, or refresh the multi-repo project map. action=discover scans a dir; track adds single path; refresh prunes+rescans.",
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
        }),
        json!({
            "name": "cortex_mesh_cross_read_interface",
            "description": "Read public API signatures (Rust pub / Go exported) from a file in another project without opening it in the IDE.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target_project_path": {
                        "type": "string",
                        "description": "Absolute path to the root of the target project."
                    },
                    "file_path": {
                        "type": "string",
                        "description": "Relative path to a Rust (`.rs`) or Go (`.go`) source file within the project."
                    }
                },
                "required": ["target_project_path", "file_path"]
            }
        }),
        json!({
            "name": "cortex_mesh_remote_tool_call",
            "description": "Execute any Cortex tool against a different project by injecting its repoPath. Cross-project reads, edits, and diagnostics.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target_project_path": {
                        "type": "string",
                        "description": "Absolute path to the root of the target project."
                    },
                    "tool_name": {
                        "type": "string",
                        "description": "Any Cortex tool name to invoke against the remote project (e.g., 'cortex_code_explorer', 'cortex_run_diagnostics', 'cortex_act_edit_ast')."
                    },
                    "arguments": {
                        "type": "object",
                        "description": "Arguments object for the target tool — same schema as a direct call.",
                        "default": {}
                    }
                },
                "required": ["target_project_path", "tool_name"]
            }
        }),
    ]
}
