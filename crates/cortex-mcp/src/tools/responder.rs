//! # cortex_respond — Headless Output Router
//!
//! The Cloud LLM is FORBIDDEN from replying via standard chat.
//! It MUST call this tool to deliver its final answer.
//!
//! Execution:
//! 1. Receive dense Robot Language payload from the cloud LLM.
//! 2. Load active responder system prompt from `agent_rules` DB (scope=responder).
//! 3. Forward to local LLM to translate/format the payload.
//! 4. Return translated text as the tool's result — which the IDE renders as
//!    the assistant's reply visible to the user.
//!
//! ## System prompt source
//! Rules with `scope = "responder"` are loaded live from the `agent_rules`
//! LanceDB table (managed in cortex-studio UI via `cortex_learn_rule`).
//! No Thai or hardcoded translation rules live in this file.

use serde_json::Value;

use crate::config::llm_config::{load_config, load_profile};
use super::db_rules;

// ─── Public entry point ───────────────────────────────────────────────────────

/// Dispatch handler for `cortex_respond`.
pub fn run(args: &Value) -> Result<String, String> {
    let robot_payload = args
        .get("robot_payload")
        .and_then(|v| v.as_str())
        .ok_or("'robot_payload' is required")?;

    if robot_payload.trim().is_empty() {
        return Err("'robot_payload' must not be empty".into());
    }

    // Resolve local LLM profile (same logic as compressor).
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

    call_local_llm(
        &profile.base_url,
        &profile.model,
        profile.api_key.as_deref().unwrap_or(""),
        robot_payload,
    )
}

// ─── Synchronous local LLM call ───────────────────────────────────────────────

fn call_local_llm(base_url: &str, model: &str, api_key: &str, payload: &str) -> Result<String, String> {
    let url = format!("{}/chat/completions", base_url.trim_end_matches('/'));

    // Strict DB-driven prompt resolution (no fallback text in code).
    let system_prompt = db_rules::load_system_prompt("responder")?;

    let body = serde_json::json!({
        "model": model,
        "temperature": 0.3,
        "max_tokens": 2048,
        "messages": [
            {"role": "system", "content": system_prompt},
            {"role": "user",   "content": payload}
        ]
    });

    let req = ureq::post(&url).set("Content-Type", "application/json");
    let req = if api_key.trim().is_empty() {
        req
    } else {
        req.set("Authorization", &format!("Bearer {}", api_key.trim()))
    };

    let resp: serde_json::Value = req
        .send_json(body)
        .map_err(|e| format!("cortex_respond: LLM request failed — {e}"))?
        .into_json()
        .map_err(|e| format!("cortex_respond: failed to parse LLM response — {e}"))?;

    resp["choices"][0]["message"]["content"]
        .as_str()
        .map(|s| s.trim().to_string())
        .ok_or_else(|| format!("cortex_respond: unexpected LLM response shape — {resp}"))
}
