//! cortex_mcp_hot_reload — Seamless Rebirth step 1: exit(42) for supervisor restart.
//!
//! ## Seamless Rebirth Protocol
//!
//! 1. Agent builds new release binary (`cargo build --release -p cortex-mcp`).
//! 2. Agent calls `cortex_mcp_hot_reload`.
//! 3. `main.rs` writes the success JSON-RPC response and flushes stdout.
//! 4. This function exits the worker with code **42** after a short delay.
//! 5. The supervisor process detects exit(42) and restarts the worker.
//! 6. The new binary boots and, upon receiving `notifications/initialized`
//!    from the IDE, emits `notifications/tools/list_changed` automatically.
//! 7. The IDE re-fetches `tools/list` and updates its cache — no window reload.

use anyhow::Result;
use serde_json::Value;
use std::time::Duration;

/// Schedule process exit with code 42 so the supervisor can restart the worker
/// with the newly compiled binary.  The 500 ms delay lets the success response
/// that `main.rs` already wrote to stdout finish flushing before termination.
pub fn run(args: &Value) -> Result<String> {
    let reason = args
        .get("reason")
        .and_then(|v| v.as_str())
        .unwrap_or("no reason provided")
        .to_string();

    tracing::info!(
        reason,
        "cortex_mcp_hot_reload: Seamless Rebirth — worker exits with code 42 in 500ms"
    );

    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(500));
        std::process::exit(42);
    });

    Ok("Seamless Rebirth: worker will exit(42) in ~500ms. Supervisor will restart with new binary; new binary will auto-emit notifications/tools/list_changed on boot.".to_string())
}
