//! # memory — Cortex Agent Long-Term Memory (Phase 44: LanceDB Migration)
//!
//! Apache Arrow / LanceDB–backed persistent key-value store that reuses the
//! existing `cortex-db` infrastructure.  Replaces the Phase 37 SQLite
//! implementation; no separate `.sqlite` file needed — all agent memory lives
//! in the shared LanceDB store at `~/.cortexast/data/cortex_lance/`, table
//! `cortex_agent_memory`.
//!
//! ## Table schema
//!
//! | Column     | Arrow type | Nullable | Notes                        |
//! |------------|------------|----------|------------------------------|
//! | key        | Utf8       | false    | Unique identifier            |
//! | value      | Utf8       | false    | Stored content               |
//! | tags       | Utf8       | true     | JSON array `["tag1","tag2"]` |
//! | updated_at | Int64      | true     | Unix epoch milliseconds      |
//!
//! ## Thread safety
//!
//! `LanceDb` is cheaply cloneable (`Arc<lancedb::Connection>` internally).
//! The singleton lives in `OnceLock<CortexMemory>` — no extra mutex required.
//! Each public method calls the local `run_sync` bridge, which uses
//! `block_in_place` when called from a tokio worker thread and spawns a
//! fresh `current_thread` runtime when called from the synchronous MCP stdio
//! loop.

use std::sync::{Arc, OnceLock};

use arrow_array::{Array, Int64Array, RecordBatch, RecordBatchIterator, StringArray};
use arrow_schema::{DataType, Field, Schema, SchemaRef};
use cortex_db::LanceDb;
use futures_util::TryStreamExt;
use lancedb::query::{ExecutableQuery, QueryBase};

// ─────────────────────────────────────────────────────────────────────────────
// Constants & singleton
// ─────────────────────────────────────────────────────────────────────────────

const TABLE: &str = "cortex_agent_memory";

static MEMORY: OnceLock<CortexMemory> = OnceLock::new();

/// Return the global memory instance, initialising it on first call.
///
/// Panics on database failure — a broken memory store is a fatal
/// misconfiguration, not a recoverable error.
pub fn memory() -> &'static CortexMemory {
    MEMORY.get_or_init(|| {
        CortexMemory::new().expect("Failed to initialise Cortex agent memory (LanceDB)")
    })
}

// ─────────────────────────────────────────────────────────────────────────────
// Arrow schema — zero-copy columnar layout
// ─────────────────────────────────────────────────────────────────────────────

/// Build the Arrow schema for the `cortex_agent_memory` table.
///
/// Extensible: a `vector` column for ANN search can be appended in a future
/// migration without breaking existing rows.
fn kv_schema() -> SchemaRef {
    Arc::new(Schema::new(vec![
        Field::new("key",        DataType::Utf8,  false),
        Field::new("value",      DataType::Utf8,  false),
        Field::new("tags",       DataType::Utf8,  true),
        Field::new("updated_at", DataType::Int64, true),
    ]))
}

// ─────────────────────────────────────────────────────────────────────────────
// Core struct
// ─────────────────────────────────────────────────────────────────────────────

/// Persistent long-term memory store backed by LanceDB / Apache Arrow.
pub struct CortexMemory {
    db: LanceDb,
}

impl CortexMemory {
    /// Open the shared LanceDB store and provision the `cortex_agent_memory`
    /// table if it does not already exist.
    pub fn new() -> Result<Self, String> {
        let db = LanceDb::open_default_sync()
            .map_err(|e| format!("Cannot open LanceDB for agent memory: {e}"))?;

        // Eagerly provision the table so the first write never pays the cost.
        run_sync(ensure_table(&db))
            .map_err(|e| format!("Cannot provision agent memory table: {e}"))?;

        tracing::info!(
            target: "cortex_memory",
            table = TABLE,
            "Cortex agent memory table ready (LanceDB/Arrow)"
        );
        Ok(Self { db })
    }

    // ── Write ─────────────────────────────────────────────────────────────

    /// Insert or replace a memory entry (upsert semantics — delete-then-add).
    pub fn set(&self, key: &str, value: &str, tags: &[String]) -> Result<(), String> {
        run_sync(set_async(&self.db, key, value, tags))
            .map_err(|e| e.to_string())
    }

