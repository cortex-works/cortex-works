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

#[allow(unused_imports)]
pub use cortex_scout::core::llm_config::{
    load_config,
    load_profile,
};
