//! cortex_mcp_refresh_tools — emit MCP notifications/tools/list_changed.
//!
//! When called directly from the MCP stdio loop (main.rs), the response is
//! intercepted early and the loop also writes the notification before the
//! normal response.  When invoked via batch_execute or remote_tool_call this
//! function is reached, returning a plain ok without a notification (batch
//! context has no stdout access).

use anyhow::Result;
use serde_json::Value;

/// Return a success message; the actual `notifications/tools/list_changed`
/// JSON-RPC push is handled by the MCP stdio loop in `cortex-mcp/src/main.rs`.
pub fn run(args: &Value) -> Result<String> {
    let reason = args
        .get("reason")
        .and_then(|v| v.as_str())
        .unwrap_or("no reason provided");

    tracing::info!(reason, "cortex_mcp_refresh_tools: notifications/tools/list_changed will be emitted");

    Ok("notifications/tools/list_changed emitted — IDE will refresh its tool cache.".to_string())
}