    /// Delete a memory entry.  Returns `true` if a row was found and deleted.
    pub fn delete(&self, key: &str) -> Result<bool, String> {
        run_sync(delete_async(&self.db, key))
            .map_err(|e| e.to_string())
    }

    // ── Read ──────────────────────────────────────────────────────────────

    /// Retrieve a single entry by exact key.
    ///
    /// Returns `None` if the key does not exist.
    pub fn get(&self, key: &str) -> Result<Option<MemoryEntry>, String> {
        run_sync(get_async(&self.db, key))
            .map_err(|e| e.to_string())
    }

    /// Search entries whose `tags` JSON array contains the given tag.
    ///
    /// Uses a LIKE scan on the serialised JSON string — efficient enough for
    /// the expected number of memory rows (< 100 000).
    pub fn search_by_tag(&self, tag: &str) -> Result<Vec<MemoryEntry>, String> {
        run_sync(search_by_tag_async(&self.db, tag))
            .map_err(|e| e.to_string())
    }

    /// Return every entry in the table, ordered by last-updated descending.
    pub fn list_all(&self) -> Result<Vec<MemoryEntry>, String> {
        run_sync(list_all_async(&self.db))
            .map_err(|e| e.to_string())
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Async implementations (free functions avoid self + async borrow issues)
// ─────────────────────────────────────────────────────────────────────────────

async fn ensure_table(db: &LanceDb) -> anyhow::Result<()> {
    get_table(db).await.map(|_| ())
}

/// Open (or lazily create) the `cortex_agent_memory` LanceDB table.
async fn get_table(db: &LanceDb) -> anyhow::Result<lancedb::Table> {
    let schema = kv_schema();
    match db.conn().open_table(TABLE).execute().await {
        Ok(t) => Ok(t),
        Err(_) => {
            // Table doesn't exist yet — create it with an empty seed batch.
            let empty  = RecordBatch::new_empty(schema.clone());
            let reader = RecordBatchIterator::new(vec![Ok(empty)], schema);
            Ok(db.conn().create_table(TABLE, reader).execute().await?)
        }
    }
}

/// Upsert: first remove any existing row with this key, then insert the new row.
async fn set_async(
    db: &LanceDb,
    key: &str,
    value: &str,
    tags: &[String],
) -> anyhow::Result<()> {
    let table = get_table(db).await?;

    // Remove stale row first so the key stays unique.
    table.delete(&format!("key = '{}'", esc(key))).await?;

    let tags_json = serde_json::to_string(tags)?;
    let now_ms    = chrono::Utc::now().timestamp_millis();
    let batch     = build_row(key, value, &tags_json, now_ms)?;
    let schema    = kv_schema();
    let reader    = RecordBatchIterator::new(vec![Ok(batch)], schema);

    table.add(reader).execute().await?;

    tracing::debug!(target: "cortex_memory", key = %key, "memory entry stored");
    Ok(())
}

async fn delete_async(db: &LanceDb, key: &str) -> anyhow::Result<bool> {
    let table  = get_table(db).await?;
    let filter = format!("key = '{}'", esc(key));

    // Check existence first — LanceDB `delete` returns `()`, not a row count.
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

async fn get_async(db: &LanceDb, key: &str) -> anyhow::Result<Option<MemoryEntry>> {
    let table   = get_table(db).await?;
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
            return Ok(Some(row_to_entry(batch, 0)));
        }
    }
    Ok(None)
}

async fn search_by_tag_async(db: &LanceDb, tag: &str) -> anyhow::Result<Vec<MemoryEntry>> {
    let table   = get_table(db).await?;

    // LIKE filter against the JSON-serialised tags string.
    // e.g. tag="rust" → filter: tags LIKE '%"rust"%'
    let escaped = esc(tag);
    let filter  = format!(r#"tags LIKE '%"{escaped}"%'"#);

    let batches: Vec<RecordBatch> = table
        .query()
        .only_if(filter.as_str())
        .execute()
        .await?
        .try_collect()
        .await?;

    let mut entries = batches_to_entries(batches);
    // ISO 8601 strings are lexicographically ordered — newest-first sort works.
    entries.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    Ok(entries)
}

async fn list_all_async(db: &LanceDb) -> anyhow::Result<Vec<MemoryEntry>> {
    let table   = get_table(db).await?;
    let batches: Vec<RecordBatch> = table
        .query()
        .execute()
        .await?
        .try_collect()
        .await?;

    let mut entries = batches_to_entries(batches);
    entries.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    Ok(entries)
}

// ─────────────────────────────────────────────────────────────────────────────
// Data types
// ─────────────────────────────────────────────────────────────────────────────

/// A single memory entry returned by read operations.
#[derive(Debug, serde::Serialize)]
pub struct MemoryEntry {
    pub key:        String,
    pub value:      String,
    pub tags:       Vec<String>,
    /// ISO 8601 timestamp string (e.g. `"2024-01-15T12:34:56.789Z"`).
    pub updated_at: String,
}

// ─────────────────────────────────────────────────────────────────────────────
// Helpers
// ─────────────────────────────────────────────────────────────────────────────

/// Build a single-row Arrow `RecordBatch` for a KV memory entry.
fn build_row(
    key: &str,
    value: &str,
    tags_json: &str,
    updated_at_ms: i64,
) -> anyhow::Result<RecordBatch> {
    Ok(RecordBatch::try_new(
        kv_schema(),
        vec![
            Arc::new(StringArray::from(vec![key]))             as Arc<dyn Array>,
            Arc::new(StringArray::from(vec![value]))           as Arc<dyn Array>,
            Arc::new(StringArray::from(vec![Some(tags_json)])) as Arc<dyn Array>,
            Arc::new(Int64Array::from(vec![Some(updated_at_ms)])) as Arc<dyn Array>,
        ],
    )?)
}

/// Extract a string column value from a `RecordBatch` at the given row index.
fn read_str(batch: &RecordBatch, col: &str, row: usize) -> String {
    batch
        .column_by_name(col)
        .and_then(|c| c.as_any().downcast_ref::<StringArray>())
        .map(|a| if a.is_null(row) { String::new() } else { a.value(row).to_string() })
        .unwrap_or_default()
}

/// Convert a collection of `RecordBatch`es into `MemoryEntry` values (zero-copy
/// column reads via Arrow's `as_any().downcast_ref` pattern).
fn batches_to_entries(batches: Vec<RecordBatch>) -> Vec<MemoryEntry> {
    let mut entries = Vec::new();
    for batch in &batches {
        for row in 0..batch.num_rows() {
            entries.push(row_to_entry(batch, row));
        }
    }
    entries
}

/// Build a `MemoryEntry` from a single row in a `RecordBatch`.
fn row_to_entry(batch: &RecordBatch, row: usize) -> MemoryEntry {
    let key       = read_str(batch, "key",   row);
    let value     = read_str(batch, "value", row);
    let tags_json = read_str(batch, "tags",  row);

    let updated_at_ms = batch
        .column_by_name("updated_at")
        .and_then(|c| c.as_any().downcast_ref::<Int64Array>())
        .map(|a| if a.is_null(row) { 0_i64 } else { a.value(row) })
        .unwrap_or(0);

    let tags:       Vec<String> = serde_json::from_str(&tags_json).unwrap_or_default();
    let updated_at: String      = ms_to_iso(updated_at_ms);

    MemoryEntry { key, value, tags, updated_at }
}

/// Format a Unix-epoch-millisecond timestamp as an ISO 8601 string.
fn ms_to_iso(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|dt: chrono::DateTime<chrono::Utc>| dt.to_rfc3339())
        .unwrap_or_else(|| ms.to_string())
}

/// Escape a string for safe embedding inside a LanceDB SQL filter expression
/// (DataFusion dialect — single-quote–only escaping required).
fn esc(s: &str) -> String {
    s.replace('\'', "''")
}

// ─────────────────────────────────────────────────────────────────────────────
// Sync / async bridge
// ─────────────────────────────────────────────────────────────────────────────

/// Run an async future to completion regardless of the calling context.
///
/// | Call-site context         | Mechanism                             |
/// |---------------------------|---------------------------------------|
/// | Inside multi-thread Tokio | `block_in_place` + `handle.block_on` |
/// | Outside any Tokio runtime | Fresh `current_thread` runtime        |
fn run_sync<F, T>(f: F) -> anyhow::Result<T>
where
    F: std::future::Future<Output = anyhow::Result<T>>,
{
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => tokio::task::block_in_place(|| handle.block_on(f)),
        Err(_) => tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("cortex-memory: failed to build Tokio runtime")
            .block_on(f),
    }
}

