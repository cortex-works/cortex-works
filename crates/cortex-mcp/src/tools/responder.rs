//! # cortex_respond — Headless Output Router
//!
//! The Cloud LLM is FORBIDDEN from replying via standard chat.
//! It MUST call this tool to deliver its final answer.
//!
//! Execution:
//! 1. Receive dense Robot Language payload from the cloud LLM.
//! 2. Load active responder system prompt from `agent_rules` DB (scope=responder).
//! 3. Forward to configured local LLM to translate/format.
//! 4. Return translated text as the tool's result — rendered as the assistant's
//!    reply visible to the user.
//!
//! ## Engine resolution (priority order)
//! 1. **Inference settings** — `~/.cortex/inference_settings.json` (managed via
//!    `POST http://127.0.0.1:47474/api/inference/settings` from cortex-sync).
//! 2. **Legacy port probe** — fast TCP probe on 8080–8089 for backward compat.
//! 3. **Unavailable** — returns `Err` so the agent notifies the user.
//!
//! ## System prompt source
//! Rules with `scope = "responder"` are loaded live from the `agent_rules`
//! LanceDB table (managed in cortex-studio UI via `cortex_learn_rule`).

use super::db_rules;
use serde_json::Value;

// ─── Inference-settings resolver ─────────────────────────────────────────────

/// Returns `(completions_url, api_key)` for the configured LLM engine.
fn resolve_llm_endpoint() -> Option<(String, String)> {
    if let Some(settings_path) =
        dirs::home_dir().map(|h| h.join(".cortex").join("inference_settings.json"))
    {
        if let Ok(raw) = std::fs::read_to_string(&settings_path) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
                let base = v["url"]
                    .as_str()
                    .unwrap_or("")
                    .trim_end_matches('/')
                    .to_string();
                let api_key = v["api_key"].as_str().unwrap_or("").to_string();
                if !base.is_empty() {
                    let url = if base.ends_with("/v1") || base.contains("/v1/") {
                        format!("{base}/chat/completions")
                    } else {
                        format!("{base}/v1/chat/completions")
                    };
                    return Some((url, api_key));
                }
            }
        }
    }
    for port in 8080u16..=8089 {
        if std::net::TcpStream::connect_timeout(
            &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
            std::time::Duration::from_millis(200),
        )
        .is_ok()
        {
            return Some((
                format!("http://127.0.0.1:{port}/v1/chat/completions"),
                String::new(),
            ));
        }
    }
    None
}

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

    // Load system prompt from DB (strict — returns error if scope not found).
    let system_prompt = db_rules::load_system_prompt("responder")?;

    if let Some((url, api_key)) = resolve_llm_endpoint() {
        return call_endpoint(&url, &api_key, &system_prompt, robot_payload, 0.3, 2048);
    }

    Err(
        "⚠️ Robot Language translation engine unavailable — no LLM configured. \
         Configure via POST http://127.0.0.1:47474/api/inference/settings, then retry."
            .into(),
    )
}

// ─── Shared HTTP call helper ──────────────────────────────────────────────────

fn call_endpoint(
    url: &str,
    api_key: &str,
    system_prompt: &str,
    payload: &str,
    temperature: f64,
    max_tokens: u32,
) -> Result<String, String> {
    let body = serde_json::json!({
        "model": "embedded",
        "temperature": temperature,
        "max_tokens": max_tokens,
        "messages": [
            {"role": "system", "content": system_prompt},
            {"role": "user",   "content": payload}
        ]
    });
    let req = ureq::post(url).set("Content-Type", "application/json");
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
