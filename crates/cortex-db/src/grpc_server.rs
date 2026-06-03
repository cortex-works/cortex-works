//! # cortex-db — gRPC Storage Microservice (Phase 51)
//!
//! Implements the `CortexStorage` gRPC service defined in `proto/cortex.proto`.
//!
//! **Single owner principle:** this server is the ONLY code in the entire
//! monorepo that:
//! - Holds an open `LanceDb` connection to `~/.cortexast/data/cortex_lance/`
//! - Loads the `potion-base-8M` (256-dim) and `potion-retrieval-32M` (512-dim)
//!   model2vec models into memory
//!
//! All other crates (`cortex-mcp`, `cortex-sync`) communicate with this service
//! via the generated `CortexStorageClient` gRPC stub over localhost.
//!
//! ## Binding
//! Default: `[::1]:47477`  (constant [`GRPC_ADDR`])

use std::sync::Arc;

use anyhow::Result;
use arrow_array::{
    Array, FixedSizeListArray, Float32Array, Int64Array, RecordBatch, RecordBatchIterator,
    StringArray,
};
use arrow_schema::{DataType, Field, Schema, SchemaRef};
use futures_util::TryStreamExt;
use lancedb::query::{ExecutableQuery, QueryBase};
use model2vec_rs::model::StaticModel;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::sync::oneshot;
use tonic::{Request, Response, Status, transport::Server};

use crate::LanceDb;
use crate::project_work_store::{
    self, WorkAttachment, WorkComment, WorkDoc, WorkEvent, WorkLink, WorkListParams, WorkProject,
    WorkRelationListParams, WorkSearchParams, WorkTask,
};

// ── Proto includes ─────────────────────────────────────────────────────────────

/// Generated protobuf types for the `cortex.storage` package.
pub mod proto {
    tonic::include_proto!("cortex.storage");
}

use proto::{
    cortex_storage_server::{CortexStorage, CortexStorageServer},
    *,
};

// ── Constants ─────────────────────────────────────────────────────────────────

/// Default localhost gRPC binding address.
pub const GRPC_ADDR: &str = "[::1]:47477";
pub const GRPC_ENDPOINT: &str = "http://[::1]:47477";

const TABLE: &str = "cortex_agent_memory";
const VECTOR_DIM: i32 = 256;
const MODEL_SMALL: &str = "minishlab/potion-base-8M"; // 256-dim — agent memory
const MODEL_LARGE: &str = "minishlab/potion-retrieval-32M"; // 512-dim — corpus/journal

// ── Schema ────────────────────────────────────────────────────────────────────

fn kv_schema() -> SchemaRef {
    Arc::new(Schema::new(vec![
        Field::new("key", DataType::Utf8, false),
        Field::new("value", DataType::Utf8, false),
        Field::new("tags", DataType::Utf8, true),
        Field::new("updated_at", DataType::Int64, true),
        Field::new(
            "vector",
            DataType::FixedSizeList(
                Arc::new(Field::new("item", DataType::Float32, true)),
                VECTOR_DIM,
            ),
            true,
        ),
    ]))
}

// ── Service struct ─────────────────────────────────────────────────────────────

/// gRPC service implementation — owns the DB connection and both model weights.
pub struct CortexStorageService {
    db: LanceDb,
    /// potion-base-8M (256-dim) — used for agent memory storage & search.
    model_small: Arc<StaticModel>,
    /// potion-retrieval-32M (512-dim) — provided for cortex-sync journal embeddings.
    model_large: Arc<StaticModel>,
}

// StaticModel is safe to share across threads (read-only weights).
unsafe impl Send for CortexStorageService {}
unsafe impl Sync for CortexStorageService {}

impl CortexStorageService {
    /// Create the service, loading models and provisioning the DB table.
    ///
    /// Must be called from within a tokio multi-thread runtime because it
    /// uses `spawn_blocking` for CPU-bound model loading.
    pub async fn new() -> Result<Self> {
        let db = LanceDb::open_default().await?;
        ensure_table(&db).await?;

        let model_small = tokio::task::spawn_blocking(|| {
            StaticModel::from_pretrained(MODEL_SMALL, None, None, None)
                .map_err(|e| anyhow::anyhow!("Failed to load {MODEL_SMALL}: {e}"))
        })
        .await??;

        let model_large = tokio::task::spawn_blocking(|| {
            StaticModel::from_pretrained(MODEL_LARGE, None, None, None)
                .map_err(|e| anyhow::anyhow!("Failed to load {MODEL_LARGE}: {e}"))
        })
        .await??;

        tracing::info!(
            target: "cortex_db",
            model_small = MODEL_SMALL,
            model_large = MODEL_LARGE,
            table = TABLE,
            "CortexStorageService ready"
        );

        Ok(Self {
            db,
            model_small: Arc::new(model_small),
            model_large: Arc::new(model_large),
        })
    }
}

// ── gRPC trait implementation ─────────────────────────────────────────────────

#[tonic::async_trait]
impl CortexStorage for CortexStorageService {
    // ── EmbedText ──────────────────────────────────────────────────────────

    async fn embed_text(
        &self,
        request: Request<EmbedRequest>,
    ) -> Result<Response<EmbedResponse>, Status> {
        let req = request.into_inner();
        let use_large = req.model == "large";
        let model = if use_large {
            self.model_large.clone()
        } else {
            self.model_small.clone()
        };
        let model_used = if use_large { "large" } else { "small" }.to_string();

        let text = req.text;
        let vector = tokio::task::spawn_blocking(move || model.encode_single(&text))
            .await
            .map_err(|e| Status::internal(format!("spawn_blocking: {e}")))?;

        Ok(Response::new(EmbedResponse { vector, model_used }))
    }

    // ── StoreMemory ────────────────────────────────────────────────────────

    async fn store_memory(
        &self,
        request: Request<StoreMemoryRequest>,
    ) -> Result<Response<StoreMemoryResponse>, Status> {
        let req = request.into_inner();
        let model = self.model_small.clone();
        let text_for_embed = req.value.clone();

        let vector = tokio::task::spawn_blocking(move || model.encode_single(&text_for_embed))
            .await
            .map_err(|e| Status::internal(format!("embed spawn: {e}")))?;

        match store_entry(&self.db, &req.key, &req.value, &req.tags, &vector).await {
            Ok(()) => Ok(Response::new(StoreMemoryResponse {
                ok: true,
                message: "ok".into(),
            })),
            Err(e) => Ok(Response::new(StoreMemoryResponse {
                ok: false,
                message: e.to_string(),
            })),
        }
    }

    // ── StoreJournal ───────────────────────────────────────────────────────

