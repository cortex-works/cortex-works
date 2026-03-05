//! # cortex_respond — Headless Output Router
//!
//! The Cloud LLM is FORBIDDEN from replying via standard chat.
//! It MUST call this tool to deliver its final answer.
//!
//! Execution:
//! 1. Receive dense Robot Language payload from the cloud LLM.
//! 2. Load active responder system prompt from `agent_rules` DB (scope=responder).
//! 3. Forward to embedded local LLM (via cortex-proxy) to translate/format.
//! 4. Return translated text as the tool's result — rendered as the assistant's
//!    reply visible to the user.
//!
//! ## Engine resolution (priority order)
//! 1. **Embedded proxy** — `http://127.0.0.1:{port}/v1/local/chat/completions`
//!    (llama-cpp-2 GGUF, started automatically by cortex-mcp).
//! 2. **CortexDaemon standalone proxy** — probed on ports 8080–8089 automatically.
//! 3. **Unavailable** — returns `Err` so the agent notifies the user.
//!
//! ## System prompt source
//! Rules with `scope = "responder"` are loaded live from the `agent_rules`
//! LanceDB table (managed in cortex-studio UI via `cortex_learn_rule`).

use serde_json::Value;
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

    // Load system prompt from DB (strict — returns error if scope not found).
    let system_prompt = db_rules::load_system_prompt("responder")?;

    // ── Locate a running cortex-proxy (embedded OR standalone CortexDaemon) ──
    if let Some(port) = cortex_proxy::probe_local_port() {
        let url = format!("http://127.0.0.1:{port}/v1/local/chat/completions");
        return call_endpoint(&url, "", &system_prompt, robot_payload, 0.3, 2048);
    }

    // ── No local engine — return payload as-is with a warning ────────────
    // The agent will display the raw Robot Language payload and the warning.
    Err(
        "⚠️ Robot Language translation engine unavailable — cortex-proxy is not running. \
         Start it via CortexDaemon tray → \"Start Proxy\", then retry."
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
