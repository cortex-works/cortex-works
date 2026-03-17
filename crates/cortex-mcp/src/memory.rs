//! # memory — Cortex Agent Long-Term Memory
//!
//! Apache Arrow / LanceDB backed persistent key-value store that reuses the
//! existing `cortex-db` infrastructure. Agent memories live in the shared
//! LanceDB store at `~/.cortexast/data/cortex_lance/`, table
//! `cortex_agent_memory`.

use std::sync::{Arc, OnceLock};

use anyhow::Context;
use arrow_array::{
    Array, FixedSizeListArray, Float32Array, Int64Array, RecordBatch, RecordBatchIterator,
    StringArray,
};
use arrow_schema::{DataType, Field, Schema, SchemaRef};
use cortex_db::LanceDb;
use futures_util::TryStreamExt;
use lancedb::query::{ExecutableQuery, QueryBase};
use model2vec_rs::model::StaticModel;

const TABLE: &str = "cortex_agent_memory";
const VECTOR_DIM: i32 = 256;
const MODEL_ID: &str = "minishlab/potion-base-8M";

/// Global memory instance shared across tools and background auto-ingestion tasks.
/// Initialised once (lazily) via [`memory()`]; can be cloned cheaply from any thread.
pub static GLOBAL_MEMORY: OnceLock<Arc<CortexMemory>> = OnceLock::new();

/// Return the global `CortexMemory` instance, initialising it on first call.
///
/// Returns an `Arc` so callers can clone it into background threads without
/// lifetime constraints.
pub fn memory() -> Arc<CortexMemory> {
    GLOBAL_MEMORY
        .get_or_init(|| {
            Arc::new(
                CortexMemory::new()
                    .expect("Failed to initialise Cortex agent memory (LanceDB)"),
            )
        })
        .clone()
}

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

pub struct CortexMemory {
    db: LanceDb,
    model: Arc<StaticModel>,
}

impl CortexMemory {
    pub fn new() -> Result<Self, String> {
        let db = LanceDb::open_default_sync()
            .map_err(|e| format!("Cannot open LanceDB for agent memory: {e}"))?;
        let model = StaticModel::from_pretrained(MODEL_ID, None, None, None)
            .map(Arc::new)
            .map_err(|e| format!("Cannot load model2vec memory model '{MODEL_ID}': {e}"))?;

        run_sync(ensure_table(&db))
            .map_err(|e| format!("Cannot provision agent memory table: {e}"))?;

        tracing::info!(
            target: "cortex_memory",
            table = TABLE,
            model = MODEL_ID,
            "Cortex agent memory table ready"
        );

        Ok(Self { db, model })
    }

    pub fn set(&self, key: &str, value: &str, tags: &[String]) -> Result<(), String> {
        run_sync(self.set_async(key, value, tags)).map_err(|e| e.to_string())
    }

    pub fn delete(&self, key: &str) -> Result<bool, String> {
        run_sync(delete_async(&self.db, key)).map_err(|e| e.to_string())
    }

    pub fn get(&self, key: &str) -> Result<Option<MemoryEntry>, String> {
        run_sync(get_async(&self.db, key)).map_err(|e| e.to_string())
    }

    pub fn search_by_tag(&self, tag: &str) -> Result<Vec<MemoryEntry>, String> {
        run_sync(search_by_tag_async(&self.db, tag)).map_err(|e| e.to_string())
    }

    pub fn list_all(&self) -> Result<Vec<MemoryEntry>, String> {
        run_sync(list_all_async(&self.db)).map_err(|e| e.to_string())
    }

    pub fn semantic_search(&self, query: &str, limit: usize) -> Result<Vec<(String, String, f32)>, String> {
        run_sync(self.semantic_search_async(query, limit)).map_err(|e| e.to_string())
    }

