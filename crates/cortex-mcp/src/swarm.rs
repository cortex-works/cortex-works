//! Swarm client — blocking HTTP delegation to Ollama / OpenAI (Phase 39).
//!
//! # Design
//!
//! The MCP main thread is **fully synchronous** (no tokio runtime attached).
//! We therefore spin up a short-lived `tokio::Runtime` for each delegation
//! call, run the async `reqwest` HTTP request to completion, then drop it.
//! This avoids any dependency on an external runtime while keeping the actual
//! I/O non-blocking inside the temporary runtime.
//!
//! # Supported providers
//!
//! | Provider | Endpoint                                      | Auth                  |
//! |----------|-----------------------------------------------|-----------------------|
//! | `ollama` | `http://localhost:11434/api/chat`             | None (local)          |
//! | `openai` | `https://api.openai.com/v1/chat/completions`  | `OPENAI_API_KEY` env  |

use serde_json::{Value, json};

// ── Public API ────────────────────────────────────────────────────────────────

/// Everything the caller needs to describe a sub-agent delegation request.
pub struct DelegateRequest<'a> {
    /// System prompt / persona for the sub-agent.
    pub agent_role: &'a str,
    /// The actual task body sent as the user message.
    pub task: &'a str,
    /// `"ollama"` or `"openai"`.
    pub provider: &'a str,
    /// E.g. `"llama3"`, `"gpt-4o"`, `"mistral"`.
    pub model: &'a str,
}

/// Delegate a task to a secondary LLM and return its plain-text reply.
///
/// Blocking — creates a fresh tokio runtime internally.
pub fn delegate(req: DelegateRequest<'_>) -> Result<String, String> {
    let rt = tokio::runtime::Runtime::new()
        .map_err(|e| format!("swarm: failed to create tokio runtime: {e}"))?;
    rt.block_on(delegate_async(req))
}

// ── Async inner ───────────────────────────────────────────────────────────────

async fn delegate_async(req: DelegateRequest<'_>) -> Result<String, String> {
    match req.provider {
        "ollama" => ollama_chat(req).await,
        "openai" => openai_chat(req).await,
        other    => Err(format!(
            "Unknown provider '{other}'. Valid values: 'ollama', 'openai'."
        )),
    }
}

// ── Ollama ────────────────────────────────────────────────────────────────────

async fn ollama_chat(req: DelegateRequest<'_>) -> Result<String, String> {
    const URL: &str = "http://localhost:11434/api/chat";

    let body = json!({
        "model": req.model,
        "messages": [
            { "role": "system", "content": req.agent_role },
            { "role": "user",   "content": req.task       },
        ],
        // stream=false → single JSON blob response (not NDJSON).
        "stream": false,
    });

    let client = reqwest::Client::builder()
        // Generous timeout — local models can be slow on first inference.
        .timeout(std::time::Duration::from_secs(300))
        .build()
        .map_err(|e| format!("swarm/ollama: failed to build HTTP client: {e}"))?;

    let resp = client
        .post(URL)
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("swarm/ollama: request failed — is Ollama running? ({e})"))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        return Err(format!("swarm/ollama: HTTP {status} — {text}"));
    }

    let json: Value = resp
        .json()
        .await
        .map_err(|e| format!("swarm/ollama: failed to parse response JSON: {e}"))?;

    // Ollama /api/chat (non-streaming) shape:
    //   { "message": { "role": "assistant", "content": "<reply>" }, ... }
    json["message"]["content"]
        .as_str()
        .map(ToOwned::to_owned)
        .ok_or_else(|| format!("swarm/ollama: unexpected response shape: {json}"))
}

// ── OpenAI ────────────────────────────────────────────────────────────────────

async fn openai_chat(req: DelegateRequest<'_>) -> Result<String, String> {
    // Fail fast with a clear message rather than a cryptic 401.
    let api_key = std::env::var("OPENAI_API_KEY")
        .map_err(|_| "swarm/openai: OPENAI_API_KEY env var is not set".to_string())?;

    const URL: &str = "https://api.openai.com/v1/chat/completions";

    let body = json!({
        "model": req.model,
        "messages": [
            { "role": "system", "content": req.agent_role },
            { "role": "user",   "content": req.task       },
        ],
    });

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(120))
        .build()
        .map_err(|e| format!("swarm/openai: failed to build HTTP client: {e}"))?;

    let resp = client
        .post(URL)
        .bearer_auth(&api_key)
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("swarm/openai: request failed: {e}"))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        return Err(format!("swarm/openai: HTTP {status} — {text}"));
    }

    let json: Value = resp
        .json()
        .await
        .map_err(|e| format!("swarm/openai: failed to parse response JSON: {e}"))?;

    // OpenAI chat completions shape:
    //   { "choices": [ { "message": { "content": "<reply>" } } ] }
    json["choices"][0]["message"]["content"]
        .as_str()
        .map(ToOwned::to_owned)
        .ok_or_else(|| format!("swarm/openai: unexpected response shape: {json}"))
}
