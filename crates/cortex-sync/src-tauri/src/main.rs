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

// ─────────────────────────────────────────────────────────────────────────────
// App-state wrappers
// ─────────────────────────────────────────────────────────────────────────────

struct SyncRunning(Arc<AtomicBool>);
struct Modules(Arc<ModuleFlags>);
struct DaemonGuard(Arc<Mutex<Option<cortex_sync::DaemonHandle>>>);
struct Exiting(Arc<AtomicBool>);

// ─────────────────────────────────────────────────────────────────────────────
// Helpers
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

// ─────────────────────────────────────────────────────────────────────────────
// LaunchAgent helpers (macOS only)
// ─────────────────────────────────────────────────────────────────────────────

#[cfg(target_os = "macos")]
fn launch_agent_path() -> std::path::PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| std::path::PathBuf::from("."))
        .join("Library")
        .join("LaunchAgents")
        .join("com.cortexsync.desktop.plist")
}

#[cfg(target_os = "macos")]
fn is_launch_on_login() -> bool {
    launch_agent_path().exists()
}

#[cfg(target_os = "macos")]
fn set_launch_on_login(enable: bool) {
    let path = launch_agent_path();

    if enable {
        let exe = std::env::current_exe().unwrap_or_else(|_| "/usr/local/bin/cortex-sync".into());
        let plist = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN"
  "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>com.cortexsync.desktop</string>
    <key>ProgramArguments</key>
    <array>
        <string>{}</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
    <key>KeepAlive</key>
    <false/>
    <key>StandardOutPath</key>
    <string>/tmp/cortex-sync.log</string>
    <key>StandardErrorPath</key>
    <string>/tmp/cortex-sync.err</string>
</dict>
</plist>
"#,
            exe.to_string_lossy()
        );
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Err(e) = std::fs::write(&path, plist) {
            eprintln!("[cortex_sync_desktop] Failed to write LaunchAgent: {e}");
        } else {
            // Tell launchd to load it immediately.
            let _ = std::process::Command::new("launchctl")
                .args(["load", "-w", &path.to_string_lossy()])
                .status();
        }
    } else {
        if path.exists() {
            // Unload first, then delete.
            let _ = std::process::Command::new("launchctl")
                .args(["unload", "-w", &path.to_string_lossy()])
                .status();
            let _ = std::fs::remove_file(&path);
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn is_launch_on_login() -> bool { false }
#[cfg(not(target_os = "macos"))]
fn set_launch_on_login(_enable: bool) {}

// ─────────────────────────────────────────────────────────────────────────────
// Menu construction
// ─────────────────────────────────────────────────────────────────────────────

fn refresh_tray_menu(app: &AppHandle) -> tauri::Result<()> {
    let running = app.state::<SyncRunning>().0.load(Ordering::Relaxed);
    let flags = app.state::<Modules>().0.clone();

    let status = if running { "🟢  Running" } else { "🔴  Paused" };
    let toggle = if running { "Pause Sync" } else { "Resume Sync" };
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
            check_label("Claude Desktop", flags.claude_desktop.load(Ordering::Relaxed)),
            true,
            None::<&str>,
        )?)
        .build()?;

    let menu = MenuBuilder::new(app)
        // ── Status ──────────────────────────────────────────────────────────
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "status",
            status,
            false, // not interactive
            None::<&str>,
        )?)
        .separator()
        // ── Global pause / resume ────────────────────────────────────────────
        .item(&tauri::menu::MenuItem::with_id(
            app, "toggle", toggle, true, None::<&str>,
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
            app, "quit", "Quit CortexSync", true, None::<&str>,
        )?)
        .build()?;

    let tray = app.tray_by_id("main").expect("tray 'main' must exist");
    tray.set_menu(Some(menu))?;
    tray.set_tooltip(Some(if running {
        "CortexSync — Running"
    } else {
        "CortexSync — Paused"
    }))?;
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
                "[cortex_sync_desktop] Global sync {}.",
                if now_running { "resumed" } else { "paused" }
            );
        }
        "mod_sync_history" => {
            let flags = &app.state::<Modules>().0;
            let now = !flags.sync_history.fetch_not(Ordering::AcqRel);
            eprintln!(
                "[cortex_sync_desktop] Memory history → {}.",
                if now { "on" } else { "off" }
            );
        }
        "mod_sync_rules" => {
            let flags = &app.state::<Modules>().0;
            let now = !flags.sync_rules.fetch_not(Ordering::AcqRel);
            // Mirror into the bootstrapper global so adapters see the change.
            cortex_sync::bootstrapper::RULES_SYNC_ENABLED.store(now, Ordering::Relaxed);
            eprintln!(
                "[cortex_sync_desktop] Rules bootstrap → {}.",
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
                "[cortex_sync_desktop] Module '{id}' → {}.",
                if now { "on" } else { "off" }
            );
        }
        "settings" => {
            let dir = cortex_sync::config::cortexast_dir();
            if let Err(e) = std::fs::create_dir_all(&dir) {
                eprintln!("[cortex_sync_desktop] Cannot create config dir: {e}");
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
        eprintln!("[cortex_sync_desktop] Menu refresh failed: {e}");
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
    let daemon_storage: Arc<Mutex<Option<cortex_sync::DaemonHandle>>> = Arc::new(Mutex::new(None));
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
        .setup(move |app| {
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);

            let hb_flag = heartbeat_flag.clone();
            std::thread::spawn(move || loop {
                write_sync_state(hb_flag.load(Ordering::Relaxed));
                std::thread::sleep(Duration::from_secs(8));
            });

            // ── Tray icon ──────────────────────────────────────────────────
            // Load the bundled tray icon.  Falls back to a plain white square
            // if the asset is missing (e.g. first dev checkout before icons
            // are generated).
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

            let init_menu = MenuBuilder::new(app)
                .text("status", "🟢  Running")
                .separator()
                .text("toggle", "Pause Sync")
                .separator()
                .text("mod_sync_history", "📚  Memory History  ✓")
                .item(&init_ide_sub)
                .separator()
                .text("mod_sync_rules", "🛡  Rules Bootstrap  ✓")
                .separator()
                .text("settings", "⚙  Open Config Folder…")
                .text("launch_on_login", "🔁  Launch on Login")
                .separator()
                .text("quit", "Quit CortexSync")
                .build()?;

            TrayIconBuilder::with_id("main")
                .icon(tray_icon)
                .icon_as_template(true)
                .menu(&init_menu)
                .show_menu_on_left_click(true)
                .tooltip("CortexSync — Running")
                .on_menu_event(on_menu_event)
                .build(app)?;

            // ── Start daemon ───────────────────────────────────────────────
            let storage = storage_setup.clone();
            tauri::async_runtime::spawn(async move {
                match cortex_sync::start_daemon(flag_setup, mods_setup).await {
                    Ok(h) => {
                        eprintln!("[cortex_sync_desktop] Daemon started.");
                        write_sync_state(true);
                        if let Ok(mut g) = storage.lock() {
                            *g = Some(h);
                        }
                    }
                    Err(e) => eprintln!("[cortex_sync_desktop] Daemon failed: {e:#}"),
                }
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("Failed to build Tauri app")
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