    async fn store_journal(
        &self,
        request: Request<StoreJournalRequest>,
    ) -> Result<Response<StoreJournalResponse>, Status> {
        let req = request.into_inner();
        if req.id.trim().is_empty() {
            return Err(Status::invalid_argument("store_journal: 'id' is required"));
        }

        let embed_text = build_journal_embed_text(&req);
        let model = self.model_large.clone();
        let vector = if embed_text.trim().is_empty() {
            Vec::new()
        } else {
            tokio::task::spawn_blocking(move || {
                let passage = format!("passage: {embed_text}");
                model.encode_single(&passage)
            })
            .await
            .map_err(|e| Status::internal(format!("journal embed spawn: {e}")))?
        };

        let timestamp_iso = if req.timestamp_ms > 0 {
            ms_to_iso(req.timestamp_ms)
        } else {
            chrono::Utc::now().to_rfc3339()
        };
        let data_json = build_journal_json(&req, &timestamp_iso, &vector)?;

        match crate::memory_store::insert_raw(
            &self.db,
            &req.id,
            &req.session_id,
            &req.project_path,
            &timestamp_iso,
            &data_json,
        ) {
            Ok(()) => Ok(Response::new(StoreJournalResponse {
                success: true,
                message: "ok".into(),
            })),
            Err(e) => Ok(Response::new(StoreJournalResponse {
                success: false,
                message: e.to_string(),
            })),
        }
    }

    async fn list_journal_memory(
        &self,
        request: Request<ListJournalMemoryRequest>,
    ) -> Result<Response<ListJournalMemoryResponse>, Status> {
        let req = request.into_inner();
        let rows = if req.project_path.trim().is_empty() {
            crate::memory_store::load_all_json(&self.db)
        } else {
            crate::memory_store::load_by_project(&self.db, req.project_path.trim())
        }
        .map_err(|e| Status::internal(e.to_string()))?;

        let limit = if req.limit == 0 {
            usize::MAX
        } else {
            req.limit as usize
        };

        let entries = rows
            .into_iter()
            .rev()
            .take(limit)
            .filter_map(|data| journal_entry_from_json(&data))
            .collect();

        Ok(Response::new(ListJournalMemoryResponse { entries }))
    }

    async fn get_journal_memory(
        &self,
        request: Request<GetJournalMemoryRequest>,
    ) -> Result<Response<GetJournalMemoryResponse>, Status> {
        let id = request.into_inner().id;
        let entry = crate::memory_store::get_by_id(&self.db, &id)
            .map_err(|e| Status::internal(e.to_string()))?
            .and_then(|data| journal_entry_from_json(&data));

        Ok(Response::new(GetJournalMemoryResponse {
            found: entry.is_some(),
            entry,
        }))
    }

    async fn update_journal_memory(
        &self,
        request: Request<UpdateJournalMemoryRequest>,
    ) -> Result<Response<UpdateJournalMemoryResponse>, Status> {
        let req = request.into_inner();
        let updated = crate::memory_store::update_data(&self.db, &req.id, &req.data_json)
            .map_err(|e| Status::internal(e.to_string()))?;
        Ok(Response::new(UpdateJournalMemoryResponse {
            updated,
            message: if updated {
                "ok".into()
            } else {
                "not found".into()
            },
        }))
    }

    async fn delete_journal_memory(
        &self,
        request: Request<DeleteJournalMemoryRequest>,
    ) -> Result<Response<DeleteJournalMemoryResponse>, Status> {
        let id = request.into_inner().id;
        let deleted = crate::memory_store::delete_by_id(&self.db, &id)
            .map_err(|e| Status::internal(e.to_string()))?;
        Ok(Response::new(DeleteJournalMemoryResponse {
            deleted,
            message: if deleted {
                "ok".into()
            } else {
                "not found".into()
            },
        }))
    }

    async fn delete_journal_memory_by_project(
        &self,
        request: Request<DeleteJournalMemoryByProjectRequest>,
    ) -> Result<Response<DeleteJournalMemoryByProjectResponse>, Status> {
        let path = request.into_inner().project_path;
        let deleted = crate::memory_store::delete_by_project(&self.db, &path)
            .map_err(|e| Status::internal(e.to_string()))?;
        Ok(Response::new(DeleteJournalMemoryByProjectResponse {
            deleted: deleted as u32,
            message: "ok".into(),
        }))
    }

    async fn clear_journal_memory(
        &self,
        _request: Request<ClearJournalMemoryRequest>,
    ) -> Result<Response<ClearJournalMemoryResponse>, Status> {
        crate::memory_store::delete_all(&self.db).map_err(|e| Status::internal(e.to_string()))?;
        Ok(Response::new(ClearJournalMemoryResponse {
            success: true,
            message: "ok".into(),
        }))
    }

    async fn count_journal_memory(
        &self,
        _request: Request<CountJournalMemoryRequest>,
    ) -> Result<Response<CountJournalMemoryResponse>, Status> {
        let count =
            crate::memory_store::count(&self.db).map_err(|e| Status::internal(e.to_string()))?;
        Ok(Response::new(CountJournalMemoryResponse {
            count: count as u64,
        }))
    }

    async fn semantic_search_journal(
        &self,
        request: Request<SearchJournalRequest>,
    ) -> Result<Response<SearchJournalResponse>, Status> {
        let req = request.into_inner();
        let query = req.query.trim().to_string();
        if query.is_empty() {
            return Ok(Response::new(SearchJournalResponse {
                entries: Vec::new(),
            }));
        }

        let model = self.model_large.clone();
        let top_k = (req.top_k as usize).max(1);
        let threshold = if req.distance_threshold == 0.0 {
            1.5_f32
        } else {
            req.distance_threshold
        };

        let query_vec = tokio::task::spawn_blocking(move || {
            let prefixed = format!("query: {query}");
            model.encode_single(&prefixed)
        })
        .await
        .map_err(|e| Status::internal(format!("journal query embed spawn: {e}")))?;

        let entries = semantic_search_journal_impl(&self.db, &query_vec, top_k, threshold)
            .await
            .map_err(|e| Status::internal(e.to_string()))?;

        Ok(Response::new(SearchJournalResponse { entries }))
    }

    async fn upsert_code_index(
        &self,
        request: Request<UpsertCodeIndexRequest>,
    ) -> Result<Response<UpsertCodeIndexResponse>, Status> {
        let req = request.into_inner();
        let model = self.model_large.clone();

        let nodes = tokio::task::spawn_blocking(move || {
            req.nodes
                .into_iter()
                .map(|node| grpc_code_node_to_store_node(node, &model))
                .collect::<Vec<_>>()
        })
        .await
        .map_err(|e| Status::internal(format!("upsert_code_index spawn: {e}")))?;

        crate::code_store::upsert_code_nodes(&self.db, &nodes)
            .map_err(|e| Status::internal(e.to_string()))?;

        Ok(Response::new(UpsertCodeIndexResponse {
            success: true,
            message: "ok".into(),
        }))
    }

    async fn delete_code_file_index(
        &self,
        request: Request<DeleteCodeFileIndexRequest>,
    ) -> Result<Response<DeleteCodeFileIndexResponse>, Status> {
        let req = request.into_inner();
        crate::code_store::delete_file_nodes(&self.db, &req.project_path, &req.file_path)
            .map_err(|e| Status::internal(e.to_string()))?;
        Ok(Response::new(DeleteCodeFileIndexResponse {
            success: true,
            message: "ok".into(),
        }))
    }

    async fn get_code_content_hash(
        &self,
        request: Request<GetCodeContentHashRequest>,
    ) -> Result<Response<GetCodeContentHashResponse>, Status> {
        let id = request.into_inner().id;
        let content_hash = crate::code_store::get_content_hash(&self.db, &id)
            .map_err(|e| Status::internal(e.to_string()))?;
        Ok(Response::new(GetCodeContentHashResponse {
            found: content_hash.is_some(),
            content_hash: content_hash.unwrap_or_default(),
        }))
    }

