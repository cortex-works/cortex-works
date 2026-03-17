pub mod handlers;
pub mod http;
// stdio removed — cortex-mcp uses its own protocol loop; standalone scout uses bin/scout.rs
pub mod tooling;

// Preserve existing call sites: cortex_scout::mcp::{list_tools, call_tool, call_tool_inner}
pub use http::{
    McpCallRequest, McpCallResponse, McpContent, McpTool, McpToolsResponse, call_tool,
    call_tool_inner, list_tools,
};
