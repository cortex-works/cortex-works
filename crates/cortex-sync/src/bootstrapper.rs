use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{
    Mutex, OnceLock,
    atomic::{AtomicBool, Ordering},
};

use crate::storage_client::proto::{DeleteRuleRequest, ListRulesRequest, StoreRuleRequest};
use crate::storage_client::{client as storage_client, run_async};

/// Runtime kill-switch for rule-file bootstrapping.  When set to `false`
/// (e.g. via the tray menu "Sync Rules" toggle) the bootstrapper becomes a
/// no-op without needing to pass the flag through every call-site.
pub static RULES_SYNC_ENABLED: AtomicBool = AtomicBool::new(true);

/// Per-daemon-session dedup cache.  Key = "<project_path>:<ide_name>".
/// Prevents redundant rule-file writes after the first successful bootstrap
/// within a running daemon process — zero I/O cost on subsequent hits.
static BOOTSTRAPPED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

#[inline]
fn bootstrapped_cache() -> &'static Mutex<HashSet<String>> {
    BOOTSTRAPPED.get_or_init(|| Mutex::new(HashSet::new()))
}

const BOOTSTRAP_PAYLOAD_SCOPE: &str = "bootstrap_payload";

/// First line of the payload — used as the idempotency sentinel.
const BOOTSTRAP_HEADER: &str = "# 🚨 CORTEX SYSTEM BOOTSTRAP";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RulesBootstrapSettings {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub disabled_ides: Vec<String>,
    #[serde(default)]
    pub disabled_codebases: Vec<String>,
}

impl Default for RulesBootstrapSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            disabled_ides: vec![],
            disabled_codebases: vec![],
        }
    }
}

fn default_true() -> bool {
    true
}

pub fn run_for_project(project_path: &Path) {
    run_for_project_with_ide(project_path, None);
}

/// Evict `project_path` (+ all IDE variants) from the in-memory bootstrap
/// cache so the next `run_for_project*` call re-checks and re-writes the
/// rule files if needed.  Called by the indexer when it detects that a rule
/// file has been deleted or its content modified.
pub fn clear_cache(project_path: &Path) {
    let canonical = match project_path.canonicalize() {
        Ok(p) => p,
        Err(_) => project_path.to_path_buf(),
    };
    let prefix = canonical.to_string_lossy().into_owned();
    let mut set = bootstrapped_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    // Remove all keys that start with "<path>:" (covers every IDE variant).
    set.retain(|k| !k.starts_with(&format!("{prefix}:")));
}

/// Same as [`run_for_project`], but allows per-IDE disable checks.
pub fn run_for_project_with_ide(project_path: &Path, ide: Option<&str>) {
    // Fast path: global kill-switch from tray "Sync Rules" toggle.
    if !RULES_SYNC_ENABLED.load(Ordering::Relaxed) {
        return;
    }
    let Some(normalized) = normalize_project_path(project_path) else {
        return;
    };

    let canonical = match normalized.canonicalize() {
        Ok(p) => p,
        Err(_) => normalized,
    };

    // ── Zero-cost in-memory guard ─────────────────────────────────────────────
    // Key combines path + IDE so VS Code and Windsurf can each bootstrap the
    // same project independently without conflicting.
    let ide_tag = ide.unwrap_or("").trim().to_lowercase();
    let cache_key = format!("{}:{}", canonical.display(), ide_tag);
    {
        let mut set = bootstrapped_cache()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if set.contains(&cache_key) {
            // Cache says "done" — but verify the rule files actually exist on
            // disk.  If any is missing (user deleted them), evict the cache
            // entry so the write path runs again.
            let targets = targets_for_ide(&canonical, ide);
            let all_present = targets.iter().all(|t| t.exists());
            if all_present {
                return; // truly nothing to do
            }
            // At least one file is gone — evict so we fall through and recreate.
            set.remove(&cache_key);
        }
        set.insert(cache_key);
    } // lock released before any I/O

    let settings = read_settings();
    if !settings.enabled {
        return;
    }
    if is_disabled_for_codebase(&settings, &canonical) {
        return;
    }
    if is_disabled_for_ide(&settings, ide) {
        return;
    }

    let disable_flag = canonical.join(".cortex_disable_rules");
    if disable_flag.exists() {
        tracing::info!(
            "[cortex_sync] bootstrapper: opt-out flag detected ({}), skipping",
            disable_flag.display()
        );
        return;
    }

    let targets = targets_for_ide(&canonical, ide);
    for target in &targets {
        if let Err(e) = prepend_payload_if_missing(target) {
            tracing::info!(
                "[cortex_sync] bootstrapper: failed to inject into {}: {e}",
                target.display()
            );
        }
    }
}

