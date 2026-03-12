#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use cortex_sync::ModuleFlags;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{
    AppHandle, Manager,
    menu::{MenuBuilder, SubmenuBuilder},
    tray::TrayIconBuilder,
};
use rfd::FileDialog;

// ─────────────────────────────────────────────────────────────────────────────
// App-state wrappers
// ─────────────────────────────────────────────────────────────────────────────

struct SyncRunning(Arc<AtomicBool>);
struct Modules(Arc<ModuleFlags>);
struct DaemonGuard(Arc<Mutex<Option<cortex_sync::DaemonHandle>>>);
struct Exiting(Arc<AtomicBool>);

/// Tracks a cortex-proxy child process spawned by this tray app.
/// None = proxy not managed here (may still be running embedded in cortex-mcp).
struct ProxyChild(Arc<Mutex<Option<std::process::Child>>>);

// configuration persisted to disk for the tray helper
#[derive(serde::Serialize, serde::Deserialize, Default)]
struct DaemonConfig {
    /// last path the user provided for a local .vsix file
    sync_ext_path: Option<String>,
    /// optional marketplace identifier (e.g. "devshero.cortex-sync-extension")
    sync_ext_marketplace: Option<String>,
    /// which IDEs the user wants to target when installing the extension
    sync_targets: Vec<String>,
}

struct DaemonConfigState(Arc<Mutex<DaemonConfig>>);

fn config_path() -> std::path::PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| std::path::PathBuf::from("."))
        .join(".cortex")
        .join("daemon_config.json")
}
fn load_config() -> DaemonConfig {
    let path = config_path();
    if let Ok(contents) = std::fs::read_to_string(&path) {
        serde_json::from_str(&contents).unwrap_or_default()
    } else {
        DaemonConfig::default()
    }
}
fn save_config(cfg: &DaemonConfig) {
    if let Some(parent) = config_path().parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(cfg) {
        let _ = std::fs::write(config_path(), json);
    }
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

fn install_sync_vsix(vsix: &str, targets: &[String]) {
    for t in targets {
        if let Some(cmd) = ide_command_for(t) {
            let _ = std::process::Command::new(cmd)
                .arg("--install-extension")
                .arg(vsix)
                .status();
        }
    }
}

fn install_sync_marketplace(id: &str, targets: &[String]) {
    for t in targets {
        if let Some(cmd) = ide_command_for(t) {
            let _ = std::process::Command::new(cmd)
                .arg("--install-extension")
                .arg(id)
                .status();
        }
    }
}

fn ide_command_for(name: &str) -> Option<&'static str> {
    match name {
        "vscode" => Some("code"),
        "antigravity" => Some("ag"), // assume CLI alias
        "cursor" => Some("cursor"),
        "trae" => Some("trae"),
        "windsurf" => Some("windsurf"),
        _ => None,
    }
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

// ─────────────────────────────────────────────────────────────────────────────
// Helpers — proxy
// ─────────────────────────────────────────────────────────────────────────────

/// Locate the proxy binary.
/// Prefers `cortex-proxy` (lightweight standalone HTTP proxy);
/// falls back to `cortex-mcp` (which embeds the proxy as a background thread).
///
/// Search order for each candidate:
///   1. `~/.cortex/bin/<name>`  — canonical install location
///   2. Sibling of this executable (inside .app bundle MacOS dir)
///   3. PATH via `which <name>`
fn find_proxy_binary() -> Option<std::path::PathBuf> {
    for name in &["cortex-proxy", "cortex-mcp"] {
        // 1. ~/.cortex/bin/
        if let Some(home) = dirs::home_dir() {
            let p = home.join(".cortex").join("bin").join(name);
            if p.exists() {
                return Some(p);
            }
        }
        // 2. Sibling of this executable
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                let p = dir.join(name);
                if p.exists() {
                    return Some(p);
                }
            }
        }
        // 3. PATH
        if let Ok(output) = std::process::Command::new("which").arg(name).output() {
            if output.status.success() {
                let s = String::from_utf8_lossy(&output.stdout).trim().to_string();
                if !s.is_empty() {
                    return Some(std::path::PathBuf::from(s));
                }
            }
        }
    }
    None
}

