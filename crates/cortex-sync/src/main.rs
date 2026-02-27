/// Standalone headless binary entry point.
/// All daemon logic lives in `lib.rs`; this file is intentionally minimal.
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    cortex_sync::run_daemon(
        std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
    )
    .await
}