    async fn get_embedding(&self, text: &str) -> anyhow::Result<Vec<f32>> {
        let model = Arc::clone(&self.model);
        let text_owned = text.to_string();

        let embedding = tokio::task::spawn_blocking(move || {
            Ok::<_, anyhow::Error>(model.encode_single(&text_owned))
        })
        .await?
        .context("Failed to generate memory embedding")?;

        anyhow::ensure!(
            embedding.len() == VECTOR_DIM as usize,
            "Unexpected embedding dimension from Model2Vec: expected {}, got {}",
            VECTOR_DIM,
            embedding.len()
        );

        Ok(embedding)
    }

    pub async fn set_async(&self, key: &str, value: &str, tags: &[String]) -> anyhow::Result<()> {
        let table = get_table(&self.db).await?;
        let vector = self.get_embedding(value).await?;

        table.delete(&format!("key = '{}'", esc(key))).await?;

        let tags_json = serde_json::to_string(tags)?;
        let now_ms = chrono::Utc::now().timestamp_millis();
        let batch = build_row(key, value, &tags_json, now_ms, &vector)?;
        let reader = RecordBatchIterator::new(vec![Ok(batch)], kv_schema());

        table.add(reader).execute().await?;

        tracing::debug!(target: "cortex_memory", key = %key, "memory entry stored");
        Ok(())
    }

    async fn semantic_search_async(
        &self,
        query: &str,
        limit: usize,
    ) -> anyhow::Result<Vec<(String, String, f32)>> {
        let table = get_table(&self.db).await?;
        let query_vec = self.get_embedding(query).await?;

        let batches: Vec<RecordBatch> = table
            .query()
            .nearest_to(query_vec.as_slice())?
            .limit(limit.max(1))
            .execute()
            .await?
            .try_collect()
            .await?;

        let mut results = Vec::new();
        'outer: for batch in &batches {
            for row in 0..batch.num_rows() {
                results.push((
                    read_str(batch, "key", row),
                    read_str(batch, "value", row),
                    read_f32(batch, "_distance", row),
                ));
                if results.len() >= limit.max(1) {
                    break 'outer;
                }
            }
        }

        Ok(results)
    }
}

async fn ensure_table(db: &LanceDb) -> anyhow::Result<()> {
    match db.conn().open_table(TABLE).execute().await {
        Ok(table) => {
            let schema = table.schema().await?;
            if schema_needs_rebuild(schema.as_ref()) {
                tracing::warn!(
                    target: "cortex_memory",
                    table = TABLE,
                    "Recreating cortex memory table to apply vector schema upgrade"
                );
                let _ = db.conn().drop_table(TABLE, &[]).await;
                create_table(db).await?;
            }
            Ok(())
        }
        Err(_) => create_table(db).await.map(|_| ()),
    }
}

async fn get_table(db: &LanceDb) -> anyhow::Result<lancedb::Table> {
    match db.conn().open_table(TABLE).execute().await {
        Ok(t) => Ok(t),
        Err(_) => create_table(db).await,
    }
}

async fn create_table(db: &LanceDb) -> anyhow::Result<lancedb::Table> {
    let schema = kv_schema();
    let empty = RecordBatch::new_empty(schema.clone());
    let reader = RecordBatchIterator::new(vec![Ok(empty)], schema);
    Ok(db.conn().create_table(TABLE, reader).execute().await?)
}

