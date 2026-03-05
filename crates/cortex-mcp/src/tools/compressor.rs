//! # cortex_prompt_compressor — Local Brain Gateway
//!
//! Sends a verbose (or non-English) user prompt to a **local / fast** LLM
//! and returns a dense "Robot Language" technical payload that the main cloud
//! LLM can execute cheaply, without re-reading all the context boilerplate.
//!
//! ## Engine resolution (priority order)
//! 1. **Embedded proxy** — `http://127.0.0.1:{port}/v1/local/chat/completions`
//!    (llama-cpp-2 GGUF, started automatically by cortex-mcp).
//! 2. **CortexDaemon standalone proxy** — probed on ports 8080–8089 automatically.
//!    Use CortexDaemon tray → "Start Proxy" to enable this path.
//! 3. **Unavailable** — returns `Err` so the agent notifies the user.
//!
//! ## System prompt source
//! Rules with `scope = "compressor"` are loaded live from the `agent_rules`
//! LanceDB table (managed in cortex-studio UI via `cortex_learn_rule`).
use serde_json::Value;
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

    // ── Locate a running cortex-proxy (embedded OR standalone CortexDaemon) ──
    // probe_local_port() checks the in-process BOUND_PORT first, then does a
    // fast TCP probe on 8080-8089 so CortexDaemon's standalone proxy also works.
    if let Some(port) = cortex_proxy::probe_local_port() {
        let url = format!("http://127.0.0.1:{port}/v1/local/chat/completions");
        return call_endpoint(&url, "", &system_prompt, user_prompt, 0.1, 512);
    }

    // ── No local engine available — fail gracefully ───────────────────────
    // Returning Err surfaces the message as a tool error in the agent's context.
    // The cloud LLM then informs the user that Robot Language is unavailable
    // and forwards the raw prompt as-is for this turn.
    Err(
        "⚠️ Robot Language engine unavailable — cortex-proxy is not running. \
         Start it via CortexDaemon tray → \"Start Proxy\", then retry. \
         Raw prompt forwarded for this turn."
            .into(),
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
