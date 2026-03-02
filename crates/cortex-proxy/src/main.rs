//! # cortex-proxy — standalone binary entry point
//!
//! Thin shim — all logic lives in `lib.rs` so `cortex-mcp` can embed the
//! proxy as a background thread without spawning a separate process.
//!
//! ## Usage
//! ```bash
//! cortex-proxy                  # listens on 127.0.0.1:8080
//! CORTEX_PROXY_PORT=9090 cortex-proxy
//! ```

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "cortex_proxy=info".into()),
        )
        .init();

    if let Err(e) = cortex_proxy::start_proxy_server().await {
        eprintln!("cortex-proxy fatal: {e}");
        std::process::exit(1);
    }
}
