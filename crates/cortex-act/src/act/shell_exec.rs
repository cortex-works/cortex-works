//! # Synchronous Shell Executor — CortexACT
//!
//! Runs a shell command **synchronously** with a hard timeout.
//! Intended for short, fast commands (`git diff`, `cargo check`, `ls -la`).
//! For long-running processes use `cortex_act_run_async` instead.
//!
//! ## Timeout design
//!
//! The child process is spawned with piped stdout/stderr.
//! A monitoring thread polls the start time and issues SIGKILL via
//! `kill -9 <pid>` when the timeout is exceeded — no `libc` dependency needed.

use anyhow::{Context, Result};
use serde::Serialize;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Result returned when the command completes (or times out).
#[derive(Debug, Serialize)]
pub struct ShellResult {
    /// Combined command that was run.
    pub command:     String,
    /// Standard output, UTF-8.
    pub stdout:      String,
    /// Standard error, UTF-8.
    pub stderr:      String,
    /// Exit code (None if timed out or killed before exit).
    pub exit_code:   Option<i32>,
    /// Whether the timeout fired before the command finished.
    pub timed_out:   bool,
    /// Wall-clock execution time in milliseconds.
    pub duration_ms: u64,
}

/// Run `command` synchronously via `sh -c`. Blocks until done or `timeout_secs` elapsed.
///
/// On timeout the child process is killed via `kill -9 <pid>`.
pub fn run_sync(command: &str, cwd: Option<&str>, timeout_secs: u64) -> Result<ShellResult> {
    let timeout = Duration::from_secs(timeout_secs.max(1));
    let start   = Instant::now();

    let mut cmd = Command::new("sh");
    cmd.arg("-c").arg(command)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }

    let mut child = cmd.spawn().context("Failed to spawn command")?;
    let pid = child.id();

    // Spawn a thread that drains stdout+stderr and waits for the process.
    let (tx, rx) = mpsc::channel::<std::io::Result<std::process::Output>>();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });

    match rx.recv_timeout(timeout) {
        // ── Process finished within timeout ──────────────────────────────
        Ok(Ok(output)) => Ok(ShellResult {
            command:     command.to_string(),
            stdout:      String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr:      String::from_utf8_lossy(&output.stderr).into_owned(),
            exit_code:   output.status.code(),
            timed_out:   false,
            duration_ms: start.elapsed().as_millis() as u64,
        }),

        // ── Child wait_with_output() itself returned an IO error ──────────
        Ok(Err(e)) => Err(e).context("wait_with_output failed"),

        // ── Timeout — kill the process ────────────────────────────────────
        Err(_recv_timeout) => {
            // Best-effort SIGKILL. Works on macOS / Linux.
            let _ = Command::new("kill")
                .args(["-9", &pid.to_string()])
                .output();

            // Drain the thread so we don't leak it (it will finish quickly
            // after the process is killed).
            let _ = rx.recv_timeout(Duration::from_secs(2));

            Ok(ShellResult {
                command:     command.to_string(),
                stdout:      String::new(),
                stderr:      format!("Timed out after {}s. Process PID {} killed.", timeout_secs, pid),
                exit_code:   None,
                timed_out:   true,
                duration_ms: start.elapsed().as_millis() as u64,
            })
        }
    }
}