    async fn purge_excluded_code_index(
        &self,
        request: Request<PurgeExcludedCodeIndexRequest>,
    ) -> Result<Response<PurgeExcludedCodeIndexResponse>, Status> {
        let project_path = request.into_inner().project_path;
        let deleted = crate::code_store::purge_excluded_file_paths(&self.db, &project_path)
            .map_err(|e| Status::internal(e.to_string()))?;
        Ok(Response::new(PurgeExcludedCodeIndexResponse {
            deleted,
            message: "ok".into(),
        }))
    }

    async fn list_indexed_project_paths(
        &self,
        _request: Request<ListIndexedProjectPathsRequest>,
    ) -> Result<Response<ListIndexedProjectPathsResponse>, Status> {
        let paths = crate::project_store::list_paths(&self.db)
            .map_err(|e| Status::internal(e.to_string()))?;
        Ok(Response::new(ListIndexedProjectPathsResponse { paths }))
    }

    async fn list_rules(
        &self,
        request: Request<ListRulesRequest>,
    ) -> Result<Response<ListRulesResponse>, Status> {
        let req = request.into_inner();
        let rules = if req.scopes.is_empty() {
            crate::rules_store::list_all_rules(&self.db)
        } else {
            let scopes: Vec<&str> = req.scopes.iter().map(String::as_str).collect();
            crate::rules_store::list_rules_for_scopes(&self.db, &scopes)
        }
        .map_err(|e| Status::internal(e.to_string()))?;

        Ok(Response::new(ListRulesResponse {
            rules: rules
                .into_iter()
                .map(|rule| RuleEntry {
                    id: rule.id,
                    scope: rule.scope,
                    rule: rule.rule,
                    ts: rule.ts,
                })
                .collect(),
        }))
    }

    async fn store_rule(
        &self,
        request: Request<StoreRuleRequest>,
    ) -> Result<Response<StoreRuleResponse>, Status> {
        let req = request.into_inner();
        let id = crate::rules_store::insert_rule(&self.db, &req.scope, &req.rule)
            .map_err(|e| Status::internal(e.to_string()))?;
        Ok(Response::new(StoreRuleResponse {
            success: true,
            id,
            message: "ok".into(),
        }))
    }

    async fn delete_rule(
        &self,
        request: Request<DeleteRuleRequest>,
    ) -> Result<Response<DeleteRuleResponse>, Status> {
        let id = request.into_inner().id;
        crate::rules_store::delete_rule(&self.db, &id)
            .map_err(|e| Status::internal(e.to_string()))?;
        Ok(Response::new(DeleteRuleResponse {
            success: true,
            message: "ok".into(),
        }))
    }

    // ── Work ───────────────────────────────────────────────────────────────

    async fn create_work_project(
        &self,
        request: Request<CreateWorkProjectRequest>,
    ) -> Result<Response<WorkProjectResponse>, Status> {
        let req = request.into_inner();
        let project: WorkProject = parse_work_json("create_work_project", &req.data_json)?;
        let item = project_work_store::create_project(&self.db, project)
            .map_err(status_from_work_error)?;
        Ok(Response::new(WorkProjectResponse {
            found: true,
            item: Some(work_project_record(&item)?),
            message: "ok".into(),
        }))
    }

    async fn get_work_project(
        &self,
        request: Request<GetWorkProjectRequest>,
    ) -> Result<Response<WorkProjectResponse>, Status> {
        let id = request.into_inner().id;
        let item =
            project_work_store::get_project(&self.db, &id).map_err(status_from_work_error)?;
        Ok(Response::new(WorkProjectResponse {
            found: item.is_some(),
            item: item.as_ref().map(work_project_record).transpose()?,
            message: if item.is_some() {
                "ok".into()
            } else {
                "not found".into()
            },
        }))
    }

    async fn list_work_projects(
        &self,
        request: Request<ListWorkProjectsRequest>,
    ) -> Result<Response<ListWorkProjectsResponse>, Status> {
        let req = request.into_inner();
        let items = project_work_store::list_projects(
            &self.db,
            WorkListParams {
                status: empty_to_none(req.status),
                priority: None,
                q: empty_to_none(req.q),
                limit: req.limit as usize,
                offset: req.offset as usize,
            },
        )
        .map_err(status_from_work_error)?;

        Ok(Response::new(ListWorkProjectsResponse {
            items: items
                .iter()
                .map(work_project_record)
                .collect::<Result<Vec<_>, _>>()?,
        }))
    }

    async fn update_work_project(
        &self,
        request: Request<UpdateWorkProjectRequest>,
    ) -> Result<Response<WorkProjectResponse>, Status> {
        let req = request.into_inner();
        let mut project: WorkProject = parse_work_json("update_work_project", &req.data_json)?;
        project.id = req.id;
        let item = project_work_store::update_project(&self.db, project)
            .map_err(status_from_work_error)?;
        Ok(Response::new(WorkProjectResponse {
            found: item.is_some(),
            item: item.as_ref().map(work_project_record).transpose()?,
            message: if item.is_some() {
                "ok".into()
            } else {
                "not found".into()
            },
        }))
    }

    async fn delete_work_project(
        &self,
        request: Request<DeleteWorkProjectRequest>,
    ) -> Result<Response<DeleteWorkProjectResponse>, Status> {
        let id = request.into_inner().id;
        let deleted =
            project_work_store::delete_project(&self.db, &id).map_err(status_from_work_error)?;
        Ok(Response::new(DeleteWorkProjectResponse {
            deleted,
            message: if deleted {
                "ok".into()
            } else {
                "not found".into()
            },
        }))
    }

    async fn create_work_task(
        &self,
        request: Request<CreateWorkTaskRequest>,
    ) -> Result<Response<WorkTaskResponse>, Status> {
        let req = request.into_inner();
        let mut task: WorkTask = parse_work_json("create_work_task", &req.data_json)?;
        if !req.project_id.trim().is_empty() {
            task.project_id = req.project_id;
        }
        let item =
            project_work_store::create_task(&self.db, task).map_err(status_from_work_error)?;
        Ok(Response::new(WorkTaskResponse {
            found: true,
            item: Some(work_task_record(&item)?),
            message: "ok".into(),
        }))
    }

    async fn get_work_task(
        &self,
        request: Request<GetWorkTaskRequest>,
    ) -> Result<Response<WorkTaskResponse>, Status> {
        let id = request.into_inner().id;
        let item = project_work_store::get_task(&self.db, &id).map_err(status_from_work_error)?;
        Ok(Response::new(WorkTaskResponse {
            found: item.is_some(),
            item: item.as_ref().map(work_task_record).transpose()?,
            message: if item.is_some() {
                "ok".into()
            } else {
                "not found".into()
            },
        }))
    }

    async fn list_work_tasks(
        &self,
        request: Request<ListWorkTasksRequest>,
    ) -> Result<Response<ListWorkTasksResponse>, Status> {
        let req = request.into_inner();
        let items = project_work_store::list_tasks(
            &self.db,
            &req.project_id,
            WorkListParams {
                status: empty_to_none(req.status),
                priority: empty_to_none(req.priority),
                q: empty_to_none(req.q),
                limit: req.limit as usize,
                offset: req.offset as usize,
            },
        )
        .map_err(status_from_work_error)?;

        Ok(Response::new(ListWorkTasksResponse {
            items: items
                .iter()
                .map(work_task_record)
                .collect::<Result<Vec<_>, _>>()?,
        }))
    }