fn targets_for_ide(project_root: &Path, ide: Option<&str>) -> Vec<PathBuf> {
    let key = ide.unwrap_or("").trim().to_lowercase();
    match key.as_str() {
        "cursor" => vec![project_root.join(".cursorrules")],
        "vscode" | "vscodecopilot" => {
            vec![project_root.join(".github").join("copilot-instructions.md")]
        }
        "windsurf" => vec![project_root.join(".windsurfrules")],
        // Claude Code reads CLAUDE.md at the project root (official name).
        "claude" | "claudecode" => vec![project_root.join("CLAUDE.md")],
        // OpenAI Codex CLI reads AGENTS.md at the project root.
        "codex" => vec![project_root.join("AGENTS.md")],
        // Droid (Factory) — custom dotfile.
        "droid" => vec![project_root.join(".droidrules")],
        // Gemini CLI reads GEMINI.md at the project root.
        "gemini" => vec![project_root.join("GEMINI.md")],
        // Google Antigravity — custom dotfile.
        "antigravity" => vec![project_root.join(".antigravityrules")],
        // Trae IDE stores rules at .trae/rules/project_rules.md.
        "trae" => vec![
            project_root
                .join(".trae")
                .join("rules")
                .join("project_rules.md"),
        ],
        // Generic fallback: write all common standard files.
        _ => vec![
            project_root.join(".cursorrules"),
            project_root.join(".windsurfrules"),
            project_root.join(".clinerules"),
            project_root.join(".github").join("copilot-instructions.md"),
            project_root.join("CLAUDE.md"),
            project_root.join("AGENTS.md"),
            project_root.join("GEMINI.md"),
        ],
    }
}

pub fn settings_path() -> PathBuf {
    crate::config::prefer_primary_or_legacy_path(
        crate::config::rules_bootstrap_settings_path(),
        crate::config::legacy_rules_bootstrap_settings_path(),
    )
}

pub fn read_bootstrap_payload() -> Result<String, Box<dyn std::error::Error>> {
    let rules = run_async(async move {
        let mut client = storage_client();
        client
            .list_rules(ListRulesRequest {
                scopes: vec![BOOTSTRAP_PAYLOAD_SCOPE.to_string()],
            })
            .await
    })?
    .into_inner()
    .rules;

    let payload = rules
        .into_iter()
        .filter(|r| r.scope.trim().eq_ignore_ascii_case(BOOTSTRAP_PAYLOAD_SCOPE))
        .map(|r| r.rule.trim().to_string())
        .filter(|r| !r.is_empty())
        .last()
        .ok_or_else(|| {
            "System Error: Rule not found in DB for scope 'bootstrap_payload'. Please configure it in Cortex Studio."
                .to_string()
        })?;

    Ok(payload)
}

pub fn write_bootstrap_payload(payload: &str) -> Result<(), Box<dyn std::error::Error>> {
    let trimmed = payload.trim();
    if trimmed.is_empty() {
        return Err("rules content cannot be empty".into());
    }

    let existing = run_async(async move {
        let mut client = storage_client();
        client
            .list_rules(ListRulesRequest {
                scopes: vec![BOOTSTRAP_PAYLOAD_SCOPE.to_string()],
            })
            .await
    })?
    .into_inner()
    .rules;

    for entry in existing
        .into_iter()
        .filter(|r| r.scope.trim().eq_ignore_ascii_case(BOOTSTRAP_PAYLOAD_SCOPE))
    {
        let id = entry.id;
        let _ = run_async(async move {
            let mut client = storage_client();
            client.delete_rule(DeleteRuleRequest { id }).await
        });
    }

    run_async(async move {
        let mut client = storage_client();
        client
            .store_rule(StoreRuleRequest {
                scope: BOOTSTRAP_PAYLOAD_SCOPE.to_string(),
                rule: trimmed.to_string(),
            })
            .await
    })?;
    Ok(())
}

