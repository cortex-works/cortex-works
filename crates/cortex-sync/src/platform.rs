//! # Platform Path Utilities
//!
//! Central authority for OS-aware storage paths used by every IDE adapter.
//! Add new IDE entries here instead of scattering `#[cfg(target_os)]` blocks
//! across individual adapter files.
//!
//! ## Supported platforms
//!
//! | Platform | App-support base | Notes |
//! |----------|-----------------|-------|
//! | macOS    | `~/Library/Application Support/<App>` | Default for all GUI IDEs |
//! | Linux    | `~/.config/<App>` | Follows XDG Base Directory |
//! | Windows  | `%APPDATA%\<App>` | `APPDATA` env var, falls back to `~\AppData\Roaming` |
//!
//! ## Per-OS Cursor globalStorage path
//!
//! | Platform | Path |
//! |----------|------|
//! | macOS    | `~/Library/Application Support/Cursor/User/globalStorage/state.vscdb` |
//! | Linux    | `~/.config/Cursor/User/globalStorage/state.vscdb` |
//! | Windows  | `%APPDATA%\Cursor\User\globalStorage\state.vscdb` |
//!
//! ## Antigravity brain (platform-independent)
//!
//! Antigravity always stores its brain in `~/.gemini/antigravity/brain/`
//! across all platforms (it is a CLI-first tool, not a GUI app).
//!
//! ## Adding a new IDE
//!
//! 1. Ensure the `IdeApp` variant list covers it.
//! 2. If the IDE follows the standard `appSupportBase/<App>/User/workspaceStorage`
//!    layout, just call `workspace_storage_root(IdeApp::YourIde)`.
//! 3. If it deviates (like Windsurf's lowercase app dir on macOS), override in
//!    `workspace_storage_root`.

use std::path::PathBuf;

use anyhow::{Context, Result, bail};

// ─────────────────────────────────────────────────────────────────────────────
// Known IDE application names (used to build storage paths)
// ─────────────────────────────────────────────────────────────────────────────

/// IDE variant used as a key into OS-specific storage directory maps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdeApp {
    /// VS Code — official Microsoft release (`Code`).
    VsCode,
    /// VS Code Insiders (`Code - Insiders`).
    VsCodeInsiders,
    /// Cursor AI IDE.
    Cursor,
    /// Windsurf by Codeium.
    Windsurf,
    /// Trae IDE by ByteDance.
    Trae,
    /// Antigravity by Google (uses `~/.gemini/...`, not app-support).
    Antigravity,
}

// ─────────────────────────────────────────────────────────────────────────────
// Base directory — OS-specific application data root
// ─────────────────────────────────────────────────────────────────────────────

/// Returns the OS-specific "application support" base directory.
///
/// - macOS  → `~/Library/Application Support`
/// - Linux  → `$XDG_CONFIG_HOME` if set, else `~/.config`
/// - Windows → `%APPDATA%` (`~\AppData\Roaming`)
pub fn app_support_base() -> Result<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let home = dirs::home_dir().context("cannot resolve $HOME")?;
        return Ok(home.join("Library").join("Application Support"));
    }

    #[cfg(target_os = "linux")]
    {
        // Honour XDG_CONFIG_HOME if the user has set it.
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
            let p = PathBuf::from(xdg);
            if p.is_absolute() {
                return Ok(p);
            }
        }
        let home = dirs::home_dir().context("cannot resolve $HOME")?;
        return Ok(home.join(".config"));
    }

    #[cfg(target_os = "windows")]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            return Ok(PathBuf::from(appdata));
        }
        // Fallback: %USERPROFILE%\AppData\Roaming
        let home = dirs::home_dir().context("cannot resolve %USERPROFILE%")?;
        return Ok(home.join("AppData").join("Roaming"));
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let home = dirs::home_dir().context("cannot resolve $HOME")?;
        Ok(home.join(".config"))
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Per-IDE app directory name
// ─────────────────────────────────────────────────────────────────────────────

