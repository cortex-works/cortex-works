//! `cortex_save_checkpoint` / `cortex_search_checkpoint` — The Second Brain
//!
//! These two tools form an upsert-capable vector checkpoint layer that lets
//! the agent persist and recall reusable logic blueprints without relying on
//! the general-purpose episodic memory (`cortex_remember`).
//!
//! ## Tools
//! | Tool                        | Purpose                                |
//! |-----------------------------|----------------------------------------|
//! | `cortex_save_checkpoint`    | Upsert a named logic blueprint         |
//! | `cortex_search_checkpoint`  | ANN-search the blueprint library       |
//!
//! Both tools operate strictly against the isolated `agent_checkpoints` table
//! in `~/.cortexast/data/cortex_lance/` — they never touch `code_nodes`,
//! `memory_entries`, or `agent_rules`.

use anyhow::Result;
use cortex_db::LanceDb;
use serde_json::Value;

// ─────────────────────────────────────────────────────────────────────────────
// cortex_save_checkpoint
// ─────────────────────────────────────────────────────────────────────────────

/// Save (or overwrite) a logic blueprint in the `agent_checkpoints` table.
///
/// If a checkpoint with the same `concept_key` already exists it is **deleted
/// before insertion** so stale blueprints never accumulate.
pub fn run_save(args: &Value) -> Result<String> {
    let concept_key = args
        .get("concept_key")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("'concept_key' required"))?;

    let core_logic = args
        .get("core_logic")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("'core_logic' required"))?;

    let tags: Vec<String> = args
        .get("tags")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str())
                .map(|s| s.to_string())
                .collect()
        })
        .unwrap_or_default();

    let db = LanceDb::open_default_sync()?;
    let id = cortex_db::checkpoint_store::upsert_checkpoint(
        &db,
        concept_key,
        core_logic,
        &tags,
    )?;

    Ok(format!(
        "Checkpoint saved (id: `{id}`).\n\
         **Key:** `{concept_key}`\n\
         **Logic:** {core_logic}\n\
         **Tags:** {tags:?}\n\n\
         Use `cortex_search_checkpoint` with `query: \"{concept_key}\"` to retrieve this blueprint."
    ))
}

// ─────────────────────────────────────────────────────────────────────────────
// cortex_search_checkpoint
// ─────────────────────────────────────────────────────────────────────────────

/// AI-lean projection — strips `id`, `ts`, and any vector metadata.
#[derive(serde::Serialize)]
struct LeanCheckpoint<'a> {
    concept_key: &'a str,
    core_logic:  &'a str,
    tags:        &'a [String],
}

/// Search the `agent_checkpoints` table — vector ANN when the embedding
/// model is available, keyword LIKE fallback otherwise.
///
/// Returns a lean JSON array containing ONLY `concept_key`, `core_logic`,
/// and `tags` — internal UUIDs, timestamps, and vector floats are stripped
/// before the payload reaches the LLM.
pub fn run_search(args: &Value) -> Result<String> {
    let query = args
        .get("query")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let limit = args
        .get("limit")
        .and_then(|v| v.as_u64())
        .unwrap_or(3) as usize;

    let query_vec = cortex_db::embed::embed_query(&query);
    let db = LanceDb::open_default_sync()?;

    let results = cortex_db::checkpoint_store::search_checkpoints(
        &db,
        &query,
        query_vec,
        limit,
    )?;

    if results.is_empty() {
        return Ok(format!("No checkpoints found matching `{query}`."));
    }

    // Project to lean shape — no UUIDs, no timestamps, no vector floats.
    let lean: Vec<LeanCheckpoint<'_>> = results
        .iter()
        .map(|r| LeanCheckpoint {
            concept_key: &r.concept_key,
            core_logic:  &r.core_logic,
            tags:        &r.tags,
        })
        .collect();

    serde_json::to_string_pretty(&lean).map_err(|e| anyhow::anyhow!(e))
}
