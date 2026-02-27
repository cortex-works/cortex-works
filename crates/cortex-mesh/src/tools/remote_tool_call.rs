//! stub

use serde_json::Value;

pub fn run(_args: &Value) -> Result<String, String> {
    Err("Use cortex-mcp gateway instead.".to_string())
}
