#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use cortex_sync::ModuleFlags;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use tauri::{
    AppHandle, Manager,
    menu::{MenuBuilder, SubmenuBuilder},
    tray::TrayIconBuilder,
};

struct SyncRunning(Arc<AtomicBool>);
struct Modules(Arc<ModuleFlags>);
struct DaemonGuard(Arc<Mutex<Option<cortex_sync::DaemonHandle>>>);

fn mod_label(name: &str, enabled: bool) -> String {
    if enabled {
        format!("✓  {name}")
    } else {
        format!("      {name}")
    }
}

fn refresh_tray_menu(app: &AppHandle) -> tauri::Result<()> {
    let running = app.state::<SyncRunning>().0.load(Ordering::Relaxed);
    let flags = app.state::<Modules>().0.clone();
    let status = if running {
        "🟢  Running"
    } else {
        "🔴  Stopped"
    };
    let toggle = if running { "Turn Off" } else { "Turn On" };

    let sub = SubmenuBuilder::new(app, "Sync Modules")
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "mod_cursor",
            mod_label("Cursor", flags.cursor.load(Ordering::Relaxed)),
            true,
            None::<&str>,
        )?)
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "mod_claude",
            mod_label("Claude Code", flags.claude_code.load(Ordering::Relaxed)),
            true,
            None::<&str>,
        )?)
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "mod_vscode",
            mod_label("VS Code Copilot", flags.vscode.load(Ordering::Relaxed)),
            true,
            None::<&str>,
        )?)
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "mod_windsurf",
            mod_label("Windsurf", flags.windsurf.load(Ordering::Relaxed)),
            true,
            None::<&str>,
        )?)
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "mod_codex",
            mod_label("Codex CLI", flags.codex.load(Ordering::Relaxed)),
            true,
            None::<&str>,
        )?)
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "mod_droid",
            mod_label("Droid CLI", flags.droid.load(Ordering::Relaxed)),
            true,
            None::<&str>,
        )?)
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "mod_gemini",
            mod_label("Gemini CLI", flags.gemini.load(Ordering::Relaxed)),
            true,
            None::<&str>,
        )?)
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "mod_trae",
            mod_label("Trae", flags.trae.load(Ordering::Relaxed)),
            true,
            None::<&str>,
        )?)
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "mod_antigravity",
            mod_label("Antigravity", flags.antigravity.load(Ordering::Relaxed)),
            true,
            None::<&str>,
        )?)
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "mod_claude_desktop",
            mod_label(
                "Claude Desktop",
                flags.claude_desktop.load(Ordering::Relaxed),
            ),
            true,
            None::<&str>,
        )?)
        .build()?;

    let menu = MenuBuilder::new(app)
        .text("status", status)
        .separator()
        .text("toggle", toggle)
        .separator()
        .item(&sub)
        .separator()
        .text("settings", "Open Config Folder…")
        .separator()
        .text("quit", "Quit CortexSync")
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

fn on_menu_event(app: &AppHandle, event: tauri::menu::MenuEvent) {
    let id = event.id().as_ref();
    match id {
        "toggle" => {
            let was = app.state::<SyncRunning>().0.fetch_not(Ordering::AcqRel);
            eprintln!(
                "[cortex_sync_desktop] Global sync {}.",
                if !was { "resumed" } else { "paused" }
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
                "[cortex_sync_desktop] Module '{}' → {}.",
                id,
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
        "quit" => {
            if let Some(s) = app.try_state::<SyncRunning>() {
                s.0.store(false, Ordering::SeqCst);
            }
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

fn main() {
    let sync_running: Arc<AtomicBool> = Arc::new(AtomicBool::new(true));
    let module_flags: Arc<ModuleFlags> = Arc::new(ModuleFlags::default());
    let daemon_storage: Arc<Mutex<Option<cortex_sync::DaemonHandle>>> = Arc::new(Mutex::new(None));
    let (flag_setup, mods_setup, storage_setup) = (
        sync_running.clone(),
        module_flags.clone(),
        daemon_storage.clone(),
    );

    tauri::Builder::default()
        .manage(SyncRunning(sync_running))
        .manage(Modules(module_flags))
        .manage(DaemonGuard(daemon_storage))
        .setup(move |app| {
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);

            const ICON_RGBA: &[u8] = &[255u8; 16 * 16 * 4];
            let tray_icon = tauri::image::Image::new(ICON_RGBA, 16, 16);

            let init_sub = SubmenuBuilder::new(app, "Sync Modules")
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
                .text("toggle", "Turn Off")
                .separator()
                .item(&init_sub)
                .separator()
                .text("settings", "Open Config Folder…")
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

            let storage = storage_setup.clone();
            tauri::async_runtime::spawn(async move {
                match cortex_sync::start_daemon(flag_setup, mods_setup).await {
                    Ok(h) => {
                        eprintln!("[cortex_sync_desktop] Daemon started.");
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
        .run(|_, ev| {
            if let tauri::RunEvent::ExitRequested { api, .. } = ev {
                api.prevent_exit();
            }
        });
}
