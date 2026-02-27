//! # cortex-mesh — library surface
//!
//! Exposes the tool logic so `cortex-mcp` can call into it directly.
//! The standalone binary (`src/main.rs`) is kept behind feature = "standalone".

pub mod tools;

use serde_json::Value;

/// Dispatch a single mesh tool call.
///
/// # Returns
/// * `Ok(text)` — tool succeeded.
/// * `Err(msg)` — tool failed.
pub fn dispatch(name: &str, args: &Value) -> Result<String, String> {
    match name {
        "cortex_mesh_discover"              => tools::discover::run(args),
        "cortex_mesh_cross_read_interface"  => tools::cross_read::run(args),
        "cortex_mesh_remote_shell"          => tools::remote_shell::run(args),
        "cortex_mesh_remote_tool_call"      => tools::remote_tool_call::run(args),
        "cortex_mesh_track_project"         => tools::track_project::run(args),
        "cortex_mesh_refresh_map"           => tools::refresh_map::run(args),
        other => Err(format!("Unknown mesh tool: '{other}'")),
    }
}
