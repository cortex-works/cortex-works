//! # cortex-sync — Project Configuration
//!
//! Parses `.cortexast.json` in a project workspace to drive:
//! - Rule-engine behaviour (tier-2 sync, team cluster ID)
//! - Future: additional per-project daemon settings
//!
//! ## Expected JSON layout
//! ```json
//! {
//!   "rules_engine": {
//!     "enable_sync": true,
//!     "team_cluster_id": "team_alpha"
//!   }
//! }
//! ```
//!
//! Missing keys default to safe values (sync enabled, no team ID).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

// ─────────────────────────────────────────────────────────────────────────────
// Structs
// ─────────────────────────────────────────────────────────────────────────────

/// Root of `.cortexast.json`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct CortexastConfig {
    #[serde(default)]
    pub rules_engine: RulesEngineConfig,
}

/// `rules_engine` block inside `.cortexast.json`.
#[derive(Debug, Clone, Deserialize)]
pub struct RulesEngineConfig {
    /// When `false`, Tier 2 (team/cluster) rules are skipped entirely.
    /// Defaults to `true` (opt-in by default).
    #[serde(default = "default_true")]
    pub enable_sync: bool,

    /// ID used to locate `~/.cortexast/cluster/{id}_rules.yml`.
    /// `None` when absent — Tier 2 is then skipped even if `enable_sync=true`.
    pub team_cluster_id: Option<String>,
}

impl Default for RulesEngineConfig {
    fn default() -> Self {
        Self {
            enable_sync: true,
            team_cluster_id: None,
        }
    }
}

fn default_true() -> bool {
    true
}

fn home_dir_fallback() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("."))
}

pub fn user_home_dir() -> PathBuf {
    home_dir_fallback()
}

fn config_base_dir() -> PathBuf {
    dirs::config_dir().unwrap_or_else(|| home_dir_fallback().join(".config"))
}