    async fn update_work_task(
        &self,
        request: Request<UpdateWorkTaskRequest>,
    ) -> Result<Response<WorkTaskResponse>, Status> {
        let req = request.into_inner();
        let mut task: WorkTask = parse_work_json("update_work_task", &req.data_json)?;
        task.id = req.id;
        let item =
            project_work_store::update_task(&self.db, task).map_err(status_from_work_error)?;
        Ok(Response::new(WorkTaskResponse {
            found: item.is_some(),
            item: item.as_ref().map(work_task_record).transpose()?,
            message: if item.is_some() {
                "ok".into()
            } else {
                "not found".into()
            },
        }))
    }

    async fn move_work_task(
        &self,
        request: Request<MoveWorkTaskRequest>,
    ) -> Result<Response<WorkTaskResponse>, Status> {
        let req = request.into_inner();
        let item = project_work_store::move_task(
            &self.db,
            &req.id,
            &req.status,
            req.has_sort_order.then_some(req.sort_order),
        )
        .map_err(status_from_work_error)?;
        Ok(Response::new(WorkTaskResponse {
            found: item.is_some(),
            item: item.as_ref().map(work_task_record).transpose()?,
            message: if item.is_some() {
                "ok".into()
            } else {
                "not found".into()
            },
        }))
    }

    async fn delete_work_task(
        &self,
        request: Request<DeleteWorkTaskRequest>,
    ) -> Result<Response<DeleteWorkTaskResponse>, Status> {
        let id = request.into_inner().id;
        let deleted =
            project_work_store::delete_task(&self.db, &id).map_err(status_from_work_error)?;
        Ok(Response::new(DeleteWorkTaskResponse {
            deleted,
            message: if deleted {
                "ok".into()
            } else {
                "not found".into()
            },
        }))
    }

    async fn create_work_doc(
        &self,
        request: Request<CreateWorkDocRequest>,
    ) -> Result<Response<WorkDocResponse>, Status> {
        let req = request.into_inner();
        let mut doc: WorkDoc = parse_work_json("create_work_doc", &req.data_json)?;
        if !req.project_id.trim().is_empty() {
            doc.project_id = req.project_id;
        }
        let item = project_work_store::create_doc(&self.db, doc).map_err(status_from_work_error)?;
        Ok(Response::new(WorkDocResponse {
            found: true,
            item: Some(work_doc_record(&item)?),
            message: "ok".into(),
        }))
    }

    async fn get_work_doc(
        &self,
        request: Request<GetWorkDocRequest>,
    ) -> Result<Response<WorkDocResponse>, Status> {
        let id = request.into_inner().id;
        let item = project_work_store::get_doc(&self.db, &id).map_err(status_from_work_error)?;
        Ok(Response::new(WorkDocResponse {
            found: item.is_some(),
            item: item.as_ref().map(work_doc_record).transpose()?,
            message: if item.is_some() {
                "ok".into()
            } else {
                "not found".into()
            },
        }))
    }

    async fn list_work_docs(
        &self,
        request: Request<ListWorkDocsRequest>,
    ) -> Result<Response<ListWorkDocsResponse>, Status> {
        let req = request.into_inner();
        let items = project_work_store::list_docs(
            &self.db,
            &req.project_id,
            WorkListParams {
                status: empty_to_none(req.status),
                priority: None,
                q: empty_to_none(req.q),
                limit: req.limit as usize,
                offset: req.offset as usize,
            },
        )
        .map_err(status_from_work_error)?;

        Ok(Response::new(ListWorkDocsResponse {
            items: items
                .iter()
                .map(work_doc_record)
                .collect::<Result<Vec<_>, _>>()?,
        }))
    }

    async fn update_work_doc(
        &self,
        request: Request<UpdateWorkDocRequest>,
    ) -> Result<Response<WorkDocResponse>, Status> {
        let req = request.into_inner();
        let mut doc: WorkDoc = parse_work_json("update_work_doc", &req.data_json)?;
        doc.id = req.id;
        let item = project_work_store::update_doc(&self.db, doc).map_err(status_from_work_error)?;
        Ok(Response::new(WorkDocResponse {
            found: item.is_some(),
            item: item.as_ref().map(work_doc_record).transpose()?,
            message: if item.is_some() {
                "ok".into()
            } else {
                "not found".into()
            },
        }))
    }

    async fn delete_work_doc(
        &self,
        request: Request<DeleteWorkDocRequest>,
    ) -> Result<Response<DeleteWorkDocResponse>, Status> {
        let id = request.into_inner().id;
        let deleted =
            project_work_store::delete_doc(&self.db, &id).map_err(status_from_work_error)?;
        Ok(Response::new(DeleteWorkDocResponse {
            deleted,
            message: if deleted {
                "ok".into()
            } else {
                "not found".into()
            },
        }))
    }

    async fn create_work_comment(
        &self,
        request: Request<CreateWorkCommentRequest>,
    ) -> Result<Response<WorkCommentResponse>, Status> {
        let req = request.into_inner();
        let mut comment: WorkComment = parse_work_json("create_work_comment", &req.data_json)?;
        if !req.project_id.trim().is_empty() {
            comment.project_id = req.project_id;
        }
        if !req.entity_type.trim().is_empty() {
            comment.entity_type = req.entity_type;
        }
        if !req.entity_id.trim().is_empty() {
            comment.entity_id = req.entity_id;
        }
        let item = project_work_store::create_comment(&self.db, comment)
            .map_err(status_from_work_error)?;
        Ok(Response::new(WorkCommentResponse {
            found: true,
            item: Some(work_comment_record(&item)?),
            message: "ok".into(),
        }))
    }

    async fn list_work_comments(
        &self,
        request: Request<ListWorkCommentsRequest>,
    ) -> Result<Response<ListWorkCommentsResponse>, Status> {
        let req = request.into_inner();
        let items = project_work_store::list_comments(
            &self.db,
            relation_list_params(
                req.project_id,
                req.entity_type,
                req.entity_id,
                req.limit,
                req.offset,
            ),
        )
        .map_err(status_from_work_error)?;
        Ok(Response::new(ListWorkCommentsResponse {
            items: items
                .iter()
                .map(work_comment_record)
                .collect::<Result<Vec<_>, _>>()?,
        }))
    }

    async fn create_work_link(
        &self,
        request: Request<CreateWorkLinkRequest>,
    ) -> Result<Response<WorkLinkResponse>, Status> {
        let req = request.into_inner();
        let mut link: WorkLink = parse_work_json("create_work_link", &req.data_json)?;
        if !req.project_id.trim().is_empty() {
            link.project_id = req.project_id;
        }
        if !req.source_type.trim().is_empty() {
            link.source_type = req.source_type;
        }
        if !req.source_id.trim().is_empty() {
            link.source_id = req.source_id;
        }
        if !req.target_type.trim().is_empty() {
            link.target_type = req.target_type;
        }
        if !req.target_id.trim().is_empty() {
            link.target_id = req.target_id;
        }
        let item =
            project_work_store::create_link(&self.db, link).map_err(status_from_work_error)?;
        Ok(Response::new(WorkLinkResponse {
            found: true,
            item: Some(work_link_record(&item)?),
            message: "ok".into(),
        }))
    }

