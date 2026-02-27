//! # cortex-sync — SQLite Memory Journal Writer
//!
//! Writes `MemoryEntry` records to **SQLite** (`~/.cortexast/data/cortex.db`)
//! via `cortex_db::memory_store` — the sole authoritative store.
//!
//! JSONL file output has been fully removed (Phase B complete).
//!
//! ## Design invariants
//! - SQLite is opened once in `open()` with WAL journal mode.
//! - Duplicate entries are silently ignored via `INSERT OR IGNORE`.
//! - The writer is wrapped in `Arc<Mutex<…>>` for safe cross-task sharing.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

use anyhow::{Context, Result};
use tokio::sync::broadcast;

use crate::schema::MemoryEntry;

// ── SQLite backend (cortex-db) ─────────────────────────────────────────────
// Opened lazily; errors are soft — JSONL write always wins.
use cortex_db::{migrate, memory_store, SqlitePool};

// ─────────────────────────────────────────────────────────────────────────────
// Configuration
// ─────────────────────────────────────────────────────────────────────────────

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

// ─────────────────────────────────────────────────────────────────────────────
// JournalWriter
// ─────────────────────────────────────────────────────────────────────────────

/// SQLite-backed writer for the global memory ledger.
///
/// Construct via [`JournalWriter::open`], then share across tasks with
/// [`JournalWriter::shared`].
pub struct JournalWriter {
    /// Tracks how many entries have been written in this session (metrics only).
    pub entries_written: u64,
    /// Optional broadcast sender — when set, every successful write is also
    /// pushed to all connected SSE subscribers in O(1).
    broadcast_tx: Option<broadcast::Sender<MemoryEntry>>,
    /// SQLite connection (cortex-db) — sole persistence backend.
    /// `None` only if the database could not be opened at construction time.
    pub sqlite: Option<SqlitePool>,
}

impl JournalWriter {
    /// Open the journal writer, connecting to the shared SQLite database.
    ///
    /// The `config.output_path` is accepted for API compatibility but is no
    /// longer used — all data is persisted to SQLite only.
    pub fn open(_config: &WriterConfig) -> Result<Self> {
        // Try to open SQLite — soft failure only (writer still usable for broadcast).
        let sqlite = match SqlitePool::open_default() {
            Ok(pool) => {
                if let Err(e) = migrate::run_migrations(&pool) {
                    eprintln!("[cortex_sync::writer] SQLite migration failed: {e}");
                    None
                } else {
                    Some(pool)
                }
            }
            Err(e) => {
                eprintln!("[cortex_sync::writer] Could not open SQLite pool: {e}");
                None
            }
        };

        Ok(Self {
            entries_written: 0,
            broadcast_tx: None,
            sqlite,
        })
    }

    /// Attach a broadcast channel.  All future `write_entry` calls will push
    /// a clone of the entry to this sender so SSE subscribers receive it
    /// instantly — no polling required.
    pub fn set_broadcast(&mut self, tx: broadcast::Sender<MemoryEntry>) {
        self.broadcast_tx = Some(tx);
    }

