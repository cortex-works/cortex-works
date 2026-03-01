//! `cortex_memory_retriever` — semantic search over global memory.
//!
//! On each call the text query is first embedded into a 512-dim vector using
//! `cortex_db::embed::embed_query` (backed by `model2vec-rs` /
//! `potion-retrieval-32M`).  The vector is then handed to LanceDB's ANN engine
//! for cosine-nearest-neighbour search over `~/.cortexast/data/cortex_lance/`.
//!
//! If the embedding model is unavailable (e.g. no internet on first run),
//! the retriever transparently falls back to keyword LIKE search so the tool
//! is never completely broken.
//!
//! ## Output projection
//! Raw DB rows contain UUIDs, session IDs, source IDE tags, and full JSON blobs.
//! This module projects them down to **AI-lean** shape before returning to the
//! LLM: `intent`, `decision`, `tags`, `files_touched` only.

use cortex_db::{
    LanceDb,
    memory_store::{self, SearchParams},
};
use serde_json::Value;

// ── AI-lean projection type ────────────────────────────────────────────────

/// Lean response row — only the high-signal fields the LLM cares about.
/// Internal UUIDs, session IDs, source IDE labels, raw JSON blobs, and
/// timestamps are dropped before the payload reaches the context window.
#[derive(serde::Serialize)]
struct LeanMemory {
    intent:        String,
    decision:      String,
    tags:          Vec<String>,
    files_touched: Vec<String>,
}

/// Entry-point called by `crate::act::dispatch`.
pub fn run(args: &Value) -> Result<String, String> {
    let query = args
        .get("query")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let project_path = args
        .get("project_path")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    let tags: Option<Vec<String>> = args
        .get("tags")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str())
                .map(|s| s.to_string())
                .collect()
        });

    let start_date = args
        .get("start_date")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    let end_date = args
        .get("end_date")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    // Accept both `top_k` (MCP schema name) and `limit` for backwards compat.
    let limit = args
        .get("top_k")
        .or_else(|| args.get("limit"))
        .and_then(|v| v.as_u64())
        .unwrap_or(5) as usize;

    // ── Embed the query ───────────────────────────────────────────────────
    // `embed_query` is lazy — the model loads on first call (~30 MB, cached).
    // Returns `None` if the model is unavailable; `search_history` will fall
    // back to keyword LIKE search in that case.
    let query_vec = cortex_db::embed::embed_query(&query);

    let db = LanceDb::open_default_sync().map_err(|e| format!("DB open error: {e}"))?;

    let params = SearchParams {
        project_path,
        tags,
        start_date,
        end_date,
        limit,
        query_vec,
    };

    let results =
        memory_store::search_history(&db, &query, params)
            .map_err(|e| format!("Search failed: {e}"))?;

    // Project to lean shape: strip UUIDs, session IDs, timestamps, vector floats.
    // `files_touched` is stored in the `data` JSON blob — extract it if present.
    let lean: Vec<LeanMemory> = results
        .into_iter()
        .map(|entry| {
            let files_touched: Vec<String> = serde_json::from_str::<Value>(&entry.data)
                .ok()
                .and_then(|v| v.get("files_touched").cloned())
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default();
            LeanMemory {
                intent:   entry.intent,
                decision: entry.decision,
                tags:     entry.tags,
                files_touched,
            }
        })
        .collect();

    serde_json::to_string_pretty(&lean)
        .map_err(|e| format!("JSON serialization error: {e}"))
}
