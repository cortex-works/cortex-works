//! # cortex-remote
//!
//! Lightweight, cross-platform "Remote Hands" agent.
//!
//! ## Modes
//!
//! | Flag                            | Behaviour                                                          |
//! |---------------------------------|--------------------------------------------------------------------|
//! | `--listen <ADDR>`               | **Passive** — runs the MCP HTTP/SSE server (default).              |
//! | `--connect <URL>`               | **Active** — dials out to a Fleet Commander.                       |
//! | `--inject <CONTAINER> --connect <URL>` | **Inception** — copies binary into container and starts it. |
//!
//! ## Usage
//!
//! ```bash
//! # Passive mode on default port
//! cargo run -p cortex-remote
//!
//! # Passive mode on a custom address
//! cargo run -p cortex-remote -- --listen 0.0.0.0:9090
//!
//! # Reverse-tunnel mode (Phase 5 placeholder)
//! cargo run -p cortex-remote -- --connect wss://sync.example.com/node/register
//! ```
//!
//! ## Modules
//!
//! | Module      | Responsibility                                            |
//! |-------------|-----------------------------------------------------------|
//! | `server`    | Axum router, SSE transport, MCP JSON-RPC dispatch.        |
//! | `tools`     | Tool registry and execution logic.                        |

mod client;
mod fleet_config;
mod mdns_publisher;
mod server;
mod tools;

use clap::Parser;

// ── CLI definition ────────────────────────────────────────────────────────────

/// cortex-remote — lightweight cross-platform Remote Hands agent.
#[derive(Parser, Debug)]
#[command(
    name    = "cortex-remote",
    version = env!("CARGO_PKG_VERSION"),
    about   = "MCP-compatible Remote Hands agent. Runs in passive SSE mode by default."
)]
struct Args {
    /// Address to listen on in passive SSE mode.
    /// Ignored when --connect is supplied.
    #[arg(long, default_value = "0.0.0.0:47475", value_name = "ADDR")]
    listen: String,

    /// WebSocket URL of the Fleet Commander (cortex-sync) to reverse-connect to.
    /// When provided, the agent skips the passive server and dials outward instead.
    #[arg(long, value_name = "URL")]
    connect: Option<String>,

    /// Docker Inception mode: copy the current binary into a running container
    /// and start it in reverse-tunnel mode pointing at the --connect URL.
    /// Requires --connect to also be set.
    /// Example: cortex-remote --inject my_container --connect wss://fleet.example.com/node/register
    #[arg(long, value_name = "CONTAINER")]
    inject: Option<String>,
}


// ── Log helpers ───────────────────────────────────────────────────────────────

struct RotatingFileState {
    dir: std::path::PathBuf,
    file_name: String,
    max_bytes: u64,
    max_files: usize,
    lock: std::sync::Mutex<()>,
}

impl RotatingFileState {
    fn base_path(&self) -> std::path::PathBuf {
        self.dir.join(&self.file_name)
    }

    fn indexed_path(&self, idx: usize) -> std::path::PathBuf {
        self.dir.join(format!("{}.{}", self.file_name, idx))
    }

    fn rotate_if_needed(&self) {
        let base = self.base_path();
        let current_len = std::fs::metadata(&base).map(|m| m.len()).unwrap_or(0);
        if current_len <= self.max_bytes {
            return;
        }

        if self.max_files > 1 {
            let oldest = self.indexed_path(self.max_files - 1);
            let _ = std::fs::remove_file(oldest);

            for i in (1..self.max_files - 1).rev() {
                let src = self.indexed_path(i);
                let dst = self.indexed_path(i + 1);
                if src.exists() {
                    let _ = std::fs::rename(src, dst);
                }
            }

            if base.exists() {
                let _ = std::fs::rename(base.clone(), self.indexed_path(1));
            }
        } else {
            let _ = std::fs::remove_file(base.clone());
        }
    }

    fn write_line(&self, buf: &[u8]) -> std::io::Result<()> {
        let _guard = self
            .lock
            .lock()
            .map_err(|_| std::io::Error::other("rotating logger mutex poisoned"))?;

        let _ = std::fs::create_dir_all(&self.dir);

        // Phase 100: Ensure file handle is completely dropped before rotation.
        // On Windows, file locking prevents rename while a handle exists.
        {
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.base_path())?;
            std::io::Write::write_all(&mut file, buf)?;
            std::io::Write::flush(&mut file)?;
            // File handle explicitly dropped here before rotation check
        }

        // Now that the file is closed, safely check and rotate if needed.
        self.rotate_if_needed();
        Ok(())
    }
}

#[derive(Clone)]
struct RotatingMakeWriter {
    state: std::sync::Arc<RotatingFileState>,
}

impl RotatingMakeWriter {
    fn new(dir: std::path::PathBuf, file_name: &str, max_bytes: u64, max_files: usize) -> Self {
        Self {
            state: std::sync::Arc::new(RotatingFileState {
                dir,
                file_name: file_name.to_string(),
                max_bytes,
                max_files: max_files.max(1),
                lock: std::sync::Mutex::new(()),
            }),
        }
    }
}

struct RotatingWriter {
    state: std::sync::Arc<RotatingFileState>,
}

impl std::io::Write for RotatingWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.state.write_line(buf)?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for RotatingMakeWriter {
    type Writer = RotatingWriter;

    fn make_writer(&'a self) -> Self::Writer {
        RotatingWriter {
            state: self.state.clone(),
        }
    }
}

/// A [`tracing_subscriber::fmt::MakeWriter`] that writes each log line to
/// both a file appender and stderr simultaneously.
struct DualWriter<F, S> {
    file: F,
    stderr: S,
}