    async fn get_work_link(
        &self,
        request: Request<GetWorkLinkRequest>,
    ) -> Result<Response<WorkLinkResponse>, Status> {
        let id = request.into_inner().id;
        let item = project_work_store::get_link(&self.db, &id).map_err(status_from_work_error)?;
        Ok(Response::new(WorkLinkResponse {
            found: item.is_some(),
            item: item.as_ref().map(work_link_record).transpose()?,
            message: if item.is_some() {
                "ok".into()
            } else {
                "not found".into()
            },
        }))
    }

    async fn list_work_links(
        &self,
        request: Request<ListWorkLinksRequest>,
    ) -> Result<Response<ListWorkLinksResponse>, Status> {
        let req = request.into_inner();
        let items = project_work_store::list_links(
            &self.db,
            relation_list_params(
                req.project_id,
                req.entity_type,
                req.entity_id,
                req.limit,
                req.offset,
            ),
        )
        .map_err(status_from_work_error)?;
        Ok(Response::new(ListWorkLinksResponse {
            items: items
                .iter()
                .map(work_link_record)
                .collect::<Result<Vec<_>, _>>()?,
        }))
    }

    async fn update_work_link(
        &self,
        request: Request<UpdateWorkLinkRequest>,
    ) -> Result<Response<WorkLinkResponse>, Status> {
        let req = request.into_inner();
        let mut link: WorkLink = parse_work_json("update_work_link", &req.data_json)?;
        link.id = req.id;
        let item =
            project_work_store::update_link(&self.db, link).map_err(status_from_work_error)?;
        Ok(Response::new(WorkLinkResponse {
            found: item.is_some(),
            item: item.as_ref().map(work_link_record).transpose()?,
            message: if item.is_some() {
                "ok".into()
            } else {
                "not found".into()
            },
        }))
    }

    async fn delete_work_link(
        &self,
        request: Request<DeleteWorkLinkRequest>,
    ) -> Result<Response<DeleteWorkLinkResponse>, Status> {
        let id = request.into_inner().id;
        let deleted =
            project_work_store::delete_link(&self.db, &id).map_err(status_from_work_error)?;
        Ok(Response::new(DeleteWorkLinkResponse {
            deleted,
            message: if deleted {
                "ok".into()
            } else {
                "not found".into()
            },
        }))
    }

    async fn create_work_attachment(
        &self,
        request: Request<CreateWorkAttachmentRequest>,
    ) -> Result<Response<WorkAttachmentResponse>, Status> {
        let req = request.into_inner();
        let mut attachment: WorkAttachment =
            parse_work_json("create_work_attachment", &req.data_json)?;
        if !req.project_id.trim().is_empty() {
            attachment.project_id = req.project_id;
        }
        if !req.entity_type.trim().is_empty() {
            attachment.entity_type = req.entity_type;
        }
        if !req.entity_id.trim().is_empty() {
            attachment.entity_id = req.entity_id;
        }
        let item = project_work_store::create_attachment_metadata(&self.db, attachment)
            .map_err(status_from_work_error)?;
        Ok(Response::new(WorkAttachmentResponse {
            found: true,
            item: Some(work_attachment_record(&item)?),
            message: "ok".into(),
        }))
    }

    async fn get_work_attachment(
        &self,
        request: Request<GetWorkAttachmentRequest>,
    ) -> Result<Response<WorkAttachmentResponse>, Status> {
        let id = request.into_inner().id;
        let item =
            project_work_store::get_attachment(&self.db, &id).map_err(status_from_work_error)?;
        Ok(Response::new(WorkAttachmentResponse {
            found: item.is_some(),
            item: item.as_ref().map(work_attachment_record).transpose()?,
            message: if item.is_some() {
                "ok".into()
            } else {
                "not found".into()
            },
        }))
    }

    async fn list_work_attachments(
        &self,
        request: Request<ListWorkAttachmentsRequest>,
    ) -> Result<Response<ListWorkAttachmentsResponse>, Status> {
        let req = request.into_inner();
        let items = project_work_store::list_attachments(
            &self.db,
            relation_list_params(
                req.project_id,
                req.entity_type,
                req.entity_id,
                req.limit,
                req.offset,
            ),
        )
        .map_err(status_from_work_error)?;
        Ok(Response::new(ListWorkAttachmentsResponse {
            items: items
                .iter()
                .map(work_attachment_record)
                .collect::<Result<Vec<_>, _>>()?,
        }))
    }

    async fn update_work_attachment(
        &self,
        request: Request<UpdateWorkAttachmentRequest>,
    ) -> Result<Response<WorkAttachmentResponse>, Status> {
        let req = request.into_inner();
        let mut attachment: WorkAttachment =
            parse_work_json("update_work_attachment", &req.data_json)?;
        attachment.id = req.id;
        let item = project_work_store::update_attachment(&self.db, attachment)
            .map_err(status_from_work_error)?;
        Ok(Response::new(WorkAttachmentResponse {
            found: item.is_some(),
            item: item.as_ref().map(work_attachment_record).transpose()?,
            message: if item.is_some() {
                "ok".into()
            } else {
                "not found".into()
            },
        }))
    }

    async fn delete_work_attachment(
        &self,
        request: Request<DeleteWorkAttachmentRequest>,
    ) -> Result<Response<DeleteWorkAttachmentResponse>, Status> {
        let id = request.into_inner().id;
        let deleted =
            project_work_store::delete_attachment(&self.db, &id).map_err(status_from_work_error)?;
        Ok(Response::new(DeleteWorkAttachmentResponse {
            deleted,
            message: if deleted {
                "ok".into()
            } else {
                "not found".into()
            },
        }))
    }

    async fn append_work_event(
        &self,
        request: Request<AppendWorkEventRequest>,
    ) -> Result<Response<WorkEventResponse>, Status> {
        let req = request.into_inner();
        let mut event: WorkEvent = parse_work_json("append_work_event", &req.data_json)?;
        if !req.project_id.trim().is_empty() {
            event.project_id = req.project_id;
        }
        if !req.entity_type.trim().is_empty() {
            event.entity_type = req.entity_type;
        }
        if !req.entity_id.trim().is_empty() {
            event.entity_id = req.entity_id;
        }
        if !req.action.trim().is_empty() {
            event.action = req.action;
        }
        let item =
            project_work_store::append_event(&self.db, event).map_err(status_from_work_error)?;
        Ok(Response::new(WorkEventResponse {
            found: true,
            item: Some(work_event_record(&item)?),
            message: "ok".into(),
        }))
    }

    async fn list_work_events(
        &self,
        request: Request<ListWorkEventsRequest>,
    ) -> Result<Response<ListWorkEventsResponse>, Status> {
        let req = request.into_inner();
        let items = project_work_store::list_events(
            &self.db,
            relation_list_params(
                req.project_id,
                req.entity_type,
                req.entity_id,
                req.limit,
                req.offset,
            ),
        )
        .map_err(status_from_work_error)?;
        Ok(Response::new(ListWorkEventsResponse {
            items: items
                .iter()
                .map(work_event_record)
                .collect::<Result<Vec<_>, _>>()?,
        }))
    }

