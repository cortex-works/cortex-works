#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use cortex_sync::ModuleFlags;
use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

// ─────────────────────────────────────────────────────────────────────────────
// Signal handling — graceful SIGTERM / SIGINT shutdown
// ─────────────────────────────────────────────────────────────────────────────

/// Set to `true` by the SIGTERM/SIGINT handler.  The Housekeeper loop polls
/// this flag and initiates a clean shutdown when it fires.
static SIGTERM_RECEIVED: AtomicBool = AtomicBool::new(false);

/// Async-signal-safe handler: just set the flag; all cleanup happens on
/// the Housekeeper thread which owns the AppHandle and the DaemonGuard.
///
/// Declared `unsafe extern "C"` to match `libc::sighandler_t` exactly,
/// suppressing the "direct cast of function item into an integer" warning.
#[cfg(unix)]
unsafe extern "C" fn on_term(_: libc::c_int) {
    SIGTERM_RECEIVED.store(true, Ordering::SeqCst);
}
use tauri::{
    AppHandle, Manager,
    menu::{MenuBuilder, SubmenuBuilder},
    tray::TrayIconBuilder,
};

fn init_tracing() {
    let default_filter = if cfg!(debug_assertions) {
        tracing_subscriber::EnvFilter::new("info")
    } else {
        tracing_subscriber::EnvFilter::new("warn")
    };

    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or(default_filter),
        )
        .with_target(true)
        .with_writer(std::io::stderr)
        .try_init();
}

// ─────────────────────────────────────────────────────────────────────────────
// App-state wrappers
// ─────────────────────────────────────────────────────────────────────────────

struct SyncRunning(Arc<AtomicBool>);
struct Modules(Arc<ModuleFlags>);
struct DaemonGuard(Arc<Mutex<Option<cortex_sync::DaemonHandle>>>);
struct McpGuard(Arc<Mutex<Option<Child>>>);
struct Exiting(Arc<AtomicBool>);

// ─────────────────────────────────────────────────────────────────────────────
// Task tracking — Zombie Reaper
// ─────────────────────────────────────────────────────────────────────────────

/// A process that has been marked completed or cancelled but may still be
/// running.  The Housekeeper loop checks each entry and force-kills stragglers.
struct CompletedTask {
    pid: u32,
    label: String,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct DependencyCheck {
    name: String,
    required: bool,
    found: bool,
    path: Option<String>,
    hint: String,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct DaemonPreflightReport {
    checked_at_ms: u128,
    ok: bool,
    missing_required: Vec<String>,
    missing_optional: Vec<String>,
    dependencies: Vec<DependencyCheck>,
}

/// Registry of processes pending zombie-reaping.  Wrapped in Tauri state so
/// the Housekeeper thread and the tray event-handler can both enqueue entries.
/// Returns `true` if the given PID is still running in the OS process table.
#[cfg(unix)]
fn pid_alive(pid: u32) -> bool {
    // POSIX: kill(pid, 0) succeeds (returns 0) if the process exists.
    unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
}
#[cfg(not(unix))]
fn pid_alive(_pid: u32) -> bool {
    false
}

/// Send SIGKILL (Unix) to a single PID.  No-op if the process is already gone.
fn force_kill_pid(pid: u32, label: &str) {
    #[cfg(unix)]
    {
        unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
        tracing::warn!("[housekeeper] SIGKILL → zombie PID {pid} ({label})");
    }
    #[cfg(not(unix))]
    tracing::warn!(
        "[housekeeper] zombie PID {pid} ({label}) — kill not supported on this platform"
    );
}

/// Drain completed-task entries: for each entry whose PID is still alive,
/// send SIGKILL and log.  All entries are removed regardless — once we've
/// attempted a kill, our obligation is discharged.
fn reap_zombies(registry: &Arc<Mutex<Vec<CompletedTask>>>) {
    let mut tasks = registry.lock().unwrap_or_else(|e| e.into_inner());
    tasks.retain(|task| {
        if pid_alive(task.pid) {
            force_kill_pid(task.pid, &task.label);
        }
        false // always remove after handling
    });
}

// ─────────────────────────────────────────────────────────────────────────────
// Helpers — sync
// ─────────────────────────────────────────────────────────────────────────────

fn check_label(label: &str, enabled: bool) -> String {
    if enabled {
        format!("✓  {label}")
    } else {
        format!("      {label}")
    }
}

fn toggle_label(label: &str, enabled: bool) -> String {
    if enabled {
        format!("{label}  ✓")
    } else {
        format!("{label}")
    }
}

fn sync_state_path() -> PathBuf {
    cortex_sync::config::sync_state_path()
}

fn legacy_sync_state_path() -> PathBuf {
    cortex_sync::config::legacy_sync_state_path()
}

fn write_json_file(path: &Path, payload: &str) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, payload);
}

fn write_compat_json(primary: &Path, legacy: &Path, payload: &str) {
    write_json_file(primary, payload);
    if primary != legacy {
        write_json_file(legacy, payload);
    }
}

fn write_sync_state(running: bool) {
    let updated_at_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let payload = format!(
        "{{\"running\":{},\"updated_at_ms\":{}}}",
        if running { "true" } else { "false" },
        updated_at_ms
    );
    write_compat_json(&sync_state_path(), &legacy_sync_state_path(), &payload);
}

fn executable_extensions() -> Vec<&'static str> {
    #[cfg(target_os = "windows")]
    {
        let pathext =
            std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_string());
        let mut extensions: Vec<&'static str> = Vec::new();
        for ext in pathext.split(';') {
            match ext.trim().to_ascii_lowercase().as_str() {
                ".com" => extensions.push(".com"),
                ".exe" => extensions.push(".exe"),
                ".bat" => extensions.push(".bat"),
                ".cmd" => extensions.push(".cmd"),
                _ => {}
            }
        }
        if extensions.is_empty() {
            vec![".exe", ".cmd", ".bat", ".com"]
        } else {
            extensions
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        vec![""]
    }
}

