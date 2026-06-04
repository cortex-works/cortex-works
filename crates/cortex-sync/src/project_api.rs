use axum::{
    Json, Router,
    extract::{Path, Query},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use cortex_db::project_work_store::{
    WORK_TASK_STATUS_BLOCKED, WORK_TASK_STATUS_DONE, WORK_TASK_STATUS_IN_PROGRESS,
    normalize_project_key,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tonic::Code;

use crate::{
    api::AppState,
    events::{self, SyncEvent},
    project_schema::{
        ActorOnlyPayload, WORK_DEFAULT_LIMIT, WORK_MAX_LIMIT, WorkAttachment,
        WorkAttachmentCreatePayload, WorkAttachmentUpdatePayload, WorkComment,
        WorkCommentCreatePayload, WorkDoc, WorkDocCreatePayload, WorkDocUpdatePayload, WorkEvent,
        WorkEventCreatePayload, WorkLink, WorkLinkCreatePayload, WorkLinkUpdatePayload,
        WorkListQuery, WorkMemoryLinkPayload, WorkMutation, WorkOverview, WorkOverviewStats,
        WorkOverviewUpdatePayload, WorkProject, WorkProjectCreatePayload, WorkProjectUpdatePayload,
        WorkRelationQuery, WorkSearchQuery, WorkSearchResult, WorkTask, WorkTaskCreatePayload,
        WorkTaskMovePayload, WorkTaskUpdatePayload, clamp_limit, empty_to_none, merge_data,
        normalize_offset, validate_relation_filter,
    },
    storage_client::{client as storage_client, proto::*},
};

type ApiResult<T> = Result<T, ApiError>;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/projects", get(list_projects).post(create_project))
        .route(
            "/projects/{project_id}",
            get(get_project)
                .patch(update_project)
                .delete(delete_project),
        )
        .route(
            "/projects/{project_id}/overview",
            get(get_project_overview).put(update_project_overview),
        )
        .route(
            "/projects/{project_id}/tasks",
            get(list_project_tasks).post(create_project_task),
        )
        .route(
            "/tasks/{task_id}",
            get(get_task).patch(update_task).delete(delete_task),
        )
        .route("/tasks/{task_id}/move", post(move_task))
        .route(
            "/tasks/{task_id}/comments",
            get(list_task_comments).post(create_task_comment),
        )
        .route(
            "/tasks/{task_id}/links",
            get(list_task_links).post(create_task_link),
        )
        .route(
            "/tasks/{task_id}/attachments",
            get(list_task_attachments).post(create_task_attachment),
        )
        .route(
            "/tasks/{task_id}/link-recent-memory",
            post(link_recent_memory),
        )
        .route(
            "/projects/{project_id}/docs",
            get(list_project_docs).post(create_project_doc),
        )
        .route(
            "/docs/{doc_id}",
            get(get_doc).patch(update_doc).delete(delete_doc),
        )
        .route(
            "/docs/{doc_id}/comments",
            get(list_doc_comments).post(create_doc_comment),
        )
        .route(
            "/projects/{project_id}/comments",
            get(list_project_comments).post(create_project_comment),
        )
        .route(
            "/projects/{project_id}/links",
            get(list_project_links).post(create_project_link),
        )
        .route(
            "/links/{link_id}",
            get(get_link).patch(update_link).delete(delete_link),
        )
        .route(
            "/projects/{project_id}/attachments",
            get(list_project_attachments).post(create_project_attachment),
        )
        .route(
            "/attachments/{attachment_id}",
            get(get_attachment)
                .patch(update_attachment)
                .delete(delete_attachment),
        )
        .route(
            "/projects/{project_id}/activity",
            get(list_project_activity).post(append_project_activity),
        )
        .route("/search", get(search_work).post(search_work_post))
}

struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    fn bad_request(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message: message.into(),
        }
    }

    fn not_found(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            message: message.into(),
        }
    }

    fn internal(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: message.into(),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(json!({
                "ok": false,
                "error": self.message,
            })),
        )
            .into_response()
    }
}

async fn list_projects(Query(query): Query<WorkListQuery>) -> ApiResult<Json<Value>> {
    let items = list_projects_rpc(query).await?;
    Ok(ok_items(items))
}

async fn create_project(
    Json(mut payload): Json<WorkMutation<WorkProjectCreatePayload>>,
) -> ApiResult<Json<Value>> {
    let actor = payload.actor.take().unwrap_or_default();
    let project = create_project_rpc(WorkProject {
        name: payload.item.name,
        key: payload.item.key,
        description: payload.item.description,
        codebase_path: payload.item.codebase_path,
        source: payload.item.source,
        settings: payload.item.settings,
        data: payload.item.data,
        ..WorkProject::default()
    })
    .await?;

    append_activity_event(
        &project.id,
        "project",
        &project.id,
        "created",
        actor,
        project_summary("created", &project),
        json!({ "item": project.clone() }),
    )
    .await?;
    events::publish(SyncEvent::WorkProjectUpdated {
        action: "created".to_string(),
        id: project.id.clone(),
        updated_at: Some(project.updated_at.clone()),
    });

    Ok(ok_item(project))
}

async fn get_project(Path(project_id): Path<String>) -> ApiResult<Json<Value>> {
    let Some(item) = fetch_project(&project_id).await? else {
        return Err(ApiError::not_found("work project not found"));
    };
    Ok(ok_item(item))
}

async fn update_project(
    Path(project_id): Path<String>,
    Json(mut payload): Json<WorkMutation<WorkProjectUpdatePayload>>,
) -> ApiResult<Json<Value>> {
    let actor = payload.actor.take().unwrap_or_default();
    let Some(mut project) = fetch_project(&project_id).await? else {
        return Err(ApiError::not_found("work project not found"));
    };

    if let Some(name) = payload.item.name {
        project.name = name;
    }
    if let Some(key) = payload.item.key {
        project.key = key;
    }
    if let Some(description) = payload.item.description {
        project.description = description;
    }
    if let Some(status) = payload.item.status {
        project.status = status;
    }
    if let Some(codebase_path) = payload.item.codebase_path {
        project.codebase_path = codebase_path;
    }
    if let Some(overview_doc_id) = payload.item.overview_doc_id {
        project.overview_doc_id = overview_doc_id;
    }
    if let Some(source) = payload.item.source {
        project.source = source;
    }
    if let Some(settings) = payload.item.settings {
        project.settings = settings;
    }
    project.data = merge_data(project.data, payload.item.data);

    let project = update_project_rpc(project).await?;
    append_activity_event(
        &project.id,
        "project",
        &project.id,
        "updated",
        actor,
        project_summary("updated", &project),
        json!({ "item": project.clone() }),
    )
    .await?;
    events::publish(SyncEvent::WorkProjectUpdated {
        action: "updated".to_string(),
        id: project.id.clone(),
        updated_at: Some(project.updated_at.clone()),
    });

    Ok(ok_item(project))
}

async fn delete_project(
    Path(project_id): Path<String>,
    maybe_actor: Option<Json<ActorOnlyPayload>>,
) -> ApiResult<Json<Value>> {
    let actor = maybe_actor
        .and_then(|payload| payload.actor.clone())
        .unwrap_or_default();
    let Some(project) = fetch_project(&project_id).await? else {
        return Err(ApiError::not_found("work project not found"));
    };

    let deleted = delete_project_rpc(&project_id).await?;
    if !deleted {
        return Err(ApiError::not_found("work project not found"));
    }

    append_activity_event(
        &project.id,
        "project",
        &project.id,
        "deleted",
        actor,
        format!("Archived project {}", project.name),
        json!({ "item": project.clone() }),
    )
    .await?;
    events::publish(SyncEvent::WorkProjectUpdated {
        action: "deleted".to_string(),
        id: project.id.clone(),
        updated_at: Some(project.updated_at.clone()),
    });

    Ok(ok_deleted(true))
}

async fn get_project_overview(Path(project_id): Path<String>) -> ApiResult<Json<Value>> {
    let Some(project) = fetch_project(&project_id).await? else {
        return Err(ApiError::not_found("work project not found"));
    };

    let mut tasks = collect_all_tasks(&project_id).await?;
    let recent_docs = list_docs_rpc(
        &project_id,
        WorkListQuery {
            limit: Some(6),
            offset: Some(0),
            ..WorkListQuery::default()
        },
    )
    .await?;
    let recent_activity = list_events_rpc(
        &project_id,
        WorkRelationQuery {
            limit: Some(12),
            offset: Some(0),
            ..WorkRelationQuery::default()
        },
    )
    .await?;

    tasks.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    let stats = WorkOverviewStats {
        total_tasks: tasks.len(),
        in_progress_tasks: tasks
            .iter()
            .filter(|task| task.status == WORK_TASK_STATUS_IN_PROGRESS)
            .count(),
        blocked_tasks: tasks
            .iter()
            .filter(|task| task.status == WORK_TASK_STATUS_BLOCKED)
            .count(),
        done_tasks: tasks
            .iter()
            .filter(|task| task.status == WORK_TASK_STATUS_DONE)
            .count(),
    };

    Ok(ok_item(WorkOverview {
        project,
        stats,
        recent_tasks: tasks.into_iter().take(8).collect(),
        recent_docs,
        recent_activity,
    }))
}

