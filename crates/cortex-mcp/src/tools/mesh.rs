//! cortex-mesh tool schemas and name registry.

use serde_json::{Value, json};

/// Every cortex-mesh tool name.
pub const TOOL_NAMES: &[&str] = &[
    "cortex_mesh_manage_map",
    "cortex_mesh_cross_read_interface",
    "cortex_mesh_remote_tool_call",
];

/// Full MCP tool schema for all cortex-mesh tools.
pub fn tools() -> Vec<Value> {
    vec![
        json!({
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
        }),
        json!({
            "name": "cortex_mesh_cross_read_interface",
            "description": "Peek into another project's public API without opening it in the IDE. Extracts only public signatures (pub fn, pub struct, pub enum, pub trait, pub type, pub const) from a Rust source file — strips all internal logic to save tokens.",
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
        }),
        json!({
            "name": "cortex_mesh_remote_tool_call",
            "description": "Execute ANY Cortex tool natively against a remote project by injecting its workspace root. Zero IPC overhead — runs in-process with the target project's context. Use for cross-project exploration, diagnostics, or memory retrieval without switching workspaces.",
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