    async fn search_work(
        &self,
        request: Request<SearchWorkRequest>,
    ) -> Result<Response<SearchWorkResponse>, Status> {
        let req = request.into_inner();
        let hits = project_work_store::search_work(
            &self.db,
            &req.query,
            WorkSearchParams {
                project_id: empty_to_none(req.project_id),
                limit: req.limit as usize,
                offset: req.offset as usize,
                query_vector: None,
            },
        )
        .map_err(status_from_work_error)?;
        Ok(Response::new(SearchWorkResponse {
            hits: hits.into_iter().map(work_search_hit).collect(),
        }))
    }

    // ── GetMemory ──────────────────────────────────────────────────────────

    async fn get_memory(
        &self,
        request: Request<GetMemoryRequest>,
    ) -> Result<Response<GetMemoryResponse>, Status> {
        let key = request.into_inner().key;
        match get_entry(&self.db, &key).await {
            Ok(Some(hit)) => Ok(Response::new(GetMemoryResponse {
                found: true,
                hit: Some(hit),
            })),
            Ok(None) => Ok(Response::new(GetMemoryResponse {
                found: false,
                hit: None,
            })),
            Err(e) => Err(Status::internal(e.to_string())),
        }
    }

    // ── DeleteMemory ───────────────────────────────────────────────────────

    async fn delete_memory(
        &self,
        request: Request<DeleteMemoryRequest>,
    ) -> Result<Response<DeleteMemoryResponse>, Status> {
        let key = request.into_inner().key;
        match delete_entry(&self.db, &key).await {
            Ok(existed) => Ok(Response::new(DeleteMemoryResponse { existed, ok: true })),
            Err(_e) => Ok(Response::new(DeleteMemoryResponse {
                existed: false,
                ok: false,
            })),
        }
    }

    // ── SearchByTag ────────────────────────────────────────────────────────

    async fn search_by_tag(
        &self,
        request: Request<SearchByTagRequest>,
    ) -> Result<Response<SearchResponse>, Status> {
        let tag = request.into_inner().tag;
        match search_by_tag(&self.db, &tag).await {
            Ok(hits) => Ok(Response::new(SearchResponse { hits })),
            Err(e) => Err(Status::internal(e.to_string())),
        }
    }

    // ── ListAllMemory ──────────────────────────────────────────────────────

    async fn list_all_memory(
        &self,
        _request: Request<ListAllRequest>,
    ) -> Result<Response<SearchResponse>, Status> {
        match list_all(&self.db).await {
            Ok(hits) => Ok(Response::new(SearchResponse { hits })),
            Err(e) => Err(Status::internal(e.to_string())),
        }
    }

    // ── SemanticSearch ─────────────────────────────────────────────────────

    async fn semantic_search(
        &self,
        request: Request<SearchRequest>,
    ) -> Result<Response<SearchResponse>, Status> {
        let req = request.into_inner();
        let model = self.model_small.clone();
        let query = req.query.clone();
        let top_k = (req.top_k as usize).max(1);
        let threshold = if req.distance_threshold == 0.0 {
            1.5_f32
        } else {
            req.distance_threshold
        };

        let query_vec = tokio::task::spawn_blocking(move || model.encode_single(&query))
            .await
            .map_err(|e| Status::internal(format!("embed spawn: {e}")))?;

        match semantic_search_impl(&self.db, &query_vec, top_k, threshold).await {
            Ok(hits) => Ok(Response::new(SearchResponse { hits })),
            Err(e) => Err(Status::internal(e.to_string())),
        }
    }
}

// ── Public server entry point ─────────────────────────────────────────────────

/// Start the `CortexStorage` gRPC server.
///
/// Binds to `addr`, initialises the service (loads models + opens LanceDB),
/// then serves indefinitely.  Returns only on fatal error.
///
/// Call from a dedicated tokio task:
/// ```ignore
/// let (tx, rx) = tokio::sync::oneshot::channel();
/// GLOBAL_RUNTIME.spawn(async move {
///     let addr = cortex_db::grpc_server::GRPC_ADDR.parse().unwrap();
///     cortex_db::grpc_server::start_server(addr, rx).await
/// });
/// // later, to free the port:
/// tx.send(()).ok();
/// ```
pub async fn start_server(
    addr: std::net::SocketAddr,
    shutdown: oneshot::Receiver<()>,
) -> Result<()> {
    let service = CortexStorageService::new().await?;
    tracing::info!(target: "cortex_db", %addr, "gRPC CortexStorage server listening");
    Server::builder()
        .add_service(CortexStorageServer::new(service))
        // serve_with_shutdown stops accepting new connections and drains
        // existing ones when the shutdown signal fires (or the sender drops).
        .serve_with_shutdown(addr, async move {
            shutdown.await.ok();
        })
        .await?;
    tracing::info!(target: "cortex_db", "gRPC CortexStorage server stopped — port 47477 freed");
    Ok(())
}

// ── LanceDB helpers ───────────────────────────────────────────────────────────

async fn ensure_table(db: &LanceDb) -> Result<()> {
    match db.conn().open_table(TABLE).execute().await {
        Ok(table) => {
            let schema = table.schema().await?;
            if schema_needs_rebuild(schema.as_ref()) {
                tracing::warn!(target: "cortex_db", table = TABLE, "Rebuilding memory table for schema upgrade");
                let _ = db.conn().drop_table(TABLE, &[]).await;
                create_table(db).await?;
            }
        }
        Err(_) => {
            create_table(db).await?;
        }
    }
    Ok(())
}

async fn create_table(db: &LanceDb) -> Result<lancedb::Table> {
    let schema = kv_schema();
    let empty = RecordBatch::new_empty(schema.clone());
    let reader = RecordBatchIterator::new(vec![Ok(empty)], schema);
    Ok(db.conn().create_table(TABLE, reader).execute().await?)
}

async fn get_or_create_table(db: &LanceDb) -> Result<lancedb::Table> {
    match db.conn().open_table(TABLE).execute().await {
        Ok(t) => Ok(t),
        Err(_) => create_table(db).await,
    }
}

fn schema_needs_rebuild(schema: &arrow_schema::Schema) -> bool {
    match schema.field_with_name("vector") {
        Ok(field) => !matches!(
            field.data_type(),
            DataType::FixedSizeList(_, dims) if *dims == VECTOR_DIM
        ),
        Err(_) => true,
    }
}

fn build_journal_embed_text(req: &StoreJournalRequest) -> String {
    let mut parts = Vec::new();
    for part in [
        req.intent.trim(),
        req.normalized.trim(),
        req.decision.trim(),
        req.active_file.trim(),
    ] {
        if !part.is_empty() {
            parts.push(part.to_string());
        }
    }
    if !req.tags.is_empty() {
        parts.push(format!("tags: {}", req.tags.join(", ")));
    }
    if !req.files_touched.is_empty() {
        parts.push(format!("files: {}", req.files_touched.join(", ")));
    }
    parts.join(" | ")
}