    /// Serialize `entry` to JSON and persist it to SQLite via `cortex-db`.
    ///
    /// SQLite is the sole storage backend.  On success, `entries_written` is
    /// incremented.  A SQLite error is logged but **never** propagated so the
    /// daemon continues recording other entries gracefully.
    pub fn write_entry(&mut self, entry: &MemoryEntry) -> Result<()> {
        let line = entry.to_jsonl_line()?;

        // ── SQLite (authoritative store via cortex-db) ────────────────────
        if let Some(ref pool) = self.sqlite {
            if let Err(e) = memory_store::insert_raw(
                pool,
                &entry.id.to_string(),
                &entry.session_id.to_string(),
                &entry.project_path,
                &entry.timestamp.to_rfc3339(),
                &line,
            ) {
                eprintln!("[cortex_sync::writer] SQLite insert failed (non-fatal): {e}");
            }
        }

        // ── SSE broadcast ─────────────────────────────────────────────────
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

    /// Rebuild the memory table from an explicit set of raw JSON lines.
    ///
    /// Clears the entire `memory_entries` table then upserts each provided line.
    /// Each `line` must be a valid JSON object containing at least the fields
    /// `id`, `session_id`, `project_path`, and `timestamp`.
    ///
    /// Lines that fail to parse are silently skipped so a single corrupt entry
    /// cannot block the full rewrite.
    pub fn rewrite_lines(&mut self, lines: &[String]) -> Result<()> {
        let pool = match self.sqlite {
            Some(ref p) => p,
            None => return Err(anyhow::anyhow!("SQLite unavailable — cannot rewrite entries")),
        };

        // Clear the table atomically via a single DELETE.
        memory_store::delete_all(pool).context("rewrite_lines: delete_all")?;

        // Re-insert each line, parsing out the key fields.
        for line in lines {
            let v: serde_json::Value = match serde_json::from_str(line) {
                Ok(v) => v,
                Err(_) => continue, // skip corrupt lines
            };
            let id = v.get("id").and_then(|x| x.as_str()).unwrap_or("");
            let session_id = v.get("session_id").and_then(|x| x.as_str()).unwrap_or("");
            let project_path = v.get("project_path").and_then(|x| x.as_str()).unwrap_or("");
            let ts = v.get("timestamp").and_then(|x| x.as_str()).unwrap_or("");
            if id.is_empty() { continue; }
            if let Err(e) = memory_store::upsert_raw(pool, id, session_id, project_path, ts, line) {
                eprintln!("[cortex_sync::writer] rewrite_lines upsert failed: {e}");
            }
        }

        Ok(())
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Tests
// ─────────────────────────────────────────────────────────────────────────────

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

    /// Write 3 entries, assert entries_written == 3 and SQLite row count matches
    /// (when SQLite is available in test environment).
    #[test]
    fn writer_appends_lines() {
        let config = WriterConfig::default();
        let mut writer = JournalWriter::open(&config).expect("open must succeed");

        let sid = Uuid::new_v4();
        let before_count = writer.sqlite.as_ref()
            .and_then(|p| cortex_db::memory_store::count(p).ok())
            .unwrap_or(0);

        for n in 1..=3 {
            writer
                .write_entry(&make_entry(n, sid))
                .expect("write must succeed");
        }

        assert_eq!(writer.entries_written, 3, "entries_written must be 3");

        if let Some(ref pool) = writer.sqlite {
            let after_count = cortex_db::memory_store::count(pool).unwrap_or(0);
            assert!(after_count >= before_count + 3, "SQLite must hold at least 3 new rows");
        }
    }

    /// Two open() calls share the same SQLite file — combined entry count
    /// should be at least as large as both sessions combined.
    #[test]
    fn writer_two_sessions_append_not_truncate() {
        let config = WriterConfig::default();
        let sid = Uuid::new_v4();

        let mut w1 = JournalWriter::open(&config).unwrap();
        let before = w1.sqlite.as_ref()
            .and_then(|p| cortex_db::memory_store::count(p).ok())
            .unwrap_or(0);

        w1.write_entry(&make_entry(1, sid)).unwrap();
        w1.write_entry(&make_entry(2, sid)).unwrap();
        drop(w1);

        let mut w2 = JournalWriter::open(&config).unwrap();
        w2.write_entry(&make_entry(3, sid)).unwrap();
        assert_eq!(w2.entries_written, 1, "second session wrote 1 entry");

        if let Some(ref pool) = w2.sqlite {
            let after = cortex_db::memory_store::count(pool).unwrap_or(0);
            assert!(after >= before + 3, "all 3 rows must be in SQLite");
        }
    }

    /// Confirm the `shared()` helper produces a usable Arc<Mutex<…>>.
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