async fn delete_async(db: &LanceDb, key: &str) -> anyhow::Result<bool> {
    let table = get_table(db).await?;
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

async fn get_async(db: &LanceDb, key: &str) -> anyhow::Result<Option<MemoryEntry>> {
    let table = get_table(db).await?;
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
    let table = get_table(db).await?;
    let filter = format!(r#"tags LIKE '%"{}"%'"#, esc(tag));

    let batches: Vec<RecordBatch> = table
        .query()
        .only_if(filter.as_str())
        .execute()
        .await?
        .try_collect()
        .await?;

    let mut entries = batches_to_entries(batches);
    entries.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    Ok(entries)
}

async fn list_all_async(db: &LanceDb) -> anyhow::Result<Vec<MemoryEntry>> {
    let table = get_table(db).await?;
    let batches: Vec<RecordBatch> = table.query().execute().await?.try_collect().await?;

    let mut entries = batches_to_entries(batches);
    entries.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    Ok(entries)
}

#[derive(Debug, serde::Serialize)]
pub struct MemoryEntry {
    pub key: String,
    pub value: String,
    pub tags: Vec<String>,
    pub updated_at: String,
}

fn build_row(
    key: &str,
    value: &str,
    tags_json: &str,
    updated_at_ms: i64,
    vector: &[f32],
) -> anyhow::Result<RecordBatch> {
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
            Arc::new(StringArray::from(vec![Some(tags_json)])) as Arc<dyn Array>,
            Arc::new(Int64Array::from(vec![Some(updated_at_ms)])) as Arc<dyn Array>,
            vector_col,
        ],
    )?)
}

fn read_str(batch: &RecordBatch, col: &str, row: usize) -> String {
    batch
        .column_by_name(col)
        .and_then(|c| c.as_any().downcast_ref::<StringArray>())
        .map(|a| if a.is_null(row) { String::new() } else { a.value(row).to_string() })
        .unwrap_or_default()
}

fn read_f32(batch: &RecordBatch, col: &str, row: usize) -> f32 {
    batch
        .column_by_name(col)
        .and_then(|c| c.as_any().downcast_ref::<Float32Array>())
        .map(|a| if a.is_null(row) { 0.0 } else { a.value(row) })
        .unwrap_or(0.0)
}

fn batches_to_entries(batches: Vec<RecordBatch>) -> Vec<MemoryEntry> {
    let mut entries = Vec::new();
    for batch in &batches {
        for row in 0..batch.num_rows() {
            entries.push(row_to_entry(batch, row));
        }
    }
    entries
}

fn row_to_entry(batch: &RecordBatch, row: usize) -> MemoryEntry {
    let key = read_str(batch, "key", row);
    let value = read_str(batch, "value", row);
    let tags_json = read_str(batch, "tags", row);

    let updated_at_ms = batch
        .column_by_name("updated_at")
        .and_then(|c| c.as_any().downcast_ref::<Int64Array>())
        .map(|a| if a.is_null(row) { 0_i64 } else { a.value(row) })
        .unwrap_or(0);

    let tags = serde_json::from_str(&tags_json).unwrap_or_default();
    let updated_at = ms_to_iso(updated_at_ms);

    MemoryEntry {
        key,
        value,
        tags,
        updated_at,
    }
}

fn ms_to_iso(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|dt: chrono::DateTime<chrono::Utc>| dt.to_rfc3339())
        .unwrap_or_else(|| ms.to_string())
}

fn schema_needs_rebuild(schema: &Schema) -> bool {
    match schema.field_with_name("vector") {
        Ok(field) => !matches!(
            field.data_type(),
            DataType::FixedSizeList(_, dims) if *dims == VECTOR_DIM
        ),
        Err(_) => true,
    }
}

fn esc(s: &str) -> String {
    s.replace('\'', "''")
}

/// Bridge from synchronous tool handlers (MCP main thread, no tokio context)
/// to async LanceDB / model2vec operations.
///
/// * If called from **within** a tokio context (e.g. fleet thread) — use
///   `block_in_place` so the current worker yields correctly.
/// * If called from **outside** any runtime (MCP main thread, auto-ingestion
///   background threads) — delegate to `crate::GLOBAL_RUNTIME` instead of
///   spinning up a fresh current-thread runtime on each call.
fn run_sync<F, T>(f: F) -> anyhow::Result<T>
where
    F: std::future::Future<Output = anyhow::Result<T>>,
{
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => tokio::task::block_in_place(|| handle.block_on(f)),
        Err(_) => crate::GLOBAL_RUNTIME.block_on(f),
    }
}
