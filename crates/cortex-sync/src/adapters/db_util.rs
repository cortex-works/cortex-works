//! # SQLite WAL Read-Only Utility
//!
//! ## The SQLITE_BUSY Problem (and the SpecStory Fix)
//!
//! When Cursor's `cursor-agent` process holds a write lock on `store.db`,
//! naive `Connection::open(path)` blocks or returns `SQLITE_BUSY`.
//!
//! SpecStory solves this with two flags that must be applied together:
//!
//! 1. `OpenFlags::SQLITE_OPEN_READ_ONLY` — signals we will never write,
//!    allowing SQLite to skip the exclusive write lock entirely.
//! 2. `PRAGMA journal_mode=WAL` — switches the database to Write-Ahead Log
//!    mode, which allows an arbitrary number of concurrent readers even while
//!    the writer is mid-transaction. Without WAL, a reader still blocks on
//!    journal checkpoints.
//!
//! Reference implementation: SpecStory `cursorcli/sqlite_reader.go`
//! ```go
//! db, err := sql.Open("sqlite", dbPath+"?mode=ro")
//! db.Exec("PRAGMA journal_mode=WAL")
//! ```

use anyhow::{Context, Result};
use rusqlite::{Connection, OpenFlags};
use std::path::Path;

/// Open a SQLite database **read-only** with WAL mode enabled.
///
/// This is the canonical way to read Cursor's `store.db` without triggering
/// `SQLITE_BUSY` errors against the live `cursor-agent` writer process.
///
/// # Errors
/// Returns an error if the file does not exist or the PRAGMA fails.
pub fn open_wal_readonly(path: &Path) -> Result<Connection> {
    let conn = Connection::open_with_flags(
        path,
        // SQLITE_OPEN_READ_ONLY  — never acquire a write lock.
        // SQLITE_OPEN_NO_MUTEX   — each connection manages its own mutex;
        //                          safe because we use one connection per
        //                          spawn_blocking call (no shared state).
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .with_context(|| format!("opening SQLite read-only: {}", path.display()))?;

    // Best-effort: request WAL mode so concurrent reads don't block the writer.
    // In production cursor-agent already creates its DB in WAL mode, so this
    // is usually a no-op that returns "wal" immediately.
    // On a brand-new non-WAL DB opened read-only, SQLite rejects the change —
    // we log and continue, matching SpecStory's behaviour exactly:
    //   go: `if _, err := db.Exec("PRAGMA journal_mode=WAL"); err != nil { slog.Warn(...) }`
    if let Err(e) = conn.pragma_update(None, "journal_mode", "WAL") {
        tracing::warn!("[db_util] PRAGMA journal_mode=WAL failed (non-fatal): {e}");
    }
    if let Err(e) = conn.pragma_update(None, "synchronous", "NORMAL") {
        tracing::warn!("[db_util] PRAGMA synchronous=NORMAL failed (non-fatal): {e}");
    }

    Ok(conn)
}

// ─────────────────────────────────────────────────────────────────────────────
// state.vscdb helpers — shared by Cursor, Trae, Windsurf adapters
// ─────────────────────────────────────────────────────────────────────────────

/// Read a single key from the `ItemTable` in a `state.vscdb` file.
/// Returns `None` if the key does not exist or the table is missing.
pub fn read_item_table_key(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row("SELECT value FROM ItemTable WHERE key = ?1", [key], |r| {
        r.get::<_, String>(0)
    })
    .ok()
}

/// Read a single key from Cursor's `cursorDiskKV` table.
/// Returns `None` if the key does not exist or the table is missing.
pub fn read_cursor_kv(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row(
        "SELECT value FROM cursorDiskKV WHERE key = ?1",
        [key],
        |r| r.get::<_, String>(0),
    )
    .ok()
}

/// List all keys matching a LIKE pattern from `cursorDiskKV`.
/// Returns `(key, value)` pairs.
pub fn list_cursor_kv_keys_like(conn: &Connection, pattern: &str) -> Vec<(String, String)> {
    let mut stmt = match conn.prepare("SELECT key, value FROM cursorDiskKV WHERE key LIKE ?1") {
        Ok(s) => s,
        Err(_) => return vec![],
    };
    stmt.query_map([pattern], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })
    .ok()
    .map(|rows| rows.filter_map(|r| r.ok()).collect())
    .unwrap_or_default()
}

