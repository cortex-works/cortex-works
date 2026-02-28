//! `cortex_mesh_remote_shell` — run a shell command in another project's directory.
//!
//! This gives the AI agent a "long arm" to reach into any project in the
//! Cortex ecosystem and execute commands there without requiring the user to
//! switch workspace roots.
//!
//! ## Example
//! ```json
//! {
//!   "target_project": "/Users/hero/Documents/GitHub/my-other-app",
//!   "command":        "cargo check 2>&1 | tail -20",
//!   "timeout_secs":   60
//! }
//! ```

use serde_json::{Value, json};
use std::process::Command;
use std::time::Duration;

// ─────────────────────────────────────────────────────────────────────────────
// Public entry point
// ─────────────────────────────────────────────────────────────────────────────

/// Execute a shell command inside `target_project` and return structured output.
pub fn run(args: &Value) -> Result<String, String> {
    let target = args["target_project"]
        .as_str()
        .ok_or("'target_project' (absolute path to the project root) is required")?;

    let command = args["command"]
        .as_str()
        .ok_or("'command' (shell command string) is required")?;

    let timeout_secs = args["timeout_secs"].as_u64().unwrap_or(60);

    // Validate the directory exists before spawning.
    if !std::path::Path::new(target).is_dir() {
        return Err(format!(
            "target_project does not exist or is not a directory: {target}"
        ));
    }

    let output = spawn_with_timeout(command, target, Duration::from_secs(timeout_secs))
        .map_err(|e| format!("Failed to execute command: {e}"))?;

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let exit_code = output.status.code().unwrap_or(-1);

    serde_json::to_string(&json!({
        "target_project": target,
        "command":        command,
        "exit_code":      exit_code,
        "success":        output.status.success(),
        "stdout":         stdout.trim_end(),
        "stderr":         stderr.trim_end(),
    }))
    .map_err(|e| e.to_string())
}

// ─────────────────────────────────────────────────────────────────────────────
// Helpers
// ─────────────────────────────────────────────────────────────────────────────

fn spawn_with_timeout(
    command: &str,
    cwd: &str,
    _timeout: Duration, // TODO: enforce via `wait_timeout` crate when added
) -> anyhow::Result<std::process::Output> {
    Command::new("sh")
        .arg("-c")
        .arg(command)
        .current_dir(cwd)
        .output()
        .map_err(anyhow::Error::from)
}