/// Returns the application directory name for a given IDE under
/// `app_support_base()`.  Handles cases where the name differs per OS
/// (e.g. Windsurf uses lowercase `windsurf` on macOS/Linux but `Windsurf` on
/// Windows because the Windows installer writes a differently-cased folder).
fn app_dir_name(ide: IdeApp) -> &'static str {
    match ide {
        IdeApp::VsCode => "Code",
        IdeApp::VsCodeInsiders => "Code - Insiders",
        IdeApp::Cursor => "Cursor",
        // Windsurf installer writes lowercase on macOS/Linux, title-case on Windows.
        #[cfg(target_os = "windows")]
        IdeApp::Windsurf => "Windsurf",
        #[cfg(not(target_os = "windows"))]
        IdeApp::Windsurf => "windsurf",
        IdeApp::Trae => "Trae",
        IdeApp::Antigravity => unreachable!("Antigravity does not use app_support_base()"),
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// workspaceStorage root
// ─────────────────────────────────────────────────────────────────────────────

/// Returns `<app_support_base>/<App>/User/workspaceStorage` for the given IDE.
///
/// # OS paths
///
/// | IDE | macOS | Linux | Windows |
/// |-----|-------|-------|---------|
/// | VS Code | `~/Library/Application Support/Code/User/workspaceStorage` | `~/.config/Code/User/workspaceStorage` | `%APPDATA%\Code\User\workspaceStorage` |
/// | Windsurf | `~/Library/Application Support/windsurf/User/workspaceStorage` | `~/.config/windsurf/User/workspaceStorage` | `%APPDATA%\Windsurf\User\workspaceStorage` |
/// | Trae | `~/Library/Application Support/Trae/User/workspaceStorage` | `~/.config/Trae/User/workspaceStorage` | `%APPDATA%\Trae\User\workspaceStorage` |
/// | Cursor | `~/Library/Application Support/Cursor/User/workspaceStorage` | `~/.config/Cursor/User/workspaceStorage` | `%APPDATA%\Cursor\User\workspaceStorage` |
pub fn workspace_storage_root(ide: IdeApp) -> Result<PathBuf> {
    if ide == IdeApp::Antigravity {
        bail!("Antigravity does not use workspaceStorage — use antigravity_brain_root() instead");
    }
    let base = app_support_base()?;
    Ok(base
        .join(app_dir_name(ide))
        .join("User")
        .join("workspaceStorage"))
}

// ─────────────────────────────────────────────────────────────────────────────
// globalStorage root
// ─────────────────────────────────────────────────────────────────────────────

/// Returns `<app_support_base>/<App>/User/globalStorage` for the given IDE.
pub fn global_storage_root(ide: IdeApp) -> Result<PathBuf> {
    if ide == IdeApp::Antigravity {
        bail!("Antigravity does not use globalStorage — use antigravity_brain_root() instead");
    }
    let base = app_support_base()?;
    Ok(base
        .join(app_dir_name(ide))
        .join("User")
        .join("globalStorage"))
}

// ─────────────────────────────────────────────────────────────────────────────
// Cursor — globalStorage SQLite database
// ─────────────────────────────────────────────────────────────────────────────

/// Returns the path to Cursor's `state.vscdb` SQLite database, or `None` if
/// the file does not exist on this machine.
///
/// | OS | Path |
/// |----|------|
/// | macOS | `~/Library/Application Support/Cursor/User/globalStorage/state.vscdb` |
/// | Linux | `~/.config/Cursor/User/globalStorage/state.vscdb` |
/// | Windows | `%APPDATA%\Cursor\User\globalStorage\state.vscdb` |
pub fn cursor_global_storage_db() -> Option<PathBuf> {
    let path = global_storage_root(IdeApp::Cursor)
        .ok()?
        .join("state.vscdb");
    if path.exists() { Some(path) } else { None }
}

// ─────────────────────────────────────────────────────────────────────────────
// Antigravity — brain directory (platform-independent)
// ─────────────────────────────────────────────────────────────────────────────

/// Returns `~/.gemini/antigravity/brain` — the directory containing one
/// sub-directory per Antigravity chat session.
///
/// This path is the same on all platforms because Antigravity is a CLI-first
/// tool that always writes to the user's home directory.
pub fn antigravity_brain_root() -> Result<PathBuf> {
    let home = dirs::home_dir().context("cannot resolve $HOME")?;
    Ok(home.join(".gemini").join("antigravity").join("brain"))
}

// ─────────────────────────────────────────────────────────────────────────────
// Tests
// ─────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_support_base_is_absolute() {
        let base = app_support_base().expect("should resolve on CI");
        assert!(
            base.is_absolute(),
            "app_support_base must be absolute, got: {:?}",
            base
        );
    }

    #[test]
    fn workspace_storage_root_contains_user() {
        let root = workspace_storage_root(IdeApp::VsCode).unwrap();
        let s = root.to_string_lossy();
        assert!(s.contains("User"), "expected 'User' in path, got: {s}");
        assert!(
            s.contains("workspaceStorage"),
            "expected 'workspaceStorage' in path, got: {s}"
        );
    }

    #[test]
    fn antigravity_brain_root_contains_gemini() {
        let root = antigravity_brain_root().unwrap();
        let s = root.to_string_lossy();
        assert!(
            s.contains(".gemini"),
            "expected '.gemini' in path, got: {s}"
        );
    }

    #[test]
    fn global_storage_root_contains_global() {
        let root = global_storage_root(IdeApp::Cursor).unwrap();
        let s = root.to_string_lossy();
        assert!(
            s.contains("globalStorage"),
            "expected 'globalStorage' in path, got: {s}"
        );
    }
}
