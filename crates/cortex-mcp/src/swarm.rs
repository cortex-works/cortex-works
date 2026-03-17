//! Swarm client — blocking delegation via centralized inference settings.
//!
//! The MCP process fetches daemon-managed inference settings from
//! `cortex-sync` / `cortex-daemon` and routes sub-agent requests through that
//! configured provider instead of using hardcoded local URLs or environment
//! variables.

use serde_json::{Value, json};

const INFERENCE_SETTINGS_URL: &str = "http://127.0.0.1:47474/api/inference/settings";

pub struct DelegateRequest<'a> {
    pub agent_role: &'a str,
    pub task: &'a str,
}

#[derive(Debug, serde::Deserialize)]
struct InferenceSettings {
    provider: String,
    url: String,
    api_key: String,
    model: String,
}

pub fn delegate(req: DelegateRequest<'_>) -> Result<String, String> {
    let rt = tokio::runtime::Runtime::new()
        .map_err(|e| format!("swarm: failed to create tokio runtime: {e}"))?;
    rt.block_on(delegate_async(req))
}

async fn delegate_async(req: DelegateRequest<'_>) -> Result<String, String> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(300))
        .build()
        .map_err(|e| format!("swarm: failed to build HTTP client: {e}"))?;

    let settings = fetch_inference_settings(&client).await?;

    match settings.provider.trim().to_ascii_lowercase().as_str() {
        "ollama" => ollama_chat(&client, req, &settings).await,
        "openai" | "lmstudio" | "openrouter" => {
            openai_compatible_chat(&client, req, &settings).await
        }
        other => Err(format!(
            "swarm: unsupported centralized inference provider '{other}'"
        )),
    }
}

async fn fetch_inference_settings(client: &reqwest::Client) -> Result<InferenceSettings, String> {
    let resp = client
        .get(INFERENCE_SETTINGS_URL)
        .send()
        .await
        .map_err(|e| format!("swarm: failed to fetch centralized inference settings: {e}"))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        return Err(format!("swarm: inference settings HTTP {status} — {text}"));
    }

    resp.json()
        .await
        .map_err(|e| format!("swarm: failed to parse inference settings response: {e}"))
}

fn resolve_chat_endpoint(settings: &InferenceSettings) -> Result<String, String> {
    let base = settings.url.trim().trim_end_matches('/');
    if base.is_empty() {
        return Err("swarm: centralized inference settings contain an empty base URL".to_string());
    }

    let provider = settings.provider.trim().to_ascii_lowercase();
    Ok(if provider == "ollama" {
        if base.ends_with("/api/chat") || base.contains("/api/chat?") {
            base.to_string()
        } else {
            format!("{base}/api/chat")
        }
    } else if base.ends_with("/v1") || base.contains("/v1/") {
        format!("{base}/chat/completions")
    } else {
        format!("{base}/v1/chat/completions")
    })
}

async fn ollama_chat(
    client: &reqwest::Client,
    req: DelegateRequest<'_>,
    settings: &InferenceSettings,
) -> Result<String, String> {
    let url = resolve_chat_endpoint(settings)?;

    let body = json!({
        "model": settings.model,
        "messages": [
            { "role": "system", "content": req.agent_role },
            { "role": "user",   "content": req.task       }
        ],
        "stream": false,
    });

    let resp = client
        .post(url)
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("swarm/ollama: request failed via centralized inference hub ({e})"))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        return Err(format!("swarm/ollama: HTTP {status} — {text}"));
    }

    let json: Value = resp
        .json()
        .await
        .map_err(|e| format!("swarm/ollama: failed to parse response JSON: {e}"))?;

    json["message"]["content"]
        .as_str()
        .map(ToOwned::to_owned)
        .ok_or_else(|| format!("swarm/ollama: unexpected response shape: {json}"))
}

async fn openai_compatible_chat(
    client: &reqwest::Client,
    req: DelegateRequest<'_>,
    settings: &InferenceSettings,
) -> Result<String, String> {
    let url = resolve_chat_endpoint(settings)?;

    let body = json!({
        "model": settings.model,
        "messages": [
            { "role": "system", "content": req.agent_role },
            { "role": "user",   "content": req.task       }
        ]
    });

    let mut request = client.post(url).json(&body);
    if !settings.api_key.trim().is_empty() {
        request = request.bearer_auth(settings.api_key.trim());
    }

    let resp = request
        .send()
        .await
        .map_err(|e| format!("swarm/openai-compatible: request failed: {e}"))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        return Err(format!("swarm/openai-compatible: HTTP {status} — {text}"));
    }

    let json: Value = resp
        .json()
        .await
        .map_err(|e| format!("swarm/openai-compatible: failed to parse response JSON: {e}"))?;

    json["choices"][0]["message"]["content"]
        .as_str()
        .map(ToOwned::to_owned)
        .ok_or_else(|| format!("swarm/openai-compatible: unexpected response shape: {json}"))
}
