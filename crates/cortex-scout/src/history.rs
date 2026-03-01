//! # Stub history module
//!
//! The full ShadowCrawl `MemoryManager` (lancedb 0.26) has been replaced by
//! `cortex-db` + `cortex_memory_retriever` from `cortex-act`.
//!
//! This file provides compile-time-compatible stubs for all `MemoryManager`
//! methods called by the existing tool files (scrape.rs, search/mod.rs,
//! deep_research.rs, features/non_robot_search.rs).  At runtime, `AppState.memory`
//! is always `None`, so none of these code paths are ever reached.

use anyhow::Result;
use chrono::{DateTime, Utc};
use model2vec_rs::model::StaticModel;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Entry type enum kept for any code that imports it from this module.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryType {
    Search,
    Scrape,
    Research,
    Fetch,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub id: String,
    pub entry_type: EntryType,
    pub query: String,
    pub topic: String,
    pub summary: String,
    pub full_result: serde_json::Value,
    pub timestamp: DateTime<Utc>,
    pub domain: Option<String>,
    pub source_type: Option<String>,
}

/// Zero-sized placeholder.  The `memory` field on `AppState` is always `None`
/// at runtime inside cortex-mcp; the actual vector memory lives in `cortex-db`.
pub struct MemoryManager;

impl MemoryManager {
    /// Always returns `false` — no lancedb present.
    pub async fn is_rapid_testing(&self, _url: &str) -> Result<bool> {
        Ok(false)
    }

    /// Always returns `None` — no lancedb present.
    pub async fn find_recent_duplicate(
        &self,
        _query: &str,
        _hours_back: u64,
    ) -> Result<Option<(HistoryEntry, f32)>> {
        Ok(None)
    }

    /// No-op — no lancedb present.
    pub async fn log_search(
        &self,
        _query: String,
        _results: &serde_json::Value,
        _result_count: usize,
    ) -> Result<()> {
        Ok(())
    }

    /// No-op — no lancedb present.
    pub async fn log_scrape(
        &self,
        _url: String,
        _title: Option<String>,
        _content_preview: String,
        _domain: Option<String>,
        _full_result: &serde_json::Value,
    ) -> Result<()> {
        Ok(())
    }

    /// Always errors — no embedding model loaded when running as a stub.
    pub async fn get_embedding_model(&self) -> Result<Arc<StaticModel>> {
        anyhow::bail!("MemoryManager is a stub — no embedding model available")
    }
}