async fn list_project_tasks(
    Path(project_id): Path<String>,
    Query(query): Query<WorkListQuery>,
) -> ApiResult<Json<Value>> {
    let items = list_tasks_rpc(&project_id, query).await?;
    Ok(ok_items(items))
}

async fn create_project_task(
    Path(project_id): Path<String>,
    Json(mut payload): Json<WorkMutation<WorkTaskCreatePayload>>,
) -> ApiResult<Json<Value>> {
    let actor = payload.actor.take().unwrap_or_default();
    let _project = fetch_project_required(&project_id).await?;
    let mut task = WorkTask {
        project_id: project_id.clone(),
        task_key: payload.item.task_key.unwrap_or_default(),
        title: payload.item.title,
        description: payload.item.description,
        status: payload.item.status,
        priority: payload.item.priority,
        labels: payload.item.labels,
        assignee_agent_id: payload.item.assignee_agent_id,
        acceptance_criteria: payload.item.acceptance_criteria,
        sort_order: payload.item.sort_order.unwrap_or_default(),
        parent_id: payload.item.parent_id,
        sprint_id: payload.item.sprint_id,
        task_type: payload.item.task_type,
        source_surface: payload.item.source_surface,
        codebase_path: payload.item.codebase_path,
        estimate_points: payload.item.estimate_points,
        due_at: payload.item.due_at,
        refs: payload.item.refs,
        reporter_agent_id: payload.item.reporter_agent_id,
        data: payload.item.data,
        ..WorkTask::default()
    };

    if task.task_key.trim().is_empty() {
        task.task_key = next_task_key(&project_id).await?;
    }

    let task = create_task_rpc(task).await?;
    append_activity_event(
        &task.project_id,
        "task",
        &task.id,
        "created",
        actor,
        task_summary("created", &task),
        json!({ "item": task.clone() }),
    )
    .await?;
    events::publish(SyncEvent::WorkTaskUpdated {
        action: "created".to_string(),
        id: task.id.clone(),
        project_id: task.project_id.clone(),
        status: Some(task.status.clone()),
        updated_at: Some(task.updated_at.clone()),
    });

    Ok(ok_item(task))
}

async fn get_task(Path(task_id): Path<String>) -> ApiResult<Json<Value>> {
    let Some(item) = fetch_task(&task_id).await? else {
        return Err(ApiError::not_found("work task not found"));
    };
    Ok(ok_item(item))
}

async fn update_task(
    Path(task_id): Path<String>,
    Json(mut payload): Json<WorkMutation<WorkTaskUpdatePayload>>,
) -> ApiResult<Json<Value>> {
    let actor = payload.actor.take().unwrap_or_default();
    let Some(mut task) = fetch_task(&task_id).await? else {
        return Err(ApiError::not_found("work task not found"));
    };

    if let Some(task_key) = payload.item.task_key {
        task.task_key = task_key;
    }
    if let Some(title) = payload.item.title {
        task.title = title;
    }
    if let Some(description) = payload.item.description {
        task.description = description;
    }
    if let Some(status) = payload.item.status {
        task.status = status;
    }
    if let Some(priority) = payload.item.priority {
        task.priority = priority;
    }
    if let Some(labels) = payload.item.labels {
        task.labels = labels;
    }
    if let Some(assignee_agent_id) = payload.item.assignee_agent_id {
        task.assignee_agent_id = assignee_agent_id;
    }
    if let Some(acceptance_criteria) = payload.item.acceptance_criteria {
        task.acceptance_criteria = acceptance_criteria;
    }
    if let Some(sort_order) = payload.item.sort_order {
        task.sort_order = sort_order;
    }
    if let Some(parent_id) = payload.item.parent_id {
        task.parent_id = parent_id;
    }
    if let Some(sprint_id) = payload.item.sprint_id {
        task.sprint_id = sprint_id;
    }
    if let Some(task_type) = payload.item.task_type {
        task.task_type = task_type;
    }
    if let Some(source_surface) = payload.item.source_surface {
        task.source_surface = source_surface;
    }
    if let Some(codebase_path) = payload.item.codebase_path {
        task.codebase_path = codebase_path;
    }
    if let Some(estimate_points) = payload.item.estimate_points {
        task.estimate_points = estimate_points;
    }
    if let Some(progress) = payload.item.progress {
        task.progress = progress;
    }
    if let Some(due_at) = payload.item.due_at {
        task.due_at = due_at;
    }
    if let Some(closed_at) = payload.item.closed_at {
        task.closed_at = closed_at;
    }
    if let Some(refs) = payload.item.refs {
        task.refs = refs;
    }
    if let Some(reporter_agent_id) = payload.item.reporter_agent_id {
        task.reporter_agent_id = reporter_agent_id;
    }
    task.data = merge_data(task.data, payload.item.data);

    let task = update_task_rpc(task).await?;
    append_activity_event(
        &task.project_id,
        "task",
        &task.id,
        "updated",
        actor,
        task_summary("updated", &task),
        json!({ "item": task.clone() }),
    )
    .await?;
    events::publish(SyncEvent::WorkTaskUpdated {
        action: "updated".to_string(),
        id: task.id.clone(),
        project_id: task.project_id.clone(),
        status: Some(task.status.clone()),
        updated_at: Some(task.updated_at.clone()),
    });

    Ok(ok_item(task))
}

async fn move_task(
    Path(task_id): Path<String>,
    Json(mut payload): Json<WorkMutation<WorkTaskMovePayload>>,
) -> ApiResult<Json<Value>> {
    let actor = payload.actor.take().unwrap_or_default();
    let Some(before) = fetch_task(&task_id).await? else {
        return Err(ApiError::not_found("work task not found"));
    };

    let task = move_task_rpc(&task_id, payload.item).await?;
    append_activity_event(
        &task.project_id,
        "task",
        &task.id,
        "moved",
        actor,
        format!(
            "Moved task {} from {} to {}",
            task_heading(&task),
            humanize_token(&before.status),
            humanize_token(&task.status)
        ),
        json!({
            "before": before,
            "item": task.clone(),
        }),
    )
    .await?;
    events::publish(SyncEvent::WorkTaskUpdated {
        action: "moved".to_string(),
        id: task.id.clone(),
        project_id: task.project_id.clone(),
        status: Some(task.status.clone()),
        updated_at: Some(task.updated_at.clone()),
    });

    Ok(ok_item(task))
}

async fn delete_task(
    Path(task_id): Path<String>,
    maybe_actor: Option<Json<ActorOnlyPayload>>,
) -> ApiResult<Json<Value>> {
    let actor = maybe_actor
        .and_then(|payload| payload.actor.clone())
        .unwrap_or_default();
    let Some(task) = fetch_task(&task_id).await? else {
        return Err(ApiError::not_found("work task not found"));
    };

    let deleted = delete_task_rpc(&task_id).await?;
    if !deleted {
        return Err(ApiError::not_found("work task not found"));
    }

    append_activity_event(
        &task.project_id,
        "task",
        &task.id,
        "deleted",
        actor,
        task_summary("deleted", &task),
        json!({ "item": task.clone() }),
    )
    .await?;
    events::publish(SyncEvent::WorkTaskUpdated {
        action: "deleted".to_string(),
        id: task.id.clone(),
        project_id: task.project_id.clone(),
        status: Some(task.status.clone()),
        updated_at: Some(task.updated_at.clone()),
    });

    Ok(ok_deleted(true))
}

async fn list_project_docs(
    Path(project_id): Path<String>,
    Query(query): Query<WorkListQuery>,
) -> ApiResult<Json<Value>> {
    let items = list_docs_rpc(&project_id, query).await?;
    Ok(ok_items(items))
}

async fn create_project_doc(
    Path(project_id): Path<String>,
    Json(mut payload): Json<WorkMutation<WorkDocCreatePayload>>,
) -> ApiResult<Json<Value>> {
    let actor = payload.actor.take().unwrap_or_default();
    let _project = fetch_project_required(&project_id).await?;
    let doc = create_doc_rpc(WorkDoc {
        project_id: project_id.clone(),
        title: payload.item.title,
        slug: payload.item.slug,
        body: payload.item.body,
        status: payload.item.status,
        labels: payload.item.labels,
        parent_id: payload.item.parent_id,
        doc_type: payload.item.doc_type,
        path: payload.item.path,
        created_by: payload.item.created_by,
        data: payload.item.data,
        ..WorkDoc::default()
    })
    .await?;

    append_activity_event(
        &doc.project_id,
        "doc",
        &doc.id,
        "created",
        actor,
        doc_summary("created", &doc),
        json!({ "item": doc.clone() }),
    )
    .await?;
    events::publish(SyncEvent::WorkDocUpdated {
        action: "created".to_string(),
        id: doc.id.clone(),
        project_id: doc.project_id.clone(),
        updated_at: Some(doc.updated_at.clone()),
    });

    Ok(ok_item(doc))
}

async fn get_doc(Path(doc_id): Path<String>) -> ApiResult<Json<Value>> {
    let Some(item) = fetch_doc(&doc_id).await? else {
        return Err(ApiError::not_found("work doc not found"));
    };
    Ok(ok_item(item))
}

