use anyhow::{Result, anyhow, bail};
use arrow_array::{
    Array, FixedSizeListArray, Float32Array, Int64Array, RecordBatch, RecordBatchIterator,
    StringArray,
};
use arrow_schema::{DataType, Field, Schema, SchemaRef};
use chrono::Utc;
use futures_util::TryStreamExt;
use lancedb::query::{ExecutableQuery, QueryBase};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::sync::Arc;
use uuid::Uuid;

use crate::{LanceDb, block};

const VECTOR_DIM: i32 = 512;

const TABLE_PROJECTS: &str = "work_projects";
const TABLE_TASKS: &str = "work_tasks";
const TABLE_DOCS: &str = "work_docs";
const TABLE_COMMENTS: &str = "work_comments";
const TABLE_LINKS: &str = "work_links";
const TABLE_ATTACHMENTS: &str = "work_attachments";
const TABLE_EVENTS: &str = "work_events";

pub const WORK_PROJECT_DEFAULT_KEY: &str = "WORK";
pub const WORK_PROJECT_STATUS_ACTIVE: &str = "active";
pub const WORK_PROJECT_STATUS_ARCHIVED: &str = "archived";

pub const WORK_TASK_STATUS_BACKLOG: &str = "backlog";
pub const WORK_TASK_STATUS_TODO: &str = "todo";
pub const WORK_TASK_STATUS_IN_PROGRESS: &str = "in_progress";
pub const WORK_TASK_STATUS_REVIEW: &str = "review";
pub const WORK_TASK_STATUS_DONE: &str = "done";
pub const WORK_TASK_STATUS_BLOCKED: &str = "blocked";

pub const WORK_TASK_PRIORITY_LOW: &str = "low";
pub const WORK_TASK_PRIORITY_MEDIUM: &str = "medium";
pub const WORK_TASK_PRIORITY_HIGH: &str = "high";
pub const WORK_TASK_PRIORITY_URGENT: &str = "urgent";

pub const WORK_DOC_STATUS_DRAFT: &str = "draft";
pub const WORK_DOC_STATUS_PUBLISHED: &str = "published";
pub const WORK_DOC_STATUS_ARCHIVED: &str = "archived";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkActor {
    pub kind: String,
    pub id: String,
    pub source_surface: String,
    pub display_name: String,
    pub source_ide: String,
    pub machine_name: String,
    pub os_user: String,
}

