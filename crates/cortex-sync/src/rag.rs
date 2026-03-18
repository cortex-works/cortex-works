//! # cortex-sync — Push-Based RAG Interceptor (Phase 50)
//!
//! Provides [`fetch_relevant_memory`] — called inside the `/api/chat/normalize`
//! handler to automatically append relevant long-term memories to every
//! normalized prompt before it reaches the LLM.
//!
//! ## Design
//!
//! * A process-global [`LazyLock`] initialises a `RagMemory` helper on first
//!   access. If either the model or the LanceDB connection fails to open, the
//!   helper is `None` and every subsequent call is a silent no-op — the chat
//!   flow is never broken.
//! * Embeddings use **`minishlab/potion-base-8M`** (256-dim) to match the
//!   vectors stored by `cortex-mcp`'s `CortexMemory` in the
//!   `cortex_agent_memory` table.  cortex-sync's own `Embedder` uses
//!   `potion-retrieval-32M` (512-dim) for a different purpose and must NOT
//!   be reused here.
//! * The semantic search runs against the shared LanceDB at the default path
//!   (`~/.cortexast/data/cortex_lance/`), the same instance used by
//!   `cortex-mcp`. Both processes open the same directory; LanceDB's MVCC
//!   ensures safe concurrent reads and writes.

use std::sync::{Arc, LazyLock};

use arrow_array::{Array, Float32Array, StringArray};
use cortex_db::LanceDb;
use futures_util::TryStreamExt;
use lancedb::query::{ExecutableQuery, QueryBase};
use model2vec_rs::model::StaticModel;

// ─── Constants ────────────────────────────────────────────────────────────────

const TABLE: &str = "cortex_agent_memory";
const MODEL_ID: &str = "minishlab/potion-base-8M";
const VECTOR_DIM: usize = 256;

// ─── Global helper ────────────────────────────────────────────────────────────

struct RagMemory {
    db: LanceDb,
    model: Arc<StaticModel>,
}

// SAFETY: StaticModel's encode_single takes &self (read-only / no interior
// mutability). Sharing a reference across threads is sound.
unsafe impl Send for RagMemory {}
unsafe impl Sync for RagMemory {}

/// Process-global RAG helper. `None` when the model or DB failed to initialise.
///
/// Initialised on first call to [`fetch_relevant_memory`]. Failures are logged
/// at `warn` level and the helper is permanently disabled for the process so
/// subsequent calls are O(1) no-ops.
static RAG_MEMORY: LazyLock<Option<RagMemory>> = LazyLock::new(|| {
    let db = match LanceDb::open_default_sync() {
        Ok(db) => db,
        Err(e) => {
            tracing::warn!(
                error = %e,
                "cortex-sync RAG: failed to open LanceDB — context injection disabled"
            );
            return None;
        }
    };

    let model = match StaticModel::from_pretrained(MODEL_ID, None, None, None) {
        Ok(m) => Arc::new(m),
        Err(e) => {
            tracing::warn!(
                model = MODEL_ID,
                error = %e,
                "cortex-sync RAG: failed to load model — context injection disabled"
            );
            return None;
        }
    };

    tracing::info!(
        model = MODEL_ID,
        table = TABLE,
        "cortex-sync RAG: memory helper initialized"
    );

    Some(RagMemory { db, model })
});

// ─── Public API ───────────────────────────────────────────────────────────────

/// Search `cortex_agent_memory` for the top-3 entries relevant to `query`.
///
/// Returns a formatted Markdown block ready to be appended to a normalised
/// prompt, or `None` when:
/// * the RAG helper is uninitialised / errored, or
/// * no memories are found, or
/// * any runtime error occurs (all errors are swallowed to protect chat flow).
pub async fn fetch_relevant_memory(query: &str) -> Option<String> {
    let rag = RAG_MEMORY.as_ref()?;

    // Embed the query on a blocking thread so the tokio worker is never stalled
    // by the CPU-bound model inference.
    let model = Arc::clone(&rag.model);
    let query_owned = query.to_string();
    let query_vec: Vec<f32> = tokio::task::spawn_blocking(move || {
        model.encode_single(&query_owned)
    })
    .await
    .ok()?;

    if query_vec.len() != VECTOR_DIM {
        tracing::warn!(
            expected = VECTOR_DIM,
            got = query_vec.len(),
            "cortex-sync RAG: unexpected embedding dimension — skipping context injection"
        );
        return None;
    }

    // Open the agent memory table (created by cortex-mcp on its first run).
    let table = rag
        .db
        .conn()
        .open_table(TABLE)
        .execute()
        .await
        .ok()?;

    let batches = table
        .query()
        .nearest_to(query_vec.as_slice())
        .ok()?
        .limit(3)
        .execute()
        .await
        .ok()?
        .try_collect::<Vec<_>>()
        .await
        .ok()?;

    let mut items: Vec<String> = Vec::new();
    'outer: for batch in &batches {
        for row in 0..batch.num_rows() {
            let value = batch
                .column_by_name("value")
                .and_then(|c| c.as_any().downcast_ref::<StringArray>())
                .map(|a| if a.is_null(row) { "" } else { a.value(row) })
                .unwrap_or("");

            if value.is_empty() {
                continue;
            }

            // Optionally read the distance for a threshold guard (kept loose).
            let distance = batch
                .column_by_name("_distance")
                .and_then(|c| c.as_any().downcast_ref::<Float32Array>())
                .map(|a| if a.is_null(row) { f32::MAX } else { a.value(row) })
                .unwrap_or(f32::MAX);

            // Only include memories that are meaningfully close (distance < 1.5).
            // This prevents completely unrelated auto-ingested snippets from
            // polluting every single prompt.
            if distance < 1.5 {
                // Trim value to 200 chars to keep the injected block concise.
                let trimmed: String = value.chars().take(200).collect();
                let suffix = if value.chars().count() > 200 { "…" } else { "" };
                items.push(format!("- {trimmed}{suffix}"));
            }

            if items.len() >= 3 {
                break 'outer;
            }
        }
    }

    if items.is_empty() {
        return None;
    }

    Some(format!(
        "\n\n### 🧠 Auto-Retrieved Context:\n{}",
        items.join("\n")
    ))
}
