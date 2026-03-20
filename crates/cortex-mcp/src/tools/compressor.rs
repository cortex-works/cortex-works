//! # cortex_prompt_compressor — Local Brain Gateway
//!
//! Sends a verbose (or non-English) user prompt to a **local / fast** LLM
//! and returns a dense "Robot Language" technical payload that the main cloud
//! LLM can execute cheaply, without re-reading all the context boilerplate.
//!
//! ## Engine resolution (priority order)
//! 1. **Inference settings** — `~/.cortex/inference_settings.json` (managed via
//!    `POST http://127.0.0.1:47474/api/inference/settings` from cortex-sync).
//! 2. **Legacy port probe** — fast TCP probe on 8080–8089 for backward compat.
//! 3. **Unavailable** — returns `Err` so the agent notifies the user.
//!
//! ## System prompt source
//! Rules with `scope = "compressor"` are loaded live from the `agent_rules`
//! LanceDB table (managed in cortex-studio UI via `cortex_learn_rule`).
use super::db_rules;
use super::llm;
use serde_json::Value;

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

    if let Some(endpoint) = llm::resolve_llm_endpoint() {
        return llm::call_endpoint(&endpoint, &system_prompt, user_prompt, 0.1, 512);
    }

    Err("⚠️ Robot Language engine unavailable — no LLM configured. \
         Configure via POST http://127.0.0.1:47474/api/inference/settings, then retry. \
         Raw prompt forwarded for this turn."
        .into())
}
