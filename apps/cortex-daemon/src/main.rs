#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use cortex_sync::ModuleFlags;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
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

/// Tracks a cortex-proxy child process spawned by this tray app.
/// None = proxy not managed here (may still be running embedded in cortex-mcp).
struct ProxyChild(Arc<Mutex<Option<std::process::Child>>>);
struct SyncExtSettingsState(Arc<Mutex<SyncExtSettings>>);

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum SyncExtSourceKind {
    MarketplacePath,
    LocalBuildPath,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct SyncExtSettings {
    active_source: SyncExtSourceKind,
    marketplace_path: Option<String>,
    local_build_path: Option<String>,
    selected_ide_ids: Vec<String>,
}

impl Default for SyncExtSettings {
    fn default() -> Self {
        Self {
            active_source: SyncExtSourceKind::LocalBuildPath,
            marketplace_path: None,
            local_build_path: Some(default_sync_ext_codebase_path().display().to_string()),
            selected_ide_ids: vec!["vscode".to_string()],
        }
    }
}

impl SyncExtSettings {
    fn selected_target_ids(&self) -> Vec<&'static str> {
        SYNC_EXT_IDES
            .iter()
            .filter_map(|(id, _)| self.is_target_enabled(id).then_some(*id))
            .collect()
    }

    fn is_target_enabled(&self, ide_id: &str) -> bool {
        self.selected_ide_ids.iter().any(|value| value == ide_id)
    }

    fn toggle_target(&mut self, ide_id: &str) {
        if let Some(index) = self.selected_ide_ids.iter().position(|value| value == ide_id) {
            self.selected_ide_ids.remove(index);
        } else {
            self.selected_ide_ids.push(ide_id.to_string());
            self.selected_ide_ids.sort();
        }
    }

    fn active_source_path(&self) -> Option<&str> {
        match self.active_source {
            SyncExtSourceKind::MarketplacePath => self.marketplace_path.as_deref(),
            SyncExtSourceKind::LocalBuildPath => self.local_build_path.as_deref(),
        }
    }

    fn set_path(&mut self, source_kind: SyncExtSourceKind, path: String) {
        match source_kind {
            SyncExtSourceKind::MarketplacePath => self.marketplace_path = Some(path),
            SyncExtSourceKind::LocalBuildPath => self.local_build_path = Some(path),
        }
    }
}

const SYNC_EXT_IDES: [(&str, &str); 5] = [
    ("vscode", "VSCode"),
    ("antigravity", "Antigravity"),
    ("cursor", "Cursor"),
    ("trae", "Trae"),
    ("windsurf", "Windsurf"),
];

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

// ─────────────────────────────────────────────────────────────────────────────
// Helpers — sync extension build/install
// ─────────────────────────────────────────────────────────────────────────────

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

fn default_sync_ext_codebase_path() -> PathBuf {
    repo_root().join("apps").join("cortex-sync-ext")
}

fn sync_ext_settings_path() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".cortexast")
        .join("sync_extension_install.json")
}

fn load_sync_ext_settings() -> SyncExtSettings {
    let path = sync_ext_settings_path();
    let Some(raw) = fs::read_to_string(path).ok() else {
        return SyncExtSettings::default();
    };

    serde_json::from_str::<SyncExtSettings>(&raw).unwrap_or_else(|_| SyncExtSettings::default())
}

fn save_sync_ext_settings(settings: &SyncExtSettings) {
    let path = sync_ext_settings_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(body) = serde_json::to_string_pretty(settings) {
        let _ = fs::write(path, body);
    }
}

fn sync_ext_source_label(kind: &SyncExtSourceKind) -> &'static str {
    match kind {
        SyncExtSourceKind::MarketplacePath => "Marketplace Path",
        SyncExtSourceKind::LocalBuildPath => "Local Build Path",
    }
}

fn short_path_label(path: Option<&str>) -> String {
    match path {
        Some(value) if !value.trim().is_empty() => {
            let path = Path::new(value);
            let leaf = path
                .file_name()
                .map(|value| value.to_string_lossy().to_string())
                .unwrap_or_else(|| value.to_string());
            format!("Path: {leaf}")
        }
        _ => "Path: not set".to_string(),
    }
}