/// Fast TCP probe — returns the first port in 8080–8089 that has a listener.
/// Returns None if no proxy is reachable within 50 ms per port.
fn probe_proxy_port() -> Option<u16> {
    for port in 8080_u16..8090 {
        if std::net::TcpStream::connect_timeout(
            &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
            Duration::from_millis(50),
        )
        .is_ok()
        {
            return Some(port);
        }
    }
    None
}

/// Returns true if the child process we spawned is still alive.
/// Cleans up the slot if the child has already exited.
fn proxy_child_alive(guard: &Arc<Mutex<Option<std::process::Child>>>) -> bool {
    let mut lock = guard.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(child) = lock.as_mut() {
        match child.try_wait() {
            Ok(Some(_)) => {
                *lock = None;
                false
            }
            Ok(None) => true,
            Err(_) => {
                *lock = None;
                false
            }
        }
    } else {
        false
    }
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
        let exe = std::env::current_exe()
            .unwrap_or_else(|_| "/usr/local/bin/cortex-daemon".into());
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
            eprintln!("[cortex_daemon] Failed to write LaunchAgent: {e}");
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

    let sync_status = if running { "🟢  Sync Running" } else { "🔴  Sync Paused" };
    let sync_toggle = if running { "Pause Sync" } else { "Resume Sync" };
    let login_on = is_launch_on_login();

    // ── Proxy status ───────────────────────────────────────────────────────
    let proxy_child = app.state::<ProxyChild>().0.clone();
    let our_proxy_running = proxy_child_alive(&proxy_child);
    let external_proxy_port = probe_proxy_port();
    let any_proxy_up = our_proxy_running || external_proxy_port.is_some();

    let proxy_status = if any_proxy_up {
        if let Some(port) = external_proxy_port {
            format!("🔀  Proxy → http://127.0.0.1:{port}/v1")
        } else {
            "🔀  Proxy: Running".into()
        }
    } else {
        "🔀  Proxy: Off".into()
    };
    let proxy_toggle_label = if our_proxy_running {
        "Stop Proxy"
    } else {
        "Start Proxy"
    };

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
            check_label("Claude Desktop", flags.claude_desktop.load(Ordering::Relaxed)),
            true,
            None::<&str>,
        )?)
        .build()?;

    let menu = MenuBuilder::new(app)
        // ── Sync status ──────────────────────────────────────────────────────
        .item(&tauri::menu::MenuItem::with_id(
            app, "sync_status", sync_status, false, None::<&str>,
        )?)
        .separator()
        // ── Sync toggle ──────────────────────────────────────────────────────
        .item(&tauri::menu::MenuItem::with_id(
            app, "toggle", sync_toggle, true, None::<&str>,
        )?)
        .separator()
        // ── Memory History ───────────────────────────────────────────────────
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "mod_sync_history",
            toggle_label("📚  Memory History", flags.sync_history.load(Ordering::Relaxed)),
            true,
            None::<&str>,
        )?)
        .item(&ide_sub)
        .separator()
        // ── Rules Bootstrap ──────────────────────────────────────────────────
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "mod_sync_rules",
            toggle_label("🛡  Rules Bootstrap", flags.sync_rules.load(Ordering::Relaxed)),
            true,
            None::<&str>,
        )?)
        .separator()
        // ── Proxy section ────────────────────────────────────────────────────
        .item(&tauri::menu::MenuItem::with_id(
            app, "proxy_status", &proxy_status, false, None::<&str>,
        )?)
        .item(&tauri::menu::MenuItem::with_id(
            app, "proxy_toggle", proxy_toggle_label, true, None::<&str>,
        )?)
        .separator()
        // ── Settings / Login ─────────────────────────────────────────────────
        .item(&tauri::menu::MenuItem::with_id(
            app, "settings", "⚙  Open Config Folder…", true, None::<&str>,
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
            app, "quit", "Quit CortexDaemon", true, None::<&str>,
        )?)
        .build()?;

    let tray = app.tray_by_id("main").expect("tray 'main' must exist");
    tray.set_menu(Some(menu))?;

    let tooltip = if running && any_proxy_up {
        "CortexDaemon — Sync + Proxy Running"
    } else if running {
        "CortexDaemon — Sync Running"
    } else if any_proxy_up {
        "CortexDaemon — Proxy Running"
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
            eprintln!(
                "[cortex_daemon] Sync {}.",
                if now_running { "resumed" } else { "paused" }
            );
        }
        "proxy_toggle" => {
            let proxy_guard = app.state::<ProxyChild>().0.clone();
            let is_alive = proxy_child_alive(&proxy_guard);
            if is_alive {
                // Stop our managed child
                let mut lock = proxy_guard.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(ref mut child) = lock.as_mut() {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                *lock = None;
                eprintln!("[cortex_daemon] cortex-proxy stopped.");
            } else {
                // Start cortex-proxy (standalone HTTP proxy server).
                // Falls back to cortex-mcp which embeds the proxy as a background thread.
                match find_proxy_binary() {
                    Some(bin) => {
                        match std::process::Command::new(&bin).spawn() {
                            Ok(child) => {
                                let mut lock = proxy_guard.lock().unwrap_or_else(|e| e.into_inner());
                                *lock = Some(child);
                                eprintln!("[cortex_daemon] Proxy started: {}", bin.display());
                            }
                            Err(e) => {
                                eprintln!("[cortex_daemon] Failed to start proxy: {e}");
                            }
                        }
                    }
                    None => {
                        eprintln!("[cortex_daemon] Neither cortex-proxy nor cortex-mcp found.");
                        eprintln!("[cortex_daemon] Install with: ./scripts/install_app.sh daemon");
                    }
                }
            }
        }
        "mod_sync_history" => {
            let flags = &app.state::<Modules>().0;
            let now = !flags.sync_history.fetch_not(Ordering::AcqRel);
            eprintln!(
                "[cortex_daemon] Memory history → {}.",
                if now { "on" } else { "off" }
            );
        }
        "mod_sync_rules" => {
            let flags = &app.state::<Modules>().0;
            let now = !flags.sync_rules.fetch_not(Ordering::AcqRel);
            cortex_sync::bootstrapper::RULES_SYNC_ENABLED.store(now, Ordering::Relaxed);
            eprintln!(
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
            eprintln!(
                "[cortex_daemon] Module '{id}' → {}.",
                if now { "on" } else { "off" }
            );
        }
        "build_sync_ext" => {
            // spawn build-only script asynchronously
            std::thread::spawn(|| {
                let _ = std::process::Command::new("bash")
                    .args(["scripts/install_sync_ext.sh", "--build-only"])
                    .status();
            });
            eprintln!("[cortex_daemon] Building sync extension (background)…");
        }
        "install_sync_ext" => {
            // choose VSIX file path using file dialog; if none chosen fallback to marketplace id
            let cfg_mutex = app.state::<DaemonConfigState>().0.clone();
            let mut cfg = cfg_mutex.lock().unwrap();
            let path_opt = FileDialog::new()
                .add_filter("VSIX", &["vsix"])
                .pick_file();
            if let Some(path) = path_opt {
                let s = path.to_string_lossy().to_string();
                cfg.sync_ext_path = Some(s.clone());
                save_config(&cfg);
                install_sync_vsix(&s, &cfg.sync_targets);
            } else if let Some(id) = &cfg.sync_ext_marketplace {
                install_sync_marketplace(id, &cfg.sync_targets);
            } else {
                eprintln!("[cortex_daemon] No sync extension source configured.");
            }
        }
        id if id.starts_with("target_") => {
            let name = &id[7..];
            let cfg_mutex = app.state::<DaemonConfigState>().0.clone();
            let mut cfg = cfg_mutex.lock().unwrap();
            if cfg.sync_targets.contains(&name.to_string()) {
                cfg.sync_targets.retain(|x| x != name);
            } else {
                cfg.sync_targets.push(name.to_string());
            }
            save_config(&cfg);
            eprintln!("[cortex_daemon] sync target list now: {:?}", cfg.sync_targets);
        }
        "settings" => {
            let dir = cortex_sync::config::cortexast_dir();
            if let Err(e) = std::fs::create_dir_all(&dir) {
                eprintln!("[cortex_daemon] Cannot create config dir: {e}");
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
            // Stop our managed proxy child if running.
            if let Some(pc) = app.try_state::<ProxyChild>() {
                let mut lock = pc.0.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(ref mut child) = lock.as_mut() {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                *lock = None;
            }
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
        eprintln!("[cortex_daemon] Menu refresh failed: {e}");
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Entry point
// ─────────────────────────────────────────────────────────────────────────────

fn main() {
    let sync_running: Arc<AtomicBool> = Arc::new(AtomicBool::new(true));
    let exiting_flag: Arc<AtomicBool> = Arc::new(AtomicBool::new(false));
    write_sync_state(true);

    let module_flags: Arc<ModuleFlags> = Arc::new(ModuleFlags::default());
    let daemon_storage: Arc<Mutex<Option<cortex_sync::DaemonHandle>>> =
        Arc::new(Mutex::new(None));
    let proxy_child: Arc<Mutex<Option<std::process::Child>>> = Arc::new(Mutex::new(None));
    let config_state = Arc::new(std::sync::Mutex::new(load_config()));

    let (flag_setup, mods_setup, storage_setup) = (
        sync_running.clone(),
        module_flags.clone(),
        daemon_storage.clone(),
    );
    let heartbeat_flag = sync_running.clone();

    tauri::Builder::default()
        .manage(SyncRunning(sync_running))
        .manage(Modules(module_flags))
        .manage(DaemonGuard(daemon_storage))
        .manage(Exiting(exiting_flag))
        .manage(ProxyChild(proxy_child))
        .manage(DaemonConfigState(config_state.clone()))
        .setup(move |app| {
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);

            let hb_flag = heartbeat_flag.clone();
            std::thread::spawn(move || loop {
                write_sync_state(hb_flag.load(Ordering::Relaxed));
                std::thread::sleep(Duration::from_secs(8));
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
            let init_ide_sub = SubmenuBuilder::new(app, "IDE Sources")
                .text("mod_cursor", "✓  Cursor")
                .text("mod_claude", "✓  Claude Code")
                .text("mod_vscode", "✓  VS Code Copilot")
                .text("mod_windsurf", "✓  Windsurf")
                .text("mod_codex", "✓  Codex CLI")
                .text("mod_droid", "✓  Droid CLI")
                .text("mod_gemini", "✓  Gemini CLI")
                .text("mod_trae", "✓  Trae")
                .text("mod_antigravity", "✓  Antigravity")
                .text("mod_claude_desktop", "✓  Claude Desktop")
                .build()?;

            // sync extension submenu (build/install/targets)
            let targets_sub = {
                let mut t = SubmenuBuilder::new(app, "Targets")
                    .text("target_vscode", "VS Code")
                    .text("target_antigravity", "Antigravity")
                    .text("target_cursor", "Cursor")
                    .text("target_trae", "Trae")
                    .text("target_windsurf", "Windsurf");
                if let Ok(cfg) = app.state::<DaemonConfigState>().0.lock() {
                    for name in &cfg.sync_targets {
                        let id = format!("target_{name}");
                        t = t.text(&id, &toggle_label(name, true));
                    }
                }
                t.build()?
            };
            let sync_ext_sub = SubmenuBuilder::new(app, "Sync Extension")
                .text("build_sync_ext", "Build Sync Extension")
                .text("install_sync_ext", "Install Sync Extension…")
                .separator()
                .item(&targets_sub)
                .build()?;

            let init_menu = MenuBuilder::new(app)
                .text("sync_status", "🟢  Sync Running")
                .separator()
                .text("toggle", "Pause Sync")
                .separator()
                .text("mod_sync_history", "📚  Memory History  ✓")
                .item(&init_ide_sub)
                .separator()
                .item(&sync_ext_sub)
                .separator()
                .text("mod_sync_rules", "🛡  Rules Bootstrap  ✓")
                .separator()
                .text("proxy_status", "🔀  Proxy: Off")
                .text("proxy_toggle", "Start Proxy")
                .separator()
                .text("settings", "⚙  Open Config Folder…")
                .text("launch_on_login", "🔁  Launch on Login")
                .separator()
                .text("quit", "Quit CortexDaemon")
                .build()?;

            TrayIconBuilder::with_id("main")
                .icon(tray_icon)
                .icon_as_template(false)
                .menu(&init_menu)
                .show_menu_on_left_click(true)
                .tooltip("CortexDaemon — Starting…")
                .on_menu_event(on_menu_event)
                .build(app)?;

            // ── Start cortex-sync daemon ───────────────────────────────────
            let storage = storage_setup.clone();
            tauri::async_runtime::spawn(async move {
                match cortex_sync::start_daemon(flag_setup, mods_setup).await {
                    Ok(h) => {
                        eprintln!("[cortex_daemon] Sync daemon started.");
                        write_sync_state(true);
                        if let Ok(mut g) = storage.lock() {
                            *g = Some(h);
                        }
                    }
                    Err(e) => eprintln!("[cortex_daemon] Sync daemon failed: {e:#}"),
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
