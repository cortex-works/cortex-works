//! # memory — Cortex Long-Term Memory Core (Phase 37)
//!
//! SQLite-backed persistent key-value / document store that survives context
//! window resets.  The agent can store architectural decisions, user
//! preferences, and successful shell commands here and recall them in future
//! sessions.
//!
//! ## Database layout
//!
//! File: `~/.cortex-works/memory.sqlite`
//!
//! ```sql
//! CREATE TABLE memory (
//!     key        TEXT PRIMARY KEY,
//!     value      TEXT NOT NULL,
//!     tags       TEXT NOT NULL DEFAULT '',
//!     updated_at DATETIME DEFAULT CURRENT_TIMESTAMP
//! );
//! ```
//!
//! `tags` is stored as a JSON array string (e.g. `'["rust","decision"]'`) so
//! queries can use `LIKE '%"<tag>"%'` without a normalisation schema.
//!
//! ## Thread safety
//!
//! `rusqlite::Connection` is `!Send + !Sync`, so the connection is wrapped in
//! `std::sync::Mutex<Connection>`.  Every public method locks the mutex for
//! the duration of its SQLite operation — operations are short and
//! non-blocking from the caller's perspective.

use std::sync::Mutex;

use rusqlite::{Connection, params};

// ─────────────────────────────────────────────────────────────────────────────
// Global singleton
// ─────────────────────────────────────────────────────────────────────────────

/// Global `CortexMemory` instance initialised once at process startup.
///
/// Access via [`memory()`] rather than taking the `OnceLock` directly.
static MEMORY: std::sync::OnceLock<CortexMemory> = std::sync::OnceLock::new();

/// Return the global memory instance, initialising it on first call.
///
/// Panics if the database cannot be opened — this is intentional; a failed
/// memory store is a fatal misconfiguration rather than a recoverable error.
pub fn memory() -> &'static CortexMemory {
    MEMORY.get_or_init(|| {
        CortexMemory::new().expect("Failed to initialise Cortex long-term memory database")
    })
}

// ─────────────────────────────────────────────────────────────────────────────
// Core struct
// ─────────────────────────────────────────────────────────────────────────────

/// Persistent long-term memory store backed by an embedded SQLite database.
pub struct CortexMemory {
    conn: Mutex<Connection>,
}

impl CortexMemory {
    /// Open (or create) the SQLite database and ensure the schema exists.
    ///
    /// Database path: `~/.cortex-works/memory.sqlite`
    ///
    /// Creates the parent directory if it does not already exist.
    pub fn new() -> Result<Self, String> {
        let db_path = {
            let home = dirs::home_dir()
                .ok_or_else(|| "Cannot determine home directory".to_string())?;
            let dir = home.join(".cortex-works");
            std::fs::create_dir_all(&dir)
                .map_err(|e| format!("Cannot create ~/.cortex-works: {e}"))?;
            dir.join("memory.sqlite")
        };

        let conn = Connection::open(&db_path)
            .map_err(|e| format!("Cannot open memory database at {}: {e}", db_path.display()))?;

        // WAL + concurrency tuning.
        // - WAL mode: readers never block writers; safe for concurrent tool calls.
        // - synchronous=NORMAL: flush on checkpoint rather than every write —
        //   dramatically faster while still crash-safe (no data lost on OS crash).
        // - busy_timeout=5000: wait up to 5 s before returning SQLITE_BUSY so
        //   bursty parallel tool calls don't immediately error with lock failures.
        conn.execute_batch(
            "PRAGMA journal_mode  = WAL;
             PRAGMA synchronous   = NORMAL;
             PRAGMA busy_timeout  = 5000;",
        )
        .map_err(|e| format!("Failed to apply SQLite performance pragmas: {e}"))?;

        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS memory (
                key        TEXT PRIMARY KEY,
                value      TEXT NOT NULL,
                tags       TEXT NOT NULL DEFAULT '[]',
                updated_at DATETIME DEFAULT CURRENT_TIMESTAMP
            );",
        )
        .map_err(|e| format!("Failed to initialise memory schema: {e}"))?;

        tracing::info!(
            target: "cortex_memory",
            path = %db_path.display(),
            "Cortex long-term memory database ready"
        );

        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    // ── Write ─────────────────────────────────────────────────────────────

