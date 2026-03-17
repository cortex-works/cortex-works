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
use serde_json::Value;

// ─── Inference-settings resolver ─────────────────────────────────────────────

/// Returns `(completions_url, api_key)` for the configured LLM engine.
///
/// First tries `~/.cortex/inference_settings.json`; falls back to a fast
/// port probe on 8080–8089 for backward compatibility.
fn resolve_llm_endpoint() -> Option<(String, String)> {
    // 1. Read inference settings file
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
    // 2. Legacy port probe (8080–8089)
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

    if let Some((url, api_key)) = resolve_llm_endpoint() {
        return call_endpoint(&url, &api_key, &system_prompt, user_prompt, 0.1, 512);
    }

    Err("⚠️ Robot Language engine unavailable — no LLM configured. \
         Configure via POST http://127.0.0.1:47474/api/inference/settings, then retry. \
         Raw prompt forwarded for this turn."
        .into())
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
