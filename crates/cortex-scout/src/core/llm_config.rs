//! # Unified LLM Configuration
//!
//! Resolves the active LLM profile using a **cascade** strategy so teams can
//! check a project-specific config into version control while engineers who
//! need a personal override keep one in their home directory.
//!
//! ## Cascade resolution order
//!
//! 1. **Project-local** — `.cortex_llm_config.json` in `std::env::current_dir()`
//! 2. **Global home**   — `~/.cortex/llm_config.json`
//! 3. **Env-var legacy** — `OPENAI_BASE_URL`, `OPENAI_API_KEY`, `DEEP_RESEARCH_LLM_MODEL`
//! 4. **Hardcoded defaults** — `https://api.openai.com/v1`, `gpt-4o-mini`, no key
//!
//! The first file that exists and parses successfully wins.  Neither file is
//! required — if neither exists the env-var / hardcoded fallbacks are used.
//!
//! ## File format (same schema for both locations)
//!
//! **Project-local:** `.cortex_llm_config.json` (hidden, committed to VCS)
//! **Global home:**   `~/.cortex/llm_config.json`
//!
//! ```json
//! {
//!   "active_profile": "primary",
//!   "profiles": {
//!     "primary": {
//!       "base_url": "https://api.openai.com/v1",
//!       "model":    "gpt-4o-mini",
//!       "api_key_env": "OPENAI_API_KEY"
//!     },
//!     "local": {
//!       "base_url": "http://127.0.0.1:8081/v1",
//!       "model":    "llama3",
//!       "api_key_env": ""
//!     }
//!   }
//! }
//! ```
//!
//! `api_key_env` is the **name** of the environment variable that holds the
//! API key — raw secrets are never written into the JSON file.  Set it to
//! `""` for key-less local endpoints (Ollama / LM Studio).

use std::collections::HashMap;

// ─── Schema ───────────────────────────────────────────────────────────────────

/// A single named LLM profile inside `llm_config.json`.
#[derive(serde::Deserialize, Clone, Debug, Default)]
pub struct LlmProfile {
    /// OpenAI-compatible base URL, e.g. `https://api.openai.com/v1`.
    pub base_url: Option<String>,
    /// Model identifier, e.g. `gpt-4o-mini` or `llama3`.
    pub model: Option<String>,
    /// Name of the env var whose value is the API key.
    /// Empty string → key-less endpoint (Ollama / LM Studio).
    pub api_key_env: Option<String>,
}

/// Top-level structure of `~/.cortex/llm_config.json`.
#[derive(serde::Deserialize, Clone, Debug, Default)]
pub struct LlmConfig {
    /// Name of the profile to use when no explicit profile is requested.
    pub active_profile: Option<String>,
    /// Map of profile name → profile settings.
    pub profiles: Option<HashMap<String, LlmProfile>>,
    /// Optional proxy middleware limits/timeouts.
    pub proxy: Option<ProxyConfig>,
}

/// Runtime settings for the True Middleware proxy path.
#[derive(serde::Deserialize, Clone, Debug)]
pub struct ProxyConfig {
    /// Timeout for local proxy-side transforms (compression/decompression).
    #[serde(default = "default_proxy_timeout_secs")]
    pub proxy_timeout_secs: u64,
    /// Max completion tokens requested from the local model.
    #[serde(default = "default_proxy_max_local_tokens")]
    pub proxy_max_local_tokens: u32,
    /// Enable/disable reverse translation (Robot Language -> natural language).
    #[serde(default = "default_proxy_reverse_decompression_enabled")]
    pub proxy_reverse_decompression_enabled: bool,
    /// Safety cap for buffered cloud output chars before local decompression.
    #[serde(default = "default_proxy_max_cloud_buffer_chars")]
    pub proxy_max_cloud_buffer_chars: usize,
}

impl Default for ProxyConfig {
    fn default() -> Self {
        Self {
            proxy_timeout_secs: default_proxy_timeout_secs(),
            proxy_max_local_tokens: default_proxy_max_local_tokens(),
            proxy_reverse_decompression_enabled:
                default_proxy_reverse_decompression_enabled(),
            proxy_max_cloud_buffer_chars: default_proxy_max_cloud_buffer_chars(),
        }
    }
}

fn default_proxy_timeout_secs() -> u64 {
    6
}

fn default_proxy_max_local_tokens() -> u32 {
    1024
}

fn default_proxy_reverse_decompression_enabled() -> bool {
    true
}

fn default_proxy_max_cloud_buffer_chars() -> usize {
    4000
}

/// Fully-resolved LLM credentials — all `Option`s collapsed, fallbacks applied.
#[derive(Clone, Debug)]
pub struct ResolvedProfile {
    pub base_url: String,
    pub model: String,
    /// `None` → key-less endpoint; `Some(key)` → Bearer token.
    pub api_key: Option<String>,
}

