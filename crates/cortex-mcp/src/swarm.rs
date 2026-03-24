//! Swarm client — blocking delegation via centralized inference settings.
//!
//! The MCP process fetches daemon-managed inference settings from
//! `cortex-sync` / `cortex-daemon` and routes sub-agent requests through that
//! configured provider instead of using hardcoded local URLs or environment
//! variables.

use cortex_sync::api::DASHBOARD_BASE_URL;
use serde_json::{Value, json};
use tracing::{Instrument, info_span};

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
    crate::GLOBAL_RUNTIME.block_on(delegate_async(req))
}

/// Fan-out a list of independent tasks to concurrent Tokio sub-tasks and
/// aggregate their results into a single Markdown string.
///
/// Each task is spawned as its own `tokio::spawn` future so they run in
/// parallel.  Individual failures are captured in-line rather than aborting
/// the whole batch.
pub fn delegate_concurrent(agent_role: &str, tasks: Vec<String>) -> Result<String, String> {
    let role = agent_role.to_owned();
    crate::GLOBAL_RUNTIME.block_on(async move {
        tracing::info!(
            target: "cortex_swarm",
            agent_role = %role,
            task_count = tasks.len(),
            "starting concurrent swarm delegation"
        );

        // Fetch inference settings once — all sub-tasks share the same config.
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(300))
            .build()
            .map_err(|e| format!("swarm/concurrent: failed to build HTTP client: {e}"))?;

        let settings = std::sync::Arc::new(fetch_inference_settings(&client).await?);
        let client = std::sync::Arc::new(client);

        // Spawn one Tokio task per input task.
        let handles: Vec<_> = tasks
            .iter()
            .enumerate()
            .map(|(index, task)| {
                let role = role.clone();
                let task = task.clone();
                let task_id = format!("Task-{}", index + 1);
                let settings = std::sync::Arc::clone(&settings);
                let client = std::sync::Arc::clone(&client);
                let span = info_span!(
                    "sub_agent",
                    task_id = %task_id,
                    agent_role = %role,
                    model = %settings.model,
                    provider = %settings.provider,
                );
                tokio::spawn(
                    async move {
                        tracing::info!(target: "cortex_swarm", task = %task, "sub-agent task started");
                        let req = DelegateRequest {
                            agent_role: &role,
                            task: &task,
                        };
                        let outcome = match settings.provider.trim().to_ascii_lowercase().as_str() {
                            "ollama" => ollama_chat(&client, req, &settings).await,
                            "openai" | "lmstudio" | "openrouter" => {
                                openai_compatible_chat(&client, req, &settings).await
                            }
                            other => Err(format!(
                                "swarm/concurrent: unsupported provider '{other}'"
                            )),
                        };

                        match &outcome {
                            Ok(_) => tracing::info!(target: "cortex_swarm", "sub-agent task completed"),
                            Err(error) => tracing::error!(target: "cortex_swarm", error = %error, "sub-agent task failed"),
                        }

                        outcome
                    }
                    .instrument(span),
                )
            })
            .collect();

        // Wait for all sub-tasks to complete (join_all never cancels siblings on
        // failure — every handle is awaited regardless).
        let outcomes = futures_util::future::join_all(handles).await;
        tracing::info!(target: "cortex_swarm", completed = outcomes.len(), "all sub-agent tasks joined");

        // Aggregate into a Markdown report.
        let mut parts: Vec<String> = Vec::with_capacity(tasks.len());
        for (i, (task, outcome)) in tasks.iter().zip(outcomes).enumerate() {
            let task_num = i + 1;
            let result_text = match outcome {
                Err(join_err) => {
                    tracing::error!(target: "cortex_swarm", task_num, error = %join_err, "sub-agent join failed");
                    format!("Task execution failed unexpectedly: {join_err}")
                }
                Ok(Err(agent_err)) => {
                    if agent_err.contains("request failed via centralized inference hub")
                        || agent_err.contains("failed to fetch centralized inference settings")
                    {
                        "Offline fallback: inference backend unreachable; task accepted but not executed. Configure centralized inference settings and retry.".to_string()
                    } else {
                        format!("Sub-agent error: {agent_err}")
                    }
                }
                Ok(Ok(reply)) => reply,
            };
            parts.push(format!(
                "## Task {task_num}: {task}\n\n{result_text}"
            ));
        }
        tracing::info!(target: "cortex_swarm", "concurrent swarm delegation aggregated");
        Ok(parts.join("\n\n---\n\n"))
    })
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
    .get(format!("{DASHBOARD_BASE_URL}/api/inference/settings"))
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
