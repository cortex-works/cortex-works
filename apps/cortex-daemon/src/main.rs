#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use cortex_sync::ModuleFlags;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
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
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or(default_filter),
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
    tracing::warn!("[housekeeper] zombie PID {pid} ({label}) — kill not supported on this platform");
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

fn sync_state_path() -> std::path::PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| std::path::PathBuf::from("."))
        .join(".cortexast")
        .join("sync_state.json")
}

fn write_sync_state(running: bool) {
    let path = sync_state_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let updated_at_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let payload = format!(
        "{{\"running\":{},\"updated_at_ms\":{}}}",
        if running { "true" } else { "false" },
        updated_at_ms
    );
    let _ = std::fs::write(path, payload);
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
    let path = sync_state_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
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
    let _ = std::fs::write(path, payload);
}

// ─────────────────────────────────────────────────────────────────────────────
// LaunchAgent helpers (macOS only)
// ─────────────────────────────────────────────────────────────────────────────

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
        let exe = std::env::current_exe().unwrap_or_else(|_| "/usr/local/bin/cortex-daemon".into());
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

#[cfg(not(target_os = "macos"))]
fn is_launch_on_login() -> bool {
    false
}
#[cfg(not(target_os = "macos"))]
fn set_launch_on_login(_enable: bool) {}

// ─────────────────────────────────────────────────────────────────────────────
// Menu construction
// ─────────────────────────────────────────────────────────────────────────────

fn refresh_tray_menu(app: &AppHandle) -> tauri::Result<()> {
    let running = app.state::<SyncRunning>().0.load(Ordering::Relaxed);
    let flags = app.state::<Modules>().0.clone();

    let sync_status = if running {
        "🟢  Sync Running"
    } else {
        "🔴  Sync Paused"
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
        "CortexDaemon — Sync Running"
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
    let task_registry: Arc<Mutex<Vec<CompletedTask>>> = Arc::new(Mutex::new(Vec::new()));

    let (flag_setup, mods_setup, storage_setup) = (
        sync_running.clone(),
        module_flags.clone(),
        daemon_storage.clone(),
    );
    let heartbeat_flag = sync_running.clone();
    let housekeeper_registry = task_registry.clone();

    tauri::Builder::default()
        .manage(SyncRunning(sync_running))
        .manage(Modules(module_flags))
        .manage(DaemonGuard(daemon_storage))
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
                        if let Some(e) = hk_app.try_state::<Exiting>() {
                            e.0.store(true, Ordering::SeqCst);
                        }
                        hk_app.exit(0);
                        return;
                    }

                    reap_zombies(&housekeeper_registry);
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

            // ── Start cortex-sync daemon ───────────────────────────────────
            let storage = storage_setup.clone();
            let run_flag = flag_setup.clone();
            let app_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                match cortex_sync::start_daemon(flag_setup, mods_setup).await {
                    Ok(h) => {
                        if let Ok(mut g) = storage.lock() {
                            *g = Some(h);
                        }

                        tracing::info!(
                            "[cortex_daemon] Waiting for readiness: http://127.0.0.1:47474/api/health + tcp://127.0.0.1:47477"
                        );

                        let readiness = tauri::async_runtime::spawn_blocking(|| {
                            wait_for_ready(Duration::from_secs(30), Duration::from_secs(1))
                        })
                        .await;

                        match readiness {
                            Ok(Ok(())) => {
                                write_sync_state(true);
                                tracing::info!(
                                    "🚀 Cortex-Works is fully online and ready for connections!"
                                );
                                // Log gRPC port status as informational only.
                                tracing::info!(
                                    "[cortex_daemon] cortex-db gRPC :47477 = {}",
                                    if grpc_ready() { "up" } else { "not yet bound (cortex-mcp not running)" }
                                );
                            }
                            Ok(Err(err)) => {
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
                            Err(join_err) => {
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
                    Err(e) => tracing::error!("[cortex_daemon] Sync daemon failed: {e:#}"),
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