fn find_command_in_path(name: &str) -> Option<PathBuf> {
    let candidate = PathBuf::from(name);
    if candidate.components().count() > 1 && candidate.is_file() {
        return Some(candidate);
    }

    let path_env = std::env::var_os("PATH")?;
    let extensions = executable_extensions();
    for dir in std::env::split_paths(&path_env) {
        for extension in &extensions {
            let path = if extension.is_empty() || name.ends_with(extension) {
                dir.join(name)
            } else {
                dir.join(format!("{name}{extension}"))
            };
            if path.is_file() {
                return Some(path);
            }
        }
    }
    None
}

fn collect_preflight_report() -> DaemonPreflightReport {
    let dependencies = [
        (
            "ssh",
            true,
            "Install the OpenSSH client so fleet verification and remote commands can connect to nodes.",
        ),
        (
            "scp",
            true,
            "Install the OpenSSH client so fleet artifact copies can reach remote nodes.",
        ),
        (
            "sshpass",
            false,
            "Install sshpass when you need password-based bootstrap flows; key-based SSH can work without it.",
        ),
    ];

    let mut checks = Vec::with_capacity(dependencies.len());
    let mut missing_required = Vec::new();
    let mut missing_optional = Vec::new();

    for (name, required, hint) in dependencies {
        let found_path = find_command_in_path(name);
        let found = found_path.is_some();
        if !found {
            if required {
                missing_required.push(name.to_string());
            } else {
                missing_optional.push(name.to_string());
            }
        }
        checks.push(DependencyCheck {
            name: name.to_string(),
            required,
            found,
            path: found_path.map(|path| path.display().to_string()),
            hint: hint.to_string(),
        });
    }

    DaemonPreflightReport {
        checked_at_ms: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis(),
        ok: missing_required.is_empty(),
        missing_required,
        missing_optional,
        dependencies: checks,
    }
}

fn write_preflight_report() {
    if let Ok(payload) = serde_json::to_string_pretty(&collect_preflight_report()) {
        write_compat_json(
            &cortex_sync::config::daemon_preflight_path(),
            &cortex_sync::config::legacy_daemon_preflight_path(),
            &payload,
        );
    }
}

fn http_health_ready() -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], 47474));
    let mut stream = match TcpStream::connect_timeout(&addr, Duration::from_millis(500)) {
        Ok(s) => s,
        Err(_) => return false,
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(700)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(700)));

    let req = b"GET /api/health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n";
    if stream.write_all(req).is_err() {
        return false;
    }

    let mut resp = String::new();
    if stream.read_to_string(&mut resp).is_err() {
        return false;
    }

    (resp.starts_with("HTTP/1.1 200") || resp.starts_with("HTTP/1.0 200"))
        && resp.contains("\"status\":\"ok\"")
}

/// Probe whether the cortex-db gRPC port is bound.  This is informational
/// only — the daemon does not own that port (cortex-mcp does), so its
/// readiness never hard-blocks daemon startup.
fn grpc_ready() -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], 47477));
    TcpStream::connect_timeout(&addr, Duration::from_millis(500)).is_ok()
}

fn fleet_http_ready() -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], 47476));
    let mut stream = match TcpStream::connect_timeout(&addr, Duration::from_millis(500)) {
        Ok(s) => s,
        Err(_) => return false,
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(700)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(700)));

    let req = b"GET /fleet/network-map HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n";
    if stream.write_all(req).is_err() {
        return false;
    }

    let mut resp = String::new();
    if stream.read_to_string(&mut resp).is_err() {
        return false;
    }

    resp.starts_with("HTTP/1.1 200") || resp.starts_with("HTTP/1.0 200")
}

/// Wait until the cortex-sync HTTP health endpoint answers `{"status":"ok"}`.
///
/// The gRPC port (47477) is explicitly excluded: that port is owned by
/// `cortex-mcp` / the IDE adapter, not by this daemon.  Requiring it here
/// caused the daemon to hard-exit whenever no IDE window was open.
fn wait_for_ready(max_wait: Duration, poll_every: Duration) -> Result<(), String> {
    let start = Instant::now();

    loop {
        if http_health_ready() {
            return Ok(());
        }

        if start.elapsed() >= max_wait {
            return Err(format!(
                "cortex-sync HTTP startup timeout after {}s (api/health still unreachable)",
                max_wait.as_secs()
            ));
        }

        std::thread::sleep(poll_every);
    }
}

fn wait_for_fleet_ready(max_wait: Duration, poll_every: Duration) -> Result<(), String> {
    let start = Instant::now();

    loop {
        if fleet_http_ready() {
            return Ok(());
        }

        if start.elapsed() >= max_wait {
            return Err(format!(
                "fleet startup timeout after {}s (/fleet/network-map still unreachable)",
                max_wait.as_secs()
            ));
        }

        std::thread::sleep(poll_every);
    }
}

fn cortex_runtime_dir() -> PathBuf {
    cortex_sync::config::cortex_home_dir()
}

fn mcp_log_paths() -> (PathBuf, PathBuf) {
    let dir = cortex_runtime_dir().join("logs");
    let _ = std::fs::create_dir_all(&dir);
    (
        dir.join("cortex-mcp.out.log"),
        dir.join("cortex-mcp.err.log"),
    )
}

fn daemon_log_path() -> PathBuf {
    let dir = cortex_runtime_dir().join("logs");
    let _ = std::fs::create_dir_all(&dir);
    dir.join("daemon.log")
}