    /// Insert or replace a memory entry.
    ///
    /// `tags` is serialised to a JSON array string for storage.
    pub fn set(&self, key: &str, value: &str, tags: &[String]) -> Result<(), String> {
        let tags_json = serde_json::to_string(tags)
            .map_err(|e| format!("Failed to serialise tags: {e}"))?;

        let conn = self.conn.lock().map_err(|e| format!("DB lock poisoned: {e}"))?;
        conn.execute(
            "INSERT INTO memory (key, value, tags, updated_at)
             VALUES (?1, ?2, ?3, CURRENT_TIMESTAMP)
             ON CONFLICT(key) DO UPDATE SET
                 value      = excluded.value,
                 tags       = excluded.tags,
                 updated_at = CURRENT_TIMESTAMP",
            params![key, value, tags_json],
        )
        .map_err(|e| format!("Failed to store memory entry '{key}': {e}"))?;

        tracing::debug!(target: "cortex_memory", key = %key, "memory entry stored");
        Ok(())
    }

    /// Delete a memory entry.  Returns `true` if a row was deleted.
    pub fn delete(&self, key: &str) -> Result<bool, String> {
        let conn = self.conn.lock().map_err(|e| format!("DB lock poisoned: {e}"))?;
        let n = conn
            .execute("DELETE FROM memory WHERE key = ?1", params![key])
            .map_err(|e| format!("Failed to delete memory entry '{key}': {e}"))?;
        Ok(n > 0)
    }

    // ── Read ──────────────────────────────────────────────────────────────

    /// Retrieve a single memory entry by exact key.
    ///
    /// Returns `None` if the key does not exist.
    pub fn get(&self, key: &str) -> Result<Option<MemoryEntry>, String> {
        let conn = self.conn.lock().map_err(|e| format!("DB lock poisoned: {e}"))?;
        let mut stmt = conn
            .prepare(
                "SELECT key, value, tags, updated_at FROM memory WHERE key = ?1",
            )
            .map_err(|e| format!("Failed to prepare get query: {e}"))?;

        let mut rows = stmt
            .query_map(params![key], row_to_entry)
            .map_err(|e| format!("Query failed: {e}"))?;

        match rows.next() {
            Some(Ok(entry)) => Ok(Some(entry)),
            Some(Err(e))    => Err(format!("Row error: {e}")),
            None            => Ok(None),
        }
    }

    /// Search memory entries whose `tags` JSON array contains the given tag.
    ///
    /// Uses a LIKE scan on the serialised JSON string — efficient enough for
    /// the expected number of memory rows (< 10 000) without an index.
    pub fn search_by_tag(&self, tag: &str) -> Result<Vec<MemoryEntry>, String> {
        // Escape % and _ in the tag string to avoid SQL LIKE mismatches.
        let escaped = tag.replace('%', "\\%").replace('_', "\\_");
        let pattern = format!("%\"{escaped}\"%");

        let conn = self.conn.lock().map_err(|e| format!("DB lock poisoned: {e}"))?;
        let mut stmt = conn
            .prepare(
                "SELECT key, value, tags, updated_at FROM memory
                 WHERE tags LIKE ?1 ESCAPE '\\'
                 ORDER BY updated_at DESC",
            )
            .map_err(|e| format!("Failed to prepare search query: {e}"))?;

        let rows = stmt
            .query_map(params![pattern], row_to_entry)
            .map_err(|e| format!("Query failed: {e}"))?;

        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Row collect error: {e}"))
    }

    /// Return every entry in the database, ordered by last-updated descending.
    pub fn list_all(&self) -> Result<Vec<MemoryEntry>, String> {
        let conn = self.conn.lock().map_err(|e| format!("DB lock poisoned: {e}"))?;
        let mut stmt = conn
            .prepare(
                "SELECT key, value, tags, updated_at FROM memory ORDER BY updated_at DESC",
            )
            .map_err(|e| format!("Failed to prepare list query: {e}"))?;

        let rows = stmt
            .query_map([], row_to_entry)
            .map_err(|e| format!("Query failed: {e}"))?;

        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Row collect error: {e}"))
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Data types
// ─────────────────────────────────────────────────────────────────────────────

/// A single memory entry returned by reads.
#[derive(Debug, serde::Serialize)]
pub struct MemoryEntry {
    pub key:        String,
    pub value:      String,
    pub tags:       Vec<String>,
    pub updated_at: String,
}

// ─────────────────────────────────────────────────────────────────────────────
// Helpers
// ─────────────────────────────────────────────────────────────────────────────

fn row_to_entry(row: &rusqlite::Row<'_>) -> rusqlite::Result<MemoryEntry> {
    let key:        String = row.get(0)?;
    let value:      String = row.get(1)?;
    let tags_json:  String = row.get(2)?;
    let updated_at: String = row.get(3)?;

    let tags: Vec<String> = serde_json::from_str(&tags_json).unwrap_or_default();

    Ok(MemoryEntry { key, value, tags, updated_at })
}