async fn update_doc(
    Path(doc_id): Path<String>,
    Json(mut payload): Json<WorkMutation<WorkDocUpdatePayload>>,
) -> ApiResult<Json<Value>> {
    let actor = payload.actor.take().unwrap_or_default();
    let Some(mut doc) = fetch_doc(&doc_id).await? else {
        return Err(ApiError::not_found("work doc not found"));
    };

    if let Some(title) = payload.item.title {
        doc.title = title;
    }
    if let Some(slug) = payload.item.slug {
        doc.slug = slug;
    }
    if let Some(body) = payload.item.body {
        doc.body = body;
    }
    if let Some(status) = payload.item.status {
        doc.status = status;
    }
    if let Some(labels) = payload.item.labels {
        doc.labels = labels;
    }
    if let Some(parent_id) = payload.item.parent_id {
        doc.parent_id = parent_id;
    }
    if let Some(doc_type) = payload.item.doc_type {
        doc.doc_type = doc_type;
    }
    if let Some(path) = payload.item.path {
        doc.path = path;
    }
    if let Some(created_by) = payload.item.created_by {
        doc.created_by = created_by;
    }
    if let Some(updated_by) = payload.item.updated_by {
        doc.updated_by = updated_by;
    }
    doc.data = merge_data(doc.data, payload.item.data);

    let doc = update_doc_rpc(doc).await?;
    append_activity_event(
        &doc.project_id,
        "doc",
        &doc.id,
        "updated",
        actor,
        doc_summary("updated", &doc),
        json!({ "item": doc.clone() }),
    )
    .await?;
    events::publish(SyncEvent::WorkDocUpdated {
        action: "updated".to_string(),
        id: doc.id.clone(),
        project_id: doc.project_id.clone(),
        updated_at: Some(doc.updated_at.clone()),
    });

    Ok(ok_item(doc))
}

async fn delete_doc(
    Path(doc_id): Path<String>,
    maybe_actor: Option<Json<ActorOnlyPayload>>,
) -> ApiResult<Json<Value>> {
    let actor = maybe_actor
        .and_then(|payload| payload.actor.clone())
        .unwrap_or_default();
    let Some(doc) = fetch_doc(&doc_id).await? else {
        return Err(ApiError::not_found("work doc not found"));
    };

    let deleted = delete_doc_rpc(&doc_id).await?;
    if !deleted {
        return Err(ApiError::not_found("work doc not found"));
    }

    append_activity_event(
        &doc.project_id,
        "doc",
        &doc.id,
        "deleted",
        actor,
        format!("Archived doc {}", doc_heading(&doc)),
        json!({ "item": doc.clone() }),
    )
    .await?;
    events::publish(SyncEvent::WorkDocUpdated {
        action: "deleted".to_string(),
        id: doc.id.clone(),
        project_id: doc.project_id.clone(),
        updated_at: Some(doc.updated_at.clone()),
    });

    Ok(ok_deleted(true))
}

async fn list_project_comments(
    Path(project_id): Path<String>,
    Query(query): Query<WorkRelationQuery>,
) -> ApiResult<Json<Value>> {
    validate_relation_filter(&query.entity_type, &query.entity_id)
        .map_err(ApiError::bad_request)?;
    let items = list_comments_rpc(&project_id, query).await?;
    Ok(ok_items(items))
}

async fn create_project_comment(
    Path(project_id): Path<String>,
    Json(mut payload): Json<WorkMutation<WorkCommentCreatePayload>>,
) -> ApiResult<Json<Value>> {
    let actor = payload.actor.take().unwrap_or_default();
    let comment = create_comment_rpc(WorkComment {
        project_id: project_id.clone(),
        entity_type: payload.item.entity_type,
        entity_id: payload.item.entity_id,
        body: payload.item.body,
        actor: actor.clone(),
        data: payload.item.data,
        ..WorkComment::default()
    })
    .await?;

    append_activity_event(
        &comment.project_id,
        "comment",
        &comment.id,
        "created",
        actor,
        format!(
            "Added comment on {} {}",
            humanize_token(&comment.entity_type),
            comment.entity_id
        ),
        json!({ "item": comment.clone() }),
    )
    .await?;
    events::publish(SyncEvent::WorkCommentUpdated {
        action: "created".to_string(),
        id: comment.id.clone(),
        project_id: comment.project_id.clone(),
        entity_type: comment.entity_type.clone(),
        entity_id: comment.entity_id.clone(),
    });

    Ok(ok_item(comment))
}

async fn list_project_links(
    Path(project_id): Path<String>,
    Query(query): Query<WorkRelationQuery>,
) -> ApiResult<Json<Value>> {
    validate_relation_filter(&query.entity_type, &query.entity_id)
        .map_err(ApiError::bad_request)?;
    let items = list_links_rpc(&project_id, query).await?;
    Ok(ok_items(items))
}

async fn create_project_link(
    Path(project_id): Path<String>,
    Json(mut payload): Json<WorkMutation<WorkLinkCreatePayload>>,
) -> ApiResult<Json<Value>> {
    let actor = payload.actor.take().unwrap_or_default();
    let link = create_link_rpc(WorkLink {
        project_id: project_id.clone(),
        source_type: payload.item.source_type,
        source_id: payload.item.source_id,
        target_type: payload.item.target_type,
        target_id: payload.item.target_id,
        target_uri: payload.item.target_uri,
        relation: payload.item.relation,
        confidence: payload.item.confidence,
        created_by: payload.item.created_by,
        data: payload.item.data,
        ..WorkLink::default()
    })
    .await?;

    append_activity_event(
        &link.project_id,
        "link",
        &link.id,
        "created",
        actor,
        format!(
            "Linked {} {} to {} {}",
            humanize_token(&link.source_type),
            link.source_id,
            humanize_token(&link.target_type),
            link.target_id,
        ),
        json!({ "item": link.clone() }),
    )
    .await?;
    events::publish(SyncEvent::WorkLinkUpdated {
        action: "created".to_string(),
        id: link.id.clone(),
        project_id: link.project_id.clone(),
    });

    Ok(ok_item(link))
}

async fn get_link(Path(link_id): Path<String>) -> ApiResult<Json<Value>> {
    let Some(item) = fetch_link(&link_id).await? else {
        return Err(ApiError::not_found("work link not found"));
    };
    Ok(ok_item(item))
}

async fn update_link(
    Path(link_id): Path<String>,
    Json(mut payload): Json<WorkMutation<WorkLinkUpdatePayload>>,
) -> ApiResult<Json<Value>> {
    let actor = payload.actor.take().unwrap_or_default();
    let Some(mut link) = fetch_link(&link_id).await? else {
        return Err(ApiError::not_found("work link not found"));
    };

    if let Some(source_type) = payload.item.source_type {
        link.source_type = source_type;
    }
    if let Some(source_id) = payload.item.source_id {
        link.source_id = source_id;
    }
    if let Some(target_type) = payload.item.target_type {
        link.target_type = target_type;
    }
    if let Some(target_id) = payload.item.target_id {
        link.target_id = target_id;
    }
    if let Some(target_uri) = payload.item.target_uri {
        link.target_uri = target_uri;
    }
    if let Some(relation) = payload.item.relation {
        link.relation = relation;
    }
    if let Some(confidence) = payload.item.confidence {
        link.confidence = confidence;
    }
    if let Some(created_by) = payload.item.created_by {
        link.created_by = created_by;
    }
    link.data = merge_data(link.data, payload.item.data);

    let link = update_link_rpc(link).await?;
    append_activity_event(
        &link.project_id,
        "link",
        &link.id,
        "updated",
        actor,
        format!(
            "Updated link {} {} -> {} {}",
            humanize_token(&link.source_type),
            link.source_id,
            humanize_token(&link.target_type),
            link.target_id,
        ),
        json!({ "item": link.clone() }),
    )
    .await?;
    events::publish(SyncEvent::WorkLinkUpdated {
        action: "updated".to_string(),
        id: link.id.clone(),
        project_id: link.project_id.clone(),
    });

    Ok(ok_item(link))
}

async fn delete_link(
    Path(link_id): Path<String>,
    maybe_actor: Option<Json<ActorOnlyPayload>>,
) -> ApiResult<Json<Value>> {
    let actor = maybe_actor
        .and_then(|payload| payload.actor.clone())
        .unwrap_or_default();
    let Some(link) = fetch_link(&link_id).await? else {
        return Err(ApiError::not_found("work link not found"));
    };

    let deleted = delete_link_rpc(&link_id).await?;
    if !deleted {
        return Err(ApiError::not_found("work link not found"));
    }

    append_activity_event(
        &link.project_id,
        "link",
        &link.id,
        "deleted",
        actor,
        format!(
            "Removed link {} {} -> {} {}",
            humanize_token(&link.source_type),
            link.source_id,
            humanize_token(&link.target_type),
            link.target_id,
        ),
        json!({ "item": link.clone() }),
    )
    .await?;
    events::publish(SyncEvent::WorkLinkUpdated {
        action: "deleted".to_string(),
        id: link.id.clone(),
        project_id: link.project_id.clone(),
    });

    Ok(ok_deleted(true))
}

