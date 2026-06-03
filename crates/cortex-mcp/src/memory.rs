//! # memory — Cortex Agent Long-Term Memory (Phase 51: gRPC client)
//!
//! All LanceDB and model2vec operations have been centralised in the
//! `cortex-db` gRPC server (port `[::1]:47477`).  This module is now a thin
//! async client wrapper around the generated `CortexStorageClient` stub.
//!
//! ## Unchanged public surface
//! - [`GLOBAL_MEMORY`] — global `OnceLock<Arc<CortexMemory>>`
//! - [`memory()`] — lazy singleton accessor
//! - [`CortexMemory`] — all sync/async methods preserved
//! - [`MemoryEntry`] — same data shape as before

use std::sync::{Arc, OnceLock};

use cortex_db::grpc_server::GRPC_ENDPOINT;
use serde_json::json;

/// Generated protobuf client for the `cortex.storage` gRPC package.
pub mod cortex_storage {
    tonic::include_proto!("cortex.storage");
}

use cortex_storage::{
    DeleteMemoryRequest, GetMemoryRequest, ListAllRequest, MemoryHit, SearchByTagRequest,
    SearchRequest, StoreMemoryRequest, cortex_storage_client::CortexStorageClient,
};

/// Global memory instance — holds a lazy-connect gRPC channel; initialised once.
pub static GLOBAL_MEMORY: OnceLock<Arc<CortexMemory>> = OnceLock::new();

/// Return the global [`CortexMemory`] instance, initialising it on first call.
///
/// Channel creation is lazy (no real TCP connection until the first RPC),
/// so this is safe to call before the gRPC server has fully bound its port.
pub fn memory() -> Arc<CortexMemory> {
    GLOBAL_MEMORY
        .get_or_init(|| {
            Arc::new(CortexMemory::new().expect("Failed to create Cortex gRPC memory client"))
        })
        .clone()
}

// ── CortexMemory ──────────────────────────────────────────────────────────────

/// Handle to the remote `CortexStorage` gRPC service.
///
/// `CortexStorageClient<Channel>` is `Clone` + `Send + Sync`; callers can
/// clone it freely.  All sync methods bridge to the shared `GLOBAL_RUNTIME`
/// tokio runtime.
pub struct CortexMemory {
    client: CortexStorageClient<tonic::transport::Channel>,
}

impl CortexMemory {
    pub fn new() -> Result<Self, String> {
        // `connect_lazy()` is synchronous — no TCP connection is made here.
        // hyper-util still expects a Tokio reactor while constructing the lazy
        // channel, so enter the shared runtime explicitly before calling it.
        let channel = lazy_grpc_channel();
        Ok(Self {
            client: CortexStorageClient::new(channel),
        })
    }

    // ── Sync wrappers (called from the synchronous MCP stdio loop) ─────────

    pub fn set(&self, key: &str, value: &str, tags: &[String]) -> Result<(), String> {
        run_sync(self.set_async(key, value, tags)).map_err(|e| e.to_string())
    }

    pub fn delete(&self, key: &str) -> Result<bool, String> {
        run_sync(self.delete_async(key)).map_err(|e| e.to_string())
    }

    pub fn get(&self, key: &str) -> Result<Option<MemoryEntry>, String> {
        run_sync(self.get_async(key)).map_err(|e| e.to_string())
    }

    pub fn search_by_tag(&self, tag: &str) -> Result<Vec<MemoryEntry>, String> {
        run_sync(self.search_by_tag_async(tag)).map_err(|e| e.to_string())
    }

    pub fn list_all(&self) -> Result<Vec<MemoryEntry>, String> {
        run_sync(self.list_all_async()).map_err(|e| e.to_string())
    }