fn cortex_home_override() -> Option<PathBuf> {
    std::env::var("CORTEX_HOME")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

pub fn prefer_primary_or_legacy_path(primary: PathBuf, legacy: PathBuf) -> PathBuf {
    if primary.exists() || !legacy.exists() {
        primary
    } else {
        legacy
    }
}

fn default_debounce_seconds() -> u64 {
    3
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StudioSettings {
    #[serde(default)]
    pub offline_mode: bool,
    #[serde(default)]
    pub anonymize_paths: bool,
    #[serde(default)]
    pub auto_cleanup: bool,
    #[serde(default = "default_debounce_seconds")]
    pub debounce_seconds: u64,
    #[serde(default)]
    pub exclude_pattern: String,
    #[serde(default)]
    pub launch_on_startup: bool,
}

// ─────────────────────────────────────────────────────────────────────────────
// Loader
// ─────────────────────────────────────────────────────────────────────────────

impl CortexastConfig {
    /// Load `.cortexast.json` from `project_dir`.
    ///
    /// Returns `CortexastConfig::default()` if the file does not exist or
    /// cannot be parsed — callers should treat absence as "use all defaults".
    pub fn load(project_dir: &Path) -> Self {
        let path = project_dir.join(".cortexast.json");
        if !path.exists() {
            return Self::default();
        }
        let content = match std::fs::read_to_string(&path) {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!("[cortex_sync] could not read {}: {e}", path.display());
                return Self::default();
            }
        };
        match serde_json::from_str::<Self>(&content) {
            Ok(cfg) => cfg,
            Err(e) => {
                tracing::info!("[cortex_sync] could not parse {}: {e}", path.display());
                Self::default()
            }
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Directory helpers
// ─────────────────────────────────────────────────────────────────────────────

/// Portable replacement for the legacy `~/.cortex` runtime directory.
pub fn cortex_home_dir() -> PathBuf {
    cortex_home_override().unwrap_or_else(|| config_base_dir().join("CortexWorks"))
}

/// Previous runtime location retained for compatibility reads.
pub fn legacy_cortex_home_dir() -> PathBuf {
    cortex_home_override().unwrap_or_else(|| home_dir_fallback().join(".cortex"))
}

/// Portable replacement for the legacy `~/.cortexast/` state directory.
pub fn cortexast_dir() -> PathBuf {
    cortex_home_dir().join("sync")
}

/// Previous Cortex Sync state location retained for compatibility reads.
pub fn legacy_cortexast_dir() -> PathBuf {
    home_dir_fallback().join(".cortexast")
}

/// `~/.cortexast/cluster/` — where synced team rule payloads live.
/// `cortex_sync` creates this at startup; `cortex_get_rules` reads from it.
pub fn cortexast_cluster_dir() -> PathBuf {
    cortexast_dir().join("cluster")
}

pub fn memory_journal_path() -> PathBuf {
    cortexast_dir().join("global_memory.jsonl")
}

pub fn legacy_memory_journal_path() -> PathBuf {
    legacy_cortexast_dir().join("global_memory.jsonl")
}

pub fn topics_journal_path() -> PathBuf {
    cortexast_dir().join("global_topics.jsonl")
}

pub fn legacy_topics_journal_path() -> PathBuf {
    legacy_cortexast_dir().join("global_topics.jsonl")
}

pub fn studio_settings_path() -> PathBuf {
    cortexast_dir().join("studio_settings.json")
}

pub fn legacy_studio_settings_path() -> PathBuf {
    legacy_cortexast_dir().join("studio_settings.json")
}

pub fn rules_engine_state_path() -> PathBuf {
    cortexast_dir().join("rules_engine_state.json")
}

pub fn legacy_rules_engine_state_path() -> PathBuf {
    legacy_cortexast_dir().join("rules_engine_state.json")
}

pub fn adapter_state_dir() -> PathBuf {
    cortexast_dir().join("state")
}

pub fn legacy_adapter_state_dir() -> PathBuf {
    legacy_cortexast_dir().join("state")
}

pub fn tracked_codebases_path() -> PathBuf {
    cortexast_dir().join("tracked_codebases.json")
}

pub fn legacy_tracked_codebases_path() -> PathBuf {
    legacy_cortexast_dir().join("tracked_codebases.json")
}

pub fn rules_bootstrap_settings_path() -> PathBuf {
    cortexast_dir().join("rules_bootstrap_settings.json")
}

pub fn legacy_rules_bootstrap_settings_path() -> PathBuf {
    legacy_cortexast_dir().join("rules_bootstrap_settings.json")
}

pub fn sync_state_path() -> PathBuf {
    cortexast_dir().join("sync_state.json")
}

pub fn legacy_sync_state_path() -> PathBuf {
    legacy_cortexast_dir().join("sync_state.json")
}

pub fn daemon_preflight_path() -> PathBuf {
    cortex_home_dir().join("daemon_preflight.json")
}

pub fn legacy_daemon_preflight_path() -> PathBuf {
    legacy_cortex_home_dir().join("daemon_preflight.json")
}

pub fn llm_config_path() -> PathBuf {
    cortex_home_dir().join("llm_config.json")
}

pub fn legacy_llm_config_path() -> PathBuf {
    legacy_cortex_home_dir().join("llm_config.json")
}

pub fn inference_settings_path() -> PathBuf {
    cortex_home_dir().join("inference_settings.json")
}

pub fn pending_queue_path() -> PathBuf {
    cortex_home_dir().join("pending_queue.json")
}

pub fn tmp_dir() -> PathBuf {
    cortex_home_dir().join("tmp")
}

// External IDE/agent storage roots (used by adapters)
pub fn codex_sessions_dir() -> PathBuf {
    user_home_dir().join(".codex").join("sessions")
}

pub fn gemini_tmp_dir() -> PathBuf {
    user_home_dir().join(".gemini").join("tmp")
}

pub fn droid_sessions_dir() -> PathBuf {
    user_home_dir().join(".factory").join("sessions")
}

pub fn claude_projects_dir() -> PathBuf {
    user_home_dir().join(".claude").join("projects")
}

pub fn cursor_chats_dir() -> PathBuf {
    user_home_dir().join(".cursor").join("chats")
}

pub fn load_studio_settings() -> StudioSettings {
    let path = prefer_primary_or_legacy_path(studio_settings_path(), legacy_studio_settings_path());
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|content| serde_json::from_str::<StudioSettings>(&content).ok())
        .unwrap_or_default()
}

pub fn save_studio_settings(settings: &StudioSettings) -> std::io::Result<()> {
    let path = studio_settings_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let data = serde_json::to_string_pretty(settings).unwrap_or_else(|_| "{}".to_string());
    std::fs::write(path, data)
}

pub fn reset_adapter_state_files() -> std::io::Result<usize> {
    let dir = prefer_primary_or_legacy_path(adapter_state_dir(), legacy_adapter_state_dir());
    if !dir.exists() {
        return Ok(0);
    }

    let mut removed = 0usize;
    for entry in std::fs::read_dir(&dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            std::fs::remove_dir_all(&path)?;
            removed += 1;
        } else {
            std::fs::remove_file(&path)?;
            removed += 1;
        }
    }
    Ok(removed)
}

// ─────────────────────────────────────────────────────────────────────────────
// Tests
// ─────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn config_defaults_when_file_absent() {
        let tmp = TempDir::new().unwrap();
        let cfg = CortexastConfig::load(tmp.path());
        tracing::info!("[config_defaults] {cfg:?}");
        assert!(
            cfg.rules_engine.enable_sync,
            "enable_sync must default to true"
        );
        assert!(cfg.rules_engine.team_cluster_id.is_none());
    }

    #[test]
    fn config_parses_full_block() {
        let tmp = TempDir::new().unwrap();
        std::fs::write(
            tmp.path().join(".cortexast.json"),
            r#"{
            "rules_engine": {
                "enable_sync": true,
                "team_cluster_id": "team_alpha"
            }
        }"#,
        )
        .unwrap();
        let cfg = CortexastConfig::load(tmp.path());
        tracing::info!("[config_full] {cfg:?}");
        assert!(cfg.rules_engine.enable_sync);
        assert_eq!(
            cfg.rules_engine.team_cluster_id.as_deref(),
            Some("team_alpha")
        );
    }

    #[test]
    fn config_enable_sync_false() {
        let tmp = TempDir::new().unwrap();
        std::fs::write(
            tmp.path().join(".cortexast.json"),
            r#"{
            "rules_engine": {
                "enable_sync": false,
                "team_cluster_id": "blocked_team"
            }
        }"#,
        )
        .unwrap();
        let cfg = CortexastConfig::load(tmp.path());
        tracing::info!("[config_disable_sync] {cfg:?}");
        assert!(
            !cfg.rules_engine.enable_sync,
            "enable_sync must parse as false"
        );
        assert_eq!(
            cfg.rules_engine.team_cluster_id.as_deref(),
            Some("blocked_team")
        );
    }

    #[test]
    fn cortexast_cluster_dir_ends_in_cluster() {
        let dir = cortexast_cluster_dir();
        assert!(
            dir.ends_with("cluster"),
            "cluster dir must end with 'cluster', got: {dir:?}"
        );
        tracing::info!("[cortexast_cluster_dir] {}", dir.display());
    }
}