async fn list_project_attachments(
    Path(project_id): Path<String>,
    Query(query): Query<WorkRelationQuery>,
) -> ApiResult<Json<Value>> {
    validate_relation_filter(&query.entity_type, &query.entity_id)
        .map_err(ApiError::bad_request)?;
    let items = list_attachments_rpc(&project_id, query).await?;
    Ok(ok_items(items))
}

async fn create_project_attachment(
    Path(project_id): Path<String>,
    Json(mut payload): Json<WorkMutation<WorkAttachmentCreatePayload>>,
) -> ApiResult<Json<Value>> {
    let actor = payload.actor.take().unwrap_or_default();
    let attachment = create_attachment_rpc(WorkAttachment {
        project_id: project_id.clone(),
        entity_type: payload.item.entity_type,
        entity_id: payload.item.entity_id,
        name: payload.item.name,
        content_type: payload.item.content_type,
        storage_uri: payload.item.storage_uri,
        size_bytes: payload.item.size_bytes,
        content_hash: payload.item.content_hash,
        summary: payload.item.summary,
        created_by: payload.item.created_by,
        data: payload.item.data,
        ..WorkAttachment::default()
    })
    .await?;

    append_activity_event(
        &attachment.project_id,
        "attachment",
        &attachment.id,
        "created",
        actor,
        format!("Attached {}", attachment.name),
        json!({ "item": attachment.clone() }),
    )
    .await?;
    events::publish(SyncEvent::WorkAttachmentUpdated {
        action: "created".to_string(),
        id: attachment.id.clone(),
        project_id: attachment.project_id.clone(),
        entity_type: attachment.entity_type.clone(),
        entity_id: attachment.entity_id.clone(),
    });

    Ok(ok_item(attachment))
}

async fn get_attachment(Path(attachment_id): Path<String>) -> ApiResult<Json<Value>> {
    let Some(item) = fetch_attachment(&attachment_id).await? else {
        return Err(ApiError::not_found("work attachment not found"));
    };
    Ok(ok_item(item))
}

async fn update_attachment(
    Path(attachment_id): Path<String>,
    Json(mut payload): Json<WorkMutation<WorkAttachmentUpdatePayload>>,
) -> ApiResult<Json<Value>> {
    let actor = payload.actor.take().unwrap_or_default();
    let Some(mut attachment) = fetch_attachment(&attachment_id).await? else {
        return Err(ApiError::not_found("work attachment not found"));
    };

    if let Some(entity_type) = payload.item.entity_type {
        attachment.entity_type = entity_type;
    }
    if let Some(entity_id) = payload.item.entity_id {
        attachment.entity_id = entity_id;
    }
    if let Some(name) = payload.item.name {
        attachment.name = name;
    }
    if let Some(content_type) = payload.item.content_type {
        attachment.content_type = content_type;
    }
    if let Some(storage_uri) = payload.item.storage_uri {
        attachment.storage_uri = storage_uri;
    }
    if let Some(size_bytes) = payload.item.size_bytes {
        attachment.size_bytes = size_bytes;
    }
    if let Some(content_hash) = payload.item.content_hash {
        attachment.content_hash = content_hash;
    }
    if let Some(summary) = payload.item.summary {
        attachment.summary = summary;
    }
    if let Some(created_by) = payload.item.created_by {
        attachment.created_by = created_by;
    }
    attachment.data = merge_data(attachment.data, payload.item.data);

    let attachment = update_attachment_rpc(attachment).await?;
    append_activity_event(
        &attachment.project_id,
        "attachment",
        &attachment.id,
        "updated",
        actor,
        format!("Updated attachment {}", attachment.name),
        json!({ "item": attachment.clone() }),
    )
    .await?;
    events::publish(SyncEvent::WorkAttachmentUpdated {
        action: "updated".to_string(),
        id: attachment.id.clone(),
        project_id: attachment.project_id.clone(),
        entity_type: attachment.entity_type.clone(),
        entity_id: attachment.entity_id.clone(),
    });

    Ok(ok_item(attachment))
}

async fn delete_attachment(
    Path(attachment_id): Path<String>,
    maybe_actor: Option<Json<ActorOnlyPayload>>,
) -> ApiResult<Json<Value>> {
    let actor = maybe_actor
        .and_then(|payload| payload.actor.clone())
        .unwrap_or_default();
    let Some(attachment) = fetch_attachment(&attachment_id).await? else {
        return Err(ApiError::not_found("work attachment not found"));
    };

    let deleted = delete_attachment_rpc(&attachment_id).await?;
    if !deleted {
        return Err(ApiError::not_found("work attachment not found"));
    }

    append_activity_event(
        &attachment.project_id,
        "attachment",
        &attachment.id,
        "deleted",
        actor,
        format!("Removed attachment {}", attachment.name),
        json!({ "item": attachment.clone() }),
    )
    .await?;
    events::publish(SyncEvent::WorkAttachmentUpdated {
        action: "deleted".to_string(),
        id: attachment.id.clone(),
        project_id: attachment.project_id.clone(),
        entity_type: attachment.entity_type.clone(),
        entity_id: attachment.entity_id.clone(),
    });

    Ok(ok_deleted(true))
}

async fn list_project_activity(
    Path(project_id): Path<String>,
    Query(query): Query<WorkRelationQuery>,
) -> ApiResult<Json<Value>> {
    validate_relation_filter(&query.entity_type, &query.entity_id)
        .map_err(ApiError::bad_request)?;
    let items = list_events_rpc(&project_id, query).await?;
    Ok(ok_items(items))
}

async fn append_project_activity(
    Path(project_id): Path<String>,
    Json(mut payload): Json<WorkMutation<WorkEventCreatePayload>>,
) -> ApiResult<Json<Value>> {
    let actor = payload.actor.take().unwrap_or_default();
    let summary = if payload.item.summary.trim().is_empty() {
        humanize_token(&payload.item.action)
    } else {
        payload.item.summary.clone()
    };

    let event = append_activity_event(
        &project_id,
        payload.item.entity_type.trim(),
        payload.item.entity_id.trim(),
        payload.item.action.trim(),
        actor,
        summary,
        payload.item.data,
    )
    .await?;

    Ok(ok_item(event))
}

async fn search_work(Query(query): Query<WorkSearchQuery>) -> ApiResult<Json<Value>> {
    let search_query =
        empty_to_none(query.q).ok_or_else(|| ApiError::bad_request("q is required"))?;

    let items = search_work_rpc(
        &search_query,
        empty_to_none(query.project_id),
        clamp_limit(query.limit, 20),
        normalize_offset(query.offset),
    )
    .await?;
    Ok(ok_items(items))
}

async fn search_work_post(Json(query): Json<WorkSearchQuery>) -> ApiResult<Json<Value>> {
    let search_query =
        empty_to_none(query.q).ok_or_else(|| ApiError::bad_request("q is required"))?;

    let items = search_work_rpc(
        &search_query,
        empty_to_none(query.project_id),
        clamp_limit(query.limit, 20),
        normalize_offset(query.offset),
    )
    .await?;
    Ok(ok_items(items))
}

async fn update_project_overview(
    Path(project_id): Path<String>,
    Json(mut payload): Json<WorkMutation<WorkOverviewUpdatePayload>>,
) -> ApiResult<Json<Value>> {
    let actor = payload.actor.take().unwrap_or_default();
    let mut project = fetch_project_required(&project_id).await?;

    let title = payload.item.title.unwrap_or_else(|| "Overview".to_string());
    let title = if title.trim().is_empty() {
        "Overview".to_string()
    } else {
        title.trim().to_string()
    };
    let path = payload
        .item
        .path
        .unwrap_or_else(|| "/Overview.md".to_string());
    let path = if path.trim().is_empty() {
        "/Overview.md".to_string()
    } else {
        path.trim().to_string()
    };

    if !project.overview_doc_id.is_empty() {
        if let Some(mut doc) = fetch_doc(&project.overview_doc_id).await? {
            doc.body = payload.item.body;
            doc.title = title;
            doc.path = path;
            let doc = update_doc_rpc(doc).await?;
            project.updated_at = now_iso();
            project = update_project_rpc(project).await?;
            append_activity_event(
                &project.id,
                "doc",
                &doc.id,
                "updated",
                actor,
                format!("Updated overview doc {}", doc_heading(&doc)),
                json!({ "item": doc }),
            )
            .await?;
            events::publish(SyncEvent::WorkDocUpdated {
                action: "updated".to_string(),
                id: doc.id.clone(),
                project_id: project.id.clone(),
                updated_at: Some(doc.updated_at.clone()),
            });
            return Ok(ok_item(project));
        }
    }

    let doc = create_doc_rpc(WorkDoc {
        project_id: project.id.clone(),
        title: title.clone(),
        body: payload.item.body,
        doc_type: "overview".to_string(),
        path: path.clone(),
        ..WorkDoc::default()
    })
    .await?;

    project.overview_doc_id = doc.id.clone();
    project.updated_at = now_iso();
    project = update_project_rpc(project).await?;

    append_activity_event(
        &project.id,
        "doc",
        &doc.id,
        "created",
        actor,
        format!("Created overview doc {}", doc_heading(&doc)),
        json!({ "item": doc }),
    )
    .await?;
    events::publish(SyncEvent::WorkDocUpdated {
        action: "created".to_string(),
        id: doc.id.clone(),
        project_id: project.id.clone(),
        updated_at: Some(doc.updated_at.clone()),
    });

    Ok(ok_item(project))
}

