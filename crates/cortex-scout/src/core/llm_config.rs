//! # Unified LLM Configuration
//!
//! Reads `~/.cortex/llm_config.json` and resolves the active LLM profile to
//! concrete `base_url`, `model`, and `api_key` values.
//!
//! ## File format (`~/.cortex/llm_config.json`)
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
//!       "base_url": "http://localhost:11434/v1",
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
//!
//! ## Fallback chain
//! 1. `~/.cortex/llm_config.json` active profile
//! 2. Legacy env vars: `OPENAI_BASE_URL`, `OPENAI_API_KEY`, `DEEP_RESEARCH_LLM_MODEL`
//! 3. Hardcoded defaults: `https://api.openai.com/v1`, `gpt-4o-mini`, no key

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
    }

    // All fallback paths: read legacy env vars.
    legacy_resolved()
}

// ─── Internal helpers ─────────────────────────────────────────────────────────

/// Try to parse `~/.cortex/llm_config.json`. Returns `None` on any error.
fn read_file() -> Option<LlmConfig> {
    let path = dirs::home_dir()?.join(".cortex").join("llm_config.json");
    let contents = std::fs::read_to_string(&path).ok()?;
    match serde_json::from_str::<LlmConfig>(&contents) {
        Ok(cfg) => {
            tracing::debug!("llm_config.json loaded from {}", path.display());
            Some(cfg)
        }
        Err(e) => {
            tracing::warn!(
                "llm_config.json parse error at {}: {} — using legacy env vars",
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

fn legacy_base_url() -> String {
    std::env::var("OPENAI_BASE_URL")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| "https://api.openai.com/v1".to_string())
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