impl<F, S> std::io::Write for DualWriterInstance<F, S>
where
    F: std::io::Write,
    S: std::io::Write,
{
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let _ = self.file.write_all(buf);
        self.stderr.write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        let _ = self.file.flush();
        self.stderr.flush()
    }
}

struct DualWriterInstance<F, S> {
    file: F,
    stderr: S,
}

impl<'a, F, S> tracing_subscriber::fmt::MakeWriter<'a> for DualWriter<F, S>
where
    F: tracing_subscriber::fmt::MakeWriter<'a> + 'a,
    S: tracing_subscriber::fmt::MakeWriter<'a> + 'a,
{
    type Writer = DualWriterInstance<F::Writer, S::Writer>;
    fn make_writer(&'a self) -> Self::Writer {
        DualWriterInstance {
            file: self.file.make_writer(),
            stderr: self.stderr.make_writer(),
        }
    }
}

// ── Entry point ───────────────────────────────────────────────────────────────

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let default_filter: tracing_subscriber::EnvFilter = if cfg!(debug_assertions) {
        "cortex_remote=info".into()
    } else {
        "cortex_remote=warn".into()
    };

    // ── Log directory: $CORTEX_REMOTE_LOG_DIR or ~/.cortex/logs ──────────
    let log_dir = std::env::var("CORTEX_REMOTE_LOG_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| {
            dirs::home_dir()
                .unwrap_or_else(|| std::path::PathBuf::from("/tmp"))
                .join(".cortex/logs")
        });
    let rotating_file = RotatingMakeWriter::new(
        log_dir,
        "cortex-remote.log",
        10 * 1024 * 1024,
        5,
    );

    // ── Dual writer: file + stderr ────────────────────────────────────────
    let dual_writer = DualWriter {
        file: rotating_file,
        stderr: std::io::stderr,
    };

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or(default_filter),
        )
        .with_target(false)
        .with_writer(dual_writer)
        .init();

    let args = Args::parse();

    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        os = std::env::consts::OS,
        arch = std::env::consts::ARCH,
        "cortex-remote starting"
    );

    if let Some(ref container) = args.inject {
        let url = args.connect.as_deref().ok_or_else(|| {
            anyhow::anyhow!(
                "--inject requires --connect <URL> so the injected binary knows where to dial"
            )
        })?;
        return inject_into_container(container, url);
    }

    if let Some(ref url) = args.connect {
        run_reverse_client(url).await
    } else {
        run_passive_server(&args.listen).await
    }
}

// ── Mode runners ──────────────────────────────────────────────────────────────

/// Passive listen mode: start the MCP HTTP/SSE server on `addr`.
async fn run_passive_server(addr: &str) -> anyhow::Result<()> {
    server::run_passive_server(addr).await
}

/// Reverse-tunnel (dial-out) mode — dials `url`, receives JSON-RPC requests
/// from the Fleet Commander over the WebSocket, and dispatches them through
/// the shared MCP handler.  Reconnects automatically on any failure.
async fn run_reverse_client(url: &str) -> anyhow::Result<()> {
    client::run(url).await
}

/// Docker Inception mode.
///
/// Copies the current executable into `container` at `/tmp/cortex-remote` then
/// starts it in the background with `--connect <url>`.  The freshly-injected
/// binary will dial out to the Fleet Commander and register as a new node.
///
/// This function is **synchronous** (non-async) — it exits after the two
/// `docker` commands complete successfully, so the host process terminates
/// immediately rather than hanging.
fn inject_into_container(container: &str, url: &str) -> anyhow::Result<()> {
    let exe = std::env::current_exe()
        .map_err(|e| anyhow::anyhow!("Cannot locate current executable: {e}"))?;

    let exe_str = exe
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("Executable path is not valid UTF-8"))?;

    let dest = format!("{container}:/tmp/cortex-remote");

    // ── Step 1: docker cp <exe> <container>:/tmp/cortex-remote ────────────
    tracing::info!(exe = exe_str, container, "injecting binary via docker cp");
    let cp_status = std::process::Command::new("docker")
        .args(["cp", exe_str, &dest])
        .status()
        .map_err(|e| anyhow::anyhow!("Failed to run 'docker cp': {e}"))?;

    if !cp_status.success() {
        anyhow::bail!(
            "docker cp exited with status {}: could not copy binary into '{container}'",
            cp_status
        );
    }

    // ── Step 2: docker exec -d [-e TOKEN] <container> /tmp/cortex-remote --connect <url>
    tracing::info!(container, url, "starting injected binary inside container");
    let mut exec_cmd = std::process::Command::new("docker");
    exec_cmd.arg("exec").arg("-d");

    // Forward the canonical PSK into the container so it can authenticate with
    // the Fleet Commander. Only set -e when the variable exists and is non-empty.
    if let Ok(token) = std::env::var("CORTEX_FLEET_SECRET") {
        if !token.trim().is_empty() {
            exec_cmd
                .arg("-e")
                .arg(format!("CORTEX_FLEET_SECRET={token}"));
        }
    }

    exec_cmd.args([container, "/tmp/cortex-remote", "--connect", url]);

    let exec_status = exec_cmd
        .status()
        .map_err(|e| anyhow::anyhow!("Failed to run 'docker exec': {e}"))?;

    if !exec_status.success() {
        anyhow::bail!(
            "docker exec exited with status {}: could not start injected binary in '{container}'",
            exec_status
        );
    }

    println!(
        "✓ cortex-remote injected into container '{container}' and started with --connect {url}"
    );
    println!("  The container node will appear in cortex_fleet_list_nodes once it connects.");
    Ok(())
}