pub fn read_settings() -> RulesBootstrapSettings {
    let path = settings_path();
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<RulesBootstrapSettings>(&s).ok())
        .unwrap_or_default()
}

pub fn write_settings(settings: &RulesBootstrapSettings) -> Result<(), Box<dyn std::error::Error>> {
    let path = settings_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let data = serde_json::to_string_pretty(settings)?;
    std::fs::write(path, data)?;
    Ok(())
}

fn is_disabled_for_ide(settings: &RulesBootstrapSettings, ide: Option<&str>) -> bool {
    let Some(ide) = ide else {
        return false;
    };
    let ide = ide.trim().to_lowercase();
    if ide.is_empty() {
        return false;
    }
    settings.disabled_ides.iter().any(|x| {
        let v = x.trim().to_lowercase();
        v == ide
            || (ide == "vscode" && v == "vscodecopilot")
            || (ide == "vscodecopilot" && v == "vscode")
            || (ide == "claude" && v == "claudecode")
            || (ide == "claudecode" && v == "claude")
    })
}

fn is_disabled_for_codebase(settings: &RulesBootstrapSettings, project: &Path) -> bool {
    settings.disabled_codebases.iter().any(|raw| {
        let p = Path::new(raw);
        let normalized = normalize_project_path(p).unwrap_or_else(|| p.to_path_buf());
        match normalized.canonicalize() {
            Ok(c) => c == project,
            Err(_) => normalized == project,
        }
    })
}

fn normalize_project_path(project_path: &Path) -> Option<PathBuf> {
    let raw = project_path.to_string_lossy().trim().to_string();
    if raw.is_empty() || raw == "Unknown Project" {
        return None;
    }
    if raw.len() == 32 && raw.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }

    let decoded = decode_uri_component(&raw);
    let local = if decoded.starts_with("file://") {
        decoded.trim_start_matches("file://").to_string()
    } else if decoded.contains("://") {
        // non-file URIs are not local project directories
        return None;
    } else {
        decoded
    };

    let mut path = PathBuf::from(local);
    if path.extension().is_some_and(|e| e == "code-workspace") || path.is_file() {
        path = path.parent()?.to_path_buf();
    }
    if !path.is_absolute() {
        return None;
    }
    Some(path)
}

fn decode_uri_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            ) {
                out.push((h * 16 + l) as u8 as char);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}

/// Write `BOOTSTRAP_PAYLOAD` to `path` **only if the header sentinel is not
/// already present**.  This prevents an infinite self-healing loop:
/// bootstrap writes → `FileModified` event → clear_cache → bootstrap →
/// file already has header → skip → loop breaks.
fn prepend_payload_if_missing(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(parent) = path.parent() {
        if !parent.exists() {
            std::fs::create_dir_all(parent)?;
        }
    }

    let payload = read_bootstrap_payload()?;
    let final_payload = if payload.ends_with('\n') {
        payload
    } else {
        format!("{payload}\n")
    };

    if path.exists() {
        let existing = std::fs::read_to_string(path).unwrap_or_default();
        if existing.contains(BOOTSTRAP_HEADER) {
            if existing == final_payload {
                return Ok(());
            }
            write_atomic(path, &final_payload)?;
            tracing::info!(
                "[cortex_sync] bootstrapper: updated directives in {}",
                path.display()
            );
            return Ok(());
        }
    }

    write_atomic(path, &final_payload)?;
    tracing::info!(
        "[cortex_sync] bootstrapper: wrote directives into {}",
        path.display()
    );
    Ok(())
}

fn write_atomic(path: &Path, content: &str) -> Result<(), Box<dyn std::error::Error>> {
    let parent = path
        .parent()
        .ok_or_else(|| format!("bootstrapper: path has no parent: {}", path.display()))?;

    let filename = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "bootstrap.tmp".to_string());

    let tmp_path: PathBuf = parent.join(format!(".{}.cortex-sync.tmp", filename));

    std::fs::write(&tmp_path, content)?;
    std::fs::rename(&tmp_path, path)?;
    Ok(())
}