fn append_daemon_log(message: &str) {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    if let Ok(mut file) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(daemon_log_path())
    {
        let _ = writeln!(file, "[{ts}] {message}");
    }
}

fn read_mcp_stderr_tail(max_chars: usize) -> String {
    let (_, stderr_path) = mcp_log_paths();
    let Ok(content) = std::fs::read_to_string(stderr_path) else {
        return "(cortex-mcp stderr log is unavailable)".to_string();
    };
    let total_chars = content.chars().count();
    if total_chars <= max_chars {
        return content;
    }
    content
        .chars()
        .skip(total_chars.saturating_sub(max_chars))
        .collect()
}

fn mcp_binary_name() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        "cortex-mcp.exe"
    }
    #[cfg(not(target_os = "windows"))]
    {
        "cortex-mcp"
    }
}

fn cortex_mcp_target_suffixes() -> &'static [&'static str] {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        &["x86_64-unknown-linux-gnu", "x86_64-unknown-linux-musl"]
    }
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    {
        &["aarch64-unknown-linux-gnu", "aarch64-unknown-linux-musl"]
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        &["aarch64-apple-darwin"]
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        &["x86_64-apple-darwin"]
    }
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        &[
            "x86_64-pc-windows-msvc",
            "x86_64-pc-windows-gnu",
            "x86_64-pc-windows-gnullvm",
        ]
    }
    #[cfg(all(target_os = "windows", target_arch = "aarch64"))]
    {
        &[
            "aarch64-pc-windows-msvc",
            "aarch64-pc-windows-gnu",
            "aarch64-pc-windows-gnullvm",
        ]
    }
}

fn cortex_mcp_candidate_names() -> Vec<String> {
    let mut names = vec![mcp_binary_name().to_string()];
    for suffix in cortex_mcp_target_suffixes() {
        names.push(format!("cortex-mcp-{suffix}"));
        names.push(format!("cortex-mcp-{suffix}.exe"));
    }
    names
}

fn push_named_candidates(out: &mut Vec<PathBuf>, dir: &Path, names: &[String]) {
    for name in names {
        push_unique_path(out, dir.join(name));
    }
}

fn push_path_env_candidates(out: &mut Vec<PathBuf>, names: &[String]) {
    if let Some(path_env) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_env) {
            push_named_candidates(out, &dir, names);
        }
    }
}

fn push_unique_path(out: &mut Vec<PathBuf>, path: PathBuf) {
    if !out.iter().any(|existing| existing == &path) {
        out.push(path);
    }
}

fn resolve_cortex_mcp_path() -> Result<PathBuf, String> {
    if let Ok(from_env) = std::env::var("CORTEX_MCP_BIN") {
        let path = PathBuf::from(from_env.trim());
        if path.is_file() {
            return Ok(path);
        }
    }

    let mut candidates = Vec::new();
    let names = cortex_mcp_candidate_names();

    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            push_named_candidates(&mut candidates, dir, &names);
            push_named_candidates(&mut candidates, &dir.join("bin"), &names);
            push_named_candidates(&mut candidates, &dir.join("binaries"), &names);
            if let Some(parent) = dir.parent() {
                push_named_candidates(&mut candidates, &parent.join("Resources"), &names);
                push_named_candidates(
                    &mut candidates,
                    &parent.join("Resources").join("binaries"),
                    &names,
                );
                push_named_candidates(&mut candidates, &parent.join("MacOS"), &names);
                push_named_candidates(
                    &mut candidates,
                    &parent.join("MacOS").join("binaries"),
                    &names,
                );
            }
            if let Some(root) = dir.parent().and_then(|parent| parent.parent()) {
                push_named_candidates(
                    &mut candidates,
                    &root.join("lib").join("cortex-daemon"),
                    &names,
                );
                push_named_candidates(
                    &mut candidates,
                    &root.join("lib").join("CortexDaemon"),
                    &names,
                );
                push_named_candidates(
                    &mut candidates,
                    &root.join("lib").join("cortex_daemon"),
                    &names,
                );
            }
        }
    }

    if let Ok(cwd) = std::env::current_dir() {
        push_named_candidates(&mut candidates, &cwd.join("target").join("release"), &names);
        push_named_candidates(&mut candidates, &cwd.join("target").join("debug"), &names);
        push_named_candidates(&mut candidates, &cwd.join("bin"), &names);
    }

    push_named_candidates(&mut candidates, &cortex_runtime_dir().join("bin"), &names);
    push_path_env_candidates(&mut candidates, &names);

    for candidate in candidates {
        if candidate.is_file() {
            return Ok(candidate);
        }
    }

    Err(format!(
        "Could not locate cortex-mcp. Set CORTEX_MCP_BIN, install it under the shared Cortex data bin directory, or ship it with the desktop bundle"
    ))
}

fn startup_prompt_marker(name: &str) -> PathBuf {
    cortex_runtime_dir().join("permission-prompts").join(name)
}

#[cfg(target_os = "macos")]
fn request_macos_startup_permissions() {
    let marker = startup_prompt_marker("macos-firewall-hint-v1");
    if marker.exists() {
        return;
    }
    if let Some(parent) = marker.parent() {
        let _ = std::fs::create_dir_all(parent);
    }

    let script = r#"display dialog \"CortexDaemon is starting Fleet Commander. macOS may ask whether to allow incoming network connections for CortexDaemon or cortex-mcp. Click Allow so remote fleet nodes can connect. If you previously denied access, open Firewall settings now.\" buttons {\"Later\", \"Open Firewall Settings\", \"Continue\"} default button \"Continue\" with title \"Cortex Works Permissions\""#;
    let should_open_settings = Command::new("osascript")
        .args(["-e", script])
        .output()
        .ok()
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .map(|stdout| stdout.contains("Open Firewall Settings"))
        .unwrap_or(false);

    if should_open_settings {
        let _ = Command::new("open")
            .arg("x-apple.systempreferences:com.apple.preference.security?Firewall")
            .spawn();
    }

    let _ = std::fs::write(marker, b"shown\n");
}

