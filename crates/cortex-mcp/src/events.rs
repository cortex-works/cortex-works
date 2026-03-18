use std::sync::LazyLock;

use reqwest::Client;
use serde_json::{Map, Value};

const SYNC_EVENT_BRIDGE_URL: &str = "http://127.0.0.1:47474/api/internal/events/fire";

static HTTP_CLIENT: LazyLock<Client> = LazyLock::new(Client::new);

fn sync_event_type(event_name: &str) -> Option<&'static str> {
    match event_name {
        "MemoryUpdated" => Some("memory_updated"),
        "RuleUpdated" => Some("rule_updated"),
        "ChronosCheckpointCreated" => Some("chronos_checkpoint_created"),
        "ChatHistoryUpdated" => Some("chat_history_updated"),
        "QueueUpdated" => Some("queue_updated"),
        "TopicUpdated" => Some("topic_updated"),
        _ => None,
    }
}

pub fn fire_sync_event(event_name: &str, payload: Value) {
    let Some(event_type) = sync_event_type(event_name) else {
        tracing::warn!(target: "cortex_sync_bridge", event = %event_name, "Unknown sync event name");
        return;
    };
    let event_name = event_name.to_string();

    let mut body: Map<String, Value> = match payload {
        Value::Object(map) => map,
        Value::Null => Map::new(),
        _ => {
            tracing::warn!(
                target: "cortex_sync_bridge",
                event = %event_name,
                "Sync event payload must be a JSON object"
            );
            return;
        }
    };
    body.insert("type".to_string(), Value::String(event_type.to_string()));

    crate::GLOBAL_RUNTIME.spawn(async move {
        match HTTP_CLIENT
            .post(SYNC_EVENT_BRIDGE_URL)
            .json(&Value::Object(body))
            .send()
            .await
        {
            Ok(response) if response.status().is_success() => {}
            Ok(response) => tracing::warn!(
                target: "cortex_sync_bridge",
                event = %event_name,
                status = %response.status(),
                "Sync event bridge returned non-success status"
            ),
            Err(error) => tracing::warn!(
                target: "cortex_sync_bridge",
                event = %event_name,
                error = %error,
                "Failed to POST sync event bridge"
            ),
        }
    });
}