async fn list_task_comments(
    Path(task_id): Path<String>,
    Query(query): Query<WorkRelationQuery>,
) -> ApiResult<Json<Value>> {
    let task = fetch_task_required(&task_id).await?;
    let items = list_comments_rpc(
        &task.project_id,
        WorkRelationQuery {
            entity_type: Some("task".to_string()),
            entity_id: Some(task_id.clone()),
            limit: query.limit,
            offset: query.offset,
            ..WorkRelationQuery::default()
        },
    )
    .await?;
    Ok(ok_items(items))
}

async fn create_task_comment(
    Path(task_id): Path<String>,
    Json(mut payload): Json<WorkMutation<WorkCommentCreatePayload>>,
) -> ApiResult<Json<Value>> {
    let actor = payload.actor.take().unwrap_or_default();
    let task = fetch_task_required(&task_id).await?;
    let _project = fetch_project_required(&task.project_id).await?;
    let comment = create_comment_rpc(WorkComment {
        project_id: task.project_id.clone(),
        entity_type: "task".to_string(),
        entity_id: task_id.clone(),
        body: payload.item.body,
        actor: actor.clone(),
        data: payload.item.data,
        ..WorkComment::default()
    })
    .await?;

    append_activity_event(
        &comment.project_id,
        "comment",
        &comment.id,
        "created",
        actor,
        format!("Added comment on task {}", task_heading(&task)),
        json!({ "item": comment.clone() }),
    )
    .await?;
    events::publish(SyncEvent::WorkCommentUpdated {
        action: "created".to_string(),
        id: comment.id.clone(),
        project_id: comment.project_id.clone(),
        entity_type: "task".to_string(),
        entity_id: task_id.clone(),
    });

    Ok(ok_item(comment))
}

async fn list_doc_comments(
    Path(doc_id): Path<String>,
    Query(query): Query<WorkRelationQuery>,
) -> ApiResult<Json<Value>> {
    let doc = fetch_doc_required(&doc_id).await?;
    let items = list_comments_rpc(
        &doc.project_id,
        WorkRelationQuery {
            entity_type: Some("doc".to_string()),
            entity_id: Some(doc_id.clone()),
            limit: query.limit,
            offset: query.offset,
            ..WorkRelationQuery::default()
        },
    )
    .await?;
    Ok(ok_items(items))
}

async fn create_doc_comment(
    Path(doc_id): Path<String>,
    Json(mut payload): Json<WorkMutation<WorkCommentCreatePayload>>,
) -> ApiResult<Json<Value>> {
    let actor = payload.actor.take().unwrap_or_default();
    let doc = fetch_doc_required(&doc_id).await?;
    let _project = fetch_project_required(&doc.project_id).await?;
    let comment = create_comment_rpc(WorkComment {
        project_id: doc.project_id.clone(),
        entity_type: "doc".to_string(),
        entity_id: doc_id.clone(),
        body: payload.item.body,
        actor: actor.clone(),
        data: payload.item.data,
        ..WorkComment::default()
    })
    .await?;

    append_activity_event(
        &comment.project_id,
        "comment",
        &comment.id,
        "created",
        actor,
        format!("Added comment on doc {}", doc_heading(&doc)),
        json!({ "item": comment.clone() }),
    )
    .await?;
    events::publish(SyncEvent::WorkCommentUpdated {
        action: "created".to_string(),
        id: comment.id.clone(),
        project_id: comment.project_id.clone(),
        entity_type: "doc".to_string(),
        entity_id: doc_id.clone(),
    });

    Ok(ok_item(comment))
}

async fn list_task_links(
    Path(task_id): Path<String>,
    Query(query): Query<WorkRelationQuery>,
) -> ApiResult<Json<Value>> {
    let task = fetch_task_required(&task_id).await?;
    let items = list_links_rpc(
        &task.project_id,
        WorkRelationQuery {
            entity_type: Some("task".to_string()),
            entity_id: Some(task_id.clone()),
            limit: query.limit,
            offset: query.offset,
            ..WorkRelationQuery::default()
        },
    )
    .await?;
    Ok(ok_items(items))
}

async fn create_task_link(
    Path(task_id): Path<String>,
    Json(mut payload): Json<WorkMutation<WorkLinkCreatePayload>>,
) -> ApiResult<Json<Value>> {
    let actor = payload.actor.take().unwrap_or_default();
    let task = fetch_task_required(&task_id).await?;
    let _project = fetch_project_required(&task.project_id).await?;
    let link = create_link_rpc(WorkLink {
        project_id: task.project_id.clone(),
        source_type: "task".to_string(),
        source_id: task_id.clone(),
        target_type: payload.item.target_type,
        target_id: payload.item.target_id,
        target_uri: payload.item.target_uri,
        relation: payload.item.relation,
        confidence: payload.item.confidence,
        created_by: payload.item.created_by,
        data: payload.item.data,
        ..WorkLink::default()
    })
    .await?;

    append_activity_event(
        &link.project_id,
        "link",
        &link.id,
        "created",
        actor,
        format!(
            "Linked task {} to {} {}",
            task_heading(&task),
            link.target_type,
            link.target_id
        ),
        json!({ "item": link.clone() }),
    )
    .await?;
    events::publish(SyncEvent::WorkLinkUpdated {
        action: "created".to_string(),
        id: link.id.clone(),
        project_id: link.project_id.clone(),
    });

    Ok(ok_item(link))
}

async fn list_task_attachments(
    Path(task_id): Path<String>,
    Query(query): Query<WorkRelationQuery>,
) -> ApiResult<Json<Value>> {
    let task = fetch_task_required(&task_id).await?;
    let items = list_attachments_rpc(
        &task.project_id,
        WorkRelationQuery {
            entity_type: Some("task".to_string()),
            entity_id: Some(task_id.clone()),
            limit: query.limit,
            offset: query.offset,
            ..WorkRelationQuery::default()
        },
    )
    .await?;
    Ok(ok_items(items))
}

async fn create_task_attachment(
    Path(task_id): Path<String>,
    Json(mut payload): Json<WorkMutation<WorkAttachmentCreatePayload>>,
) -> ApiResult<Json<Value>> {
    let actor = payload.actor.take().unwrap_or_default();
    let task = fetch_task_required(&task_id).await?;
    let _project = fetch_project_required(&task.project_id).await?;
    let attachment = create_attachment_rpc(WorkAttachment {
        project_id: task.project_id.clone(),
        entity_type: "task".to_string(),
        entity_id: task_id.clone(),
        name: payload.item.name,
        content_type: payload.item.content_type,
        storage_uri: payload.item.storage_uri,
        size_bytes: payload.item.size_bytes,
        content_hash: payload.item.content_hash,
        summary: payload.item.summary,
        created_by: payload.item.created_by,
        data: payload.item.data,
        ..WorkAttachment::default()
    })
    .await?;

    append_activity_event(
        &attachment.project_id,
        "attachment",
        &attachment.id,
        "created",
        actor,
        format!(
            "Attached {} to task {}",
            attachment.name,
            task_heading(&task)
        ),
        json!({ "item": attachment.clone() }),
    )
    .await?;
    events::publish(SyncEvent::WorkAttachmentUpdated {
        action: "created".to_string(),
        id: attachment.id.clone(),
        project_id: attachment.project_id.clone(),
        entity_type: "task".to_string(),
        entity_id: task_id.clone(),
    });

    Ok(ok_item(attachment))
}

async fn link_recent_memory(
    Path(task_id): Path<String>,
    Json(mut payload): Json<WorkMutation<WorkMemoryLinkPayload>>,
) -> ApiResult<Json<Value>> {
    let actor = payload.actor.take().unwrap_or_default();
    let task = fetch_task_required(&task_id).await?;
    let _project = fetch_project_required(&task.project_id).await?;

    let limit = payload.item.limit.unwrap_or(5).min(20);
    let mut client = storage_client();
    let memory_response = client
        .list_all_memory(ListAllRequest {
            limit: limit as u32,
        })
        .await
        .map_err(grpc_status)?;

    let mut created_links = Vec::new();
    for hit in memory_response.into_inner().hits {
        let memory_id = hit.key.clone();
        let link = create_link_rpc(WorkLink {
            project_id: task.project_id.clone(),
            source_type: "task".to_string(),
            source_id: task_id.clone(),
            target_type: "memory_entry".to_string(),
            target_id: memory_id.clone(),
            relation: "references".to_string(),
            ..WorkLink::default()
        })
        .await?;

        append_activity_event(
            &link.project_id,
            "link",
            &link.id,
            "created",
            actor.clone(),
            format!(
                "Linked task {} to memory {}",
                task_heading(&task),
                memory_id
            ),
            json!({ "item": link.clone() }),
        )
        .await?;
        events::publish(SyncEvent::WorkLinkUpdated {
            action: "created".to_string(),
            id: link.id.clone(),
            project_id: link.project_id.clone(),
        });
        created_links.push(link);
    }

    append_activity_event(
        &task.project_id,
        "task",
        &task.id,
        "linked_memory",
        actor,
        format!(
            "Linked task {} to {} recent memory entries",
            task_heading(&task),
            created_links.len()
        ),
        json!({ "count": created_links.len() }),
    )
    .await?;

    Ok(ok_items(created_links))
}

fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339()
}

async fn fetch_project_required(project_id: &str) -> ApiResult<WorkProject> {
    fetch_project(project_id)
        .await?
        .ok_or_else(|| ApiError::not_found("work project not found"))
}

async fn fetch_task_required(task_id: &str) -> ApiResult<WorkTask> {
    fetch_task(task_id)
        .await?
        .ok_or_else(|| ApiError::not_found("work task not found"))
}

async fn fetch_doc_required(doc_id: &str) -> ApiResult<WorkDoc> {
    fetch_doc(doc_id)
        .await?
        .ok_or_else(|| ApiError::not_found("work doc not found"))
}

async fn list_projects_rpc(query: WorkListQuery) -> ApiResult<Vec<WorkProject>> {
    let mut client = storage_client();
    let response = client
        .list_work_projects(ListWorkProjectsRequest {
            status: empty_to_none(query.status).unwrap_or_default(),
            q: empty_to_none(query.q).unwrap_or_default(),
            limit: clamp_limit(query.limit, WORK_DEFAULT_LIMIT) as u32,
            offset: normalize_offset(query.offset) as u32,
        })
        .await
        .map_err(grpc_status)?;

    response
        .into_inner()
        .items
        .into_iter()
        .map(project_from_record)
        .collect()
}

async fn create_project_rpc(project: WorkProject) -> ApiResult<WorkProject> {
    let mut client = storage_client();
    let response = client
        .create_work_project(CreateWorkProjectRequest {
            data_json: to_json_string(&project)?,
        })
        .await
        .map_err(grpc_status)?;

    parse_project_response(response.into_inner(), "create work project")
}

async fn update_project_rpc(project: WorkProject) -> ApiResult<WorkProject> {
    let mut client = storage_client();
    let response = client
        .update_work_project(UpdateWorkProjectRequest {
            id: project.id.clone(),
            data_json: to_json_string(&project)?,
        })
        .await
        .map_err(grpc_status)?;

    parse_project_response(response.into_inner(), "update work project")
}

async fn delete_project_rpc(project_id: &str) -> ApiResult<bool> {
    let mut client = storage_client();
    client
        .delete_work_project(DeleteWorkProjectRequest {
            id: project_id.to_string(),
        })
        .await
        .map(|response| response.into_inner().deleted)
        .map_err(grpc_status)
}

async fn fetch_project(project_id: &str) -> ApiResult<Option<WorkProject>> {
    let mut client = storage_client();
    let response = client
        .get_work_project(GetWorkProjectRequest {
            id: project_id.to_string(),
        })
        .await
        .map_err(grpc_status)?;

    let inner = response.into_inner();
    if !inner.found {
        return Ok(None);
    }

    let record = inner
        .item
        .ok_or_else(|| ApiError::internal("work project response missing item"))?;
    project_from_record(record).map(Some)
}

async fn list_tasks_rpc(project_id: &str, query: WorkListQuery) -> ApiResult<Vec<WorkTask>> {
    let mut client = storage_client();
    let response = client
        .list_work_tasks(ListWorkTasksRequest {
            project_id: project_id.to_string(),
            status: empty_to_none(query.status).unwrap_or_default(),
            priority: empty_to_none(query.priority).unwrap_or_default(),
            q: empty_to_none(query.q).unwrap_or_default(),
            limit: clamp_limit(query.limit, WORK_DEFAULT_LIMIT) as u32,
            offset: normalize_offset(query.offset) as u32,
        })
        .await
        .map_err(grpc_status)?;

    response
        .into_inner()
        .items
        .into_iter()
        .map(task_from_record)
        .collect()
}

async fn collect_all_tasks(project_id: &str) -> ApiResult<Vec<WorkTask>> {
    let mut all = Vec::new();
    let mut offset = 0usize;

    loop {
        let page = list_tasks_rpc(
            project_id,
            WorkListQuery {
                limit: Some(WORK_MAX_LIMIT),
                offset: Some(offset),
                ..WorkListQuery::default()
            },
        )
        .await?;
        let page_len = page.len();
        all.extend(page);
        if page_len < WORK_MAX_LIMIT {
            break;
        }
        offset += page_len;
    }

    Ok(all)
}

async fn create_task_rpc(task: WorkTask) -> ApiResult<WorkTask> {
    let mut client = storage_client();
    let response = client
        .create_work_task(CreateWorkTaskRequest {
            project_id: task.project_id.clone(),
            data_json: to_json_string(&task)?,
        })
        .await
        .map_err(grpc_status)?;

    parse_task_response(response.into_inner(), "create work task")
}

async fn update_task_rpc(task: WorkTask) -> ApiResult<WorkTask> {
    let mut client = storage_client();
    let response = client
        .update_work_task(UpdateWorkTaskRequest {
            id: task.id.clone(),
            data_json: to_json_string(&task)?,
        })
        .await
        .map_err(grpc_status)?;

    parse_task_response(response.into_inner(), "update work task")
}

async fn move_task_rpc(task_id: &str, payload: WorkTaskMovePayload) -> ApiResult<WorkTask> {
    let mut client = storage_client();
    let response = client
        .move_work_task(MoveWorkTaskRequest {
            id: task_id.to_string(),
            status: payload.status,
            sort_order: payload.sort_order.unwrap_or_default(),
            has_sort_order: payload.sort_order.is_some(),
        })
        .await
        .map_err(grpc_status)?;

    parse_task_response(response.into_inner(), "move work task")
}

async fn delete_task_rpc(task_id: &str) -> ApiResult<bool> {
    let mut client = storage_client();
    client
        .delete_work_task(DeleteWorkTaskRequest {
            id: task_id.to_string(),
        })
        .await
        .map(|response| response.into_inner().deleted)
        .map_err(grpc_status)
}

async fn fetch_task(task_id: &str) -> ApiResult<Option<WorkTask>> {
    let mut client = storage_client();
    let response = client
        .get_work_task(GetWorkTaskRequest {
            id: task_id.to_string(),
        })
        .await
        .map_err(grpc_status)?;

    let inner = response.into_inner();
    if !inner.found {
        return Ok(None);
    }

    let record = inner
        .item
        .ok_or_else(|| ApiError::internal("work task response missing item"))?;
    task_from_record(record).map(Some)
}

async fn list_docs_rpc(project_id: &str, query: WorkListQuery) -> ApiResult<Vec<WorkDoc>> {
    let mut client = storage_client();
    let response = client
        .list_work_docs(ListWorkDocsRequest {
            project_id: project_id.to_string(),
            status: empty_to_none(query.status).unwrap_or_default(),
            q: empty_to_none(query.q).unwrap_or_default(),
            limit: clamp_limit(query.limit, WORK_DEFAULT_LIMIT) as u32,
            offset: normalize_offset(query.offset) as u32,
        })
        .await
        .map_err(grpc_status)?;

    response
        .into_inner()
        .items
        .into_iter()
        .map(doc_from_record)
        .collect()
}

async fn create_doc_rpc(doc: WorkDoc) -> ApiResult<WorkDoc> {
    let mut client = storage_client();
    let response = client
        .create_work_doc(CreateWorkDocRequest {
            project_id: doc.project_id.clone(),
            data_json: to_json_string(&doc)?,
        })
        .await
        .map_err(grpc_status)?;

    parse_doc_response(response.into_inner(), "create work doc")
}

async fn update_doc_rpc(doc: WorkDoc) -> ApiResult<WorkDoc> {
    let mut client = storage_client();
    let response = client
        .update_work_doc(UpdateWorkDocRequest {
            id: doc.id.clone(),
            data_json: to_json_string(&doc)?,
        })
        .await
        .map_err(grpc_status)?;

    parse_doc_response(response.into_inner(), "update work doc")
}

async fn delete_doc_rpc(doc_id: &str) -> ApiResult<bool> {
    let mut client = storage_client();
    client
        .delete_work_doc(DeleteWorkDocRequest {
            id: doc_id.to_string(),
        })
        .await
        .map(|response| response.into_inner().deleted)
        .map_err(grpc_status)
}

async fn fetch_doc(doc_id: &str) -> ApiResult<Option<WorkDoc>> {
    let mut client = storage_client();
    let response = client
        .get_work_doc(GetWorkDocRequest {
            id: doc_id.to_string(),
        })
        .await
        .map_err(grpc_status)?;

    let inner = response.into_inner();
    if !inner.found {
        return Ok(None);
    }

    let record = inner
        .item
        .ok_or_else(|| ApiError::internal("work doc response missing item"))?;
    doc_from_record(record).map(Some)
}