fn normalize_existing_path(input: &str) -> Option<PathBuf> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }

    let expanded = if trimmed == "~" {
        dirs::home_dir()? 
    } else if let Some(rest) = trimmed.strip_prefix("~/") {
        dirs::home_dir()?.join(rest)
    } else {
        PathBuf::from(trimmed)
    };

    if expanded.exists() {
        fs::canonicalize(expanded).ok().or(Some(PathBuf::from(trimmed)))
    } else {
        None
    }
}

fn prompt_sync_ext_path(source_kind: &SyncExtSourceKind, current: Option<&str>) -> Option<String> {
    let default_value = current
        .map(|value| value.to_string())
        .unwrap_or_else(|| match source_kind {
            SyncExtSourceKind::MarketplacePath => String::new(),
            SyncExtSourceKind::LocalBuildPath => {
                default_sync_ext_codebase_path().display().to_string()
            }
        });
    let title = match source_kind {
        SyncExtSourceKind::MarketplacePath => "Set Sync Extension Marketplace Path",
        SyncExtSourceKind::LocalBuildPath => "Set Sync Extension Local Build Path",
    };
    let prompt = match source_kind {
        SyncExtSourceKind::MarketplacePath => {
            "Enter the unpacked cortex-sync-ext directory from a marketplace install"
        }
        SyncExtSourceKind::LocalBuildPath => {
            "Enter the local cortex-sync-ext source/build directory to inject into IDEs"
        }
    };

    let input = prompt_user_input(title, prompt, &default_value)?;
    let Some(path) = normalize_existing_path(&input) else {
        eprintln!("[cortex_daemon] Sync extension path does not exist: {}", input.trim());
        return None;
    };
    if !path.is_dir() {
        eprintln!(
            "[cortex_daemon] Sync extension path must be a directory, got: {}",
            path.display()
        );
        return None;
    }

    Some(path.display().to_string())
}

#[cfg(target_os = "macos")]
fn escape_applescript(input: &str) -> String {
    input.replace('\\', "\\\\").replace('"', "\\\"")
}

fn prompt_user_input(title: &str, prompt: &str, default_value: &str) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let script = format!(
            "text returned of (display dialog \"{}\" with title \"{}\" default answer \"{}\" buttons {{\"Cancel\", \"Save\"}} default button \"Save\")",
            escape_applescript(prompt),
            escape_applescript(title),
            escape_applescript(default_value),
        );
        let output = Command::new("osascript").arg("-e").arg(script).output().ok()?;
        if !output.status.success() {
            return None;
        }
        let value = String::from_utf8_lossy(&output.stdout).trim().to_string();
        return (!value.is_empty()).then_some(value);
    }

    #[cfg(target_os = "windows")]
    {
        let command = format!(
            "Add-Type -AssemblyName Microsoft.VisualBasic; [Microsoft.VisualBasic.Interaction]::InputBox('{prompt}','{title}','{default_value}')"
        );
        let output = Command::new("powershell")
            .args(["-NoProfile", "-Command", &command])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let value = String::from_utf8_lossy(&output.stdout).trim().to_string();
        return (!value.is_empty()).then_some(value);
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let output = Command::new("zenity")
            .args([
                "--entry",
                "--title",
                title,
                "--text",
                prompt,
                "--entry-text",
                default_value,
            ])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let value = String::from_utf8_lossy(&output.stdout).trim().to_string();
        return (!value.is_empty()).then_some(value);
    }

    #[allow(unreachable_code)]
    None
}

fn sync_ext_target_dir(ide_id: &str) -> Option<PathBuf> {
    let home = dirs::home_dir()?;
    match ide_id {
        "vscode" => Some(home.join(".vscode").join("extensions")),
        "antigravity" => Some(home.join(".antigravity").join("extensions")),
        "cursor" => Some(home.join(".cursor").join("extensions")),
        "trae" => Some(home.join(".trae").join("extensions")),
        "windsurf" => Some(home.join(".windsurf").join("extensions")),
        _ => None,
    }
}