#[cfg(not(target_os = "macos"))]
fn request_macos_startup_permissions() {}

#[cfg(target_os = "windows")]
fn request_windows_startup_permissions(mcp_path: &Path) {
    let program = mcp_path.display().to_string().replace('"', "\"\"");
    let rule_name = "Cortex Works Fleet Commander";

    let already_present = Command::new("netsh")
        .args([
            "advfirewall",
            "firewall",
            "show",
            "rule",
            &format!("name={rule_name}"),
        ])
        .output()
        .map(|out| out.status.success())
        .unwrap_or(false);
    if already_present {
        return;
    }

    let elevated = format!(
        "Start-Process PowerShell -Verb RunAs -ArgumentList '-NoProfile','-Command','netsh advfirewall firewall add rule name=\"{rule_name}\" dir=in action=allow program=\"{program}\" enable=yes profile=any'"
    );
    let _ = Command::new("powershell")
        .args(["-NoProfile", "-Command", &elevated])
        .spawn();
}

#[cfg(not(target_os = "windows"))]
fn request_windows_startup_permissions(_mcp_path: &Path) {}

#[cfg(target_os = "linux")]
fn request_linux_startup_permissions() {
    let marker = startup_prompt_marker("linux-firewall-hint-v1");
    if marker.exists() {
        return;
    }

    if let Some(parent) = marker.parent() {
        let _ = std::fs::create_dir_all(parent);
    }

    let firewalld_active = Command::new("sh")
        .args([
            "-lc",
            "command -v firewall-cmd >/dev/null 2>&1 && systemctl is-active --quiet firewalld",
        ])
        .status()
        .map(|status| status.success())
        .unwrap_or(false);
    if firewalld_active {
        tracing::warn!(
            "[cortex_daemon] firewalld is active. If remote fleet nodes must reach this machine, open TCP port 47476 manually."
        );
        let _ = std::fs::write(marker, b"warned\n");
        return;
    }

    let ufw_active = Command::new("sh")
        .args([
            "-lc",
            "command -v ufw >/dev/null 2>&1 && ufw status | grep -qi 'Status: active'",
        ])
        .status()
        .map(|status| status.success())
        .unwrap_or(false);
    if ufw_active {
        tracing::warn!(
            "[cortex_daemon] ufw is active. If remote fleet nodes must reach this machine, run 'sudo ufw allow 47476/tcp'."
        );
        let _ = std::fs::write(marker, b"warned\n");
    }
}

#[cfg(not(target_os = "linux"))]
fn request_linux_startup_permissions() {}

fn request_platform_startup_permissions(mcp_path: &Path) {
    request_macos_startup_permissions();
    request_windows_startup_permissions(mcp_path);
    request_linux_startup_permissions();
}

fn spawn_cortex_mcp_child() -> Result<Child, String> {
    let mcp_path = resolve_cortex_mcp_path()?;
    request_platform_startup_permissions(&mcp_path);
    append_daemon_log(&format!(
        "starting cortex-mcp sidecar from {}",
        mcp_path.display()
    ));

    let (stdout_path, stderr_path) = mcp_log_paths();
    let stdout = OpenOptions::new()
        .create(true)
        .append(true)
        .open(stdout_path)
        .map_err(|e| format!("failed to open cortex-mcp stdout log: {e}"))?;
    let stderr = OpenOptions::new()
        .create(true)
        .append(true)
        .open(stderr_path)
        .map_err(|e| format!("failed to open cortex-mcp stderr log: {e}"))?;

    let mut child = Command::new(&mcp_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(stderr))
        .spawn()
        .map_err(|e| {
            let reason = format!("failed to spawn cortex-mcp ({}): {e}", mcp_path.display());
            append_daemon_log(&reason);
            reason
        })?;

    // Catch immediate crash loops and mirror the root cause to daemon.log.
    std::thread::sleep(Duration::from_millis(250));
    match child.try_wait() {
        Ok(Some(status)) => {
            let stderr_tail = read_mcp_stderr_tail(2000);
            let reason = format!(
                "cortex-mcp exited immediately with status {status}. stderr tail:\n{stderr_tail}"
            );
            append_daemon_log(&reason);
            Err(reason)
        }
        Ok(None) => Ok(child),
        Err(e) => {
            let reason = format!("failed to poll cortex-mcp after spawn: {e}");
            append_daemon_log(&reason);
            Err(reason)
        }
    }
}

fn ensure_cortex_mcp_running(storage: &Arc<Mutex<Option<Child>>>) -> Result<bool, String> {
    if fleet_http_ready() {
        return Ok(false);
    }

    let mut guard = storage.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(child) = guard.as_mut() {
        match child.try_wait() {
            Ok(None) => return Ok(false),
            Ok(Some(status)) => {
                let stderr_tail = read_mcp_stderr_tail(2000);
                append_daemon_log(&format!(
                    "detected exited cortex-mcp child (status {status}); restarting. stderr tail:\n{stderr_tail}"
                ));
                guard.take();
            }
            Err(error) => {
                append_daemon_log(&format!("failed to poll cortex-mcp child: {error}"));
                return Err(format!("failed to poll cortex-mcp child: {error}"));
            }
        }
    }

    let child = spawn_cortex_mcp_child()?;
    *guard = Some(child);
    Ok(true)
}