async fn list_comments_rpc(
    project_id: &str,
    query: WorkRelationQuery,
) -> ApiResult<Vec<WorkComment>> {
    let mut client = storage_client();
    let response = client
        .list_work_comments(ListWorkCommentsRequest {
            project_id: project_id.to_string(),
            entity_type: empty_to_none(query.entity_type).unwrap_or_default(),
            entity_id: empty_to_none(query.entity_id).unwrap_or_default(),
            limit: clamp_limit(query.limit, WORK_DEFAULT_LIMIT) as u32,
            offset: normalize_offset(query.offset) as u32,
        })
        .await
        .map_err(grpc_status)?;

    response
        .into_inner()
        .items
        .into_iter()
        .map(comment_from_record)
        .collect()
}

async fn create_comment_rpc(comment: WorkComment) -> ApiResult<WorkComment> {
    let mut client = storage_client();
    let response = client
        .create_work_comment(CreateWorkCommentRequest {
            project_id: comment.project_id.clone(),
            entity_type: comment.entity_type.clone(),
            entity_id: comment.entity_id.clone(),
            data_json: to_json_string(&comment)?,
        })
        .await
        .map_err(grpc_status)?;

    parse_comment_response(response.into_inner(), "create work comment")
}

async fn list_links_rpc(project_id: &str, query: WorkRelationQuery) -> ApiResult<Vec<WorkLink>> {
    let mut client = storage_client();
    let response = client
        .list_work_links(ListWorkLinksRequest {
            project_id: project_id.to_string(),
            entity_type: empty_to_none(query.entity_type).unwrap_or_default(),
            entity_id: empty_to_none(query.entity_id).unwrap_or_default(),
            limit: clamp_limit(query.limit, WORK_DEFAULT_LIMIT) as u32,
            offset: normalize_offset(query.offset) as u32,
        })
        .await
        .map_err(grpc_status)?;

    response
        .into_inner()
        .items
        .into_iter()
        .map(link_from_record)
        .collect()
}

async fn create_link_rpc(link: WorkLink) -> ApiResult<WorkLink> {
    let mut client = storage_client();
    let response = client
        .create_work_link(CreateWorkLinkRequest {
            project_id: link.project_id.clone(),
            source_type: link.source_type.clone(),
            source_id: link.source_id.clone(),
            target_type: link.target_type.clone(),
            target_id: link.target_id.clone(),
            data_json: to_json_string(&link)?,
        })
        .await
        .map_err(grpc_status)?;

    parse_link_response(response.into_inner(), "create work link")
}

async fn update_link_rpc(link: WorkLink) -> ApiResult<WorkLink> {
    let mut client = storage_client();
    let response = client
        .update_work_link(UpdateWorkLinkRequest {
            id: link.id.clone(),
            data_json: to_json_string(&link)?,
        })
        .await
        .map_err(grpc_status)?;

    parse_link_response(response.into_inner(), "update work link")
}

async fn delete_link_rpc(link_id: &str) -> ApiResult<bool> {
    let mut client = storage_client();
    client
        .delete_work_link(DeleteWorkLinkRequest {
            id: link_id.to_string(),
        })
        .await
        .map(|response| response.into_inner().deleted)
        .map_err(grpc_status)
}

async fn fetch_link(link_id: &str) -> ApiResult<Option<WorkLink>> {
    let mut client = storage_client();
    let response = client
        .get_work_link(GetWorkLinkRequest {
            id: link_id.to_string(),
        })
        .await
        .map_err(grpc_status)?;

    let inner = response.into_inner();
    if !inner.found {
        return Ok(None);
    }

    let record = inner
        .item
        .ok_or_else(|| ApiError::internal("work link response missing item"))?;
    link_from_record(record).map(Some)
}

async fn list_attachments_rpc(
    project_id: &str,
    query: WorkRelationQuery,
) -> ApiResult<Vec<WorkAttachment>> {
    let mut client = storage_client();
    let response = client
        .list_work_attachments(ListWorkAttachmentsRequest {
            project_id: project_id.to_string(),
            entity_type: empty_to_none(query.entity_type).unwrap_or_default(),
            entity_id: empty_to_none(query.entity_id).unwrap_or_default(),
            limit: clamp_limit(query.limit, WORK_DEFAULT_LIMIT) as u32,
            offset: normalize_offset(query.offset) as u32,
        })
        .await
        .map_err(grpc_status)?;

    response
        .into_inner()
        .items
        .into_iter()
        .map(attachment_from_record)
        .collect()
}

async fn create_attachment_rpc(attachment: WorkAttachment) -> ApiResult<WorkAttachment> {
    let mut client = storage_client();
    let response = client
        .create_work_attachment(CreateWorkAttachmentRequest {
            project_id: attachment.project_id.clone(),
            entity_type: attachment.entity_type.clone(),
            entity_id: attachment.entity_id.clone(),
            data_json: to_json_string(&attachment)?,
        })
        .await
        .map_err(grpc_status)?;

    parse_attachment_response(response.into_inner(), "create work attachment")
}

async fn update_attachment_rpc(attachment: WorkAttachment) -> ApiResult<WorkAttachment> {
    let mut client = storage_client();
    let response = client
        .update_work_attachment(UpdateWorkAttachmentRequest {
            id: attachment.id.clone(),
            data_json: to_json_string(&attachment)?,
        })
        .await
        .map_err(grpc_status)?;

    parse_attachment_response(response.into_inner(), "update work attachment")
}

async fn delete_attachment_rpc(attachment_id: &str) -> ApiResult<bool> {
    let mut client = storage_client();
    client
        .delete_work_attachment(DeleteWorkAttachmentRequest {
            id: attachment_id.to_string(),
        })
        .await
        .map(|response| response.into_inner().deleted)
        .map_err(grpc_status)
}

async fn fetch_attachment(attachment_id: &str) -> ApiResult<Option<WorkAttachment>> {
    let mut client = storage_client();
    let response = client
        .get_work_attachment(GetWorkAttachmentRequest {
            id: attachment_id.to_string(),
        })
        .await
        .map_err(grpc_status)?;

    let inner = response.into_inner();
    if !inner.found {
        return Ok(None);
    }

    let record = inner
        .item
        .ok_or_else(|| ApiError::internal("work attachment response missing item"))?;
    attachment_from_record(record).map(Some)
}

async fn list_events_rpc(project_id: &str, query: WorkRelationQuery) -> ApiResult<Vec<WorkEvent>> {
    let mut client = storage_client();
    let response = client
        .list_work_events(ListWorkEventsRequest {
            project_id: project_id.to_string(),
            entity_type: empty_to_none(query.entity_type).unwrap_or_default(),
            entity_id: empty_to_none(query.entity_id).unwrap_or_default(),
            limit: clamp_limit(query.limit, WORK_DEFAULT_LIMIT) as u32,
            offset: normalize_offset(query.offset) as u32,
        })
        .await
        .map_err(grpc_status)?;

    response
        .into_inner()
        .items
        .into_iter()
        .map(event_from_record)
        .collect()
}

async fn append_activity_event(
    project_id: &str,
    entity_type: &str,
    entity_id: &str,
    action: &str,
    actor: cortex_db::project_work_store::WorkActor,
    summary: String,
    data: Value,
) -> ApiResult<WorkEvent> {
    let event = WorkEvent {
        project_id: project_id.to_string(),
        entity_type: entity_type.to_string(),
        entity_id: entity_id.to_string(),
        action: action.to_string(),
        actor,
        summary,
        data,
        ..WorkEvent::default()
    };

    let mut client = storage_client();
    let response = client
        .append_work_event(AppendWorkEventRequest {
            project_id: event.project_id.clone(),
            entity_type: event.entity_type.clone(),
            entity_id: event.entity_id.clone(),
            action: event.action.clone(),
            data_json: to_json_string(&event)?,
        })
        .await
        .map_err(grpc_status)?;

    let event = parse_event_response(response.into_inner(), "append work event")?;
    events::publish(SyncEvent::WorkEventAppended {
        action: event.action.clone(),
        id: event.id.clone(),
        project_id: event.project_id.clone(),
        entity_type: event.entity_type.clone(),
        entity_id: event.entity_id.clone(),
    });
    Ok(event)
}

async fn search_work_rpc(
    query: &str,
    project_id: Option<String>,
    limit: usize,
    offset: usize,
) -> ApiResult<Vec<WorkSearchResult>> {
    let mut client = storage_client();
    let response = client
        .search_work(SearchWorkRequest {
            query: query.to_string(),
            project_id: project_id.unwrap_or_default(),
            limit: limit as u32,
            offset: offset as u32,
        })
        .await
        .map_err(grpc_status)?;

    Ok(response
        .into_inner()
        .hits
        .into_iter()
        .map(search_result_from_hit)
        .collect())
}

async fn next_task_key(project_id: &str) -> ApiResult<String> {
    let Some(project) = fetch_project(project_id).await? else {
        return Err(ApiError::not_found("work project not found"));
    };

    let prefix = normalize_project_key(&project.key);
    let tasks = collect_all_tasks(project_id).await?;
    let max_suffix = tasks
        .iter()
        .filter_map(|task| task_key_suffix(&task.task_key, &prefix))
        .max()
        .unwrap_or(0);

    Ok(format!("{}-{}", prefix, max_suffix + 1))
}