fn build_journal_json(
    req: &StoreJournalRequest,
    timestamp_iso: &str,
    vector: &[f32],
) -> Result<String, Status> {
    let mut value = if req.data_json.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str::<Value>(&req.data_json).map_err(|e| {
            Status::invalid_argument(format!("store_journal: invalid data_json: {e}"))
        })?
    };

    let obj = value.as_object_mut().ok_or_else(|| {
        Status::invalid_argument("store_journal: data_json must encode a JSON object")
    })?;

    obj.insert("id".into(), json!(req.id));
    if !req.session_id.is_empty() {
        obj.insert("session_id".into(), json!(req.session_id));
    }
    if !req.source_ide.is_empty() {
        obj.insert("source_ide".into(), json!(req.source_ide));
    }
    obj.insert("project_path".into(), json!(req.project_path));
    obj.insert("intent".into(), json!(req.intent));
    obj.insert("decision".into(), json!(req.decision));
    obj.insert("timestamp".into(), json!(timestamp_iso));
    obj.insert("tags".into(), json!(req.tags));
    obj.insert("files_touched".into(), json!(req.files_touched));
    obj.insert("tool_calls".into(), json!(req.tool_calls));
    obj.insert("is_manual".into(), json!(req.is_manual));
    obj.insert("vector".into(), json!(vector));

    if !req.normalized.is_empty() {
        obj.insert("normalized".into(), json!(req.normalized));
    }
    if !req.active_file.is_empty() {
        obj.insert("active_file".into(), json!(req.active_file));
    }
    if !req.agent_model.is_empty() {
        obj.insert("agent_model".into(), json!(req.agent_model));
    }
    if !req.heavy_artifacts_json.trim().is_empty() {
        let heavy_artifacts =
            serde_json::from_str::<Value>(&req.heavy_artifacts_json).map_err(|e| {
                Status::invalid_argument(format!(
                    "store_journal: invalid heavy_artifacts_json: {e}"
                ))
            })?;
        obj.insert("heavy_artifacts".into(), heavy_artifacts);
    }

    serde_json::to_string(&value)
        .map_err(|e| Status::internal(format!("store_journal: serialize json: {e}")))
}

fn journal_entry_from_json(data: &str) -> Option<JournalMemoryEntry> {
    let value: Value = serde_json::from_str(data).ok()?;
    let id = value.get("id")?.as_str()?.to_string();
    let timestamp = value
        .get("timestamp")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    let project_path = value
        .get("project_path")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    Some(JournalMemoryEntry {
        id,
        data_json: data.to_string(),
        timestamp,
        project_path,
    })
}

fn parse_work_json<T>(context: &str, data_json: &str) -> Result<T, Status>
where
    T: DeserializeOwned + Default,
{
    if data_json.trim().is_empty() {
        Ok(T::default())
    } else {
        serde_json::from_str(data_json)
            .map_err(|e| Status::invalid_argument(format!("{context}: invalid data_json: {e}")))
    }
}

fn status_from_work_error(error: anyhow::Error) -> Status {
    let message = error.to_string();
    if message.contains("required")
        || message.contains("invalid")
        || message.contains("already exists")
    {
        Status::invalid_argument(message)
    } else {
        Status::internal(message)
    }
}

fn relation_list_params(
    project_id: String,
    entity_type: String,
    entity_id: String,
    limit: u32,
    offset: u32,
) -> WorkRelationListParams {
    WorkRelationListParams {
        project_id,
        entity_type: empty_to_none(entity_type),
        entity_id: empty_to_none(entity_id),
        limit: limit as usize,
        offset: offset as usize,
    }
}

fn empty_to_none(value: String) -> Option<String> {
    let value = value.trim().to_string();
    if value.is_empty() { None } else { Some(value) }
}

fn work_json<T>(context: &str, value: &T) -> Result<String, Status>
where
    T: serde::Serialize,
{
    serde_json::to_string(value)
        .map_err(|e| Status::internal(format!("{context}: serialize json: {e}")))
}

fn work_project_record(item: &WorkProject) -> Result<WorkProjectRecord, Status> {
    Ok(WorkProjectRecord {
        id: item.id.clone(),
        key: item.key.clone(),
        data_json: work_json("work project", item)?,
    })
}

fn work_task_record(item: &WorkTask) -> Result<WorkTaskRecord, Status> {
    Ok(WorkTaskRecord {
        id: item.id.clone(),
        project_id: item.project_id.clone(),
        task_key: item.task_key.clone(),
        data_json: work_json("work task", item)?,
    })
}

fn work_doc_record(item: &WorkDoc) -> Result<WorkDocRecord, Status> {
    Ok(WorkDocRecord {
        id: item.id.clone(),
        project_id: item.project_id.clone(),
        data_json: work_json("work doc", item)?,
    })
}

fn work_comment_record(item: &WorkComment) -> Result<WorkCommentRecord, Status> {
    Ok(WorkCommentRecord {
        id: item.id.clone(),
        project_id: item.project_id.clone(),
        entity_type: item.entity_type.clone(),
        entity_id: item.entity_id.clone(),
        data_json: work_json("work comment", item)?,
    })
}

fn work_link_record(item: &WorkLink) -> Result<WorkLinkRecord, Status> {
    Ok(WorkLinkRecord {
        id: item.id.clone(),
        project_id: item.project_id.clone(),
        source_type: item.source_type.clone(),
        source_id: item.source_id.clone(),
        target_type: item.target_type.clone(),
        target_id: item.target_id.clone(),
        data_json: work_json("work link", item)?,
    })
}

fn work_attachment_record(item: &WorkAttachment) -> Result<WorkAttachmentRecord, Status> {
    Ok(WorkAttachmentRecord {
        id: item.id.clone(),
        project_id: item.project_id.clone(),
        entity_type: item.entity_type.clone(),
        entity_id: item.entity_id.clone(),
        data_json: work_json("work attachment", item)?,
    })
}

fn work_event_record(item: &WorkEvent) -> Result<WorkEventRecord, Status> {
    Ok(WorkEventRecord {
        id: item.id.clone(),
        project_id: item.project_id.clone(),
        entity_type: item.entity_type.clone(),
        entity_id: item.entity_id.clone(),
        action: item.action.clone(),
        data_json: work_json("work event", item)?,
    })
}

fn work_search_hit(item: project_work_store::WorkSearchResult) -> WorkSearchHit {
    WorkSearchHit {
        entity_type: item.entity_type,
        entity_id: item.entity_id,
        title: item.title,
        snippet: item.snippet,
        project_id: item.project_id,
        score: item.score.unwrap_or_default(),
        distance: item.distance.unwrap_or_default(),
        has_score: item.score.is_some(),
        has_distance: item.distance.is_some(),
    }
}

fn grpc_code_node_to_store_node(
    node: CodeIndexNode,
    model: &StaticModel,
) -> crate::code_store::CodeNode {
    let vector = if node.embed_text.trim().is_empty() {
        vec![0.0_f32; 512]
    } else {
        let passage = format!("passage: {}", node.embed_text);
        model.encode_single(&passage)
    };

    crate::code_store::CodeNode {
        id: node.id,
        project_path: node.project_path,
        file_path: node.file_path,
        symbol_name: node.symbol_name,
        kind: node.kind,
        content_hash: node.content_hash,
        tags: node.tags,
        vector,
    }
}