fn sync_ext_install_dir_name(source_dir: &Path) -> String {
    let package_path = source_dir.join("package.json");
    let Ok(raw) = fs::read_to_string(package_path) else {
        return source_dir
            .file_name()
            .map(|value| value.to_string_lossy().to_string())
            .unwrap_or_else(|| "cortex-sync-ext".to_string());
    };
    let Ok(package_json) = serde_json::from_str::<Value>(&raw) else {
        return source_dir
            .file_name()
            .map(|value| value.to_string_lossy().to_string())
            .unwrap_or_else(|| "cortex-sync-ext".to_string());
    };

    let publisher = package_json
        .get("publisher")
        .and_then(Value::as_str)
        .unwrap_or("Hero");
    let name = package_json
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("cortex-sync-extension");
    let version = package_json
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or("dev");

    format!("{publisher}.{name}-{version}")
}

fn remove_prior_sync_ext_versions(target_root: &Path, install_dir_name: &str) {
    let prefix = install_dir_name
        .rsplit_once('-')
        .map(|(prefix, _)| format!("{prefix}-"))
        .unwrap_or_else(|| install_dir_name.to_string());
    let Ok(entries) = fs::read_dir(target_root) else {
        return;
    };

    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name == install_dir_name || name.starts_with(&prefix) {
            let path = entry.path();
            if path.is_dir() {
                let _ = fs::remove_dir_all(path);
            } else {
                let _ = fs::remove_file(path);
            }
        }
    }
}

fn should_skip_sync_ext_copy(name: &str) -> bool {
    matches!(
        name,
        ".git"
            | ".github"
            | ".vscode"
            | "node_modules"
            | "target"
            | "release.sh"
            | "install-local.sh"
            | "package-lock.json"
    ) || name.ends_with(".vsix")
}

fn copy_sync_ext_tree(source: &Path, target: &Path) -> std::io::Result<()> {
    fs::create_dir_all(target)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if should_skip_sync_ext_copy(&name_str) {
            continue;
        }

        let source_path = entry.path();
        let target_path = target.join(name);
        if file_type.is_dir() {
            copy_sync_ext_tree(&source_path, &target_path)?;
        } else if file_type.is_file() {
            if let Some(parent) = target_path.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(source_path, target_path)?;
        }
    }

    Ok(())
}

// ─────────────────────────────────────────────────────────────────────────────
// Notification helper
// ─────────────────────────────────────────────────────────────────────────────

fn notify(title: &str, message: &str) {
    eprintln!("[cortex_daemon] {title}: {message}");
    #[cfg(target_os = "macos")]
    {
        let script = format!(
            "display notification \"{}\" with title \"CortexDaemon\" subtitle \"{}\"",
            message.replace('\\', "\\\\").replace('"', "\\\""),
            title.replace('\\', "\\\\").replace('"', "\\\""),
        );
        let _ = Command::new("osascript").arg("-e").arg(script).status();
    }
    #[cfg(target_os = "windows")]
    {
        // Windows toast via PowerShell
        let cmd = format!(
            "[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null; \
             $xml = [Windows.UI.Notifications.ToastNotificationManager]::GetTemplateContent([Windows.UI.Notifications.ToastTemplateType]::ToastText02); \
             $xml.GetElementsByTagName('text')[0].AppendChild($xml.CreateTextNode('{title}')) | Out-Null; \
             $xml.GetElementsByTagName('text')[1].AppendChild($xml.CreateTextNode('{message}')) | Out-Null; \
             $toast = [Windows.UI.Notifications.ToastNotification]::new($xml); \
             [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('CortexDaemon').Show($toast)"
        );
        let _ = Command::new("powershell")
            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &cmd])
            .spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = Command::new("notify-send")
            .arg(format!("CortexDaemon — {title}"))
            .arg(message)
            .spawn();
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// IDE CLI lookup
// ─────────────────────────────────────────────────────────────────────────────

