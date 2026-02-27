//! # cortex-db — known_projects store
//!
//! Persistent map of all Cortex Mesh projects — auto-discovered and manually
//! tracked — backed by the shared `cortex.db` SQLite database.
//!
//! ## Schema
//! ```sql
//! CREATE TABLE known_projects (
//!     path            TEXT PRIMARY KEY,   -- absolute directory path
//!     name            TEXT NOT NULL,      -- project/package name
//!     is_manual       INTEGER NOT NULL,   -- 1=user-tracked, 0=auto-discovered
//!     last_scanned_at TEXT NOT NULL       -- RFC3339 datetime
//! );
//! ```

use anyhow::Result;
use rusqlite::params;
use serde_json::{json, Value};

use crate::SqlitePool;

// ─── Write ────────────────────────────────────────────────────────────────────

/// Upsert a project into `known_projects`.
///
/// On conflict (same `path`), updates `name` and `last_scanned_at`.
/// `is_manual` is **sticky**: once a row is marked manual it stays manual
/// even if the same path is later discovered by the background scanner
/// (`MAX(is_manual, excluded.is_manual)` preserves the `1`).
pub fn upsert(pool: &SqlitePool, path: &str, name: &str, is_manual: bool) -> Result<()> {
    pool.conn.execute(
        "INSERT INTO known_projects (path, name, is_manual, last_scanned_at)
         VALUES (?1, ?2, ?3, datetime('now'))
         ON CONFLICT(path) DO UPDATE SET
             name            = excluded.name,
             is_manual       = MAX(is_manual, excluded.is_manual),
             last_scanned_at = excluded.last_scanned_at",
        params![path, name, is_manual as i32],
    )?;
    Ok(())
}

/// Delete a project by its absolute path.
/// Called when a path no longer exists on disk (prune step in refresh_map).
pub fn delete(pool: &SqlitePool, path: &str) -> Result<()> {
    pool.conn.execute(
        "DELETE FROM known_projects WHERE path = ?1",
        params![path],
    )?;
    Ok(())
}

// ─── Read ─────────────────────────────────────────────────────────────────────

/// Return all known projects as a structured JSON Value.
///
/// Shape:
/// ```json
/// {
///   "count": 3,
///   "projects": [
///     { "path": "/repos/foo", "name": "foo", "is_manual": false, "last_scanned_at": "..." },
///     ...
///   ]
/// }
/// ```
pub fn list_all(pool: &SqlitePool) -> Result<Value> {
    let mut stmt = pool.conn.prepare(
        "SELECT path, name, is_manual, last_scanned_at
         FROM known_projects
         ORDER BY name ASC",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(json!({
            "path":            row.get::<_, String>(0)?,
            "name":            row.get::<_, String>(1)?,
            "is_manual":       row.get::<_, i32>(2)? != 0,
            "last_scanned_at": row.get::<_, String>(3)?,
        }))
    })?;
    let mut projects: Vec<Value> = Vec::new();
    for row in rows {
        projects.push(row?);
    }
    Ok(json!({
        "count":    projects.len(),
        "projects": projects,
    }))
}

/// Return all project paths (used for iteration by `cortex_mesh_refresh_map`).
pub fn list_paths(pool: &SqlitePool) -> Result<Vec<String>> {
    let mut stmt = pool
        .conn
        .prepare("SELECT path FROM known_projects")?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}
