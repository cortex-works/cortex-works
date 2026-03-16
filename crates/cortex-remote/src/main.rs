//! # cortex-remote
//!
//! Lightweight, cross-platform "Remote Hands" agent.
//!
//! Starts an MCP-compatible HTTP/SSE server on `0.0.0.0:47475` and accepts
//! tool calls from any connected IDE or Proxy instance.
//!
//! ## Usage
//!
//! ```bash
//! # Start the agent (default port 47475)
//! cargo run -p cortex-remote
//!
//! # Override port via environment variable
//! CORTEX_REMOTE_PORT=9090 cargo run -p cortex-remote
//! ```
//!
//! ## Modules
//!
//! | Module      | Responsibility                                            |
//! |-------------|-----------------------------------------------------------|
//! | `server`    | Axum router, SSE transport, MCP JSON-RPC dispatch.        |
//! | `tools`     | Tool registry and execution logic (`execute_command` …).  |

mod server;
mod tools;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // ── Tracing setup (stderr only — stdout is reserved for future stdio mode)
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "cortex_remote=info".into()),
        )
        .with_target(false)
        .with_writer(std::io::stderr)
        .init();

    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        os = std::env::consts::OS,
        arch = std::env::consts::ARCH,
        "cortex-remote starting"
    );

    server::run().await
}
