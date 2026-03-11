//! Compatibility shim for direct cortex-mesh usage.

use serde_json::Value;

pub fn run(args: &Value) -> Result<String, String> {
    let target = args
        .get("target_project_path")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let tool_name = args
        .get("tool_name")
        .and_then(|v| v.as_str())
        .unwrap_or("");

    if target.is_empty() || tool_name.is_empty() {
        return Err("'target_project_path' and 'tool_name' are required".to_string());
    }

    Err(format!(
        "cortex_mesh_remote_tool_call requires the cortex-mcp gateway for nested dispatch (target: {target}, tool: {tool_name})"
    ))
}
