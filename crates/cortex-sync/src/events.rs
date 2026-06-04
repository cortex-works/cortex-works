use std::sync::LazyLock;

use tokio::sync::broadcast;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SyncEvent {
    MemoryUpdated {
        action: String,
        id: Option<String>,
        project_path: Option<String>,
    },
    RuleUpdated {
        scope: String,
    },
    ChronosCheckpointCreated {
        tag: Option<String>,
        namespace: Option<String>,
    },
    ChatHistoryUpdated {
        action: String,
        id: Option<String>,
    },
    QueueUpdated {
        action: String,
        id: Option<String>,
    },
    TopicUpdated {
        id: String,
    },
    WorkProjectUpdated {
        action: String,
        id: String,
        updated_at: Option<String>,
    },
    WorkTaskUpdated {
        action: String,
        id: String,
        project_id: String,
        status: Option<String>,
        updated_at: Option<String>,
    },
    WorkDocUpdated {
        action: String,
        id: String,
        project_id: String,
        updated_at: Option<String>,
    },
    WorkAttachmentUpdated {
        action: String,
        id: String,
        project_id: String,
        entity_type: String,
        entity_id: String,
    },
    WorkLinkUpdated {
        action: String,
        id: String,
        project_id: String,
    },
    WorkCommentUpdated {
        action: String,
        id: String,
        project_id: String,
        entity_type: String,
        entity_id: String,
    },
    WorkEventAppended {
        action: String,
        id: String,
        project_id: String,
        entity_type: String,
        entity_id: String,
    },
}

impl SyncEvent {
    pub fn event_name(&self) -> &'static str {
        match self {
            Self::MemoryUpdated { .. } => "MemoryUpdated",
            Self::RuleUpdated { .. } => "RuleUpdated",
            Self::ChronosCheckpointCreated { .. } => "ChronosCheckpointCreated",
            Self::ChatHistoryUpdated { .. } => "ChatHistoryUpdated",
            Self::QueueUpdated { .. } => "QueueUpdated",
            Self::TopicUpdated { .. } => "TopicUpdated",
            Self::WorkProjectUpdated { .. } => "WorkProjectUpdated",
            Self::WorkTaskUpdated { .. } => "WorkTaskUpdated",
            Self::WorkDocUpdated { .. } => "WorkDocUpdated",
            Self::WorkAttachmentUpdated { .. } => "WorkAttachmentUpdated",
            Self::WorkLinkUpdated { .. } => "WorkLinkUpdated",
            Self::WorkCommentUpdated { .. } => "WorkCommentUpdated",
            Self::WorkEventAppended { .. } => "WorkEventAppended",
        }
    }
}

static GLOBAL_EVENT_BUS: LazyLock<broadcast::Sender<SyncEvent>> = LazyLock::new(|| {
    let (tx, _) = broadcast::channel(256);
    tx
});

pub fn subscribe() -> broadcast::Receiver<SyncEvent> {
    GLOBAL_EVENT_BUS.subscribe()
}

pub fn publish(event: SyncEvent) {
    let _ = GLOBAL_EVENT_BUS.send(event);
}
