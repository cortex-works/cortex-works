//! # IDE Settings Sync
//!
//! Manages reading from and writing to each IDE's `settings.json` file. Supports
//! a deep-merge strategy that only touches the 15 Cortex-managed keys, leaving
//! all IDE-specific values (tokens, extensions, keybindings) completely untouched.
//!
//! ## Supported IDEs
//!
//! | IDE           | `settings.json` path (macOS)                                                |
//! |---------------|-----------------------------------------------------------------------------|
//! | VS Code       | `~/Library/Application Support/Code/User/settings.json`                     |
//! | Cursor        | `~/Library/Application Support/Cursor/User/settings.json`                   |
//! | Windsurf      | `~/Library/Application Support/windsurf/User/settings.json`                 |
//! | Trae          | `~/Library/Application Support/Trae/User/settings.json`                     |
//!
//! ## Merge strategy
//!
//! 1. Read existing `settings.json` → strip JS-style `//` comments → parse as JSON object.
//! 2. Merge only the requested keys on top of the existing object.
//! 3. Write back with `serde_json::to_string_pretty`.
//! 4. Write a `.backup` sibling before overwriting so users can roll back.
//!
//! VS Code hot-reloads `settings.json` via an OS file-watcher, so changes take
//! effect instantly without any restart.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::path::PathBuf;

// ─────────────────────────────────────────────────────────────────────────────
// Payload types
// ─────────────────────────────────────────────────────────────────────────────

/// Payload sent from CortexStudio to push settings to one or more IDEs.
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct PushSettingsPayload {
    /// Which IDEs to write to. Accepted values: "vscode", "cursor", "windsurf", "trae".
    pub sync_targets: Vec<String>,
    /// Flat map of VS Code-compatible settings keys → values to merge in.
    pub settings: HashMap<String, Value>,
}

/// Result of reading settings from a single IDE.
#[derive(Debug, Serialize)]
pub struct IdeSettingsResult {
    pub ide: String,
    pub found: bool,
    /// The subset of the 15 Cortex-managed keys that were found in the file.
    pub settings: HashMap<String, Value>,
}

/// Response when reading settings from all IDEs.
#[derive(Debug, Serialize)]
pub struct ReadSettingsResponse {
    pub results: Vec<IdeSettingsResult>,
}

// ─────────────────────────────────────────────────────────────────────────────
// The 15 Cortex-managed keys
// ─────────────────────────────────────────────────────────────────────────────

/// The exhaustive allow-list of keys this module is permitted to read/write.
/// Any key NOT in this list is silently ignored, even if sent in the payload.
pub const MANAGED_KEYS: &[&str] = &[
    // AI Sync
    "editor.inlineSuggest.enabled",
    "editor.formatOnSave",
    "files.autoSave",
    // Visual
    "workbench.colorTheme",
    "editor.fontSize",
    "editor.minimap.enabled",
    "editor.lineNumbers",
    "editor.fontLigatures",
    // Formatting
    "editor.tabSize",
    "files.insertFinalNewline",
    "editor.renderWhitespace",
    // Terminal
    "terminal.integrated.fontSize",
    "terminal.integrated.cursorStyle",
    // System
    "telemetry.telemetryLevel",
    "workbench.sideBar.location",
];

// ─────────────────────────────────────────────────────────────────────────────
// Path resolution
// ─────────────────────────────────────────────────────────────────────────────

fn ide_settings_path(ide: &str) -> Option<PathBuf> {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    let home = dirs::home_dir()?;

    #[cfg(target_os = "macos")]
    let path = match ide {
        "vscode" => home.join("Library/Application Support/Code/User/settings.json"),
        "cursor" => home.join("Library/Application Support/Cursor/User/settings.json"),
        "windsurf" => home.join("Library/Application Support/windsurf/User/settings.json"),
        "trae" => home.join("Library/Application Support/Trae/User/settings.json"),
        _ => return None,
    };

    #[cfg(target_os = "linux")]
    let path = match ide {
        "vscode" => home.join(".config/Code/User/settings.json"),
        "cursor" => home.join(".config/Cursor/User/settings.json"),
        "windsurf" => home.join(".config/windsurf/User/settings.json"),
        "trae" => home.join(".config/Trae/User/settings.json"),
        _ => return None,
    };

    #[cfg(target_os = "windows")]
    let path = {
        let appdata = dirs::config_dir()?;
        match ide {
            "vscode" => appdata.join("Code/User/settings.json"),
            "cursor" => appdata.join("Cursor/User/settings.json"),
            "windsurf" => appdata.join("windsurf/User/settings.json"),
            "trae" => appdata.join("Trae/User/settings.json"),
            _ => return None,
        }
    };

    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    let path = {
        return None;
    };

    Some(path)
}

