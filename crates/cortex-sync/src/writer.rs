//! # cortex-sync — gRPC Memory Journal Writer
//!
//! Writes `MemoryEntry` records to the `cortex-db` gRPC storage service,
//! which is the sole authoritative owner of the LanceDB journal.
//!
//! JSONL file output has been fully removed (Phase B complete).
//!
//! ## Design invariants
//! - The writer talks to `cortex-db` over localhost gRPC.
//! - Duplicate entries are silently ignored by the storage service.
//! - The writer is wrapped in `Arc<Mutex<…>>` for safe cross-task sharing.

use std::{
    path::PathBuf,
    sync::{Arc, LazyLock, Mutex},
};

use anyhow::{Result, anyhow};
use tokio::sync::broadcast;

use crate::schema::MemoryEntry;

mod cortex_storage {
    tonic::include_proto!("cortex.storage");
}

use cortex_storage::{StoreJournalRequest, cortex_storage_client::CortexStorageClient};

const GRPC_ENDPOINT: &str = "http://[::1]:47477";

static JOURNAL_CLIENT: LazyLock<CortexStorageClient<tonic::transport::Channel>> =
    LazyLock::new(|| {
        let channel = tonic::transport::Channel::from_static(GRPC_ENDPOINT).connect_lazy();
        CortexStorageClient::new(channel)
    });

/// Default output path: `~/.cortexast/global_memory.jsonl`.
pub fn default_output_path() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".cortexast")
        .join("global_memory.jsonl")
}

/// Runtime configuration for `JournalWriter`.
#[derive(Debug, Clone)]
pub struct WriterConfig {
    /// Absolute path to the output `.jsonl` file.
    pub output_path: PathBuf,
}

impl Default for WriterConfig {
    fn default() -> Self {
        Self {
            output_path: default_output_path(),
        }
    }
}

impl WriterConfig {
    pub fn new(output_path: impl Into<PathBuf>) -> Self {
        Self {
            output_path: output_path.into(),
        }
    }
}

/// gRPC-backed writer for the global memory ledger.
pub struct JournalWriter {
    /// Tracks how many entries have been written in this session (metrics only).
    pub entries_written: u64,
    /// Optional broadcast sender — when set, every successful write is also
    /// pushed to all connected SSE subscribers in O(1).
    broadcast_tx: Option<broadcast::Sender<MemoryEntry>>,
}

impl JournalWriter {
    /// Open the journal writer.
    pub fn open(_config: &WriterConfig) -> Result<Self> {
        Ok(Self {
            entries_written: 0,
            broadcast_tx: None,
        })
    }

    /// Attach a broadcast channel. All future `write_entry` calls will push
    /// a clone of the entry to this sender so SSE subscribers receive it
    /// instantly — no polling required.
    pub fn set_broadcast(&mut self, tx: broadcast::Sender<MemoryEntry>) {
        self.broadcast_tx = Some(tx);
    }

    /// Serialize `entry` and persist it via `cortex-db` gRPC.
    ///
    /// Storage failures are logged but not propagated so the daemon keeps
    /// recording future events gracefully.
    pub fn write_entry(&mut self, entry: &MemoryEntry) -> Result<()> {
        let line = entry.to_jsonl_line()?;
        let source_ide = serde_json::to_value(&entry.source_ide)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_else(|| "unknown".to_string());

        let req = StoreJournalRequest {
            id: entry.id.to_string(),
            session_id: entry.session_id.to_string(),
            source_ide,
            project_path: entry.project_path.clone(),
            intent: entry.intent.clone(),
            normalized: String::new(),
            active_file: String::new(),
            decision: entry.decision.clone(),
            tags: entry.tags.clone(),
            files_touched: entry.files_touched.clone(),
            timestamp_ms: entry.timestamp.timestamp_millis(),
            tool_calls: entry.tool_calls.clone(),
            data_json: line,
            agent_model: entry.agent_model.clone().unwrap_or_default(),
            is_manual: entry.is_manual,
            heavy_artifacts_json: serde_json::to_string(&entry.heavy_artifacts)
                .unwrap_or_else(|_| "[]".to_string()),
        };

        match run_async(async move {
            let mut client = JOURNAL_CLIENT.clone();
            client.store_journal(req).await
        }) {
            Ok(resp) => {
                let body = resp.into_inner();
                if !body.success {
                    eprintln!("[cortex_sync::writer] StoreJournal failed (non-fatal): {}", body.message);
                }
            }
            Err(e) => {
                eprintln!("[cortex_sync::writer] StoreJournal transport error (non-fatal): {e}");
            }
        }

        if let Some(ref tx) = self.broadcast_tx {
            let _ = tx.send(entry.clone());
        }

        self.entries_written += 1;
        Ok(())
    }

    /// Wrap `self` in an `Arc<Mutex<…>>` for multi-task sharing.
    pub fn shared(self) -> Arc<Mutex<Self>> {
        Arc::new(Mutex::new(self))
    }

    /// Full journal rewrites are not yet exposed over gRPC.
    pub fn rewrite_lines(&mut self, lines: &[String]) -> Result<()> {
        let _ = lines;
        Err(anyhow!(
            "rewrite_lines is not supported in gRPC journal mode yet"
        ))
    }
}

fn run_async<F>(future: F) -> F::Output
where
    F: std::future::Future,
{
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => tokio::task::block_in_place(|| handle.block_on(future)),
        Err(_) => tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("cortex-sync: failed to build Tokio runtime for gRPC writer")
            .block_on(future),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{MemoryEntry, SourceIde};
    use uuid::Uuid;

    fn make_entry(n: u32, session_id: Uuid) -> MemoryEntry {
        MemoryEntry::new(
            session_id,
            SourceIde::Cursor,
            "/project".to_string(),
            format!("intent number {n}"),
            format!("decision number {n}"),
            vec!["create_file".to_string()],
            vec![format!("/project/src/file{n}.rs")],
            vec!["test".to_string()],
        )
    }

    #[test]
    fn writer_tracks_entries_written() {
        let config = WriterConfig::default();
        let mut writer = JournalWriter::open(&config).expect("open must succeed");

        let sid = Uuid::new_v4();
        for n in 1..=3 {
            writer
                .write_entry(&make_entry(n, sid))
                .expect("write must succeed");
        }

        assert_eq!(writer.entries_written, 3, "entries_written must be 3");
    }

    #[test]
    fn writer_shared_arc_mutex() {
        let config = WriterConfig::default();
        let shared = JournalWriter::open(&config).unwrap().shared();

        let sid = Uuid::new_v4();
        {
            let mut w = shared.lock().unwrap();
            w.write_entry(&make_entry(1, sid)).unwrap();
            assert_eq!(w.entries_written, 1);
        }
    }
}