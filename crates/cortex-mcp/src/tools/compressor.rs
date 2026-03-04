//! # cortex_prompt_compressor — Local Brain Gateway
//!
//! Sends a verbose (or non-English) user prompt to a **local / fast** LLM
//! and returns a dense "Robot Language" technical payload that the main cloud
//! LLM can execute cheaply, without re-reading all the context boilerplate.
//!
//! ## Engine resolution (priority order)
//! 1. **Embedded proxy** — `http://127.0.0.1:{port}/v1/local/chat/completions`
//!    (llama-cpp-2 GGUF, started automatically by cortex-mcp).
//! 2. **External HTTP fallback** — reads `"local"` profile from the cascade
//!    config (`.cortex_llm_config.json` → `~/.cortex/llm_config.json`).
//!
//! ## System prompt source
//! Rules with `scope = "compressor"` are loaded live from the `agent_rules`
//! LanceDB table (managed in cortex-studio UI via `cortex_learn_rule`).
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

    // Load system prompt from DB (strict — returns error if scope not found).
    let system_prompt = db_rules::load_system_prompt("compressor")?;

    // ── Try embedded proxy local endpoint first ────────────────────────────
    // cortex-proxy starts embedded inside cortex-mcp and exposes /v1/local
    // for direct GGUF inference without a cloud hop.
    if let Some(port) = cortex_proxy::bound_port() {
        let url = format!("http://127.0.0.1:{port}/v1/local/chat/completions");
        return call_endpoint(&url, "", &system_prompt, user_prompt, 0.1, 512);
    }

    // ── Fallback: external HTTP LLM (Ollama / LM Studio / cloud) ──────────
    let profile = {
        let local = load_profile(Some("local"));
        let active = load_config();
        if local.base_url != "https://api.openai.com/v1" {
            local
        } else if active.base_url != local.base_url || active.model != local.model {
            active
        } else {
            local
        }
    };
    let url = format!("{}/chat/completions", profile.base_url.trim_end_matches('/'));
    call_endpoint(
        &url,
        profile.api_key.as_deref().unwrap_or(""),
        &system_prompt,
        user_prompt,
        0.1,
        512,
    )
}

// ─── Shared HTTP call helper ──────────────────────────────────────────────────

/// POST an OpenAI-compatible chat/completions request and extract the
/// assistant content string.  Works with embedded proxy, Ollama, LM Studio,
/// and any OpenAI-compatible endpoint.
fn call_endpoint(
    url: &str,
    api_key: &str,
    system_prompt: &str,
    user_prompt: &str,
    temperature: f64,
    max_tokens: u32,
) -> Result<String, String> {
    let body = serde_json::json!({
        "model": "embedded",
        "temperature": temperature,
        "max_tokens": max_tokens,
        "messages": [
            {"role": "system", "content": system_prompt},
            {"role": "user",   "content": user_prompt}
        ]
    });
    let req = ureq::post(url).set("Content-Type", "application/json");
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
    json.get("choices")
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
        })
}
