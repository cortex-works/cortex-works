use serde_json::{Value, json};

pub struct ResolvedLlm {
    pub url: String,
    pub api_key: String,
    pub provider: String,
    pub model: String,
}

pub fn resolve_llm_endpoint() -> Option<ResolvedLlm> {
    if let Some(settings_path) =
        dirs::home_dir().map(|h| h.join(".cortex").join("inference_settings.json"))
    {
        if let Ok(raw) = std::fs::read_to_string(&settings_path) {
            if let Ok(v) = serde_json::from_str::<Value>(&raw) {
                let base = v["url"]
                    .as_str()
                    .unwrap_or("")
                    .trim_end_matches('/')
                    .to_string();
                let provider = v["provider"]
                    .as_str()
                    .unwrap_or("openai")
                    .trim()
                    .to_ascii_lowercase();
                let api_key = v["api_key"].as_str().unwrap_or("").to_string();
                let model = v["model"].as_str().unwrap_or("embedded").to_string();
                if !base.is_empty() {
                    return Some(ResolvedLlm {
                        url: completions_url(&base, &provider),
                        api_key,
                        provider,
                        model: if model.trim().is_empty() {
                            "embedded".to_string()
                        } else {
                            model
                        },
                    });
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
            return Some(ResolvedLlm {
                url: format!("http://127.0.0.1:{port}/v1/chat/completions"),
                api_key: String::new(),
                provider: "openai".to_string(),
                model: "embedded".to_string(),
            });
        }
    }

    None
}

pub fn call_endpoint(
    llm: &ResolvedLlm,
    system_prompt: &str,
    user_prompt: &str,
    temperature: f64,
    max_tokens: u32,
) -> Result<String, String> {
    let body = if llm.provider == "ollama" {
        json!({
            "model": llm.model,
            "messages": [
                {"role": "system", "content": system_prompt},
                {"role": "user",   "content": user_prompt}
            ],
            "stream": false,
            "think": false,
            "options": {
                "temperature": temperature,
                "num_predict": max_tokens
            }
        })
    } else {
        json!({
            "model": llm.model,
            "temperature": temperature,
            "max_tokens": max_tokens,
            "messages": [
                {"role": "system", "content": system_prompt},
                {"role": "user",   "content": user_prompt}
            ]
        })
    };

    let req = ureq::post(&llm.url).set("Content-Type", "application/json");
    let req = if llm.api_key.trim().is_empty() {
        req
    } else {
        req.set("Authorization", &format!("Bearer {}", llm.api_key.trim()))
    };

    let resp = req
        .send_json(body)
        .map_err(|e| format!("LLM request failed (url={}): {e}", llm.url))?;
    let json: Value = resp
        .into_json()
        .map_err(|e| format!("LLM response JSON parse failed: {e}"))?;

    extract_response_text(&json).ok_or_else(|| {
        format!(
            "LLM returned no content. Full response: {}",
            serde_json::to_string_pretty(&json).unwrap_or_default()
        )
    })
}

fn completions_url(base: &str, provider: &str) -> String {
    if provider == "ollama" {
        if base.ends_with("/api/chat") || base.contains("/api/chat?") {
            base.to_string()
        } else {
            format!("{base}/api/chat")
        }
    } else if base.ends_with("/v1/chat/completions") || base.contains("/v1/chat/completions?") {
        base.to_string()
    } else if base.ends_with("/chat/completions") || base.contains("/chat/completions?") {
        base.to_string()
    } else if base.ends_with("/v1") || base.contains("/v1/") {
        format!("{base}/chat/completions")
    } else {
        format!("{base}/v1/chat/completions")
    }
}

fn extract_response_text(json: &Value) -> Option<String> {
    [
        json.get("choices")
            .and_then(|choices| choices.as_array())
            .and_then(|choices| choices.first())
            .and_then(|choice| choice.get("message"))
            .and_then(|message| message.get("content"))
            .and_then(Value::as_str),
        json.get("choices")
            .and_then(|choices| choices.as_array())
            .and_then(|choices| choices.first())
            .and_then(|choice| choice.get("text"))
            .and_then(Value::as_str),
        json.get("message")
            .and_then(|message| message.get("content"))
            .and_then(Value::as_str),
        json.get("response").and_then(Value::as_str),
    ]
    .into_iter()
    .flatten()
    .map(str::trim)
    .find(|text| !text.is_empty())
    .map(ToOwned::to_owned)
}