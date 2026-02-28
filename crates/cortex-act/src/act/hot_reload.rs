//! cortex_mcp_hot_reload — request supervisor-driven worker restart.

use anyhow::Result;
use serde_json::Value;
use std::time::Duration;

/// Trigger a hot-reload by exiting with the magic code `42` after a short delay.
///
/// The delay lets the JSON-RPC success response flush to stdout before process
/// termination. The supervisor process interprets exit code 42 as "restart
/// worker" rather than crash.
pub fn run(args: &Value) -> Result<String> {
    let reason = args
        .get("reason")
        .and_then(|v| v.as_str())
        .unwrap_or("no reason provided")
        .to_string();

    eprintln!(
        "[cortex_mcp_hot_reload] Hot-reload requested. reason='{}' (worker exits with code 42 in 500ms)",
        reason
    );

    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_millis(500));
        std::process::exit(42);
    });

    Ok("Hot-reload scheduled: worker will exit with code 42 in ~500ms".to_string())
}