fn stop_cortex_mcp(storage: &Arc<Mutex<Option<Child>>>) {
    let mut guard = storage.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(mut child) = guard.take() {
        let _ = child.kill();
        let _ = child.wait();
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Health Telemetry
// ─────────────────────────────────────────────────────────────────────────────

/// Read the highest CPU core temperature (°C) and detect thermal throttling.
/// Returns `(cpu_temp_celsius, is_throttling)`.
fn read_health() -> (Option<f32>, bool) {
    use sysinfo::Components;
    let components = Components::new_with_refreshed_list();
    let cpu_temp: Option<f32> = components
        .iter()
        .filter(|c| {
            let lbl = c.label().to_lowercase();
            lbl.contains("cpu") || lbl.contains("core") || lbl.contains("package")
        })
        .map(|c| c.temperature())
        .reduce(f32::max);

    // macOS: hw.cputhrottled == 1 → CPU is being frequency-capped by the OS.
    #[cfg(target_os = "macos")]
    let throttling = {
        let sys = std::process::Command::new("sysctl")
            .args(["-n", "hw.cputhrottled"])
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .and_then(|s| s.trim().parse::<u8>().ok())
            .map(|v| v == 1)
            .unwrap_or(false);
        // Heuristic fallback: treat > 95 °C as throttling even without sysctl.
        sys || cpu_temp.map(|t| t > 95.0).unwrap_or(false)
    };
    #[cfg(not(target_os = "macos"))]
    let throttling = cpu_temp.map(|t| t > 95.0).unwrap_or(false);

    (cpu_temp, throttling)
}

/// Write the full heartbeat payload including health telemetry.
/// Called by the Housekeeper loop every 8 s so coordinators can detect
/// thermal pressure and optionally delay heavy task scheduling.
fn write_heartbeat(running: bool) {
    let updated_at_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let (cpu_temp, thermal_throttling) = read_health();
    // Smart Scheduling Hint: raise low_priority flag when the node is
    // thermally throttled so coordinators can defer heavy work.
    let low_priority = thermal_throttling;
    let temp_str = cpu_temp
        .map(|t| format!("{:.1}", t))
        .unwrap_or_else(|| "null".to_string());
    let payload = format!(
        "{{\"running\":{running},\"updated_at_ms\":{updated_at_ms},\
\"cpu_temp_celsius\":{temp_str},\
\"thermal_throttling\":{thermal_throttling},\
\"low_priority\":{low_priority}}}"
    );
    write_compat_json(&sync_state_path(), &legacy_sync_state_path(), &payload);
}

// ─────────────────────────────────────────────────────────────────────────────
// LaunchAgent helpers (macOS only)
// ─────────────────────────────────────────────────────────────────────────────

fn launch_on_login_executable(default_name: &str) -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| PathBuf::from(default_name))
}

#[cfg(target_os = "macos")]
fn launch_agent_path() -> std::path::PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| std::path::PathBuf::from("."))
        .join("Library")
        .join("LaunchAgents")
        .join("com.cortexworks.daemon.plist")
}

#[cfg(target_os = "macos")]
fn is_launch_on_login() -> bool {
    launch_agent_path().exists()
}

#[cfg(target_os = "macos")]
fn set_launch_on_login(enable: bool) {
    let path = launch_agent_path();
    if enable {
        let exe = launch_on_login_executable("cortex_daemon");
        let plist = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN"
  "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>com.cortexworks.daemon</string>
    <key>ProgramArguments</key>
    <array>
        <string>{}</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
    <key>KeepAlive</key>
    <false/>
    <key>StandardOutPath</key>
    <string>/tmp/cortex-daemon.log</string>
    <key>StandardErrorPath</key>
    <string>/tmp/cortex-daemon.err</string>
</dict>
</plist>
"#,
            exe.to_string_lossy()
        );
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Err(e) = std::fs::write(&path, plist) {
            tracing::info!("[cortex_daemon] Failed to write LaunchAgent: {e}");
        } else {
            let _ = std::process::Command::new("launchctl")
                .args(["load", "-w", &path.to_string_lossy()])
                .status();
        }
    } else if path.exists() {
        let _ = std::process::Command::new("launchctl")
            .args(["unload", "-w", &path.to_string_lossy()])
            .status();
        let _ = std::fs::remove_file(&path);
    }
}

#[cfg(target_os = "linux")]
fn linux_autostart_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from(".").join(".config"))
        .join("autostart")
        .join("cortex-daemon.desktop")
}

#[cfg(target_os = "linux")]
fn is_launch_on_login() -> bool {
    linux_autostart_path().exists()
}

