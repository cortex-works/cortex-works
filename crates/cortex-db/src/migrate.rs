//! Schema migration helpers.
//!
//! Apply `CREATE TABLE IF NOT EXISTS` migrations in order so every crate that
//! calls `cortex-db` starts from a consistent, up-to-date schema.

use anyhow::Result;
use crate::SqlitePool;

/// Run all pending schema migrations on the given pool.
pub fn run_migrations(pool: &SqlitePool) -> Result<()> {
    pool.conn.execute_batch(MIGRATIONS)?;
    Ok(())
}

/// All DDL migrations as a single idempotent SQL batch.
///
/// v2 layout for `memory_entries`:
/// - `id`           — UUID primary key (from MemoryEntry.id)
/// - `session_id`   — groups entries from one daemon session
/// - `project_path` — absolute workspace path
/// - `ts`           — RFC3339 timestamp for ordering
/// - `data`         — full JSON serialisation of the MemoryEntry (schema-agnostic)
const MIGRATIONS: &str = r#"
CREATE TABLE IF NOT EXISTS known_projects (
    path            TEXT PRIMARY KEY,
    name            TEXT    NOT NULL DEFAULT '',
    is_manual       INTEGER NOT NULL DEFAULT 0,
    last_scanned_at TEXT    NOT NULL DEFAULT (datetime('now'))
);

CREATE INDEX IF NOT EXISTS idx_projects_name ON known_projects (name);

CREATE TABLE IF NOT EXISTS memory_entries (
    id           TEXT PRIMARY KEY,
    session_id   TEXT NOT NULL DEFAULT '',
    project_path TEXT NOT NULL DEFAULT '',
    ts           TEXT NOT NULL DEFAULT '',
    data         TEXT NOT NULL DEFAULT ''
);

CREATE TABLE IF NOT EXISTS agent_rules (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    scope       TEXT    NOT NULL,
    rule        TEXT    NOT NULL,
    created_at  TEXT    NOT NULL DEFAULT (datetime('now'))
);

CREATE INDEX IF NOT EXISTS idx_memory_session ON memory_entries (session_id);
CREATE INDEX IF NOT EXISTS idx_memory_ts      ON memory_entries (ts);
CREATE INDEX IF NOT EXISTS idx_memory_project ON memory_entries (project_path);
"#;
