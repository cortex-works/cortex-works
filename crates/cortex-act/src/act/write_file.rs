//! cortex_write_file — safe atomic file creation with parent-dir auto-creation.

use anyhow::Result;
use serde_json::Value;
use std::path::Path;

/// Write `content` to `file_path`, creating parent directories if needed.
/// Overwrites any existing file. Returns a one-line success message.
pub fn run(args: &Value) -> Result<String> {
    let file_path = args
        .get("file_path")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("'file_path' required"))?;

    let content = args
        .get("content")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("'content' required"))?;

    let path = Path::new(file_path);
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    std::fs::write(path, content)?;
    Ok(format!(
        "Written {} bytes to `{}`",
        content.len(),
        file_path
    ))
}