    pub fn semantic_search(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<(String, String, f32)>, String> {
        run_sync(self.semantic_search_async(query, limit)).map_err(|e| e.to_string())
    }

    // ── Async methods (used by background auto-ingestion, GLOBAL_RUNTIME.spawn) ─

    pub async fn set_async(&self, key: &str, value: &str, tags: &[String]) -> anyhow::Result<()> {
        let tags_json = serde_json::to_string(tags)?;
        let mut c = self.client.clone();
        let resp = c
            .store_memory(StoreMemoryRequest {
                key: key.to_string(),
                value: value.to_string(),
                tags: tags_json,
            })
            .await
            .map_err(|e| anyhow::anyhow!("gRPC StoreMemory: {e}"))?
            .into_inner();
        if !resp.ok {
            anyhow::bail!("StoreMemory failed: {}", resp.message);
        }
        crate::events::fire_sync_event(
            "MemoryUpdated",
            json!({
                "action": "upsert",
                "id": key,
                "project_path": null
            }),
        );
        tracing::debug!(target: "cortex_memory", key = %key, "memory entry stored via gRPC");
        Ok(())
    }

    async fn delete_async(&self, key: &str) -> anyhow::Result<bool> {
        let mut c = self.client.clone();
        let resp = c
            .delete_memory(DeleteMemoryRequest {
                key: key.to_string(),
            })
            .await
            .map_err(|e| anyhow::anyhow!("gRPC DeleteMemory: {e}"))?
            .into_inner();
        if resp.existed {
            crate::events::fire_sync_event(
                "MemoryUpdated",
                json!({
                    "action": "delete",
                    "id": key,
                    "project_path": null
                }),
            );
        }
        Ok(resp.existed)
    }

    async fn get_async(&self, key: &str) -> anyhow::Result<Option<MemoryEntry>> {
        let mut c = self.client.clone();
        let resp = c
            .get_memory(GetMemoryRequest {
                key: key.to_string(),
            })
            .await
            .map_err(|e| anyhow::anyhow!("gRPC GetMemory: {e}"))?
            .into_inner();
        if resp.found {
            Ok(resp.hit.map(hit_to_entry))
        } else {
            Ok(None)
        }
    }

    async fn search_by_tag_async(&self, tag: &str) -> anyhow::Result<Vec<MemoryEntry>> {
        let mut c = self.client.clone();
        let resp = c
            .search_by_tag(SearchByTagRequest {
                tag: tag.to_string(),
            })
            .await
            .map_err(|e| anyhow::anyhow!("gRPC SearchByTag: {e}"))?
            .into_inner();
        Ok(resp.hits.into_iter().map(hit_to_entry).collect())
    }

    async fn list_all_async(&self) -> anyhow::Result<Vec<MemoryEntry>> {
        let mut c = self.client.clone();
        let resp = c
            .list_all_memory(ListAllRequest { limit: 0 })
            .await
            .map_err(|e| anyhow::anyhow!("gRPC ListAllMemory: {e}"))?
            .into_inner();
        Ok(resp.hits.into_iter().map(hit_to_entry).collect())
    }

    async fn semantic_search_async(
        &self,
        query: &str,
        limit: usize,
    ) -> anyhow::Result<Vec<(String, String, f32)>> {
        let mut c = self.client.clone();
        let resp = c
            .semantic_search(SearchRequest {
                query: query.to_string(),
                top_k: limit as u32,
                distance_threshold: 0.0, // server default (1.5)
            })
            .await
            .map_err(|e| anyhow::anyhow!("gRPC SemanticSearch: {e}"))?
            .into_inner();
        Ok(resp
            .hits
            .into_iter()
            .map(|h| (h.key, h.value, h.distance))
            .collect())
    }
}

fn lazy_grpc_channel() -> tonic::transport::Channel {
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => {
            let _guard = handle.enter();
            tonic::transport::Channel::from_static(GRPC_ENDPOINT).connect_lazy()
        }
        Err(_) => {
            let _guard = crate::GLOBAL_RUNTIME.enter();
            tonic::transport::Channel::from_static(GRPC_ENDPOINT).connect_lazy()
        }
    }
}

// ── MemoryEntry (public data type used by tools layer) ────────────────────────

#[derive(Debug, serde::Serialize)]
pub struct MemoryEntry {
    pub key: String,
    pub value: String,
    pub tags: Vec<String>,
    pub updated_at: String,
}

fn hit_to_entry(hit: MemoryHit) -> MemoryEntry {
    let tags: Vec<String> = serde_json::from_str(&hit.tags).unwrap_or_default();
    MemoryEntry {
        key: hit.key,
        value: hit.value,
        tags,
        updated_at: hit.updated_at,
    }
}

// ── Sync/async bridge ─────────────────────────────────────────────────────────

/// Bridge from synchronous tool handlers (MCP stdio thread, no tokio context)
/// to async gRPC calls.
///
/// * Inside a multi-thread tokio runtime → `block_in_place` so the worker yields.
/// * Outside any runtime (MCP main thread) → delegate to `GLOBAL_RUNTIME`.
fn run_sync<F, T>(f: F) -> anyhow::Result<T>
where
    F: std::future::Future<Output = anyhow::Result<T>>,
{
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => tokio::task::block_in_place(|| handle.block_on(f)),
        Err(_) => crate::GLOBAL_RUNTIME.block_on(f),
    }
}
