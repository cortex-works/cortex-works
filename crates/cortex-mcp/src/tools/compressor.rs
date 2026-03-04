//! # cortex_prompt_compressor — Local Brain Gateway
//!
//! Sends a verbose (or non-English) user prompt to a **local / fast** LLM
//! and returns a dense "Robot Language" technical payload that the main cloud
//! LLM can execute cheaply, without re-reading all the context boilerplate.
//!
//! ## LLM profile resolution
//! 1. `local` named profile from the cascade config
//!    (`.cortex_llm_config.json` → `~/.cortex/llm_config.json`)
//! 2. Fallback: the active profile returned by `load_config()`.
//!
//! ## System prompt source
//! Rules with `scope = "compressor"` are loaded live from the `agent_rules`
//! LanceDB table (managed in cortex-studio UI via `cortex_learn_rule`).
//! No Thai or English rules are hardcoded here.

use serde_json::Value;

use crate::config::llm_config::{load_config, load_profile};
use super::db_rules;

// ─── Public entry point ───────────────────────────────────────────────────────

/// Dispatch handler for `cortex_prompt_compressor`.
pub fn run(args: &Value) -> Result<String, String> {
    let user_prompt = args
        .get("user_prompt")
        .and_then(|v| v.as_str())
        .ok_or("'user_prompt' is required")?;

    if user_prompt.trim().is_empty() {
        return Err("'user_prompt' must not be empty".into());
    }

    // ── Resolve the LLM profile (local → active) ──────────────────────────
    // Try the "local" named profile first so that a fast local model handles
    // compression even when the active profile points to a cloud API.
    let profile = {
        let local = load_profile(Some("local"));
        // If the local profile resolved to a non-default base_url we know it
        // actually existed in the config — use it.  Otherwise fall back to
        // whatever the active profile is.
        // Heuristic: if base_url still looks like the OpenAI default AND the
        // active profile is different, prefer the active profile.
        let active = load_config();
        if local.base_url != "https://api.openai.com/v1" {
            local
        } else if active.base_url != local.base_url || active.model != local.model {
            active
        } else {
            local
        }
    };

    call_llm(&profile.base_url, &profile.model, profile.api_key.as_deref().unwrap_or(""), user_prompt)
}

// ─── Synchronous LLM call ─────────────────────────────────────────────────────

fn call_llm(base_url: &str, model: &str, api_key: &str, user_prompt: &str) -> Result<String, String> {
    let url = format!("{}/chat/completions", base_url.trim_end_matches('/'));

    // Strict DB-driven prompt resolution (no fallback text in code).
    let system_prompt = db_rules::load_system_prompt("compressor")?;

    let body = serde_json::json!({
        "model": model,
        "temperature": 0.1,
        "max_tokens": 512,
        "messages": [
            {"role": "system", "content": system_prompt},
            {"role": "user",   "content": user_prompt}
        ]
    });

    // Build the ureq request.  Key-less local endpoints skip the Authorization
    // header entirely (Ollama / LM Studio don't require it).
    let req = ureq::post(&url).set("Content-Type", "application/json");
    let req = if api_key.trim().is_empty() {
        req
    } else {
        req.set("Authorization", &format!("Bearer {}", api_key.trim()))
    };

    let resp = req
        .send_json(body)
        .map_err(|e| format!("LLM request failed (url={url}): {e}"))?;

    let json: serde_json::Value = resp
        .into_json()
        .map_err(|e| format!("LLM response JSON parse failed: {e}"))?;

    // Extract the assistant message content from the OpenAI-compatible response.
    let content = json
        .get("choices")
        .and_then(|c| c.as_array())
        .and_then(|arr| arr.first())
        .and_then(|c| c.get("message"))
        .and_then(|m| m.get("content"))
        .and_then(|c| c.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            format!(
                "LLM returned no content. Full response: {}",
                serde_json::to_string_pretty(&json).unwrap_or_default()
            )
        })?;

    Ok(content)
}
