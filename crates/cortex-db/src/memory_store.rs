//! # cortex-db — MemoryEntry SQLite store
//!
//! Schema-agnostic persistence layer for `MemoryEntry` records.
//!
//! The `data` column holds the full JSON serialisation so this module
//! stays independent of the `cortex_sync::schema::MemoryEntry` type —
//! no circular dependency.
//!
//! ## Usage (from cortex-sync)
//! ```no_run
//! use cortex_db::{SqlitePool, memory_store};
//!
//! let pool = SqlitePool::open_default().unwrap();
//! cortex_db::migrate::run_migrations(&pool).unwrap();
//!
//! memory_store::insert_raw(&pool, "uuid-here", "session-uuid", "/my/project",
//!                          "2026-02-27T00:00:00Z", r#"{"id":"...","intent":"..."}"#).unwrap();
//! let rows = memory_store::load_all_json(&pool).unwrap();
//! ```

use anyhow::Result;
use rusqlite::{self, params};

use crate::SqlitePool;

// ─── Write ────────────────────────────────────────────────────────────────────

/// Insert a fully-serialised `MemoryEntry` JSON line into the database.
///
/// Uses `INSERT OR IGNORE` so duplicate IDs are silently skipped — callers
/// can retry without producing duplicates.
pub fn insert_raw(
    pool: &SqlitePool,
    id: &str,
    session_id: &str,
    project_path: &str,
    ts: &str,
    data: &str,
) -> Result<()> {
    pool.conn.execute(
        "INSERT OR IGNORE INTO memory_entries (id, session_id, project_path, ts, data)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![id, session_id, project_path, ts, data],
    )?;
    Ok(())
}

// ─── Read ─────────────────────────────────────────────────────────────────────

/// Load every entry as a raw JSON string, ordered by timestamp ascending.
///
/// The caller (e.g. cortex-ast memory retriever) can deserialise each string
/// into its own `MemoryEntry` type.
pub fn load_all_json(pool: &SqlitePool) -> Result<Vec<String>> {
    let mut stmt = pool
        .conn
        .prepare("SELECT data FROM memory_entries ORDER BY ts ASC")?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

/// Load entries for a specific project path, ordered by timestamp ascending.
pub fn load_by_project(pool: &SqlitePool, project_path: &str) -> Result<Vec<String>> {
    let mut stmt = pool.conn.prepare(
        "SELECT data FROM memory_entries WHERE project_path = ?1 ORDER BY ts ASC",
    )?;
    let rows = stmt.query_map(params![project_path], |row| row.get::<_, String>(0))?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

/// Return the raw JSON for a single entry by UUID, or `None` if not found.
pub fn get_by_id(pool: &SqlitePool, id: &str) -> Result<Option<String>> {
    let mut stmt = pool
        .conn
        .prepare("SELECT data FROM memory_entries WHERE id = ?1")?;
    let result = stmt.query_row(params![id], |row| row.get::<_, String>(0));
    match result {
        Ok(s) => Ok(Some(s)),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Return the total number of entries stored.
pub fn count(pool: &SqlitePool) -> Result<i64> {
    let n: i64 =
        pool.conn
            .query_row("SELECT COUNT(*) FROM memory_entries", [], |row| row.get(0))?;
    Ok(n)
}

// ─── Mutations ────────────────────────────────────────────────────────────────

/// Delete an entry by its UUID string.  Returns `true` if a row was removed.
pub fn delete_by_id(pool: &SqlitePool, id: &str) -> Result<bool> {
    let n = pool.conn.execute(
        "DELETE FROM memory_entries WHERE id = ?1",
        params![id],
    )?;
    Ok(n > 0)
}

/// Delete all entries whose `project_path` column equals `path`.
/// Returns the number of rows removed.
pub fn delete_by_project(pool: &SqlitePool, path: &str) -> Result<usize> {
    let n = pool.conn.execute(
        "DELETE FROM memory_entries WHERE project_path = ?1",
        params![path],
    )?;
    Ok(n)
}

/// Delete every row in `memory_entries`.
pub fn delete_all(pool: &SqlitePool) -> Result<()> {
    pool.conn.execute("DELETE FROM memory_entries", [])?;
    Ok(())
}

/// Replace the `data` JSON blob for entry `id`.
/// Returns `true` when the row was found and updated; `false` when not found.
pub fn update_data(pool: &SqlitePool, id: &str, new_data: &str) -> Result<bool> {
    let n = pool.conn.execute(
        "UPDATE memory_entries SET data = ?1 WHERE id = ?2",
        params![new_data, id],
    )?;
    Ok(n > 0)
}

/// Insert or replace a fully-serialised entry.
///
/// Unlike [`insert_raw`] (which uses `INSERT OR IGNORE`), this overwrites an
/// existing row with the same `id`.  Used by `rewrite_lines` when rebuilding
/// the table from an edited set of JSON lines.
pub fn upsert_raw(
    pool: &SqlitePool,
    id: &str,
    session_id: &str,
    project_path: &str,
    ts: &str,
    data: &str,
) -> Result<()> {
    pool.conn.execute(
        "INSERT OR REPLACE INTO memory_entries (id, session_id, project_path, ts, data)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![id, session_id, project_path, ts, data],
    )?;
    Ok(())
}

// ─── Tests ────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::migrate;
    use rusqlite::Connection;

    fn in_memory_pool() -> SqlitePool {
        let conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        let pool = SqlitePool { conn };
        migrate::run_migrations(&pool).unwrap();
        pool
    }

    #[test]
    fn round_trip_raw() {
        let pool = in_memory_pool();
        let data = r#"{"id":"abc","intent":"test","decision":"done"}"#;
        insert_raw(&pool, "abc", "sess1", "/project", "2026-01-01T00:00:00Z", data).unwrap();

        let rows = load_all_json(&pool).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0], data);
    }

    #[test]
    fn or_ignore_prevents_dupe() {
        let pool = in_memory_pool();
        insert_raw(&pool, "dup", "s", "/p", "2026-01-01T00:00:00Z", "{}").unwrap();
        insert_raw(&pool, "dup", "s", "/p", "2026-01-01T00:00:00Z", "{}").unwrap(); // should not error
        assert_eq!(count(&pool).unwrap(), 1);
    }

    #[test]
    fn filter_by_project() {
        let pool = in_memory_pool();
        insert_raw(&pool, "a1", "s", "/alpha", "2026-01-01T00:00:00Z", r#"{"id":"a1"}"#).unwrap();
        insert_raw(&pool, "b1", "s", "/beta",  "2026-01-02T00:00:00Z", r#"{"id":"b1"}"#).unwrap();

        let alpha = load_by_project(&pool, "/alpha").unwrap();
        assert_eq!(alpha.len(), 1);
        assert!(alpha[0].contains("a1"));
    }
}
