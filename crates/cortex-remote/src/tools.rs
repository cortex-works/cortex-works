//! # tools — cortex-remote tool registry
//!
//! Every tool available to remote MCP clients is defined and implemented here.
//! Adding a new tool requires:
//!   1. A new entry in [`list`] (schema for `tools/list`).
//!   2. A new branch in [`dispatch`] that calls the implementation.

use anyhow::{bail, Result};
use serde_json::{json, Value};
use std::process::Command;

// ── Tool registry ─────────────────────────────────────────────────────────────

/// Returns the JSON schema for every tool exposed by this server.
/// Used verbatim in the `tools/list` MCP response.
pub fn list() -> Vec<Value> {
    vec![json!({
        "name": "execute_command",
        "description": "Execute a shell command on the remote host OS and return the combined stdout/stderr.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "command": {
                    "type": "string",
                    "description": "The shell command to execute (passed to sh -c on Unix or cmd.exe /C on Windows)."
                }
            },
            "required": ["command"]
        }
    })]
}

/// Routes an incoming `tools/call` request to the appropriate tool implementation.
pub async fn dispatch(name: &str, arguments: &Value) -> Result<String> {
    match name {
        "execute_command" => execute_command(arguments).await,
        other => bail!("Unknown tool: {other}"),
    }
}

// ── Tool implementations ──────────────────────────────────────────────────────

/// Executes a shell command and returns the combined stdout + stderr.
///
/// The shell is chosen at runtime via [`std::env::consts::OS`]:
///   - Windows → `cmd.exe /C <command>`
///   - Everything else → `sh -c <command>`
///
/// `std::process::Command` is deliberately blocking; we push it onto a
/// Tokio blocking thread via `spawn_blocking` to avoid stalling the async
/// executor.
async fn execute_command(arguments: &Value) -> Result<String> {
    let command = arguments
        .get("command")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("Missing required parameter: command"))?
        .to_owned();

    let output = tokio::task::spawn_blocking(move || {
        if std::env::consts::OS == "windows" {
            Command::new("cmd").args(["/C", &command]).output()
        } else {
            Command::new("sh").args(["-c", &command]).output()
        }
    })
    .await??;

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    let mut result = String::new();

    if !stdout.is_empty() {
        result.push_str(stdout.trim_end());
    }
    if !stderr.is_empty() {
        if !result.is_empty() {
            result.push('\n');
        }
        result.push_str("[stderr]\n");
        result.push_str(stderr.trim_end());
    }

    if result.is_empty() {
        result = format!(
            "(process exited with code {})",
            output.status.code().unwrap_or(-1)
        );
    }

    Ok(result)
}