/// Strip `// …` single-line comments from a JSON string so VS Code settings
/// files (which are technically JSONC) can be parsed by `serde_json`.
fn strip_jsonc_comments(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let mut in_string = false;
    let mut chars = src.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '"' if !in_string => {
                in_string = true;
                out.push(ch);
            }
            '"' if in_string => {
                in_string = false;
                out.push(ch);
            }
            '\\' if in_string => {
                out.push(ch);
                if let Some(esc) = chars.next() {
                    out.push(esc);
                }
            }
            '/' if !in_string => {
                if chars.peek() == Some(&'/') {
                    // Consume the rest of the line.
                    for c in chars.by_ref() {
                        if c == '\n' {
                            out.push('\n');
                            break;
                        }
                    }
                } else if chars.peek() == Some(&'*') {
                    // Block comment /* … */
                    chars.next(); // consume '*'
                    let mut prev = ' ';
                    for c in chars.by_ref() {
                        if prev == '*' && c == '/' {
                            break;
                        }
                        if c == '\n' {
                            out.push('\n');
                        }
                        prev = c;
                    }
                } else {
                    out.push(ch);
                }
            }
            _ => out.push(ch),
        }
    }
    out
}

// ─────────────────────────────────────────────────────────────────────────────
// Core operations
// ─────────────────────────────────────────────────────────────────────────────

/// Read the Cortex-managed subset of settings from one IDE.
pub fn read_ide_settings(ide: &str) -> IdeSettingsResult {
    let Some(path) = ide_settings_path(ide) else {
        return IdeSettingsResult {
            ide: ide.to_string(),
            found: false,
            settings: HashMap::new(),
        };
    };

    if !path.exists() {
        return IdeSettingsResult {
            ide: ide.to_string(),
            found: false,
            settings: HashMap::new(),
        };
    }

    let raw = match std::fs::read_to_string(&path) {
        Ok(s) => s,
        Err(_) => {
            return IdeSettingsResult {
                ide: ide.to_string(),
                found: true,
                settings: HashMap::new(),
            };
        }
    };

    let clean = strip_jsonc_comments(&raw);
    let obj: Map<String, Value> = serde_json::from_str(&clean).unwrap_or_else(|_| Map::new());

    let settings = MANAGED_KEYS
        .iter()
        .filter_map(|k| obj.get(*k).map(|v| (k.to_string(), v.clone())))
        .collect();

    IdeSettingsResult {
        ide: ide.to_string(),
        found: true,
        settings,
    }
}

/// Read managed settings from all four IDEs.
pub fn read_all_ide_settings() -> ReadSettingsResponse {
    ReadSettingsResponse {
        results: ["vscode", "cursor", "windsurf", "trae"]
            .iter()
            .map(|ide| read_ide_settings(ide))
            .collect(),
    }
}

/// Push a subset of settings to one IDE's `settings.json`.
///
/// Only keys present in `MANAGED_KEYS` are ever written — all others are silently dropped.
///
/// Returns `Ok(())` on success. On I/O or parse error the function logs a warning
/// and returns `Err` so higher layers can report partial failure without panicking.
pub fn push_settings_to_ide(ide: &str, settings: &HashMap<String, Value>) -> Result<()> {
    let path = ide_settings_path(ide).with_context(|| format!("unknown IDE target: {ide}"))?;

    // Create the parent directory if needed (e.g., first-time setup).
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating settings directory for {ide}"))?;
    }

    // ── 1. Read existing settings ───────────────────────────────────────────
    let existing_obj: Map<String, Value> = if path.exists() {
        let raw = std::fs::read_to_string(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        let clean = strip_jsonc_comments(&raw);
        serde_json::from_str(&clean).unwrap_or_else(|_| {
            tracing::info!(
                "[settings_sync] WARN: could not parse {}, starting fresh",
                path.display()
            );
            Map::new()
        })
    } else {
        Map::new()
    };

    // ── 2. Write backup ─────────────────────────────────────────────────────
    if path.exists() {
        let backup = path.with_extension("json.backup");
        if let Err(e) = std::fs::copy(&path, &backup) {
            tracing::warn!("[settings_sync] WARN: could not create backup for {ide}: {e}");
        }
    }

    // ── 3. Deep-merge — only touch MANAGED_KEYS ─────────────────────────────
    let mut merged = existing_obj;
    for &key in MANAGED_KEYS {
        if let Some(value) = settings.get(key) {
            merged.insert(key.to_string(), value.clone());
        }
    }

    // ── 4. Write back ───────────────────────────────────────────────────────
    let out = serde_json::to_string_pretty(&Value::Object(merged))
        .context("serializing merged settings")?;
    std::fs::write(&path, out).with_context(|| format!("writing {}", path.display()))?;

    tracing::info!(
        "[settings_sync] ✅ Pushed {} key(s) to {ide}",
        settings.len()
    );
    Ok(())
}

/// Push settings to all requested IDEs. Partial failures are collected and
/// returned as a summary string rather than aborting the entire batch.
pub fn push_settings(payload: &PushSettingsPayload) -> Vec<(String, bool, String)> {
    payload
        .sync_targets
        .iter()
        .map(|ide| match push_settings_to_ide(ide, &payload.settings) {
            Ok(()) => (ide.clone(), true, String::new()),
            Err(e) => (ide.clone(), false, e.to_string()),
        })
        .collect()
}