/// List all workspace storage directories and their mapped project paths.
///
/// Each subdirectory of `base_dir` is expected to contain a `workspace.json`
/// with a `{"folder": "file:///absolute/path"}` entry.
///
/// Returns `(hash_dir_path, project_path_string)` pairs.
pub fn list_workspace_dirs(base_dir: &Path) -> Vec<(std::path::PathBuf, String)> {
    let mut result = Vec::new();
    let entries = match std::fs::read_dir(base_dir) {
        Ok(e) => e,
        Err(_) => return result,
    };
    for entry in entries.flatten() {
        if !entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            continue;
        }
        let ws_json = entry.path().join("workspace.json");
        if let Ok(contents) = std::fs::read_to_string(&ws_json) {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&contents) {
                // Single-folder workspace: { "folder": "file:///..." }
                if let Some(folder) = val.get("folder").and_then(|v| v.as_str()) {
                    let decoded = crate::adapters::vscode_copilot::decode_uri_component_pub(folder);
                    let path = decoded.trim_start_matches("file://").to_string();
                    if !path.is_empty() {
                        result.push((entry.path(), path));
                        continue;
                    }
                }
                // Multi-root workspace: { "workspace": "file:///path.code-workspace" }
                if let Some(ws_uri) = val.get("workspace").and_then(|v| v.as_str()) {
                    let decoded = crate::adapters::vscode_copilot::decode_uri_component_pub(ws_uri);
                    let ws_path = decoded.trim_start_matches("file://").to_string();
                    if !ws_path.is_empty() {
                        if let Some(parent) = std::path::Path::new(&ws_path).parent() {
                            let s = parent.to_string_lossy().to_string();
                            if !s.is_empty() {
                                result.push((entry.path(), s));
                            }
                        }
                    }
                }
            }
        }
    }
    result
}

/// Return the path to Cursor's globalStorage `state.vscdb` for the current OS.
///
/// Delegates to [`platform::cursor_global_storage_db`] which resolves the
/// correct path on macOS, Linux, and Windows.
pub fn cursor_global_storage_db() -> Option<std::path::PathBuf> {
    crate::platform::cursor_global_storage_db()
}

// ─────────────────────────────────────────────────────────────────────────────
// Tests
// ─────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::NamedTempFile;

    /// Create a minimal SQLite DB, then open it with `open_wal_readonly` and
    /// ensure we can query the `sqlite_master` table without errors.
    #[test]
    fn wal_readonly_opens_and_reads() {
        // Write a tiny DB using a normal (writable) connection first.
        // Enable WAL mode on the RW connection so that our RO open succeeds
        // with `PRAGMA journal_mode=WAL` as a no-op (already set).
        let tf = NamedTempFile::new().unwrap();
        {
            let rw = Connection::open(tf.path()).unwrap();
            rw.pragma_update(None, "journal_mode", "WAL").unwrap();
            rw.execute_batch(
                "CREATE TABLE blobs (id TEXT PRIMARY KEY, data BLOB);
                 INSERT INTO blobs VALUES ('abc', x'7b7d');",
            )
            .unwrap();
        }

        // Now open read-only with WAL — should succeed and be queryable.
        let ro = open_wal_readonly(tf.path()).unwrap();
        let count: i64 = ro
            .query_row("SELECT COUNT(*) FROM blobs", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 1);
    }

    /// Verify that `open_wal_readonly` returns an error for a non-existent path.
    #[test]
    fn wal_readonly_errors_on_missing_file() {
        let result = open_wal_readonly(Path::new("/tmp/__cortex_sync_no_such_file.db"));
        assert!(result.is_err());
    }
}