#[cfg(target_os = "linux")]
fn set_launch_on_login(enable: bool) {
    let path = linux_autostart_path();
    if enable {
        let exe = launch_on_login_executable("cortex_daemon");
        let desktop_entry = format!(
            "[Desktop Entry]\nType=Application\nVersion=1.0\nName=CortexDaemon\nExec=\"{}\"\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
            exe.display()
        );
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(path, desktop_entry);
    } else {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(target_os = "windows")]
fn is_launch_on_login() -> bool {
    Command::new("reg")
        .args([
            "query",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
            "/v",
            "CortexDaemon",
        ])
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

#[cfg(target_os = "windows")]
fn set_launch_on_login(enable: bool) {
    if enable {
        let exe = launch_on_login_executable("cortex_daemon.exe");
        let value = format!("\"{}\"", exe.display());
        let _ = Command::new("reg")
            .args([
                "add",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "CortexDaemon",
                "/t",
                "REG_SZ",
                "/d",
                &value,
                "/f",
            ])
            .status();
    } else {
        let _ = Command::new("reg")
            .args([
                "delete",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "CortexDaemon",
                "/f",
            ])
            .status();
    }
}

#[cfg(not(target_os = "macos"))]
#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn is_launch_on_login() -> bool {
    false
}
#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn set_launch_on_login(_enable: bool) {}

// ─────────────────────────────────────────────────────────────────────────────
// Menu construction
// ─────────────────────────────────────────────────────────────────────────────

fn refresh_tray_menu(app: &AppHandle) -> tauri::Result<()> {
    let running = app.state::<SyncRunning>().0.load(Ordering::Relaxed);
    let flags = app.state::<Modules>().0.clone();
    let fleet_running = fleet_http_ready();

    let sync_status = if running {
        "🟢  Sync Running"
    } else {
        "🔴  Sync Paused"
    };
    let fleet_status = if fleet_running {
        "🟢  Fleet Commander Running"
    } else {
        "🟠  Fleet Commander Starting"
    };
    let sync_toggle = if running { "Pause Sync" } else { "Resume Sync" };
    let login_on = is_launch_on_login();

    // ── IDE sub-menu ───────────────────────────────────────────────────────
    let ide_sub = SubmenuBuilder::new(app, "IDE Sources")
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "mod_cursor",
            check_label("Cursor", flags.cursor.load(Ordering::Relaxed)),
            true,
            None::<&str>,
        )?)
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "mod_claude",
            check_label("Claude Code", flags.claude_code.load(Ordering::Relaxed)),
            true,
            None::<&str>,
        )?)
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "mod_vscode",
            check_label("VS Code Copilot", flags.vscode.load(Ordering::Relaxed)),
            true,
            None::<&str>,
        )?)
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "mod_windsurf",
            check_label("Windsurf", flags.windsurf.load(Ordering::Relaxed)),
            true,
            None::<&str>,
        )?)
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "mod_codex",
            check_label("Codex CLI", flags.codex.load(Ordering::Relaxed)),
            true,
            None::<&str>,
        )?)
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "mod_droid",
            check_label("Droid CLI", flags.droid.load(Ordering::Relaxed)),
            true,
            None::<&str>,
        )?)
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "mod_gemini",
            check_label("Gemini CLI", flags.gemini.load(Ordering::Relaxed)),
            true,
            None::<&str>,
        )?)
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "mod_trae",
            check_label("Trae", flags.trae.load(Ordering::Relaxed)),
            true,
            None::<&str>,
        )?)
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "mod_antigravity",
            check_label("Antigravity", flags.antigravity.load(Ordering::Relaxed)),
            true,
            None::<&str>,
        )?)
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "mod_claude_desktop",
            check_label(
                "Claude Desktop",
                flags.claude_desktop.load(Ordering::Relaxed),
            ),
            true,
            None::<&str>,
        )?)
        .build()?;

    let menu = MenuBuilder::new(app)
        // ── Sync status ──────────────────────────────────────────────────────
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "sync_status",
            sync_status,
            false,
            None::<&str>,
        )?)
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "fleet_status",
            fleet_status,
            false,
            None::<&str>,
        )?)
        .separator()
        // ── Sync toggle ──────────────────────────────────────────────────────
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "toggle",
            sync_toggle,
            true,
            None::<&str>,
        )?)
        .separator()
        // ── Memory History ───────────────────────────────────────────────────
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "mod_sync_history",
            toggle_label(
                "📚  Memory History",
                flags.sync_history.load(Ordering::Relaxed),
            ),
            true,
            None::<&str>,
        )?)
        .item(&ide_sub)
        .separator()
        // ── Rules Bootstrap ──────────────────────────────────────────────────
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "mod_sync_rules",
            toggle_label(
                "🛡  Rules Bootstrap",
                flags.sync_rules.load(Ordering::Relaxed),
            ),
            true,
            None::<&str>,
        )?)
        .separator()
        // ── Settings / Login ─────────────────────────────────────────────────
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "settings",
            "⚙  Open Config Folder…",
            true,
            None::<&str>,
        )?)
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "launch_on_login",
            toggle_label("🔁  Launch on Login", login_on),
            true,
            None::<&str>,
        )?)
        .separator()
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "quit",
            "Quit CortexDaemon",
            true,
            None::<&str>,
        )?)
        .build()?;

    let tray = app.tray_by_id("main").expect("tray 'main' must exist");
    tray.set_menu(Some(menu))?;

    let tooltip = if running {
        if fleet_running {
            "CortexDaemon — Sync + Fleet Running"
        } else {
            "CortexDaemon — Sync Running, Fleet Starting"
        }
    } else {
        "CortexDaemon — Idle"
    };
    tray.set_tooltip(Some(tooltip))?;
    Ok(())
}

// ─────────────────────────────────────────────────────────────────────────────
// Menu event handler
// ─────────────────────────────────────────────────────────────────────────────