fn task_key_suffix(task_key: &str, prefix: &str) -> Option<u32> {
    let expected = format!("{}-", prefix);
    task_key
        .trim()
        .strip_prefix(&expected)
        .and_then(|value| value.parse::<u32>().ok())
}

fn ok_item<T: Serialize>(item: T) -> Json<Value> {
    Json(json!({ "ok": true, "item": item }))
}

fn ok_items<T: Serialize>(items: Vec<T>) -> Json<Value> {
    let total = items.len();
    Json(json!({ "ok": true, "items": items, "total": total }))
}

fn ok_deleted(deleted: bool) -> Json<Value> {
    Json(json!({ "ok": true, "deleted": deleted }))
}

fn grpc_status(error: tonic::Status) -> ApiError {
    match error.code() {
        Code::InvalidArgument => ApiError::bad_request(error.message()),
        Code::NotFound => ApiError::not_found(error.message()),
        _ => ApiError::internal(error.message()),
    }
}

fn to_json_string<T: Serialize>(value: &T) -> ApiResult<String> {
    serde_json::to_string(value)
        .map_err(|error| ApiError::internal(format!("failed to serialize work payload: {error}")))
}

fn parse_json<T: DeserializeOwned + Default>(data_json: &str, label: &str) -> ApiResult<T> {
    if data_json.trim().is_empty() {
        Ok(T::default())
    } else {
        serde_json::from_str(data_json).map_err(|error| {
            ApiError::internal(format!(
                "invalid {label} payload returned from storage: {error}"
            ))
        })
    }
}

fn project_from_record(record: WorkProjectRecord) -> ApiResult<WorkProject> {
    let mut item: WorkProject = parse_json(&record.data_json, "work project")?;
    if item.id.is_empty() {
        item.id = record.id;
    }
    if item.key.is_empty() {
        item.key = record.key;
    }
    Ok(item)
}

fn task_from_record(record: WorkTaskRecord) -> ApiResult<WorkTask> {
    let mut item: WorkTask = parse_json(&record.data_json, "work task")?;
    if item.id.is_empty() {
        item.id = record.id;
    }
    if item.project_id.is_empty() {
        item.project_id = record.project_id;
    }
    if item.task_key.is_empty() {
        item.task_key = record.task_key;
    }
    Ok(item)
}

fn doc_from_record(record: WorkDocRecord) -> ApiResult<WorkDoc> {
    let mut item: WorkDoc = parse_json(&record.data_json, "work doc")?;
    if item.id.is_empty() {
        item.id = record.id;
    }
    if item.project_id.is_empty() {
        item.project_id = record.project_id;
    }
    Ok(item)
}

fn comment_from_record(record: WorkCommentRecord) -> ApiResult<WorkComment> {
    let mut item: WorkComment = parse_json(&record.data_json, "work comment")?;
    if item.id.is_empty() {
        item.id = record.id;
    }
    if item.project_id.is_empty() {
        item.project_id = record.project_id;
    }
    if item.entity_type.is_empty() {
        item.entity_type = record.entity_type;
    }
    if item.entity_id.is_empty() {
        item.entity_id = record.entity_id;
    }
    Ok(item)
}

fn link_from_record(record: WorkLinkRecord) -> ApiResult<WorkLink> {
    let mut item: WorkLink = parse_json(&record.data_json, "work link")?;
    if item.id.is_empty() {
        item.id = record.id;
    }
    if item.project_id.is_empty() {
        item.project_id = record.project_id;
    }
    if item.source_type.is_empty() {
        item.source_type = record.source_type;
    }
    if item.source_id.is_empty() {
        item.source_id = record.source_id;
    }
    if item.target_type.is_empty() {
        item.target_type = record.target_type;
    }
    if item.target_id.is_empty() {
        item.target_id = record.target_id;
    }
    Ok(item)
}

fn attachment_from_record(record: WorkAttachmentRecord) -> ApiResult<WorkAttachment> {
    let mut item: WorkAttachment = parse_json(&record.data_json, "work attachment")?;
    if item.id.is_empty() {
        item.id = record.id;
    }
    if item.project_id.is_empty() {
        item.project_id = record.project_id;
    }
    if item.entity_type.is_empty() {
        item.entity_type = record.entity_type;
    }
    if item.entity_id.is_empty() {
        item.entity_id = record.entity_id;
    }
    Ok(item)
}

fn event_from_record(record: WorkEventRecord) -> ApiResult<WorkEvent> {
    let mut item: WorkEvent = parse_json(&record.data_json, "work event")?;
    if item.id.is_empty() {
        item.id = record.id;
    }
    if item.project_id.is_empty() {
        item.project_id = record.project_id;
    }
    if item.entity_type.is_empty() {
        item.entity_type = record.entity_type;
    }
    if item.entity_id.is_empty() {
        item.entity_id = record.entity_id;
    }
    if item.action.is_empty() {
        item.action = record.action;
    }
    Ok(item)
}

fn search_result_from_hit(hit: WorkSearchHit) -> WorkSearchResult {
    WorkSearchResult {
        entity_type: hit.entity_type,
        entity_id: hit.entity_id,
        title: hit.title,
        snippet: hit.snippet,
        project_id: hit.project_id,
        score: hit.has_score.then_some(hit.score),
        distance: hit.has_distance.then_some(hit.distance),
    }
}

fn parse_project_response(response: WorkProjectResponse, action: &str) -> ApiResult<WorkProject> {
    if !response.found {
        return Err(ApiError::not_found(action));
    }
    let record = response
        .item
        .ok_or_else(|| ApiError::internal("work project response missing item"))?;
    project_from_record(record)
}

fn parse_task_response(response: WorkTaskResponse, action: &str) -> ApiResult<WorkTask> {
    if !response.found {
        return Err(ApiError::not_found(action));
    }
    let record = response
        .item
        .ok_or_else(|| ApiError::internal("work task response missing item"))?;
    task_from_record(record)
}

fn parse_doc_response(response: WorkDocResponse, action: &str) -> ApiResult<WorkDoc> {
    if !response.found {
        return Err(ApiError::not_found(action));
    }
    let record = response
        .item
        .ok_or_else(|| ApiError::internal("work doc response missing item"))?;
    doc_from_record(record)
}

fn parse_comment_response(response: WorkCommentResponse, action: &str) -> ApiResult<WorkComment> {
    if !response.found {
        return Err(ApiError::not_found(action));
    }
    let record = response
        .item
        .ok_or_else(|| ApiError::internal("work comment response missing item"))?;
    comment_from_record(record)
}

fn parse_link_response(response: WorkLinkResponse, action: &str) -> ApiResult<WorkLink> {
    if !response.found {
        return Err(ApiError::not_found(action));
    }
    let record = response
        .item
        .ok_or_else(|| ApiError::internal("work link response missing item"))?;
    link_from_record(record)
}

fn parse_attachment_response(
    response: WorkAttachmentResponse,
    action: &str,
) -> ApiResult<WorkAttachment> {
    if !response.found {
        return Err(ApiError::not_found(action));
    }
    let record = response
        .item
        .ok_or_else(|| ApiError::internal("work attachment response missing item"))?;
    attachment_from_record(record)
}

fn parse_event_response(response: WorkEventResponse, action: &str) -> ApiResult<WorkEvent> {
    if !response.found {
        return Err(ApiError::not_found(action));
    }
    let record = response
        .item
        .ok_or_else(|| ApiError::internal("work event response missing item"))?;
    event_from_record(record)
}

fn humanize_token(value: &str) -> String {
    let value = value.trim();
    if value.is_empty() {
        return "unknown".to_string();
    }

    value
        .split('_')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn task_heading(task: &WorkTask) -> String {
    if task.task_key.trim().is_empty() {
        task.title.clone()
    } else {
        format!("{} {}", task.task_key, task.title)
    }
}

fn doc_heading(doc: &WorkDoc) -> String {
    if doc.title.trim().is_empty() {
        doc.slug.clone()
    } else {
        doc.title.clone()
    }
}

fn project_summary(action: &str, project: &WorkProject) -> String {
    match action {
        "created" => format!("Created project {}", project.name),
        "updated" => format!("Updated project {}", project.name),
        "deleted" => format!("Archived project {}", project.name),
        _ => format!("{} project {}", humanize_token(action), project.name),
    }
}

fn task_summary(action: &str, task: &WorkTask) -> String {
    match action {
        "created" => format!("Created task {}", task_heading(task)),
        "updated" => format!("Updated task {}", task_heading(task)),
        "moved" => format!(
            "Moved task {} to {}",
            task_heading(task),
            humanize_token(&task.status)
        ),
        "deleted" => format!("Deleted task {}", task_heading(task)),
        _ => format!("{} task {}", humanize_token(action), task_heading(task)),
    }
}

fn doc_summary(action: &str, doc: &WorkDoc) -> String {
    match action {
        "created" => format!("Created doc {}", doc_heading(doc)),
        "updated" => format!("Updated doc {}", doc_heading(doc)),
        "deleted" => format!("Archived doc {}", doc_heading(doc)),
        _ => format!("{} doc {}", humanize_token(action), doc_heading(doc)),
    }
}
