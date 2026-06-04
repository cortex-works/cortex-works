use std::path::PathBuf;
use std::sync::{LazyLock, RwLock};

use anyhow::{Context, Result};

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct FleetInferenceConfig {
    pub provider: String,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct FleetConfigPayload {
    pub agent_rules: String,
    pub inference: FleetInferenceConfig,
}

static FLEET_CONFIG_CACHE: LazyLock<RwLock<Option<FleetConfigPayload>>> =
    LazyLock::new(|| RwLock::new(None));

pub fn cache(payload: FleetConfigPayload) -> Result<()> {
    persist_scout_config(&payload)?;
    let mut guard = FLEET_CONFIG_CACHE
        .write()
        .map_err(|_| anyhow::anyhow!("fleet config cache poisoned"))?;
    *guard = Some(payload);
    Ok(())
}

pub fn cached() -> Option<FleetConfigPayload> {
    FLEET_CONFIG_CACHE
        .read()
        .ok()
        .and_then(|guard| guard.clone())
}

fn persist_scout_config(payload: &FleetConfigPayload) -> Result<()> {
    let path = scout_config_path().context("resolve cortex-scout config path")?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("create config directory {}", parent.display()))?;
    }

    let mut root = match std::fs::read_to_string(&path) {
        Ok(raw) => serde_json::from_str::<serde_json::Value>(&raw)
            .unwrap_or_else(|_| serde_json::json!({})),
        Err(_) => serde_json::json!({}),
    };

    if !root.is_object() {
        root = serde_json::json!({});
    }

    let root_obj = root
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("cortex-scout config root is not an object"))?;
    root_obj.insert(
        "agent_rules".to_string(),
        serde_json::Value::String(payload.agent_rules.clone()),
    );

    let deep_research = root_obj
        .entry("deep_research".to_string())
        .or_insert_with(|| serde_json::json!({}));
    if !deep_research.is_object() {
        *deep_research = serde_json::json!({});
    }
    let deep_research_obj = deep_research
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("deep_research config is not an object"))?;
    deep_research_obj.insert(
        "llm_base_url".to_string(),
        serde_json::Value::String(payload.inference.base_url.clone()),
    );
    deep_research_obj.insert(
        "llm_api_key".to_string(),
        serde_json::Value::String(payload.inference.api_key.clone()),
    );
    deep_research_obj.insert(
        "llm_model".to_string(),
        serde_json::Value::String(payload.inference.model.clone()),
    );

    let encoded = serde_json::to_string_pretty(&root)?;
    std::fs::write(&path, encoded)
        .with_context(|| format!("write cortex-scout config {}", path.display()))?;
    Ok(())
}

fn scout_config_path() -> Option<PathBuf> {
    let home = std::env::var("HOME")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| {
            std::env::var("USERPROFILE")
                .ok()
                .filter(|value| !value.trim().is_empty())
        })?;
    Some(
        PathBuf::from(home)
            .join(".cortex")
            .join("cortex-scout.json"),
    )
}