async fn store_entry(
    db: &LanceDb,
    key: &str,
    value: &str,
    tags: &str,
    vector: &[f32],
) -> Result<()> {
    let table = get_or_create_table(db).await?;
    table.delete(&format!("key = '{}'", esc(key))).await?;

    let now_ms = chrono::Utc::now().timestamp_millis();
    let batch = build_row(key, value, tags, now_ms, vector)?;
    let reader = RecordBatchIterator::new(vec![Ok(batch)], kv_schema());
    table.add(reader).execute().await?;

    tracing::debug!(target: "cortex_db", key = %key, "memory entry stored");
    Ok(())
}

async fn get_entry(db: &LanceDb, key: &str) -> Result<Option<MemoryHit>> {
    let table = get_or_create_table(db).await?;
    let batches: Vec<RecordBatch> = table
        .query()
        .only_if(format!("key = '{}'", esc(key)))
        .limit(1)
        .execute()
        .await?
        .try_collect()
        .await?;

    for batch in &batches {
        if batch.num_rows() > 0 {
            return Ok(Some(row_to_hit(batch, 0, 0.0)));
        }
    }
    Ok(None)
}

async fn delete_entry(db: &LanceDb, key: &str) -> Result<bool> {
    let table = get_or_create_table(db).await?;
    let filter = format!("key = '{}'", esc(key));

    let batches: Vec<RecordBatch> = table
        .query()
        .only_if(filter.as_str())
        .limit(1)
        .execute()
        .await?
        .try_collect()
        .await?;
    let existed = batches.iter().any(|b| b.num_rows() > 0);

    table.delete(&filter).await?;
    Ok(existed)
}

async fn search_by_tag(db: &LanceDb, tag: &str) -> Result<Vec<MemoryHit>> {
    let table = get_or_create_table(db).await?;
    let filter = format!(r#"tags LIKE '%"{}"%'"#, esc(tag));

    let batches: Vec<RecordBatch> = table
        .query()
        .only_if(filter.as_str())
        .execute()
        .await?
        .try_collect()
        .await?;

    let mut hits = batches_to_hits(batches, 0.0);
    hits.sort_by_key(|h| std::cmp::Reverse(updated_at_ms(&h.updated_at)));
    Ok(hits)
}

async fn list_all(db: &LanceDb) -> Result<Vec<MemoryHit>> {
    let table = get_or_create_table(db).await?;
    let batches: Vec<RecordBatch> = table.query().execute().await?.try_collect().await?;
    let mut hits = batches_to_hits(batches, 0.0);
    hits.sort_by_key(|h| std::cmp::Reverse(updated_at_ms(&h.updated_at)));
    Ok(hits)
}

async fn semantic_search_impl(
    db: &LanceDb,
    query_vec: &[f32],
    top_k: usize,
    threshold: f32,
) -> Result<Vec<MemoryHit>> {
    let table = get_or_create_table(db).await?;
    let batches: Vec<RecordBatch> = table
        .query()
        .nearest_to(query_vec)?
        .limit(top_k)
        .execute()
        .await?
        .try_collect()
        .await?;

    let mut hits = Vec::new();
    'outer: for batch in &batches {
        for row in 0..batch.num_rows() {
            let distance = read_f32(batch, "_distance", row);
            if distance > threshold {
                continue;
            }
            hits.push(row_to_hit(batch, row, distance));
            if hits.len() >= top_k {
                break 'outer;
            }
        }
    }
    Ok(hits)
}

async fn semantic_search_journal_impl(
    db: &LanceDb,
    query_vec: &[f32],
    top_k: usize,
    threshold: f32,
) -> Result<Vec<JournalMemoryEntry>> {
    let table = db.conn().open_table("memory_entries").execute().await?;
    let batches: Vec<RecordBatch> = table
        .query()
        .nearest_to(query_vec)?
        .limit(top_k * 4)
        .execute()
        .await?
        .try_collect()
        .await?;

    let mut entries = Vec::new();
    'outer: for batch in &batches {
        for row in 0..batch.num_rows() {
            let distance = read_f32(batch, "_distance", row);
            if distance > threshold {
                continue;
            }

            entries.push(JournalMemoryEntry {
                id: read_str(batch, "id", row),
                data_json: read_str(batch, "data", row),
                timestamp: read_str(batch, "ts", row),
                project_path: read_str(batch, "project_path", row),
            });

            if entries.len() >= top_k {
                break 'outer;
            }
        }
    }

    Ok(entries)
}

// ── Arrow serialisation helpers ───────────────────────────────────────────────

fn build_row(
    key: &str,
    value: &str,
    tags: &str,
    updated_at_ms: i64,
    vector: &[f32],
) -> Result<RecordBatch> {
    let mut padded = vector.to_vec();
    padded.resize(VECTOR_DIM as usize, 0.0_f32);

    let float_vals = Arc::new(Float32Array::from(padded)) as Arc<dyn Array>;
    let vector_col = Arc::new(FixedSizeListArray::new(
        Arc::new(Field::new("item", DataType::Float32, true)),
        VECTOR_DIM,
        float_vals,
        None,
    )) as Arc<dyn Array>;

    Ok(RecordBatch::try_new(
        kv_schema(),
        vec![
            Arc::new(StringArray::from(vec![key])) as Arc<dyn Array>,
            Arc::new(StringArray::from(vec![value])) as Arc<dyn Array>,
            Arc::new(StringArray::from(vec![Some(tags)])) as Arc<dyn Array>,
            Arc::new(Int64Array::from(vec![Some(updated_at_ms)])) as Arc<dyn Array>,
            vector_col,
        ],
    )?)
}

fn row_to_hit(batch: &RecordBatch, row: usize, distance: f32) -> MemoryHit {
    let updated_at_ms = batch
        .column_by_name("updated_at")
        .and_then(|c| c.as_any().downcast_ref::<Int64Array>())
        .map(|a| if a.is_null(row) { 0_i64 } else { a.value(row) })
        .unwrap_or(0);

    MemoryHit {
        key: read_str(batch, "key", row),
        value: read_str(batch, "value", row),
        tags: read_str(batch, "tags", row),
        distance,
        updated_at: ms_to_iso(updated_at_ms),
    }
}

fn batches_to_hits(batches: Vec<RecordBatch>, default_distance: f32) -> Vec<MemoryHit> {
    let mut hits = Vec::new();
    for batch in &batches {
        for row in 0..batch.num_rows() {
            hits.push(row_to_hit(batch, row, default_distance));
        }
    }
    hits
}

fn read_str(batch: &RecordBatch, col: &str, row: usize) -> String {
    batch
        .column_by_name(col)
        .and_then(|c| c.as_any().downcast_ref::<StringArray>())
        .map(|a| {
            if a.is_null(row) {
                String::new()
            } else {
                a.value(row).to_string()
            }
        })
        .unwrap_or_default()
}

fn read_f32(batch: &RecordBatch, col: &str, row: usize) -> f32 {
    batch
        .column_by_name(col)
        .and_then(|c| c.as_any().downcast_ref::<Float32Array>())
        .map(|a| if a.is_null(row) { 0.0 } else { a.value(row) })
        .unwrap_or(0.0)
}

fn ms_to_iso(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|dt: chrono::DateTime<chrono::Utc>| dt.to_rfc3339())
        .unwrap_or_else(|| ms.to_string())
}

fn updated_at_ms(iso: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(iso)
        .map(|dt| dt.timestamp_millis())
        .unwrap_or(0)
}

fn esc(s: &str) -> String {
    s.replace('\'', "''")
}