impl Default for WorkActor {
    fn default() -> Self {
        Self {
            kind: "studio_user".to_string(),
            id: "local".to_string(),
            source_surface: "studio".to_string(),
            display_name: String::new(),
            source_ide: String::new(),
            machine_name: String::new(),
            os_user: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WorkProject {
    pub id: String,
    pub name: String,
    pub key: String,
    pub description: String,
    pub status: String,
    pub codebase_path: String,
    pub overview_doc_id: String,
    pub source: String,
    pub last_activity_at: String,
    pub settings: Value,
    pub created_at: String,
    pub updated_at: String,
    pub archived_at: String,
    pub deleted_at: String,
    pub data: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WorkTask {
    pub id: String,
    pub project_id: String,
    pub task_key: String,
    pub title: String,
    pub description: String,
    pub status: String,
    pub priority: String,
    pub labels: Vec<String>,
    pub assignee_agent_id: String,
    pub acceptance_criteria: Vec<String>,
    pub sort_order: i64,
    pub parent_id: String,
    pub sprint_id: String,
    pub task_type: String,
    pub source_surface: String,
    pub codebase_path: String,
    pub estimate_points: i64,
    pub progress: i64,
    pub due_at: String,
    pub closed_at: String,
    pub refs: Vec<String>,
    pub reporter_agent_id: String,
    pub created_at: String,
    pub updated_at: String,
    pub archived_at: String,
    pub deleted_at: String,
    pub data: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WorkDoc {
    pub id: String,
    pub project_id: String,
    pub title: String,
    pub slug: String,
    pub body: String,
    pub version: i64,
    pub status: String,
    pub labels: Vec<String>,
    pub parent_id: String,
    pub doc_type: String,
    pub path: String,
    pub created_by: String,
    pub updated_by: String,
    pub created_at: String,
    pub updated_at: String,
    pub archived_at: String,
    pub deleted_at: String,
    pub data: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WorkComment {
    pub id: String,
    pub project_id: String,
    pub entity_type: String,
    pub entity_id: String,
    pub body: String,
    pub actor: WorkActor,
    pub created_at: String,
    pub updated_at: String,
    pub data: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WorkLink {
    pub id: String,
    pub project_id: String,
    pub source_type: String,
    pub source_id: String,
    pub target_type: String,
    pub target_id: String,
    pub target_uri: String,
    pub relation: String,
    pub confidence: f32,
    pub created_by: String,
    pub created_at: String,
    pub updated_at: String,
    pub deleted_at: String,
    pub data: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WorkAttachment {
    pub id: String,
    pub project_id: String,
    pub entity_type: String,
    pub entity_id: String,
    #[serde(alias = "file_name")]
    pub name: String,
    #[serde(alias = "mime_type")]
    pub content_type: String,
    pub storage_uri: String,
    #[serde(alias = "file_size")]
    pub size_bytes: i64,
    pub content_hash: String,
    pub summary: String,
    pub created_by: String,
    pub created_at: String,
    pub updated_at: String,
    pub deleted_at: String,
    pub data: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WorkEvent {
    pub id: String,
    pub project_id: String,
    pub entity_type: String,
    pub entity_id: String,
    pub action: String,
    pub actor: WorkActor,
    pub summary: String,
    pub source_surface: String,
    pub before_json: String,
    pub after_json: String,
    pub memory_entry_id: String,
    pub created_at: String,
    pub data: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WorkSearchResult {
    pub entity_type: String,
    pub entity_id: String,
    pub title: String,
    pub snippet: String,
    pub project_id: String,
    pub score: Option<f32>,
    pub distance: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkListParams {
    pub status: Option<String>,
    pub priority: Option<String>,
    pub q: Option<String>,
    pub limit: usize,
    pub offset: usize,
}

impl Default for WorkListParams {
    fn default() -> Self {
        Self {
            status: None,
            priority: None,
            q: None,
            limit: 50,
            offset: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkRelationListParams {
    pub project_id: String,
    pub entity_type: Option<String>,
    pub entity_id: Option<String>,
    pub limit: usize,
    pub offset: usize,
}

impl Default for WorkRelationListParams {
    fn default() -> Self {
        Self {
            project_id: String::new(),
            entity_type: None,
            entity_id: None,
            limit: 50,
            offset: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkSearchParams {
    pub project_id: Option<String>,
    pub limit: usize,
    pub offset: usize,
    pub query_vector: Option<Vec<f32>>,
}

impl Default for WorkSearchParams {
    fn default() -> Self {
        Self {
            project_id: None,
            limit: 20,
            offset: 0,
            query_vector: None,
        }
    }
}

pub fn normalize_project_key(raw: &str) -> String {
    let mut normalized: String = raw
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .collect::<String>()
        .to_uppercase();

    if normalized.len() > 8 {
        normalized.truncate(8);
    }
    if normalized.len() < 2 {
        WORK_PROJECT_DEFAULT_KEY.to_string()
    } else {
        normalized
    }
}

pub fn create_project(db: &LanceDb, item: WorkProject) -> Result<WorkProject> {
    block(async {
        let project = normalize_project_for_create(item)?;
        if get_project_any_async(db, &project.id).await?.is_some() {
            bail!("project '{}' already exists", project.id);
        }
        write_project_async(db, &project).await?;
        Ok(project)
    })
}

pub fn get_project(db: &LanceDb, id: &str) -> Result<Option<WorkProject>> {
    block(get_project_async(db, id))
}

pub fn get_project_any(db: &LanceDb, id: &str) -> Result<Option<WorkProject>> {
    block(get_project_any_async(db, id))
}

pub fn list_projects(db: &LanceDb, params: WorkListParams) -> Result<Vec<WorkProject>> {
    block(async {
        let table = get_table(db, TABLE_PROJECTS, project_schema()).await?;
        let mut filters = vec!["deleted_at = ''".to_string()];
        if let Some(status) = clean_option(&params.status) {
            filters.push(format!("status = '{}'", esc(&status)));
        }
        if let Some(q) = clean_option(&params.q) {
            push_like_filter(&mut filters, &["name", "description", "data"], &q);
        }

        let mut items =
            read_entities::<WorkProject>(&query_batches(&table, join_filters(filters)).await?);
        items.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        Ok(paginate(items, params.offset, params.limit))
    })
}

pub fn update_project(db: &LanceDb, item: WorkProject) -> Result<Option<WorkProject>> {
    block(async {
        let existing = match get_project_any_async(db, &item.id).await? {
            Some(existing) => existing,
            None => return Ok(None),
        };
        let project = normalize_project_for_update(item, &existing)?;
        write_project_async(db, &project).await?;
        Ok(Some(project))
    })
}

pub fn archive_project(db: &LanceDb, id: &str) -> Result<bool> {
    delete_project(db, id)
}

pub fn delete_project(db: &LanceDb, id: &str) -> Result<bool> {
    block(async {
        let Some(mut project) = get_project_async(db, id).await? else {
            return Ok(false);
        };

        let now = now_iso();
        project.status = WORK_PROJECT_STATUS_ARCHIVED.to_string();
        if project.archived_at.is_empty() {
            project.archived_at = now.clone();
        }
        project.deleted_at = now.clone();
        project.updated_at = now;
        write_project_async(db, &project).await?;
        Ok(true)
    })
}

pub fn create_task(db: &LanceDb, item: WorkTask) -> Result<WorkTask> {
    block(async {
        let task = normalize_task_for_create(db, item).await?;
        if get_task_any_async(db, &task.id).await?.is_some() {
            bail!("task '{}' already exists", task.id);
        }
        write_task_async(db, &task).await?;
        Ok(task)
    })
}

pub fn get_task(db: &LanceDb, id: &str) -> Result<Option<WorkTask>> {
    block(get_task_async(db, id))
}

pub fn get_task_any(db: &LanceDb, id: &str) -> Result<Option<WorkTask>> {
    block(get_task_any_async(db, id))
}

pub fn list_tasks(db: &LanceDb, project_id: &str, params: WorkListParams) -> Result<Vec<WorkTask>> {
    block(async {
        let table = get_table(db, TABLE_TASKS, task_schema()).await?;
        let mut filters = vec![
            format!("project_id = '{}'", esc(project_id)),
            "deleted_at = ''".to_string(),
        ];
        if let Some(status) = clean_option(&params.status) {
            filters.push(format!("status = '{}'", esc(&status)));
        }
        if let Some(priority) = clean_option(&params.priority) {
            filters.push(format!("priority = '{}'", esc(&priority)));
        }
        if let Some(q) = clean_option(&params.q) {
            push_like_filter(
                &mut filters,
                &["task_key", "title", "description", "data"],
                &q,
            );
        }

        let mut items =
            read_entities::<WorkTask>(&query_batches(&table, join_filters(filters)).await?);
        items.sort_by(|a, b| {
            task_status_rank(&a.status)
                .cmp(&task_status_rank(&b.status))
                .then(a.sort_order.cmp(&b.sort_order))
                .then(b.updated_at.cmp(&a.updated_at))
        });
        Ok(paginate(items, params.offset, params.limit))
    })
}

pub fn update_task(db: &LanceDb, item: WorkTask) -> Result<Option<WorkTask>> {
    block(async {
        let existing = match get_task_any_async(db, &item.id).await? {
            Some(existing) => existing,
            None => return Ok(None),
        };
        let task = normalize_task_for_update(item, &existing)?;
        write_task_async(db, &task).await?;
        Ok(Some(task))
    })
}

pub fn move_task(
    db: &LanceDb,
    id: &str,
    status: &str,
    sort_order: Option<i64>,
) -> Result<Option<WorkTask>> {
    block(async {
        let Some(mut task) = get_task_async(db, id).await? else {
            return Ok(None);
        };

        let next_status = normalize_task_status(status);
        task.status = next_status.clone();
        task.sort_order = match sort_order {
            Some(value) if value >= 0 => value,
            _ => next_sort_order_async(db, &task.project_id, &next_status).await?,
        };
        task.updated_at = now_iso();
        task.archived_at = if task.status == WORK_TASK_STATUS_DONE {
            task.archived_at
        } else {
            String::new()
        };
        write_task_async(db, &task).await?;
        Ok(Some(task))
    })
}

pub fn delete_task(db: &LanceDb, id: &str) -> Result<bool> {
    block(async {
        let Some(mut task) = get_task_async(db, id).await? else {
            return Ok(false);
        };

        let now = now_iso();
        task.deleted_at = now.clone();
        task.updated_at = now;
        write_task_async(db, &task).await?;
        Ok(true)
    })
}

pub fn create_doc(db: &LanceDb, item: WorkDoc) -> Result<WorkDoc> {
    block(async {
        let doc = normalize_doc_for_create(item)?;
        if get_doc_any_async(db, &doc.id).await?.is_some() {
            bail!("doc '{}' already exists", doc.id);
        }
        write_doc_async(db, &doc).await?;
        Ok(doc)
    })
}

pub fn get_doc(db: &LanceDb, id: &str) -> Result<Option<WorkDoc>> {
    block(get_doc_async(db, id))
}

pub fn get_doc_any(db: &LanceDb, id: &str) -> Result<Option<WorkDoc>> {
    block(get_doc_any_async(db, id))
}

pub fn list_docs(db: &LanceDb, project_id: &str, params: WorkListParams) -> Result<Vec<WorkDoc>> {
    block(async {
        let table = get_table(db, TABLE_DOCS, doc_schema()).await?;
        let mut filters = vec![
            format!("project_id = '{}'", esc(project_id)),
            "deleted_at = ''".to_string(),
        ];
        if let Some(status) = clean_option(&params.status) {
            filters.push(format!("status = '{}'", esc(&status)));
        }
        if let Some(q) = clean_option(&params.q) {
            push_like_filter(&mut filters, &["title", "slug", "body", "data"], &q);
        }

        let mut items =
            read_entities::<WorkDoc>(&query_batches(&table, join_filters(filters)).await?);
        items.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        Ok(paginate(items, params.offset, params.limit))
    })
}

pub fn update_doc(db: &LanceDb, item: WorkDoc) -> Result<Option<WorkDoc>> {
    block(async {
        let existing = match get_doc_any_async(db, &item.id).await? {
            Some(existing) => existing,
            None => return Ok(None),
        };
        let doc = normalize_doc_for_update(item, &existing)?;
        write_doc_async(db, &doc).await?;
        Ok(Some(doc))
    })
}

pub fn delete_doc(db: &LanceDb, id: &str) -> Result<bool> {
    block(async {
        let Some(mut doc) = get_doc_async(db, id).await? else {
            return Ok(false);
        };

        let now = now_iso();
        doc.status = WORK_DOC_STATUS_ARCHIVED.to_string();
        doc.archived_at = now.clone();
        doc.deleted_at = now.clone();
        doc.updated_at = now;
        write_doc_async(db, &doc).await?;
        Ok(true)
    })
}

pub fn create_comment(db: &LanceDb, item: WorkComment) -> Result<WorkComment> {
    block(async {
        let comment = normalize_comment_for_create(item)?;
        let table = get_table(db, TABLE_COMMENTS, comment_schema()).await?;
        let batch = build_comment_batch(&comment)?;
        add_row(&table, batch, comment_schema()).await?;
        Ok(comment)
    })
}

pub fn list_comments(db: &LanceDb, params: WorkRelationListParams) -> Result<Vec<WorkComment>> {
    block(async {
        let table = get_table(db, TABLE_COMMENTS, comment_schema()).await?;
        let filters = relation_filters(&params, false);
        let mut items =
            read_entities::<WorkComment>(&query_batches(&table, join_filters(filters)).await?);
        items.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        Ok(paginate(items, params.offset, params.limit))
    })
}

pub fn create_link(db: &LanceDb, item: WorkLink) -> Result<WorkLink> {
    block(async {
        let link = normalize_link_for_create(item)?;
        if get_link_any_async(db, &link.id).await?.is_some() {
            bail!("link '{}' already exists", link.id);
        }
        write_link_async(db, &link).await?;
        Ok(link)
    })
}

pub fn get_link(db: &LanceDb, id: &str) -> Result<Option<WorkLink>> {
    block(get_link_async(db, id))
}

pub fn get_link_any(db: &LanceDb, id: &str) -> Result<Option<WorkLink>> {
    block(get_link_any_async(db, id))
}

pub fn list_links(db: &LanceDb, params: WorkRelationListParams) -> Result<Vec<WorkLink>> {
    block(async {
        let table = get_table(db, TABLE_LINKS, link_schema()).await?;
        let mut filters = relation_filters(&params, true);
        filters.push("deleted_at = ''".to_string());

        let mut items =
            read_entities::<WorkLink>(&query_batches(&table, join_filters(filters)).await?);
        items.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        Ok(paginate(items, params.offset, params.limit))
    })
}

pub fn update_link(db: &LanceDb, item: WorkLink) -> Result<Option<WorkLink>> {
    block(async {
        let existing = match get_link_any_async(db, &item.id).await? {
            Some(existing) => existing,
            None => return Ok(None),
        };
        let link = normalize_link_for_update(item, &existing)?;
        write_link_async(db, &link).await?;
        Ok(Some(link))
    })
}

pub fn delete_link(db: &LanceDb, id: &str) -> Result<bool> {
    block(async {
        let Some(mut link) = get_link_async(db, id).await? else {
            return Ok(false);
        };

        link.deleted_at = now_iso();
        link.updated_at = link.deleted_at.clone();
        write_link_async(db, &link).await?;
        Ok(true)
    })
}

pub fn create_attachment_metadata(db: &LanceDb, item: WorkAttachment) -> Result<WorkAttachment> {
    block(async {
        let attachment = normalize_attachment_for_create(item)?;
        if get_attachment_any_async(db, &attachment.id)
            .await?
            .is_some()
        {
            bail!("attachment '{}' already exists", attachment.id);
        }
        write_attachment_async(db, &attachment).await?;
        Ok(attachment)
    })
}

pub fn get_attachment(db: &LanceDb, id: &str) -> Result<Option<WorkAttachment>> {
    block(get_attachment_async(db, id))
}

pub fn get_attachment_any(db: &LanceDb, id: &str) -> Result<Option<WorkAttachment>> {
    block(get_attachment_any_async(db, id))
}

pub fn list_attachments(
    db: &LanceDb,
    params: WorkRelationListParams,
) -> Result<Vec<WorkAttachment>> {
    block(async {
        let table = get_table(db, TABLE_ATTACHMENTS, attachment_schema()).await?;
        let mut filters = relation_filters(&params, false);
        filters.push("deleted_at = ''".to_string());

        let mut items =
            read_entities::<WorkAttachment>(&query_batches(&table, join_filters(filters)).await?);
        items.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        Ok(paginate(items, params.offset, params.limit))
    })
}

pub fn update_attachment(db: &LanceDb, item: WorkAttachment) -> Result<Option<WorkAttachment>> {
    block(async {
        let existing = match get_attachment_any_async(db, &item.id).await? {
            Some(existing) => existing,
            None => return Ok(None),
        };
        let attachment = normalize_attachment_for_update(item, &existing)?;
        write_attachment_async(db, &attachment).await?;
        Ok(Some(attachment))
    })
}

pub fn delete_attachment(db: &LanceDb, id: &str) -> Result<bool> {
    block(async {
        let Some(mut attachment) = get_attachment_async(db, id).await? else {
            return Ok(false);
        };

        attachment.deleted_at = now_iso();
        attachment.updated_at = attachment.deleted_at.clone();
        write_attachment_async(db, &attachment).await?;
        Ok(true)
    })
}

pub fn append_event(db: &LanceDb, item: WorkEvent) -> Result<WorkEvent> {
    block(async {
        let event = normalize_event_for_create(item)?;
        let table = get_table(db, TABLE_EVENTS, event_schema()).await?;
        let batch = build_event_batch(&event)?;
        add_row(&table, batch, event_schema()).await?;
        Ok(event)
    })
}

pub fn list_events(db: &LanceDb, params: WorkRelationListParams) -> Result<Vec<WorkEvent>> {
    block(async {
        let table = get_table(db, TABLE_EVENTS, event_schema()).await?;
        let filters = relation_filters(&params, false);
        let mut items =
            read_entities::<WorkEvent>(&query_batches(&table, join_filters(filters)).await?);
        items.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        Ok(paginate(items, params.offset, params.limit))
    })
}

pub fn search_work(
    db: &LanceDb,
    query: &str,
    params: WorkSearchParams,
) -> Result<Vec<WorkSearchResult>> {
    block(search_work_async(db, query, params))
}

fn project_schema() -> SchemaRef {
    Arc::new(Schema::new(vec![
        Field::new("id", DataType::Utf8, false),
        Field::new("name", DataType::Utf8, false),
        Field::new("key", DataType::Utf8, false),
        Field::new("description", DataType::Utf8, true),
        Field::new("status", DataType::Utf8, false),
        Field::new("created_at", DataType::Utf8, false),
        Field::new("updated_at", DataType::Utf8, false),
        Field::new("archived_at", DataType::Utf8, true),
        Field::new("deleted_at", DataType::Utf8, true),
        Field::new("data", DataType::Utf8, false),
    ]))
}

fn task_schema() -> SchemaRef {
    Arc::new(Schema::new(vec![
        Field::new("id", DataType::Utf8, false),
        Field::new("project_id", DataType::Utf8, false),
        Field::new("task_key", DataType::Utf8, false),
        Field::new("title", DataType::Utf8, false),
        Field::new("description", DataType::Utf8, true),
        Field::new("status", DataType::Utf8, false),
        Field::new("priority", DataType::Utf8, false),
        Field::new("labels", DataType::Utf8, true),
        Field::new("assignee_agent_id", DataType::Utf8, true),
        Field::new("acceptance_criteria", DataType::Utf8, true),
        Field::new("sort_order", DataType::Int64, false),
        Field::new("created_at", DataType::Utf8, false),
        Field::new("updated_at", DataType::Utf8, false),
        Field::new("archived_at", DataType::Utf8, true),
        Field::new("deleted_at", DataType::Utf8, true),
        Field::new(
            "vector",
            DataType::FixedSizeList(
                Arc::new(Field::new("item", DataType::Float32, true)),
                VECTOR_DIM,
            ),
            true,
        ),
        Field::new("data", DataType::Utf8, false),
    ]))
}

fn doc_schema() -> SchemaRef {
    Arc::new(Schema::new(vec![
        Field::new("id", DataType::Utf8, false),
        Field::new("project_id", DataType::Utf8, false),
        Field::new("title", DataType::Utf8, false),
        Field::new("slug", DataType::Utf8, false),
        Field::new("body", DataType::Utf8, true),
        Field::new("version", DataType::Int64, false),
        Field::new("status", DataType::Utf8, false),
        Field::new("labels", DataType::Utf8, true),
        Field::new("created_at", DataType::Utf8, false),
        Field::new("updated_at", DataType::Utf8, false),
        Field::new("archived_at", DataType::Utf8, true),
        Field::new("deleted_at", DataType::Utf8, true),
        Field::new(
            "vector",
            DataType::FixedSizeList(
                Arc::new(Field::new("item", DataType::Float32, true)),
                VECTOR_DIM,
            ),
            true,
        ),
        Field::new("data", DataType::Utf8, false),
    ]))
}

fn comment_schema() -> SchemaRef {
    Arc::new(Schema::new(vec![
        Field::new("id", DataType::Utf8, false),
        Field::new("project_id", DataType::Utf8, false),
        Field::new("entity_type", DataType::Utf8, false),
        Field::new("entity_id", DataType::Utf8, false),
        Field::new("body", DataType::Utf8, false),
        Field::new("actor_kind", DataType::Utf8, false),
        Field::new("actor_id", DataType::Utf8, false),
        Field::new("source_surface", DataType::Utf8, false),
        Field::new("created_at", DataType::Utf8, false),
        Field::new("updated_at", DataType::Utf8, false),
        Field::new("data", DataType::Utf8, false),
    ]))
}

fn link_schema() -> SchemaRef {
    Arc::new(Schema::new(vec![
        Field::new("id", DataType::Utf8, false),
        Field::new("project_id", DataType::Utf8, false),
        Field::new("source_type", DataType::Utf8, false),
        Field::new("source_id", DataType::Utf8, false),
        Field::new("target_type", DataType::Utf8, false),
        Field::new("target_id", DataType::Utf8, false),
        Field::new("relation", DataType::Utf8, false),
        Field::new("created_at", DataType::Utf8, false),
        Field::new("updated_at", DataType::Utf8, false),
        Field::new("deleted_at", DataType::Utf8, true),
        Field::new("data", DataType::Utf8, false),
    ]))
}

fn attachment_schema() -> SchemaRef {
    Arc::new(Schema::new(vec![
        Field::new("id", DataType::Utf8, false),
        Field::new("project_id", DataType::Utf8, false),
        Field::new("entity_type", DataType::Utf8, false),
        Field::new("entity_id", DataType::Utf8, false),
        Field::new("name", DataType::Utf8, false),
        Field::new("content_type", DataType::Utf8, true),
        Field::new("storage_uri", DataType::Utf8, true),
        Field::new("size_bytes", DataType::Int64, false),
        Field::new("created_at", DataType::Utf8, false),
        Field::new("updated_at", DataType::Utf8, false),
        Field::new("deleted_at", DataType::Utf8, true),
        Field::new("data", DataType::Utf8, false),
    ]))
}

fn event_schema() -> SchemaRef {
    Arc::new(Schema::new(vec![
        Field::new("id", DataType::Utf8, false),
        Field::new("project_id", DataType::Utf8, false),
        Field::new("entity_type", DataType::Utf8, false),
        Field::new("entity_id", DataType::Utf8, false),
        Field::new("action", DataType::Utf8, false),
        Field::new("actor_kind", DataType::Utf8, false),
        Field::new("actor_id", DataType::Utf8, false),
        Field::new("source_surface", DataType::Utf8, false),
        Field::new("summary", DataType::Utf8, false),
        Field::new("created_at", DataType::Utf8, false),
        Field::new("data", DataType::Utf8, false),
    ]))
}

async fn get_table(db: &LanceDb, table_name: &str, schema: SchemaRef) -> Result<lancedb::Table> {
    match db.conn().open_table(table_name).execute().await {
        Ok(table) => Ok(table),
        Err(_) => {
            let empty = RecordBatch::new_empty(schema.clone());
            let reader = RecordBatchIterator::new(vec![Ok(empty)], schema);
            Ok(db.conn().create_table(table_name, reader).execute().await?)
        }
    }
}

async fn add_row(table: &lancedb::Table, batch: RecordBatch, schema: SchemaRef) -> Result<()> {
    let reader = RecordBatchIterator::new(vec![Ok(batch)], schema);
    table.add(reader).execute().await?;
    Ok(())
}

async fn query_batches(table: &lancedb::Table, filter: Option<String>) -> Result<Vec<RecordBatch>> {
    let mut query = table.query();
    if let Some(filter) = filter {
        query = query.only_if(filter);
    }
    Ok(query.execute().await?.try_collect().await?)
}

async fn search_work_async(
    db: &LanceDb,
    query: &str,
    params: WorkSearchParams,
) -> Result<Vec<WorkSearchResult>> {
    let query = query.trim();
    if query.is_empty() {
        return Ok(Vec::new());
    }

    let limit = clamp_limit(params.limit);
    let offset = params.offset;
    let project_filter = params.project_id.as_deref().and_then(clean_value);
    let query_vector = params
        .query_vector
        .filter(|value| !value.is_empty())
        .or_else(|| crate::embed::embed_query(query));

    let mut results = if let Some(query_vector) = query_vector {
        let mut hits = search_tasks_vector_async(db, &query_vector, limit, project_filter).await?;
        hits.extend(search_docs_vector_async(db, &query_vector, limit, project_filter).await?);
        hits.sort_by(|a, b| {
            a.distance
                .unwrap_or(f32::MAX)
                .total_cmp(&b.distance.unwrap_or(f32::MAX))
        });
        hits
    } else {
        let mut hits = search_tasks_keyword_async(db, query, limit, project_filter).await?;
        hits.extend(search_docs_keyword_async(db, query, limit, project_filter).await?);
        hits.sort_by(|a, b| {
            b.score
                .unwrap_or_default()
                .total_cmp(&a.score.unwrap_or_default())
                .then(a.title.to_lowercase().cmp(&b.title.to_lowercase()))
        });
        hits
    };

    results.truncate(offset.saturating_add(limit));
    Ok(results.into_iter().skip(offset).take(limit).collect())
}

async fn search_tasks_vector_async(
    db: &LanceDb,
    query_vector: &[f32],
    limit: usize,
    project_id: Option<&str>,
) -> Result<Vec<WorkSearchResult>> {
    let table = get_table(db, TABLE_TASKS, task_schema()).await?;
    let mut query = table.query().nearest_to(query_vector)?.limit(limit * 4);
    if let Some(project_id) = project_id {
        query = query.only_if(format!(
            "project_id = '{}' AND deleted_at = ''",
            esc(project_id)
        ));
    } else {
        query = query.only_if("deleted_at = ''".to_string());
    }

    let batches: Vec<RecordBatch> = query.execute().await?.try_collect().await?;
    let mut out = Vec::new();
    for batch in &batches {
        for row in 0..batch.num_rows() {
            let Some(task) = parse_entity::<WorkTask>(batch, row) else {
                continue;
            };
            out.push(WorkSearchResult {
                entity_type: "task".to_string(),
                entity_id: task.id,
                title: if task.task_key.is_empty() {
                    task.title.clone()
                } else {
                    format!("{} {}", task.task_key, task.title)
                },
                snippet: make_snippet(&task.description, ""),
                project_id: task.project_id,
                score: None,
                distance: Some(read_f32(batch, "_distance", row)),
            });
        }
    }
    Ok(out)
}

async fn search_docs_vector_async(
    db: &LanceDb,
    query_vector: &[f32],
    limit: usize,
    project_id: Option<&str>,
) -> Result<Vec<WorkSearchResult>> {
    let table = get_table(db, TABLE_DOCS, doc_schema()).await?;
    let mut query = table.query().nearest_to(query_vector)?.limit(limit * 4);
    if let Some(project_id) = project_id {
        query = query.only_if(format!(
            "project_id = '{}' AND deleted_at = ''",
            esc(project_id)
        ));
    } else {
        query = query.only_if("deleted_at = ''".to_string());
    }

    let batches: Vec<RecordBatch> = query.execute().await?.try_collect().await?;
    let mut out = Vec::new();
    for batch in &batches {
        for row in 0..batch.num_rows() {
            let Some(doc) = parse_entity::<WorkDoc>(batch, row) else {
                continue;
            };
            out.push(WorkSearchResult {
                entity_type: "doc".to_string(),
                entity_id: doc.id,
                title: doc.title.clone(),
                snippet: make_snippet(&doc.body, ""),
                project_id: doc.project_id,
                score: None,
                distance: Some(read_f32(batch, "_distance", row)),
            });
        }
    }
    Ok(out)
}

async fn search_tasks_keyword_async(
    db: &LanceDb,
    query: &str,
    limit: usize,
    project_id: Option<&str>,
) -> Result<Vec<WorkSearchResult>> {
    let table = get_table(db, TABLE_TASKS, task_schema()).await?;
    let mut filters = vec!["deleted_at = ''".to_string()];
    if let Some(project_id) = project_id {
        filters.push(format!("project_id = '{}'", esc(project_id)));
    }
    push_like_filter(
        &mut filters,
        &["task_key", "title", "description", "data"],
        query,
    );

    let batches = query_batches(&table, join_filters(filters)).await?;
    let mut out = Vec::new();
    let needle = query.to_lowercase();
    for task in read_entities::<WorkTask>(&batches) {
        let haystack =
            format!("{} {} {}", task.task_key, task.title, task.description).to_lowercase();
        let score = keyword_score(&haystack, &needle);
        out.push(WorkSearchResult {
            entity_type: "task".to_string(),
            entity_id: task.id,
            title: if task.task_key.is_empty() {
                task.title.clone()
            } else {
                format!("{} {}", task.task_key, task.title)
            },
            snippet: make_snippet(&task.description, query),
            project_id: task.project_id,
            score: Some(score),
            distance: None,
        });
    }
    out.sort_by(|a, b| {
        b.score
            .unwrap_or_default()
            .total_cmp(&a.score.unwrap_or_default())
    });
    out.truncate(limit);
    Ok(out)
}

async fn search_docs_keyword_async(
    db: &LanceDb,
    query: &str,
    limit: usize,
    project_id: Option<&str>,
) -> Result<Vec<WorkSearchResult>> {
    let table = get_table(db, TABLE_DOCS, doc_schema()).await?;
    let mut filters = vec!["deleted_at = ''".to_string()];
    if let Some(project_id) = project_id {
        filters.push(format!("project_id = '{}'", esc(project_id)));
    }
    push_like_filter(&mut filters, &["title", "slug", "body", "data"], query);

    let batches = query_batches(&table, join_filters(filters)).await?;
    let mut out = Vec::new();
    let needle = query.to_lowercase();
    for doc in read_entities::<WorkDoc>(&batches) {
        let haystack = format!("{} {} {}", doc.title, doc.slug, doc.body).to_lowercase();
        let score = keyword_score(&haystack, &needle);
        out.push(WorkSearchResult {
            entity_type: "doc".to_string(),
            entity_id: doc.id,
            title: doc.title.clone(),
            snippet: make_snippet(&doc.body, query),
            project_id: doc.project_id,
            score: Some(score),
            distance: None,
        });
    }
    out.sort_by(|a, b| {
        b.score
            .unwrap_or_default()
            .total_cmp(&a.score.unwrap_or_default())
    });
    out.truncate(limit);
    Ok(out)
}

async fn get_project_async(db: &LanceDb, id: &str) -> Result<Option<WorkProject>> {
    get_project_impl_async(db, id, false).await
}

async fn get_project_any_async(db: &LanceDb, id: &str) -> Result<Option<WorkProject>> {
    get_project_impl_async(db, id, true).await
}

async fn get_project_impl_async(
    db: &LanceDb,
    id: &str,
    include_deleted: bool,
) -> Result<Option<WorkProject>> {
    let table = get_table(db, TABLE_PROJECTS, project_schema()).await?;
    let filter = if include_deleted {
        format!("id = '{}'", esc(id))
    } else {
        format!("id = '{}' AND deleted_at = ''", esc(id))
    };
    Ok(first_entity::<WorkProject>(
        &query_batches(&table, Some(filter)).await?,
    ))
}

async fn get_task_async(db: &LanceDb, id: &str) -> Result<Option<WorkTask>> {
    get_task_impl_async(db, id, false).await
}

async fn get_task_any_async(db: &LanceDb, id: &str) -> Result<Option<WorkTask>> {
    get_task_impl_async(db, id, true).await
}

async fn get_task_impl_async(
    db: &LanceDb,
    id: &str,
    include_deleted: bool,
) -> Result<Option<WorkTask>> {
    let table = get_table(db, TABLE_TASKS, task_schema()).await?;
    let filter = if include_deleted {
        format!("id = '{}'", esc(id))
    } else {
        format!("id = '{}' AND deleted_at = ''", esc(id))
    };
    Ok(first_entity::<WorkTask>(
        &query_batches(&table, Some(filter)).await?,
    ))
}

async fn get_doc_async(db: &LanceDb, id: &str) -> Result<Option<WorkDoc>> {
    get_doc_impl_async(db, id, false).await
}

async fn get_doc_any_async(db: &LanceDb, id: &str) -> Result<Option<WorkDoc>> {
    get_doc_impl_async(db, id, true).await
}

async fn get_doc_impl_async(
    db: &LanceDb,
    id: &str,
    include_deleted: bool,
) -> Result<Option<WorkDoc>> {
    let table = get_table(db, TABLE_DOCS, doc_schema()).await?;
    let filter = if include_deleted {
        format!("id = '{}'", esc(id))
    } else {
        format!("id = '{}' AND deleted_at = ''", esc(id))
    };
    Ok(first_entity::<WorkDoc>(
        &query_batches(&table, Some(filter)).await?,
    ))
}

async fn get_link_async(db: &LanceDb, id: &str) -> Result<Option<WorkLink>> {
    get_link_impl_async(db, id, false).await
}

async fn get_link_any_async(db: &LanceDb, id: &str) -> Result<Option<WorkLink>> {
    get_link_impl_async(db, id, true).await
}

async fn get_link_impl_async(
    db: &LanceDb,
    id: &str,
    include_deleted: bool,
) -> Result<Option<WorkLink>> {
    let table = get_table(db, TABLE_LINKS, link_schema()).await?;
    let filter = if include_deleted {
        format!("id = '{}'", esc(id))
    } else {
        format!("id = '{}' AND deleted_at = ''", esc(id))
    };
    Ok(first_entity::<WorkLink>(
        &query_batches(&table, Some(filter)).await?,
    ))
}

async fn get_attachment_async(db: &LanceDb, id: &str) -> Result<Option<WorkAttachment>> {
    get_attachment_impl_async(db, id, false).await
}

async fn get_attachment_any_async(db: &LanceDb, id: &str) -> Result<Option<WorkAttachment>> {
    get_attachment_impl_async(db, id, true).await
}

async fn get_attachment_impl_async(
    db: &LanceDb,
    id: &str,
    include_deleted: bool,
) -> Result<Option<WorkAttachment>> {
    let table = get_table(db, TABLE_ATTACHMENTS, attachment_schema()).await?;
    let filter = if include_deleted {
        format!("id = '{}'", esc(id))
    } else {
        format!("id = '{}' AND deleted_at = ''", esc(id))
    };
    Ok(first_entity::<WorkAttachment>(
        &query_batches(&table, Some(filter)).await?,
    ))
}

async fn write_project_async(db: &LanceDb, project: &WorkProject) -> Result<()> {
    let table = get_table(db, TABLE_PROJECTS, project_schema()).await?;
    table
        .delete(&format!("id = '{}'", esc(&project.id)))
        .await?;
    add_row(&table, build_project_batch(project)?, project_schema()).await
}

async fn write_task_async(db: &LanceDb, task: &WorkTask) -> Result<()> {
    let table = get_table(db, TABLE_TASKS, task_schema()).await?;
    table.delete(&format!("id = '{}'", esc(&task.id))).await?;
    add_row(&table, build_task_batch(task)?, task_schema()).await
}

async fn write_doc_async(db: &LanceDb, doc: &WorkDoc) -> Result<()> {
    let table = get_table(db, TABLE_DOCS, doc_schema()).await?;
    table.delete(&format!("id = '{}'", esc(&doc.id))).await?;
    add_row(&table, build_doc_batch(doc)?, doc_schema()).await
}

async fn write_link_async(db: &LanceDb, link: &WorkLink) -> Result<()> {
    let table = get_table(db, TABLE_LINKS, link_schema()).await?;
    table.delete(&format!("id = '{}'", esc(&link.id))).await?;
    add_row(&table, build_link_batch(link)?, link_schema()).await
}

async fn write_attachment_async(db: &LanceDb, attachment: &WorkAttachment) -> Result<()> {
    let table = get_table(db, TABLE_ATTACHMENTS, attachment_schema()).await?;
    table
        .delete(&format!("id = '{}'", esc(&attachment.id)))
        .await?;
    add_row(
        &table,
        build_attachment_batch(attachment)?,
        attachment_schema(),
    )
    .await
}

async fn next_sort_order_async(db: &LanceDb, project_id: &str, status: &str) -> Result<i64> {
    let table = get_table(db, TABLE_TASKS, task_schema()).await?;
    let filter = format!(
        "project_id = '{}' AND status = '{}' AND deleted_at = ''",
        esc(project_id),
        esc(status)
    );
    let mut max_sort_order = 0_i64;
    for batch in query_batches(&table, Some(filter)).await? {
        for row in 0..batch.num_rows() {
            max_sort_order = max_sort_order.max(read_i64(&batch, "sort_order", row));
        }
    }
    Ok(max_sort_order + 1)
}

fn normalize_project_for_create(mut item: WorkProject) -> Result<WorkProject> {
    let now = now_iso();
    item.id = default_id(item.id);
    item.name = item.name.trim().to_string();
    if item.name.is_empty() {
        bail!("project name is required");
    }
    item.key = normalize_project_key(if item.key.trim().is_empty() {
        &item.name
    } else {
        &item.key
    });
    item.description = item.description.trim().to_string();
    item.status = normalize_project_status(&item.status);
    item.codebase_path = item.codebase_path.trim().to_string();
    item.overview_doc_id = item.overview_doc_id.trim().to_string();
    item.source = item.source.trim().to_string();
    item.last_activity_at = item.last_activity_at.trim().to_string();
    item.settings = normalize_data(item.settings);
    item.created_at = default_time(item.created_at, &now);
    item.updated_at = now.clone();
    if item.status == WORK_PROJECT_STATUS_ARCHIVED && item.archived_at.is_empty() {
        item.archived_at = now.clone();
    }
    item.data = normalize_data(item.data);
    Ok(item)
}

fn normalize_project_for_update(
    mut item: WorkProject,
    existing: &WorkProject,
) -> Result<WorkProject> {
    item.id = existing.id.clone();
    item.name = item.name.trim().to_string();
    if item.name.is_empty() {
        bail!("project name is required");
    }
    item.key = normalize_project_key(if item.key.trim().is_empty() {
        &existing.key
    } else {
        &item.key
    });
    item.description = item.description.trim().to_string();
    item.status = normalize_project_status(&item.status);
    item.codebase_path = if item.codebase_path.trim().is_empty() {
        existing.codebase_path.clone()
    } else {
        item.codebase_path.trim().to_string()
    };
    item.overview_doc_id = if item.overview_doc_id.trim().is_empty() {
        existing.overview_doc_id.clone()
    } else {
        item.overview_doc_id.trim().to_string()
    };
    item.source = if item.source.trim().is_empty() {
        existing.source.clone()
    } else {
        item.source.trim().to_string()
    };
    item.last_activity_at = item.last_activity_at.trim().to_string();
    item.settings = normalize_data(item.settings);
    item.created_at = default_time(item.created_at, &existing.created_at);
    item.updated_at = now_iso();
    item.archived_at = if item.status == WORK_PROJECT_STATUS_ARCHIVED {
        if item.archived_at.is_empty() {
            default_time(item.archived_at, &now_iso())
        } else {
            item.archived_at
        }
    } else {
        item.archived_at
    };
    item.deleted_at = item.deleted_at.trim().to_string();
    item.data = normalize_data(item.data);
    Ok(item)
}

async fn normalize_task_for_create(db: &LanceDb, mut item: WorkTask) -> Result<WorkTask> {
    let now = now_iso();
    item.id = default_id(item.id);
    item.project_id = item.project_id.trim().to_string();
    item.task_key = item.task_key.trim().to_string();
    item.title = item.title.trim().to_string();
    item.description = item.description.trim().to_string();
    item.assignee_agent_id = item.assignee_agent_id.trim().to_string();
    item.labels = normalize_string_list(item.labels);
    item.acceptance_criteria = normalize_string_list(item.acceptance_criteria);
    if item.project_id.is_empty() {
        bail!("project_id is required");
    }
    if item.title.is_empty() {
        bail!("task title is required");
    }
    if item.task_key.is_empty() {
        item.task_key = item.id.clone();
    }
    item.status = normalize_task_status(&item.status);
    item.priority = normalize_task_priority(&item.priority);
    item.sort_order = if item.sort_order > 0 {
        item.sort_order
    } else {
        next_sort_order_async(db, &item.project_id, &item.status).await?
    };
    item.parent_id = item.parent_id.trim().to_string();
    item.sprint_id = item.sprint_id.trim().to_string();
    item.task_type = item.task_type.trim().to_string();
    item.source_surface = item.source_surface.trim().to_string();
    item.codebase_path = item.codebase_path.trim().to_string();
    item.due_at = item.due_at.trim().to_string();
    item.closed_at = item.closed_at.trim().to_string();
    item.refs = normalize_string_list(item.refs);
    item.reporter_agent_id = item.reporter_agent_id.trim().to_string();
    item.created_at = default_time(item.created_at, &now);
    item.updated_at = now;
    item.data = normalize_data(item.data);
    Ok(item)
}

fn normalize_task_for_update(mut item: WorkTask, existing: &WorkTask) -> Result<WorkTask> {
    item.id = existing.id.clone();
    item.project_id = existing.project_id.clone();
    item.task_key = if item.task_key.trim().is_empty() {
        existing.task_key.clone()
    } else {
        item.task_key.trim().to_string()
    };
    item.title = item.title.trim().to_string();
    if item.title.is_empty() {
        bail!("task title is required");
    }
    item.description = item.description.trim().to_string();
    item.status = normalize_task_status(&item.status);
    item.priority = normalize_task_priority(&item.priority);
    item.labels = normalize_string_list(item.labels);
    item.assignee_agent_id = item.assignee_agent_id.trim().to_string();
    item.acceptance_criteria = normalize_string_list(item.acceptance_criteria);
    item.sort_order = if item.sort_order > 0 {
        item.sort_order
    } else {
        existing.sort_order
    };
    item.parent_id = if item.parent_id.trim().is_empty() {
        existing.parent_id.clone()
    } else {
        item.parent_id.trim().to_string()
    };
    item.sprint_id = if item.sprint_id.trim().is_empty() {
        existing.sprint_id.clone()
    } else {
        item.sprint_id.trim().to_string()
    };
    item.task_type = if item.task_type.trim().is_empty() {
        existing.task_type.clone()
    } else {
        item.task_type.trim().to_string()
    };
    item.source_surface = if item.source_surface.trim().is_empty() {
        existing.source_surface.clone()
    } else {
        item.source_surface.trim().to_string()
    };
    item.codebase_path = if item.codebase_path.trim().is_empty() {
        existing.codebase_path.clone()
    } else {
        item.codebase_path.trim().to_string()
    };
    item.due_at = if item.due_at.trim().is_empty() {
        existing.due_at.clone()
    } else {
        item.due_at.trim().to_string()
    };
    item.closed_at = item.closed_at.trim().to_string();
    item.refs = if item.refs.is_empty() {
        existing.refs.clone()
    } else {
        normalize_string_list(item.refs)
    };
    item.reporter_agent_id = if item.reporter_agent_id.trim().is_empty() {
        existing.reporter_agent_id.clone()
    } else {
        item.reporter_agent_id.trim().to_string()
    };
    item.created_at = default_time(item.created_at, &existing.created_at);
    item.updated_at = now_iso();
    item.archived_at = item.archived_at.trim().to_string();
    item.deleted_at = item.deleted_at.trim().to_string();
    item.data = normalize_data(item.data);
    Ok(item)
}

fn normalize_doc_for_create(mut item: WorkDoc) -> Result<WorkDoc> {
    let now = now_iso();
    item.id = default_id(item.id);
    item.project_id = item.project_id.trim().to_string();
    item.title = item.title.trim().to_string();
    item.body = item.body.to_string();
    if item.project_id.is_empty() {
        bail!("project_id is required");
    }
    if item.title.is_empty() {
        bail!("doc title is required");
    }
    item.slug = if item.slug.trim().is_empty() {
        slugify(&item.title)
    } else {
        slugify(&item.slug)
    };
    item.version = if item.version <= 0 { 1 } else { item.version };
    item.status = normalize_doc_status(&item.status);
    item.labels = normalize_string_list(item.labels);
    item.parent_id = item.parent_id.trim().to_string();
    item.doc_type = item.doc_type.trim().to_string();
    item.path = item.path.trim().to_string();
    item.created_by = item.created_by.trim().to_string();
    item.updated_by = item.updated_by.trim().to_string();
    item.created_at = default_time(item.created_at, &now);
    item.updated_at = now;
    item.data = normalize_data(item.data);
    Ok(item)
}

fn normalize_doc_for_update(mut item: WorkDoc, existing: &WorkDoc) -> Result<WorkDoc> {
    item.id = existing.id.clone();
    item.project_id = existing.project_id.clone();
    item.title = item.title.trim().to_string();
    if item.title.is_empty() {
        bail!("doc title is required");
    }
    item.slug = if item.slug.trim().is_empty() {
        existing.slug.clone()
    } else {
        slugify(&item.slug)
    };
    item.body = item.body.to_string();
    item.version = existing.version + 1;
    item.status = normalize_doc_status(&item.status);
    item.labels = normalize_string_list(item.labels);
    item.parent_id = if item.parent_id.trim().is_empty() {
        existing.parent_id.clone()
    } else {
        item.parent_id.trim().to_string()
    };
    item.doc_type = if item.doc_type.trim().is_empty() {
        existing.doc_type.clone()
    } else {
        item.doc_type.trim().to_string()
    };
    item.path = if item.path.trim().is_empty() {
        existing.path.clone()
    } else {
        item.path.trim().to_string()
    };
    item.created_by = if item.created_by.trim().is_empty() {
        existing.created_by.clone()
    } else {
        item.created_by.trim().to_string()
    };
    item.updated_by = item.updated_by.trim().to_string();
    item.created_at = default_time(item.created_at, &existing.created_at);
    item.updated_at = now_iso();
    item.archived_at = item.archived_at.trim().to_string();
    item.deleted_at = item.deleted_at.trim().to_string();
    item.data = normalize_data(item.data);
    Ok(item)
}

fn normalize_comment_for_create(mut item: WorkComment) -> Result<WorkComment> {
    let now = now_iso();
    item.id = default_id(item.id);
    item.project_id = item.project_id.trim().to_string();
    item.entity_type = item.entity_type.trim().to_string();
    item.entity_id = item.entity_id.trim().to_string();
    item.body = item.body.trim().to_string();
    if item.project_id.is_empty() {
        bail!("project_id is required");
    }
    if item.entity_type.is_empty() || item.entity_id.is_empty() {
        bail!("comment entity_type and entity_id are required");
    }
    if item.body.is_empty() {
        bail!("comment body is required");
    }
    if item.actor.kind.trim().is_empty() {
        item.actor = WorkActor::default();
    }
    item.created_at = default_time(item.created_at, &now);
    item.updated_at = default_time(item.updated_at, &item.created_at);
    item.data = normalize_data(item.data);
    Ok(item)
}

fn normalize_link_for_create(mut item: WorkLink) -> Result<WorkLink> {
    let now = now_iso();
    item.id = default_id(item.id);
    item.project_id = item.project_id.trim().to_string();
    item.source_type = item.source_type.trim().to_string();
    item.source_id = item.source_id.trim().to_string();
    item.target_type = item.target_type.trim().to_string();
    item.target_id = item.target_id.trim().to_string();
    item.target_uri = item.target_uri.trim().to_string();
    item.relation = if item.relation.trim().is_empty() {
        "references".to_string()
    } else {
        item.relation.trim().to_string()
    };
    if item.project_id.is_empty() {
        bail!("project_id is required");
    }
    if item.source_type.is_empty() || item.source_id.is_empty() {
        bail!("link source is required");
    }
    let has_target_entity = !item.target_type.is_empty() && !item.target_id.is_empty();
    let has_target_uri = !item.target_uri.is_empty();
    if !has_target_entity && !has_target_uri {
        bail!("link target is required (target_type+target_id or target_uri)");
    }
    item.created_by = item.created_by.trim().to_string();
    item.created_at = default_time(item.created_at, &now);
    item.updated_at = default_time(item.updated_at, &item.created_at);
    item.data = normalize_data(item.data);
    Ok(item)
}

fn normalize_link_for_update(mut item: WorkLink, existing: &WorkLink) -> Result<WorkLink> {
    item.id = existing.id.clone();
    item.project_id = existing.project_id.clone();
    item.source_type = item.source_type.trim().to_string();
    item.source_id = item.source_id.trim().to_string();
    item.target_type = item.target_type.trim().to_string();
    item.target_id = item.target_id.trim().to_string();
    item.target_uri = item.target_uri.trim().to_string();
    if item.source_type.is_empty() || item.source_id.is_empty() {
        bail!("link source is required");
    }
    let has_target_entity = !item.target_type.is_empty() && !item.target_id.is_empty();
    let has_target_uri = !item.target_uri.is_empty();
    if !has_target_entity && !has_target_uri {
        bail!("link target is required (target_type+target_id or target_uri)");
    }
    item.relation = if item.relation.trim().is_empty() {
        existing.relation.clone()
    } else {
        item.relation.trim().to_string()
    };
    item.created_by = if item.created_by.trim().is_empty() {
        existing.created_by.clone()
    } else {
        item.created_by.trim().to_string()
    };
    item.created_at = default_time(item.created_at, &existing.created_at);
    item.updated_at = now_iso();
    item.deleted_at = item.deleted_at.trim().to_string();
    item.data = normalize_data(item.data);
    Ok(item)
}

fn normalize_attachment_for_create(mut item: WorkAttachment) -> Result<WorkAttachment> {
    let now = now_iso();
    item.id = default_id(item.id);
    item.project_id = item.project_id.trim().to_string();
    item.entity_type = item.entity_type.trim().to_string();
    item.entity_id = item.entity_id.trim().to_string();
    item.name = item.name.trim().to_string();
    item.content_type = item.content_type.trim().to_string();
    item.storage_uri = item.storage_uri.trim().to_string();
    item.content_hash = item.content_hash.trim().to_string();
    item.summary = item.summary.trim().to_string();
    item.created_by = item.created_by.trim().to_string();
    if item.project_id.is_empty() {
        bail!("project_id is required");
    }
    if item.entity_type.is_empty() || item.entity_id.is_empty() {
        bail!("attachment entity_type and entity_id are required");
    }
    if item.name.is_empty() {
        bail!("attachment name is required");
    }
    item.created_at = default_time(item.created_at, &now);
    item.updated_at = default_time(item.updated_at, &item.created_at);
    item.data = normalize_data(item.data);
    Ok(item)
}

fn normalize_attachment_for_update(
    mut item: WorkAttachment,
    existing: &WorkAttachment,
) -> Result<WorkAttachment> {
    item.id = existing.id.clone();
    item.project_id = existing.project_id.clone();
    item.entity_type = existing.entity_type.clone();
    item.entity_id = existing.entity_id.clone();
    item.name = item.name.trim().to_string();
    if item.name.is_empty() {
        bail!("attachment name is required");
    }
    item.content_type = item.content_type.trim().to_string();
    item.storage_uri = item.storage_uri.trim().to_string();
    item.content_hash = item.content_hash.trim().to_string();
    item.summary = item.summary.trim().to_string();
    item.created_by = if item.created_by.trim().is_empty() {
        existing.created_by.clone()
    } else {
        item.created_by.trim().to_string()
    };
    item.created_at = default_time(item.created_at, &existing.created_at);
    item.updated_at = now_iso();
    item.deleted_at = item.deleted_at.trim().to_string();
    item.data = normalize_data(item.data);
    Ok(item)
}

fn normalize_event_for_create(mut item: WorkEvent) -> Result<WorkEvent> {
    let now = now_iso();
    item.id = default_id(item.id);
    item.project_id = item.project_id.trim().to_string();
    item.entity_type = item.entity_type.trim().to_string();
    item.entity_id = item.entity_id.trim().to_string();
    item.action = item.action.trim().to_string();
    item.summary = item.summary.trim().to_string();
    item.source_surface = item.source_surface.trim().to_string();
    item.memory_entry_id = item.memory_entry_id.trim().to_string();
    if item.project_id.is_empty() {
        bail!("project_id is required");
    }
    if item.action.is_empty() {
        bail!("event action is required");
    }
    if item.actor.kind.trim().is_empty() {
        item.actor = WorkActor::default();
    }
    if item.summary.is_empty() {
        item.summary = item.action.clone();
    }
    item.created_at = default_time(item.created_at, &now);
    item.data = normalize_data(item.data);
    Ok(item)
}

fn build_project_batch(project: &WorkProject) -> Result<RecordBatch> {
    let data = entity_json(project)?;
    Ok(RecordBatch::try_new(
        project_schema(),
        vec![
            string_col(&project.id),
            string_col(&project.name),
            string_col(&project.key),
            string_col(&project.description),
            string_col(&project.status),
            string_col(&project.created_at),
            string_col(&project.updated_at),
            string_col(&project.archived_at),
            string_col(&project.deleted_at),
            string_col(&data),
        ],
    )?)
}

fn build_task_batch(task: &WorkTask) -> Result<RecordBatch> {
    let data = entity_json(task)?;
    let labels = serde_json::to_string(&task.labels)?;
    let acceptance_criteria = serde_json::to_string(&task.acceptance_criteria)?;
    let vector = task_vector(task);
    Ok(RecordBatch::try_new(
        task_schema(),
        vec![
            string_col(&task.id),
            string_col(&task.project_id),
            string_col(&task.task_key),
            string_col(&task.title),
            string_col(&task.description),
            string_col(&task.status),
            string_col(&task.priority),
            string_col(&labels),
            string_col(&task.assignee_agent_id),
            string_col(&acceptance_criteria),
            int64_col(task.sort_order),
            string_col(&task.created_at),
            string_col(&task.updated_at),
            string_col(&task.archived_at),
            string_col(&task.deleted_at),
            vector_col(vector),
            string_col(&data),
        ],
    )?)
}

fn build_doc_batch(doc: &WorkDoc) -> Result<RecordBatch> {
    let data = entity_json(doc)?;
    let labels = serde_json::to_string(&doc.labels)?;
    let vector = doc_vector(doc);
    Ok(RecordBatch::try_new(
        doc_schema(),
        vec![
            string_col(&doc.id),
            string_col(&doc.project_id),
            string_col(&doc.title),
            string_col(&doc.slug),
            string_col(&doc.body),
            int64_col(doc.version),
            string_col(&doc.status),
            string_col(&labels),
            string_col(&doc.created_at),
            string_col(&doc.updated_at),
            string_col(&doc.archived_at),
            string_col(&doc.deleted_at),
            vector_col(vector),
            string_col(&data),
        ],
    )?)
}

fn build_comment_batch(comment: &WorkComment) -> Result<RecordBatch> {
    let data = entity_json(comment)?;
    Ok(RecordBatch::try_new(
        comment_schema(),
        vec![
            string_col(&comment.id),
            string_col(&comment.project_id),
            string_col(&comment.entity_type),
            string_col(&comment.entity_id),
            string_col(&comment.body),
            string_col(&comment.actor.kind),
            string_col(&comment.actor.id),
            string_col(&comment.actor.source_surface),
            string_col(&comment.created_at),
            string_col(&comment.updated_at),
            string_col(&data),
        ],
    )?)
}

fn build_link_batch(link: &WorkLink) -> Result<RecordBatch> {
    let data = entity_json(link)?;
    Ok(RecordBatch::try_new(
        link_schema(),
        vec![
            string_col(&link.id),
            string_col(&link.project_id),
            string_col(&link.source_type),
            string_col(&link.source_id),
            string_col(&link.target_type),
            string_col(&link.target_id),
            string_col(&link.relation),
            string_col(&link.created_at),
            string_col(&link.updated_at),
            string_col(&link.deleted_at),
            string_col(&data),
        ],
    )?)
}

fn build_attachment_batch(attachment: &WorkAttachment) -> Result<RecordBatch> {
    let data = entity_json(attachment)?;
    Ok(RecordBatch::try_new(
        attachment_schema(),
        vec![
            string_col(&attachment.id),
            string_col(&attachment.project_id),
            string_col(&attachment.entity_type),
            string_col(&attachment.entity_id),
            string_col(&attachment.name),
            string_col(&attachment.content_type),
            string_col(&attachment.storage_uri),
            int64_col(attachment.size_bytes),
            string_col(&attachment.created_at),
            string_col(&attachment.updated_at),
            string_col(&attachment.deleted_at),
            string_col(&data),
        ],
    )?)
}

fn build_event_batch(event: &WorkEvent) -> Result<RecordBatch> {
    let data = entity_json(event)?;
    Ok(RecordBatch::try_new(
        event_schema(),
        vec![
            string_col(&event.id),
            string_col(&event.project_id),
            string_col(&event.entity_type),
            string_col(&event.entity_id),
            string_col(&event.action),
            string_col(&event.actor.kind),
            string_col(&event.actor.id),
            string_col(&event.actor.source_surface),
            string_col(&event.summary),
            string_col(&event.created_at),
            string_col(&data),
        ],
    )?)
}

fn task_vector(task: &WorkTask) -> Vec<f32> {
    let text = format!(
        "{}\n{}\nlabels: {}\nacceptance: {}",
        task.title,
        task.description,
        task.labels.join(", "),
        task.acceptance_criteria.join(" | ")
    );
    crate::embed::embed_passage(&text).unwrap_or_default()
}

fn doc_vector(doc: &WorkDoc) -> Vec<f32> {
    let text = format!("{}\n{}", doc.title, doc.body);
    crate::embed::embed_passage(&text).unwrap_or_default()
}

fn entity_json<T: Serialize>(item: &T) -> Result<String> {
    serde_json::to_string(item).map_err(|e| anyhow!(e))
}

fn relation_filters(params: &WorkRelationListParams, link_mode: bool) -> Vec<String> {
    let mut filters = Vec::new();
    if let Some(project_id) = clean_value(&params.project_id) {
        filters.push(format!("project_id = '{}'", esc(project_id)));
    }

    match (
        params.entity_type.as_deref().and_then(clean_value),
        params.entity_id.as_deref().and_then(clean_value),
    ) {
        (Some(entity_type), Some(entity_id)) if link_mode => {
            filters.push(format!(
                "((source_type = '{}' AND source_id = '{}') OR (target_type = '{}' AND target_id = '{}'))",
                esc(entity_type),
                esc(entity_id),
                esc(entity_type),
                esc(entity_id)
            ));
        }
        (Some(entity_type), Some(entity_id)) => {
            filters.push(format!(
                "entity_type = '{}' AND entity_id = '{}'",
                esc(entity_type),
                esc(entity_id)
            ));
        }
        _ => {}
    }

    filters
}

fn read_entities<T: DeserializeOwned>(batches: &[RecordBatch]) -> Vec<T> {
    let mut items = Vec::new();
    for batch in batches {
        for row in 0..batch.num_rows() {
            if let Some(item) = parse_entity::<T>(batch, row) {
                items.push(item);
            }
        }
    }
    items
}

fn first_entity<T: DeserializeOwned>(batches: &[RecordBatch]) -> Option<T> {
    for batch in batches {
        for row in 0..batch.num_rows() {
            if let Some(item) = parse_entity::<T>(batch, row) {
                return Some(item);
            }
        }
    }
    None
}

fn parse_entity<T: DeserializeOwned>(batch: &RecordBatch, row: usize) -> Option<T> {
    let data = read_str(batch, "data", row);
    if data.is_empty() {
        return None;
    }
    serde_json::from_str(&data).ok()
}

fn string_col(value: &str) -> Arc<dyn Array> {
    Arc::new(StringArray::from(vec![value])) as Arc<dyn Array>
}

fn int64_col(value: i64) -> Arc<dyn Array> {
    Arc::new(Int64Array::from(vec![value])) as Arc<dyn Array>
}

fn vector_col(vector: Vec<f32>) -> Arc<dyn Array> {
    let mut padded = vector;
    padded.resize(VECTOR_DIM as usize, 0.0_f32);
    let float_values = Arc::new(Float32Array::from(padded)) as Arc<dyn Array>;
    Arc::new(FixedSizeListArray::new(
        Arc::new(Field::new("item", DataType::Float32, true)),
        VECTOR_DIM,
        float_values,
        None,
    )) as Arc<dyn Array>
}

fn normalize_project_status(status: &str) -> String {
    match status.trim() {
        WORK_PROJECT_STATUS_ARCHIVED => WORK_PROJECT_STATUS_ARCHIVED.to_string(),
        _ => WORK_PROJECT_STATUS_ACTIVE.to_string(),
    }
}

fn normalize_task_status(status: &str) -> String {
    match status.trim() {
        WORK_TASK_STATUS_BACKLOG => WORK_TASK_STATUS_BACKLOG.to_string(),
        WORK_TASK_STATUS_TODO => WORK_TASK_STATUS_TODO.to_string(),
        WORK_TASK_STATUS_IN_PROGRESS => WORK_TASK_STATUS_IN_PROGRESS.to_string(),
        WORK_TASK_STATUS_REVIEW => WORK_TASK_STATUS_REVIEW.to_string(),
        WORK_TASK_STATUS_DONE => WORK_TASK_STATUS_DONE.to_string(),
        WORK_TASK_STATUS_BLOCKED => WORK_TASK_STATUS_BLOCKED.to_string(),
        _ => WORK_TASK_STATUS_BACKLOG.to_string(),
    }
}

fn normalize_task_priority(priority: &str) -> String {
    match priority.trim() {
        WORK_TASK_PRIORITY_LOW => WORK_TASK_PRIORITY_LOW.to_string(),
        WORK_TASK_PRIORITY_HIGH => WORK_TASK_PRIORITY_HIGH.to_string(),
        WORK_TASK_PRIORITY_URGENT => WORK_TASK_PRIORITY_URGENT.to_string(),
        _ => WORK_TASK_PRIORITY_MEDIUM.to_string(),
    }
}

fn normalize_doc_status(status: &str) -> String {
    match status.trim() {
        WORK_DOC_STATUS_PUBLISHED => WORK_DOC_STATUS_PUBLISHED.to_string(),
        WORK_DOC_STATUS_ARCHIVED => WORK_DOC_STATUS_ARCHIVED.to_string(),
        _ => WORK_DOC_STATUS_DRAFT.to_string(),
    }
}

fn normalize_data(value: Value) -> Value {
    match value {
        Value::Null => json!({}),
        other => other,
    }
}

fn normalize_string_list(values: Vec<String>) -> Vec<String> {
    values
        .into_iter()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .collect()
}

fn paginate<T>(items: Vec<T>, offset: usize, limit: usize) -> Vec<T> {
    let limit = clamp_limit(limit);
    items.into_iter().skip(offset).take(limit).collect()
}

fn clamp_limit(limit: usize) -> usize {
    match limit {
        0 => 50,
        value => value.min(200),
    }
}

fn task_status_rank(status: &str) -> usize {
    match status {
        WORK_TASK_STATUS_BACKLOG => 0,
        WORK_TASK_STATUS_TODO => 1,
        WORK_TASK_STATUS_IN_PROGRESS => 2,
        WORK_TASK_STATUS_REVIEW => 3,
        WORK_TASK_STATUS_DONE => 4,
        WORK_TASK_STATUS_BLOCKED => 5,
        _ => 99,
    }
}

fn read_str(batch: &RecordBatch, col: &str, row: usize) -> String {
    batch
        .column_by_name(col)
        .and_then(|column| column.as_any().downcast_ref::<StringArray>())
        .map(|array| {
            if array.is_null(row) {
                String::new()
            } else {
                array.value(row).to_string()
            }
        })
        .unwrap_or_default()
}

fn read_i64(batch: &RecordBatch, col: &str, row: usize) -> i64 {
    batch
        .column_by_name(col)
        .and_then(|column| column.as_any().downcast_ref::<Int64Array>())
        .map(|array| {
            if array.is_null(row) {
                0
            } else {
                array.value(row)
            }
        })
        .unwrap_or_default()
}

fn read_f32(batch: &RecordBatch, col: &str, row: usize) -> f32 {
    batch
        .column_by_name(col)
        .and_then(|column| column.as_any().downcast_ref::<Float32Array>())
        .map(|array| {
            if array.is_null(row) {
                0.0
            } else {
                array.value(row)
            }
        })
        .unwrap_or_default()
}

fn push_like_filter(filters: &mut Vec<String>, fields: &[&str], query: &str) {
    let escaped = esc(query);
    let clauses = fields
        .iter()
        .map(|field| format!("{field} LIKE '%{escaped}%'"))
        .collect::<Vec<_>>()
        .join(" OR ");
    filters.push(format!("({clauses})"));
}

fn join_filters(filters: Vec<String>) -> Option<String> {
    let filters = filters
        .into_iter()
        .filter(|filter| !filter.trim().is_empty())
        .collect::<Vec<_>>();
    if filters.is_empty() {
        None
    } else {
        Some(filters.join(" AND "))
    }
}

fn make_snippet(text: &str, query: &str) -> String {
    let text = text.trim();
    if text.is_empty() {
        return String::new();
    }

    if query.trim().is_empty() {
        return truncate_text(text, 180);
    }

    let lower = text.to_lowercase();
    let needle = query.to_lowercase();
    if let Some(index) = lower.find(&needle) {
        let start = index.saturating_sub(60);
        let end = (index + needle.len() + 120).min(text.len());
        return text.get(start..end).unwrap_or(text).trim().to_string();
    }

    truncate_text(text, 180)
}

fn truncate_text(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (idx, ch) in text.chars().enumerate() {
        if idx >= max_chars {
            out.push_str("...");
            break;
        }
        out.push(ch);
    }
    out
}

fn keyword_score(haystack: &str, needle: &str) -> f32 {
    if needle.is_empty() {
        return 0.0;
    }
    let exact_matches = haystack.matches(needle).count() as f32;
    let starts_with = if haystack.starts_with(needle) {
        2.0
    } else {
        0.0
    };
    exact_matches + starts_with
}

fn slugify(input: &str) -> String {
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in input.chars() {
        let next = if ch.is_ascii_alphanumeric() {
            prev_dash = false;
            ch.to_ascii_lowercase()
        } else if !prev_dash {
            prev_dash = true;
            '-'
        } else {
            continue;
        };
        slug.push(next);
    }
    let slug = slug.trim_matches('-').to_string();
    if slug.is_empty() {
        "doc".to_string()
    } else {
        slug
    }
}

fn default_id(current: String) -> String {
    if current.trim().is_empty() {
        Uuid::new_v4().to_string()
    } else {
        current.trim().to_string()
    }
}

fn default_time(current: String, fallback: &str) -> String {
    if current.trim().is_empty() {
        fallback.to_string()
    } else {
        current.trim().to_string()
    }
}

fn now_iso() -> String {
    Utc::now().to_rfc3339()
}

fn clean_option(value: &Option<String>) -> Option<String> {
    value
        .as_deref()
        .and_then(clean_value)
        .map(ToString::to_string)
}

fn clean_value(value: &str) -> Option<&str> {
    let value = value.trim();
    if value.is_empty() { None } else { Some(value) }
}

fn esc(value: &str) -> String {
    value.replace('\'', "''")
}
