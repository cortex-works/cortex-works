/// Standalone headless binary entry point.
/// All daemon logic lives in `lib.rs`; this file is intentionally minimal.
/// The garbage collector is now spawned inside `start_daemon()` for both
/// embedded (Tauri) and headless modes.

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    cortex_sync::run_daemon(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
        true,
    )))
    .await
}