fn ide_cli_candidates(ide_id: &str) -> Vec<PathBuf> {
    let mut candidates = vec![];
    let cmd_name = match ide_id {
        "vscode"      => "code",
        "cursor"      => "cursor",
        "windsurf"    => "windsurf",
        "trae"        => "trae",
        "antigravity" => "antigravity",
        _             => return candidates,
    };
    // 1. PATH
    if let Ok(out) = Command::new("which").arg(cmd_name).output() {
        if out.status.success() {
            let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !p.is_empty() {
                candidates.push(PathBuf::from(p));
            }
        }
    }
    // 2. macOS .app bundle hard-paths
    #[cfg(target_os = "macos")]
    {
        let app_bin: Option<&str> = match ide_id {
            "vscode"      => Some("/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code"),
            "cursor"      => Some("/Applications/Cursor.app/Contents/Resources/app/bin/cursor"),
            "windsurf"    => Some("/Applications/Windsurf.app/Contents/Resources/app/bin/windsurf"),
            "trae"        => Some("/Applications/Trae.app/Contents/Resources/app/bin/trae"),
            "antigravity" => Some("/Applications/Antigravity.app/Contents/Resources/app/bin/antigravity"),
            _             => None,
        };
        if let Some(p) = app_bin {
            let p = PathBuf::from(p);
            if p.exists() {
                candidates.push(p);
            }
        }
    }
    candidates
}

fn find_latest_vsix_in_dir(dir: &Path) -> Option<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return None;
    };
    let mut vsix_files: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("vsix"))
        .map(|e| e.path())
        .collect();
    vsix_files.sort_by(|a, b| {
        let ta = fs::metadata(a).and_then(|m| m.modified()).ok();
        let tb = fs::metadata(b).and_then(|m| m.modified()).ok();
        tb.cmp(&ta)
    });
    vsix_files.into_iter().next()
}

// ─────────────────────────────────────────────────────────────────────────────
// Install & Build
// ─────────────────────────────────────────────────────────────────────────────

fn install_sync_ext(settings: SyncExtSettings) {
    let selected_ids = settings.selected_target_ids();
    if selected_ids.is_empty() {
        notify("Install Cancelled", "No IDE targets selected.");
        return;
    }

    let source_dir = match settings.active_source_path().and_then(normalize_existing_path) {
        Some(p) if p.is_dir() => p,
        Some(p) => {
            notify("Install Failed", &format!("Source is not a directory: {}", p.display()));
            return;
        }
        None => {
            notify("Install Failed", "Source path is not configured or does not exist. Use Sync Extension → Source → Set path first.");
            return;
        }
    };

    // Try to find a pre-built VSIX in the source dir.
    let vsix_path = find_latest_vsix_in_dir(&source_dir);

    let total = selected_ids.len();
    notify("Install Starting", &format!("Installing into {total} IDE(s)…"));

    let mut success_count = 0_usize;
    for ide_id in &selected_ids {
        let display_name = SYNC_EXT_IDES
            .iter()
            .find(|(id, _)| id == ide_id)
            .map(|(_, name)| *name)
            .unwrap_or(ide_id);

        let mut installed = false;

        // ── Strategy 1: IDE CLI + VSIX (most reliable) ────────────────────
        if let Some(ref vsix) = vsix_path {
            let vsix_str = vsix.to_string_lossy().to_string();
            for cli in ide_cli_candidates(ide_id) {
                match Command::new(&cli)
                    .args(["--install-extension", &vsix_str, "--force"])
                    .output()
                {
                    Ok(out) if out.status.success() => {
                        installed = true;
                        success_count += 1;
                        eprintln!(
                            "[cortex_daemon] Installed into {display_name} via CLI ({}): {vsix_str}",
                            cli.display()
                        );
                        break;
                    }
                    Ok(out) => {
                        eprintln!(
                            "[cortex_daemon] CLI install attempt for {display_name} failed: {}",
                            String::from_utf8_lossy(&out.stderr).trim()
                        );
                    }
                    Err(e) => {
                        eprintln!("[cortex_daemon] Cannot invoke CLI for {display_name}: {e}");
                    }
                }
            }
        }

        // ── Strategy 2: Direct folder copy ────────────────────────────────
        if !installed {
            if let Some(target_root) = sync_ext_target_dir(ide_id) {
                match fs::create_dir_all(&target_root) {
                    Ok(()) => {
                        let dir_name = sync_ext_install_dir_name(&source_dir);
                        remove_prior_sync_ext_versions(&target_root, &dir_name);
                        let target_dir = target_root.join(&dir_name);
                        match copy_sync_ext_tree(&source_dir, &target_dir) {
                            Ok(()) => {
                                installed = true;
                                success_count += 1;
                                eprintln!(
                                    "[cortex_daemon] Installed into {display_name} via direct copy: {}",
                                    target_dir.display()
                                );
                            }
                            Err(e) => {
                                eprintln!("[cortex_daemon] Direct copy failed for {display_name}: {e}");
                            }
                        }
                    }
                    Err(e) => {
                        eprintln!("[cortex_daemon] Cannot create extensions directory for {display_name}: {e}");
                    }
                }
            } else {
                eprintln!("[cortex_daemon] No known extensions path for IDE: {ide_id}");
            }
        }

        if !installed {
            eprintln!("[cortex_daemon] All install strategies failed for {display_name}.");
        }
    }

    if success_count == total {
        notify(
            "Install Complete",
            &format!("Installed into all {total} IDE(s). Reload the IDE window to activate."),
        );
    } else if success_count > 0 {
        notify(
            "Install Partial",
            &format!("{success_count}/{total} IDEs updated. Some targets failed — check IDE CLI is in PATH."),
        );
    } else {
        notify(
            "Install Failed",
            "Could not install into any IDE. Build a VSIX first (Sync Extension → Build), then try again.",
        );
    }
}