fn on_menu_event(app: &AppHandle, event: tauri::menu::MenuEvent) {
    let id = event.id().as_ref();
    match id {
        "toggle" => {
            let was = app.state::<SyncRunning>().0.fetch_not(Ordering::AcqRel);
            let now_running = !was;
            write_sync_state(now_running);
            tracing::info!(
                "[cortex_daemon] Sync {}.",
                if now_running { "resumed" } else { "paused" }
            );
        }
        "mod_sync_history" => {
            let flags = &app.state::<Modules>().0;
            let now = !flags.sync_history.fetch_not(Ordering::AcqRel);
            tracing::info!(
                "[cortex_daemon] Memory history → {}.",
                if now { "on" } else { "off" }
            );
        }
        "mod_sync_rules" => {
            let flags = &app.state::<Modules>().0;
            let now = !flags.sync_rules.fetch_not(Ordering::AcqRel);
            cortex_sync::bootstrapper::RULES_SYNC_ENABLED.store(now, Ordering::Relaxed);
            tracing::info!(
                "[cortex_daemon] Rules bootstrap → {}.",
                if now { "on" } else { "off" }
            );
        }
        id if id.starts_with("mod_") => {
            let flags = &app.state::<Modules>().0;
            let flag: &AtomicBool = match id {
                "mod_cursor" => &flags.cursor,
                "mod_claude" => &flags.claude_code,
                "mod_vscode" => &flags.vscode,
                "mod_windsurf" => &flags.windsurf,
                "mod_codex" => &flags.codex,
                "mod_droid" => &flags.droid,
                "mod_gemini" => &flags.gemini,
                "mod_trae" => &flags.trae,
                "mod_antigravity" => &flags.antigravity,
                "mod_claude_desktop" => &flags.claude_desktop,
                _ => return,
            };
            let now = !flag.fetch_not(Ordering::AcqRel);
            tracing::info!(
                "[cortex_daemon] Module '{id}' → {}.",
                if now { "on" } else { "off" }
            );
        }
        "settings" => {
            let dir = cortex_sync::config::cortexast_dir();
            if let Err(e) = std::fs::create_dir_all(&dir) {
                tracing::error!("[cortex_daemon] Cannot create config dir: {e}");
                return;
            }
            #[cfg(target_os = "macos")]
            let _ = std::process::Command::new("open").arg(&dir).spawn();
            #[cfg(target_os = "windows")]
            let _ = std::process::Command::new("explorer").arg(&dir).spawn();
            #[cfg(target_os = "linux")]
            let _ = std::process::Command::new("xdg-open").arg(&dir).spawn();
        }
        "launch_on_login" => {
            set_launch_on_login(!is_launch_on_login());
        }
        "quit" => {
            if let Some(exiting) = app.try_state::<Exiting>() {
                exiting.0.store(true, Ordering::SeqCst);
            }
            if let Some(s) = app.try_state::<SyncRunning>() {
                s.0.store(false, Ordering::SeqCst);
            }
            write_sync_state(false);
            if let Some(g) = app.try_state::<DaemonGuard>() {
                if let Ok(mut i) = g.0.lock() {
                    drop(i.take());
                }
            }
            if let Some(mcp) = app.try_state::<McpGuard>() {
                stop_cortex_mcp(&mcp.0);
            }
            app.exit(0);
        }
        _ => {}
    }
    if let Err(e) = refresh_tray_menu(app) {
        tracing::warn!("[cortex_daemon] Menu refresh failed: {e}");
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Entry point
// ─────────────────────────────────────────────────────────────────────────────

fn main() {
    init_tracing();

    let sync_running: Arc<AtomicBool> = Arc::new(AtomicBool::new(true));
    let exiting_flag: Arc<AtomicBool> = Arc::new(AtomicBool::new(false));
    write_sync_state(true);

    let module_flags: Arc<ModuleFlags> = Arc::new(ModuleFlags::default());
    let daemon_storage: Arc<Mutex<Option<cortex_sync::DaemonHandle>>> = Arc::new(Mutex::new(None));
    let mcp_storage: Arc<Mutex<Option<Child>>> = Arc::new(Mutex::new(None));
    let task_registry: Arc<Mutex<Vec<CompletedTask>>> = Arc::new(Mutex::new(Vec::new()));
    write_preflight_report();

    let (flag_setup, mods_setup, storage_setup, mcp_setup) = (
        sync_running.clone(),
        module_flags.clone(),
        daemon_storage.clone(),
        mcp_storage.clone(),
    );
    let heartbeat_flag = sync_running.clone();
    let housekeeper_registry = task_registry.clone();

    tauri::Builder::default()
        .manage(SyncRunning(sync_running))
        .manage(Modules(module_flags))
        .manage(DaemonGuard(daemon_storage))
        .manage(McpGuard(mcp_storage))
        .manage(Exiting(exiting_flag))
        .setup(move |app| {
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);

            // ── SIGTERM / SIGINT handler ───────────────────────────────
            // The signal function is async-signal-safe (only writes an
            // AtomicBool).  Actual cleanup runs on the Housekeeper thread.
            #[cfg(unix)]
            unsafe {
                libc::signal(libc::SIGTERM, on_term as *const () as libc::sighandler_t);
                libc::signal(libc::SIGINT, on_term as *const () as libc::sighandler_t);
            }

            // ── Housekeeper loop ───────────────────────────────────────
            // Every 8 s:
            //  (1) Check for SIGTERM/SIGINT and gracefully quit.
            //  (2) Reap zombie processes whose PIDs are still alive.
            //  (3) Write heartbeat with health telemetry so coordinators
            //      can apply Smart Scheduling Hints.
            let hb_flag = heartbeat_flag.clone();
            let hk_app = app.handle().clone();
            std::thread::spawn(move || {
                loop {
                    // ── Graceful signal shutdown ───────────────────────
                    if SIGTERM_RECEIVED.load(Ordering::SeqCst) {
                        tracing::info!("[housekeeper] signal received — graceful shutdown");
                        write_sync_state(false);
                        if let Some(s) = hk_app.try_state::<SyncRunning>() {
                            s.0.store(false, Ordering::SeqCst);
                        }
                        if let Some(g) = hk_app.try_state::<DaemonGuard>() {
                            if let Ok(mut i) = g.0.lock() {
                                drop(i.take());
                            }
                        }
                        if let Some(mcp) = hk_app.try_state::<McpGuard>() {
                            stop_cortex_mcp(&mcp.0);
                        }
                        if let Some(e) = hk_app.try_state::<Exiting>() {
                            e.0.store(true, Ordering::SeqCst);
                        }
                        hk_app.exit(0);
                        return;
                    }

                    reap_zombies(&housekeeper_registry);
                    if let Some(mcp) = hk_app.try_state::<McpGuard>() {
                        if let Err(error) = ensure_cortex_mcp_running(&mcp.0) {
                            tracing::warn!("[housekeeper] cortex-mcp ensure failed: {error}");
                        }
                    }
                    write_preflight_report();
                    write_heartbeat(hb_flag.load(Ordering::Relaxed));
                    std::thread::sleep(Duration::from_secs(8));
                }
            });

            // ── Tray icon ──────────────────────────────────────────────────
            let tray_icon = match app.default_window_icon() {
                Some(icon) => icon.clone(),
                None => {
                    static FALLBACK: &[u8] = &[200u8; 32 * 32 * 4];
                    tauri::image::Image::new(FALLBACK, 32, 32)
                }
            };

            // ── Initial menu ───────────────────────────────────────────────
            let init_menu = MenuBuilder::new(app)
                .text("booting", "Starting CortexDaemon…")
                .build()?;

            TrayIconBuilder::with_id("main")
                .icon(tray_icon)
                .icon_as_template(false)
                .menu(&init_menu)
                .show_menu_on_left_click(true)
                .tooltip("CortexDaemon — Starting…")
                .on_menu_event(on_menu_event)
                .build(app)?;

            refresh_tray_menu(app.handle())?;

            if let Err(error) = ensure_cortex_mcp_running(&mcp_setup) {
                tracing::warn!("[cortex_daemon] initial cortex-mcp launch failed: {error}");
            }

            // ── Start cortex-sync daemon ───────────────────────────────────
            let storage = storage_setup.clone();
            let mcp_storage = mcp_setup.clone();
            let run_flag = flag_setup.clone();
            let app_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                match cortex_sync::start_daemon(flag_setup, mods_setup).await {
                    Ok(h) => {
                        if let Ok(mut g) = storage.lock() {
                            *g = Some(h);
                        }

                        tracing::info!(
                            "[cortex_daemon] Waiting for readiness: http://127.0.0.1:47474/api/health + http://127.0.0.1:47476/fleet/network-map"
                        );

                        let readiness = tauri::async_runtime::spawn_blocking(|| {
                            wait_for_ready(Duration::from_secs(30), Duration::from_secs(1))
                        })
                        .await;

                        let fleet_readiness = tauri::async_runtime::spawn_blocking(|| {
                            wait_for_fleet_ready(Duration::from_secs(30), Duration::from_secs(1))
                        })
                        .await;

                        match (readiness, fleet_readiness) {
                            (Ok(Ok(())), Ok(Ok(()))) => {
                                write_sync_state(true);
                                tracing::info!(
                                    "🚀 Cortex-Works is fully online and ready for connections!"
                                );
                                // Log gRPC port status as informational only.
                                tracing::info!(
                                    "[cortex_daemon] cortex-db gRPC :47477 = {}",
                                    if grpc_ready() { "up" } else { "not yet bound (cortex-mcp not running)" }
                                );
                                let _ = refresh_tray_menu(&app_handle);
                            }
                            (Ok(Ok(())), Ok(Err(err))) => {
                                tracing::warn!(
                                    "[cortex_daemon] fleet degraded during startup, but sync remains active: {err}"
                                );
                                write_sync_state(true);
                                if let Some(tray) = app_handle.tray_by_id("main") {
                                    let _ = tray.set_tooltip(Some(
                                        "CortexDaemon — Sync Running, Fleet unavailable (see logs)",
                                    ));
                                }
                                let _ = refresh_tray_menu(&app_handle);
                            }
                            (Ok(Err(err)), _) => {
                                // Degraded mode: cortex-sync is unhealthy but keep the tray alive
                                // so the user can see the error and quit cleanly rather than finding
                                // a phantom system-tray with no app behind it.
                                tracing::warn!("[cortex_daemon] degraded startup: {err}");
                                run_flag.store(false, Ordering::SeqCst);
                                write_sync_state(false);
                                if let Some(tray) = app_handle.tray_by_id("main") {
                                    let _ = tray.set_tooltip(Some(
                                        "CortexDaemon ⚠ — sync unavailable (see logs)",
                                    ));
                                }
                                let _ = refresh_tray_menu(&app_handle);
                            }
                            (_, Ok(Err(err))) => {
                                tracing::warn!(
                                    "[cortex_daemon] fleet readiness task reported degraded startup: {err}"
                                );
                                write_sync_state(true);
                                if let Some(tray) = app_handle.tray_by_id("main") {
                                    let _ = tray.set_tooltip(Some(
                                        "CortexDaemon — Sync Running, Fleet unavailable (see logs)",
                                    ));
                                }
                                let _ = refresh_tray_menu(&app_handle);
                            }
                            (Err(join_err), _) | (_, Err(join_err)) => {
                                tracing::error!(
                                    "[cortex_daemon] readiness check panicked: {join_err}"
                                );
                                run_flag.store(false, Ordering::SeqCst);
                                write_sync_state(false);
                                if let Some(tray) = app_handle.tray_by_id("main") {
                                    let _ = tray.set_tooltip(Some(
                                        "CortexDaemon ⚠ — startup error (see logs)",
                                    ));
                                }
                                let _ = refresh_tray_menu(&app_handle);
                            }
                        }
                    }
                    Err(e) => {
                        tracing::error!("[cortex_daemon] Sync daemon failed: {e:#}");
                        stop_cortex_mcp(&mcp_storage);
                    }
                }
            });

            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("Failed to build CortexDaemon Tauri app")
        .run(|app, ev| {
            if let tauri::RunEvent::ExitRequested { api, .. } = ev {
                let should_exit = app
                    .try_state::<Exiting>()
                    .map(|s| s.0.load(Ordering::SeqCst))
                    .unwrap_or(false);
                if !should_exit {
                    api.prevent_exit();
                }
            }
        });
}
