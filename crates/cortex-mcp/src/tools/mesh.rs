//! cortex-mesh tool schemas and name registry.

use serde_json::{json, Value};

/// Every cortex-mesh tool name.
pub const TOOL_NAMES: &[&str] = &[
    "cortex_mesh_discover",
    "cortex_mesh_cross_read_interface",
    "cortex_mesh_remote_shell",
    "cortex_mesh_remote_tool_call",
    "cortex_mesh_track_project",
    "cortex_mesh_refresh_map",
];

/// Full MCP tool schema for all cortex-mesh tools.
pub fn tools() -> Vec<Value> {
    vec![
        json!({
            "name": "cortex_mesh_discover",
            "description": "Find and index all related projects in the Cortex ecosystem. Recursively scans a base directory (up to depth 3) looking for folders that contain both a .git folder and a Cargo.toml. Returns project names and paths.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "base_dir": {
                        "type": "string",
                        "description": "Absolute path to scan for projects (e.g., /Users/hero/Documents/GitHub)."
                    },
                    "max_depth": {
                        "type": "integer",
                        "description": "Maximum recursion depth (default 3, max 5).",
                        "default": 3
                    }
                },
                "required": ["base_dir"]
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
            "name": "cortex_mesh_remote_shell",
            "description": "Run a shell command inside another project's directory and return its stdout/stderr/exit_code. Use this to build, test, lint, or inspect a sibling project without switching workspace. Runs via `sh -c` in the target directory.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target_project": {
                        "type": "string",
                        "description": "Absolute path to the root directory of the target project."
                    },
                    "command": {
                        "type": "string",
                        "description": "Shell command to execute (e.g., 'cargo check 2>&1 | tail -20', 'git log --oneline -5')."
                    },
                    "timeout_secs": {
                        "type": "integer",
                        "description": "Maximum seconds to wait for the command to complete (default 60).",
                        "default": 60
                    }
                },
                "required": ["target_project", "command"]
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
                        "description": "Any Cortex tool name to invoke against the remote project (e.g., 'cortex_code_explorer', 'run_diagnostics', 'cortex_act_edit_ast')."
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
        json!({
            "name": "cortex_mesh_track_project",
            "description": "Manually register an external project path in the persistent Cortex Mesh map. Reads Cargo.toml or package.json to derive the project name, then upserts it into cortex-db with is_manual=true. Manual entries are sticky — a subsequent background scan will never remove them. Use for projects on different drives or outside the default scan directory.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": {
                        "type": "string",
                        "description": "Absolute path to the project root directory to track."
                    }
                },
                "required": ["path"]
            }
        }),
        json!({
            "name": "cortex_mesh_refresh_map",
            "description": "Refresh the Cortex Mesh project map: prune entries whose directories no longer exist on disk, then re-scan the workspace to discover new projects. Results are persisted to SQLite so the updated map is immediately available via cortex://mesh/project_map. Optionally accepts base_dir and max_depth to control the scan scope.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "base_dir": {
                        "type": "string",
                        "description": "Root directory to scan for projects. Defaults to the parent of the current working directory."
                    },
                    "max_depth": {
                        "type": "integer",
                        "description": "Maximum recursion depth for the scan (default 3).",
                        "default": 3
                    }
                },
                "required": []
            }
        }),
    ]
}
