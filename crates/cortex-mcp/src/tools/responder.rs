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
use super::llm;
use serde_json::Value;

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

    if let Some(endpoint) = llm::resolve_llm_endpoint() {
        return llm::call_endpoint(&endpoint, &system_prompt, robot_payload, 0.3, 2048);
    }

    Err(
        "⚠️ Robot Language translation engine unavailable — no LLM configured. \
         Configure via POST http://127.0.0.1:47474/api/inference/settings, then retry."
            .into(),
    )
}
