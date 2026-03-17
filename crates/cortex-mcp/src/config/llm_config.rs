//! # Unified LLM Configuration — cortex-mcp re-export
//!
//! Thin re-export of `cortex_scout::core::llm_config` so that act-side tools
//! (e.g. `auto_healer.rs`) can resolve LLM credentials from the same unified
//! `~/.cortex/llm_config.json` file without importing cortex-scout directly.
//!
//! ## Usage
//! ```rust,no_run
//! // In any cortex-mcp tool:
//! use crate::config::llm_config;
//!
//! let profile = llm_config::load_config();
//! // profile.base_url → resolved endpoint
//! // profile.model    → resolved model name
//! // profile.api_key  → resolved API key (None = key-less endpoint)
//! ```
//!
//! ## Config file: `~/.cortex/llm_config.json`
//! ```json
//! {
//!   "active_profile": "primary",
//!   "profiles": {
//!     "primary": {
//!       "base_url":    "https://api.openai.com/v1",
//!       "model":       "gpt-4o-mini",
//!       "api_key_env": "OPENAI_API_KEY"
//!     },
//!     "local": {
//!       "base_url":    "http://127.0.0.1:8080/v1",
//!       "model":       "Qwen3-1.7B-Q4_K_M.gguf",
//!       "api_key_env": ""
//!     }
//!   }
//! }
//! ```
//! Set `api_key_env` to the **name** of an env var holding the key.
//! Empty string = key-less endpoint (LM Studio or other OpenAI-compatible endpoint).\n//!
//! Graceful fallback: if the file does not exist, the legacy
//! `OPENAI_BASE_URL`, `OPENAI_API_KEY`, and `DEEP_RESEARCH_LLM_MODEL`
//! env vars are used so existing setups are never broken.

// All symbols here are infrastructure for caller use — suppress Rust's
// dead-code lints for items not yet wired into the hot path.
#![allow(dead_code)]

// ── Inline implementation (no longer re-exported from cortex-scout) ──────────

use std::collections::HashMap;

#[derive(serde::Deserialize, Clone, Debug, Default)]
pub struct LlmProfile {
    pub base_url: Option<String>,
    pub model: Option<String>,
    pub api_key_env: Option<String>,
}

#[derive(serde::Deserialize, Clone, Debug, Default)]
pub struct LlmConfig {
    pub active_profile: Option<String>,
    pub profiles: Option<HashMap<String, LlmProfile>>,
}

#[derive(Clone, Debug)]
pub struct ResolvedProfile {
    pub base_url: String,
    pub model: String,
    pub api_key: Option<String>,
}

pub fn load_config() -> ResolvedProfile {
    load_profile(None)
}

pub fn load_profile(profile_name: Option<&str>) -> ResolvedProfile {
    if let Some(cfg) = read_file() {
        let name = profile_name
            .map(|s| s.to_string())
            .or_else(|| cfg.active_profile.clone())
            .unwrap_or_else(|| "primary".to_string());
        if let Some(profiles) = &cfg.profiles {
            if let Some(p) = profiles.get(&name) {
                return resolve_profile(p);
            }
        }
    }
    legacy_resolved()
}

fn read_file() -> Option<LlmConfig> {
    if let Ok(cwd) = std::env::current_dir() {
        let local = cwd.join(".cortex_llm_config.json");
        if local.exists() {
            if let Ok(s) = std::fs::read_to_string(&local) {
                if let Ok(cfg) = serde_json::from_str::<LlmConfig>(&s) {
                    return Some(cfg);
                }
            }
        }
    }
    let global = dirs::home_dir()?.join(".cortex").join("llm_config.json");
    let s = std::fs::read_to_string(&global).ok()?;
    serde_json::from_str::<LlmConfig>(&s).ok()
}

fn resolve_profile(p: &LlmProfile) -> ResolvedProfile {
    let base_url = p.base_url.as_deref().filter(|s| !s.trim().is_empty())
        .map(|s| s.to_string()).unwrap_or_else(|| legacy_base_url());
    let model = p.model.as_deref().filter(|s| !s.trim().is_empty())
        .map(|s| s.to_string()).unwrap_or_else(legacy_model);
    let api_key = match &p.api_key_env {
        Some(env_name) if !env_name.trim().is_empty() =>
            std::env::var(env_name.trim()).ok().filter(|v| !v.trim().is_empty()),
        Some(_) => Some(String::new()),
        None => legacy_api_key(),
    };
    ResolvedProfile { base_url, model, api_key }
}

fn legacy_resolved() -> ResolvedProfile {
    ResolvedProfile { base_url: legacy_base_url(), model: legacy_model(), api_key: legacy_api_key() }
}

fn legacy_base_url() -> String {
    std::env::var("OPENAI_BASE_URL").ok().filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| "https://api.openai.com/v1".to_string())
}

fn legacy_model() -> String {
    std::env::var("DEEP_RESEARCH_LLM_MODEL").ok().filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| "gpt-4o-mini".to_string())
}

fn legacy_api_key() -> Option<String> {
    std::env::var("OPENAI_API_KEY").ok().filter(|v| !v.trim().is_empty())
}