// ─── Public API ───────────────────────────────────────────────────────────────

/// Load `~/.cortex/llm_config.json` and return the resolved active profile.
///
/// Missing file, parse errors, and missing active-profile entries all fall
/// through to the legacy env-var chain so existing setups are never broken.
pub fn load_config() -> ResolvedProfile {
    load_profile(None)
}

/// Load a specific named profile (falls back to `active_profile` then defaults).
pub fn load_profile(profile_name: Option<&str>) -> ResolvedProfile {
    if let Some(cfg) = read_file() {
        let name = profile_name
            .map(|s| s.to_string())
            .or_else(|| cfg.active_profile.clone())
            .unwrap_or_else(|| "primary".to_string());

        if let Some(profiles) = &cfg.profiles {
            if let Some(profile) = profiles.get(&name) {
                return resolve_profile(profile);
            }
        }

        if name == "local" {
            return legacy_local_resolved();
        }
    }

    if profile_name == Some("local") {
        return legacy_local_resolved();
    }

    // All fallback paths: read legacy env vars.
    legacy_resolved()
}

/// Load proxy middleware settings from the same cascade config.
/// Falls back to safe defaults when config is missing/invalid.
pub fn load_proxy_config() -> ProxyConfig {
    read_file()
        .and_then(|cfg| cfg.proxy)
        .unwrap_or_default()
}

// ─── Internal helpers ─────────────────────────────────────────────────────────

/// Cascade-resolve the first config file that exists and parses successfully:
/// 1. `.cortex_llm_config.json` in `current_dir()` (project-local, VCS-friendly)
/// 2. `~/.cortex/llm_config.json` (global home config)
///
/// Returns `None` when neither file exists or both fail to parse.
fn read_file() -> Option<LlmConfig> {
    // Priority 1 — project-local config in CWD.
    if let Ok(cwd) = std::env::current_dir() {
        let local = cwd.join(".cortex_llm_config.json");
        if local.exists() {
            if let Some(cfg) = parse_config_file(&local) {
                return Some(cfg);
            }
        }
    }

    // Priority 2 — global home config.
    let global = dirs::home_dir()?.join(".cortex").join("llm_config.json");
    parse_config_file(&global)
}

/// Parse a single config file path.  Returns `None` on I/O or JSON errors.
fn parse_config_file(path: &std::path::Path) -> Option<LlmConfig> {
    let contents = std::fs::read_to_string(path).ok()?;
    match serde_json::from_str::<LlmConfig>(&contents) {
        Ok(cfg) => {
            tracing::debug!("llm_config loaded from {}", path.display());
            Some(cfg)
        }
        Err(e) => {
            tracing::warn!(
                "llm_config parse error at {}: {} — using fallback",
                path.display(),
                e
            );
            None
        }
    }
}

/// Resolve a profile struct to concrete values, reading `api_key_env` from the
/// environment and falling back to legacy env vars for any missing fields.
fn resolve_profile(p: &LlmProfile) -> ResolvedProfile {
    let base_url = p
        .base_url
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(legacy_base_url);

    let model = p
        .model
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(legacy_model);

    // `api_key_env` is the **name** of the env var.  An explicit empty string
    // means "key-less endpoint" → Some("").  Absent field → try legacy var.
    let api_key = match &p.api_key_env {
        Some(env_name) => {
            if env_name.trim().is_empty() {
                // Explicit key-less endpoint.
                Some(String::new())
            } else {
                std::env::var(env_name.trim())
                    .ok()
                    .filter(|v| !v.trim().is_empty())
            }
        }
        None => legacy_api_key(),
    };

    ResolvedProfile { base_url, model, api_key }
}

/// Build a `ResolvedProfile` entirely from legacy env vars and hardcoded defaults.
fn legacy_resolved() -> ResolvedProfile {
    ResolvedProfile {
        base_url: legacy_base_url(),
        model:    legacy_model(),
        api_key:  legacy_api_key(),
    }
}

fn legacy_local_resolved() -> ResolvedProfile {
    ResolvedProfile {
        base_url: legacy_local_base_url(),
        model:    legacy_model(),
        api_key:  legacy_api_key(),
    }
}

fn legacy_base_url() -> String {
    std::env::var("OPENAI_BASE_URL")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| "https://api.openai.com/v1".to_string())
}

fn legacy_local_base_url() -> String {
    std::env::var("CORTEX_LOCAL_BASE_URL")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| "http://127.0.0.1:8081/v1".to_string())
}

fn legacy_model() -> String {
    std::env::var("DEEP_RESEARCH_LLM_MODEL")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| "gpt-4o-mini".to_string())
}

fn legacy_api_key() -> Option<String> {
    std::env::var("OPENAI_API_KEY")
        .ok()
        .filter(|v| !v.trim().is_empty())
}
