use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use cortex_db::project_work_store::{
    WORK_DOC_STATUS_ARCHIVED, WORK_DOC_STATUS_DRAFT, WORK_DOC_STATUS_PUBLISHED,
    WORK_PROJECT_DEFAULT_KEY, WORK_PROJECT_STATUS_ACTIVE, WORK_PROJECT_STATUS_ARCHIVED,
    WORK_TASK_PRIORITY_HIGH, WORK_TASK_PRIORITY_LOW, WORK_TASK_PRIORITY_MEDIUM,
    WORK_TASK_PRIORITY_URGENT, WORK_TASK_STATUS_BACKLOG, WORK_TASK_STATUS_BLOCKED,
    WORK_TASK_STATUS_DONE, WORK_TASK_STATUS_IN_PROGRESS, WORK_TASK_STATUS_REVIEW,
    WORK_TASK_STATUS_TODO, WorkActor, WorkAttachment, WorkComment, WorkDoc, WorkEvent, WorkLink,
    WorkProject, WorkSearchResult, WorkTask,
};

pub const WORK_DEFAULT_LIMIT: usize = 50;
pub const WORK_MAX_LIMIT: usize = 200;

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct WorkListQuery {
    pub status: Option<String>,
    pub priority: Option<String>,
    pub q: Option<String>,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct WorkRelationQuery {
    pub entity_type: Option<String>,
    pub entity_id: Option<String>,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct WorkSearchQuery {
    pub project_id: Option<String>,
    pub q: Option<String>,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WorkMutation<T> {
    pub item: T,
    pub actor: Option<WorkActor>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ActorOnlyPayload {
    pub actor: Option<WorkActor>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WorkProjectCreatePayload {
    pub name: String,
    pub key: String,
    pub description: String,
    pub codebase_path: String,
    pub source: String,
    pub settings: Value,
    pub data: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WorkProjectUpdatePayload {
    pub name: Option<String>,
    pub key: Option<String>,
    pub description: Option<String>,
    pub status: Option<String>,
    pub codebase_path: Option<String>,
    pub overview_doc_id: Option<String>,
    pub source: Option<String>,
    pub settings: Option<Value>,
    pub data: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WorkTaskCreatePayload {
    pub task_key: Option<String>,
    pub title: String,
    pub description: String,
    pub status: String,
    pub priority: String,
    pub labels: Vec<String>,
    pub assignee_agent_id: String,
    pub acceptance_criteria: Vec<String>,
    pub sort_order: Option<i64>,
    pub parent_id: String,
    pub sprint_id: String,
    pub task_type: String,
    pub source_surface: String,
    pub codebase_path: String,
    pub estimate_points: i64,
    pub due_at: String,
    pub refs: Vec<String>,
    pub reporter_agent_id: String,
    pub data: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WorkTaskUpdatePayload {
    pub task_key: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub status: Option<String>,
    pub priority: Option<String>,
    pub labels: Option<Vec<String>>,
    pub assignee_agent_id: Option<String>,
    pub acceptance_criteria: Option<Vec<String>>,
    pub sort_order: Option<i64>,
    pub parent_id: Option<String>,
    pub sprint_id: Option<String>,
    pub task_type: Option<String>,
    pub source_surface: Option<String>,
    pub codebase_path: Option<String>,
    pub estimate_points: Option<i64>,
    pub progress: Option<i64>,
    pub due_at: Option<String>,
    pub closed_at: Option<String>,
    pub refs: Option<Vec<String>>,
    pub reporter_agent_id: Option<String>,
    pub data: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WorkTaskMovePayload {
    pub status: String,
    pub sort_order: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WorkDocCreatePayload {
    pub title: String,
    pub slug: String,
    pub body: String,
    pub status: String,
    pub labels: Vec<String>,
    pub parent_id: String,
    pub doc_type: String,
    pub path: String,
    pub created_by: String,
    pub data: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WorkDocUpdatePayload {
    pub title: Option<String>,
    pub slug: Option<String>,
    pub body: Option<String>,
    pub status: Option<String>,
    pub labels: Option<Vec<String>>,
    pub parent_id: Option<String>,
    pub doc_type: Option<String>,
    pub path: Option<String>,
    pub created_by: Option<String>,
    pub updated_by: Option<String>,
    pub data: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WorkCommentCreatePayload {
    pub entity_type: String,
    pub entity_id: String,
    pub body: String,
    pub data: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WorkLinkCreatePayload {
    pub source_type: String,
    pub source_id: String,
    pub target_type: String,
    pub target_id: String,
    pub target_uri: String,
    pub relation: String,
    pub confidence: f32,
    pub created_by: String,
    pub data: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WorkLinkUpdatePayload {
    pub source_type: Option<String>,
    pub source_id: Option<String>,
    pub target_type: Option<String>,
    pub target_id: Option<String>,
    pub target_uri: Option<String>,
    pub relation: Option<String>,
    pub confidence: Option<f32>,
    pub created_by: Option<String>,
    pub data: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WorkAttachmentCreatePayload {
    pub entity_type: String,
    pub entity_id: String,
    #[serde(alias = "file_name")]
    pub name: String,
    #[serde(alias = "mime_type", alias = "content_type")]
    pub content_type: String,
    pub storage_uri: String,
    #[serde(alias = "file_size", alias = "size_bytes")]
    pub size_bytes: i64,
    pub content_hash: String,
    pub summary: String,
    pub created_by: String,
    pub data: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WorkAttachmentUpdatePayload {
    pub entity_type: Option<String>,
    pub entity_id: Option<String>,
    #[serde(alias = "file_name")]
    pub name: Option<String>,
    #[serde(alias = "mime_type", alias = "content_type")]
    pub content_type: Option<String>,
    pub storage_uri: Option<String>,
    #[serde(alias = "file_size", alias = "size_bytes")]
    pub size_bytes: Option<i64>,
    pub content_hash: Option<String>,
    pub summary: Option<String>,
    pub created_by: Option<String>,
    pub data: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WorkEventCreatePayload {
    pub entity_type: String,
    pub entity_id: String,
    pub action: String,
    pub summary: String,
    pub source_surface: String,
    pub before_json: String,
    pub after_json: String,
    pub memory_entry_id: String,
    pub data: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WorkOverviewStats {
    pub total_tasks: usize,
    pub in_progress_tasks: usize,
    pub blocked_tasks: usize,
    pub done_tasks: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WorkOverview {
    pub project: WorkProject,
    pub stats: WorkOverviewStats,
    pub recent_tasks: Vec<WorkTask>,
    pub recent_docs: Vec<WorkDoc>,
    pub recent_activity: Vec<WorkEvent>,
}

pub fn clamp_limit(limit: Option<usize>, default_limit: usize) -> usize {
    limit.unwrap_or(default_limit).clamp(1, WORK_MAX_LIMIT)
}

pub fn normalize_offset(offset: Option<usize>) -> usize {
    offset.unwrap_or(0)
}

pub fn empty_to_none(value: Option<String>) -> Option<String> {
    value.and_then(|value| {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    })
}

pub fn merge_data(current: Value, next: Option<Value>) -> Value {
    match next {
        Some(value) => value,
        None => current,
    }
}

pub fn validate_relation_filter(
    entity_type: &Option<String>,
    entity_id: &Option<String>,
) -> Result<(), String> {
    let has_type = empty_to_none(entity_type.clone()).is_some();
    let has_id = empty_to_none(entity_id.clone()).is_some();
    if has_type ^ has_id {
        Err("entity_type and entity_id must be provided together".to_string())
    } else {
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(default)]
pub struct WorkListResponse<T: Serialize + Default> {
    pub ok: bool,
    pub items: T,
    pub total: usize,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct WorkOverviewUpdatePayload {
    pub body: String,
    pub title: Option<String>,
    pub path: Option<String>,
    pub actor: Option<WorkActor>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct WorkMemoryLinkPayload {
    pub limit: Option<usize>,
    pub actor: Option<WorkActor>,
}
