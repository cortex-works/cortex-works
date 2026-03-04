/// Standalone headless binary entry point.
/// All daemon logic lives in `lib.rs`; this file is intentionally minimal.
mod garbage_collector;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tokio::spawn(async {
        garbage_collector::run_gc().await;
    });

    cortex_sync::run_daemon(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
        true,
    )))
    .await
}