/// Opens Terminal.app (macOS) with the build command so the user sees npm output.
/// Falls back to running npm silently with a completion notification on other OSes.
fn spawn_sync_ext_build(source_dir: PathBuf) {
    notify("Build Starting", &format!("Building cortex-sync-ext from {}", source_dir.display()));
    std::thread::spawn(move || {
        #[cfg(target_os = "macos")]
        {
            // Write the shell commands to a temp script so we avoid escaping hell.
            let tmp = format!("/tmp/cortex_build_{}.sh", std::process::id());
            let script_body = format!(
                "#!/usr/bin/env bash\nset -e\ncd '{dir}'\nnpm install\nnpm run build\nosascript -e 'display notification \"Build complete!\" with title \"CortexDaemon\" subtitle \"cortex-sync-ext\"'\necho '✅  Build complete — VSIX is in {dir}'\n",
                dir = source_dir.display()
            );
            if fs::write(&tmp, &script_body).is_ok() {
                let _ = Command::new("chmod").arg("+x").arg(&tmp).status();
                let applescript = format!(
                    "tell application \"Terminal\"\n    activate\n    do script \"{}\"\nend tell",
                    tmp
                );
                let result = Command::new("osascript").arg("-e").arg(&applescript).status();
                if result.map(|s| s.success()).unwrap_or(false) {
                    return; // Terminal window opened — script will send its own notification
                }
            }
            // Fallback: run silently if Terminal open failed
            let ok = Command::new("npm")
                .arg("run")
                .arg("build")
                .current_dir(&source_dir)
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if ok {
                notify("Build Complete", "cortex-sync-ext built successfully!");
            } else {
                notify("Build Failed", "npm run build failed. Run 'npm install' in cortex-sync-ext first.");
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let ok = Command::new("npm")
                .arg("run")
                .arg("build")
                .current_dir(&source_dir)
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if ok {
                notify("Build Complete", "cortex-sync-ext built successfully!");
            } else {
                notify("Build Failed", "npm run build failed.");
            }
        }
    });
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
    let sync_ext_settings = app
        .state::<SyncExtSettingsState>()
        .0
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clone();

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

    let sync_ext_targets_sub = SubmenuBuilder::new(app, "Sync Ext Target IDEs")
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "sync_ext_target_vscode",
            check_label("VSCode", sync_ext_settings.is_target_enabled("vscode")),
            true,
            None::<&str>,
        )?)
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "sync_ext_target_antigravity",
            check_label(
                "Antigravity",
                sync_ext_settings.is_target_enabled("antigravity"),
            ),
            true,
            None::<&str>,
        )?)
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "sync_ext_target_cursor",
            check_label("Cursor", sync_ext_settings.is_target_enabled("cursor")),
            true,
            None::<&str>,
        )?)
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "sync_ext_target_trae",
            check_label("Trae", sync_ext_settings.is_target_enabled("trae")),
            true,
            None::<&str>,
        )?)
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "sync_ext_target_windsurf",
            check_label("Windsurf", sync_ext_settings.is_target_enabled("windsurf")),
            true,
            None::<&str>,
        )?)
        .build()?;

    let sync_ext_source_sub = SubmenuBuilder::new(app, "Sync Ext Source")
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "sync_ext_source_local",
            check_label(
                "Local Build Path",
                sync_ext_settings.active_source == SyncExtSourceKind::LocalBuildPath,
            ),
            true,
            None::<&str>,
        )?)
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "sync_ext_source_marketplace",
            check_label(
                "Marketplace Path",
                sync_ext_settings.active_source == SyncExtSourceKind::MarketplacePath,
            ),
            true,
            None::<&str>,
        )?)
        .separator()
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "sync_ext_set_local_path",
            "Set Local Build Path…",
            true,
            None::<&str>,
        )?)
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "sync_ext_set_marketplace_path",
            "Set Marketplace Path…",
            true,
            None::<&str>,
        )?)
        .build()?;

    let sync_ext_sub = SubmenuBuilder::new(app, "Sync Extension")
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "sync_ext_status",
            format!(
                "Source: {}",
                sync_ext_source_label(&sync_ext_settings.active_source)
            ),
            false,
            None::<&str>,
        )?)
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "sync_ext_path_status",
            short_path_label(sync_ext_settings.active_source_path()),
            false,
            None::<&str>,
        )?)
        .separator()
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "sync_ext_build",
            "Build cortex-sync-ext",
            true,
            None::<&str>,
        )?)
        .item(&tauri::menu::MenuItem::with_id(
            app,
            "sync_ext_install",
            "Install into Selected IDEs",
            true,
            None::<&str>,
        )?)
        .item(&sync_ext_source_sub)
        .item(&sync_ext_targets_sub)
        .build()?;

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
        .item(&sync_ext_sub)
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
        "sync_ext_build" => {
            let settings = app
                .state::<SyncExtSettingsState>()
                .0
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .clone();
            let source = settings
                .local_build_path
                .as_deref()
                .map(PathBuf::from)
                .unwrap_or_else(default_sync_ext_codebase_path);
            spawn_sync_ext_build(source);
        }
        "sync_ext_install" => {
            let settings = app
                .state::<SyncExtSettingsState>()
                .0
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .clone();
            std::thread::spawn(move || install_sync_ext(settings));
        }
        "sync_ext_source_local" | "sync_ext_source_marketplace" => {
            let settings_state = app.state::<SyncExtSettingsState>().0.clone();
            let mut settings = settings_state.lock().unwrap_or_else(|error| error.into_inner());
            settings.active_source = if id == "sync_ext_source_local" {
                SyncExtSourceKind::LocalBuildPath
            } else {
                SyncExtSourceKind::MarketplacePath
            };
            save_sync_ext_settings(&settings);
        }
        "sync_ext_set_local_path" | "sync_ext_set_marketplace_path" => {
            let source_kind = if id == "sync_ext_set_local_path" {
                SyncExtSourceKind::LocalBuildPath
            } else {
                SyncExtSourceKind::MarketplacePath
            };
            let settings_state = app.state::<SyncExtSettingsState>().0.clone();
            let mut settings = settings_state.lock().unwrap_or_else(|error| error.into_inner());
            if let Some(path) = prompt_sync_ext_path(
                &source_kind,
                match source_kind {
                    SyncExtSourceKind::MarketplacePath => settings.marketplace_path.as_deref(),
                    SyncExtSourceKind::LocalBuildPath => settings.local_build_path.as_deref(),
                },
            ) {
                settings.set_path(source_kind.clone(), path.clone());
                settings.active_source = source_kind;
                save_sync_ext_settings(&settings);
                eprintln!("[cortex_daemon] Sync extension path saved: {path}");
            }
        }
        id if id.starts_with("sync_ext_target_") => {
            let Some(ide_id) = id.strip_prefix("sync_ext_target_") else {
                return;
            };
            let settings_state = app.state::<SyncExtSettingsState>().0.clone();
            let mut settings = settings_state.lock().unwrap_or_else(|error| error.into_inner());
            settings.toggle_target(ide_id);
            save_sync_ext_settings(&settings);
            eprintln!(
                "[cortex_daemon] Sync extension target '{ide_id}' → {}.",
                if settings.is_target_enabled(ide_id) {
                    "on"
                } else {
                    "off"
                }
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
    let sync_ext_settings = Arc::new(Mutex::new(load_sync_ext_settings()));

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
        .manage(SyncExtSettingsState(sync_ext_settings))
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
