//! SQLite connection pool backed by `rusqlite` (bundled, no system dep).

use anyhow::Result;
use dirs::home_dir;
use rusqlite::Connection;
use std::path::PathBuf;

/// Thin wrapper around a `rusqlite::Connection`.
///
/// In the future this will grow into a proper pool (e.g. r2d2 + rusqlite).
/// For now, every caller opens a dedicated connection to the same file so
/// cross-crate wiring is established without introducing extra deps.
pub struct SqlitePool {
    pub conn: Connection,
}

impl SqlitePool {
    /// Open (or create) the default Cortex-Works SQLite database at
    /// `~/.cortexast/data/cortex.db`.
    pub fn open_default() -> Result<Self> {
        let path = db_path("cortex.db");
        std::fs::create_dir_all(path.parent().unwrap())?;
        let conn = Connection::open(&path)?;
        apply_pragmas(&conn)?;
        Ok(Self { conn })
    }

    /// Open a named database file under `~/.cortexast/data/`.
    pub fn open(name: &str) -> Result<Self> {
        let path = db_path(name);
        std::fs::create_dir_all(path.parent().unwrap())?;
        let conn = Connection::open(&path)?;
        apply_pragmas(&conn)?;
        Ok(Self { conn })
    }
}

/// Apply a consistent set of PRAGMAs to every connection opened by this crate.
///
/// | PRAGMA          | Value   | Reason                                              |
/// |-----------------|---------|-----------------------------------------------------|
/// | journal_mode    | WAL     | Enables concurrent readers + single writer; no     |
/// |                 |         | shared-cache lock on reads.                         |
/// | busy_timeout    | 5000 ms | Writer blocks ≤5 s instead of returning             |
/// |                 |         | SQLITE_BUSY immediately.  Covers the worst case of  |
/// |                 |         | cortex-sync (chat history flush) racing with        |
/// |                 |         | cortex_mesh_refresh_map (project upserts).          |
/// | synchronous     | NORMAL  | Safe with WAL; skips fsync on every page write      |
/// |                 |         | (full sync still happens at each WAL checkpoint).   |
/// | foreign_keys    | ON      | Enforce referential integrity on every connection.  |
/// | cache_size      | -8000   | 8 MB per-connection page cache (negative = kibibytes)|
fn apply_pragmas(conn: &Connection) -> Result<()> {
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "busy_timeout",  5_000_i32)?;
    conn.pragma_update(None, "synchronous",  "NORMAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.pragma_update(None, "cache_size",   -8_000_i32)?;
    Ok(())
}

fn db_path(filename: &str) -> PathBuf {
    home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".cortexast")
        .join("data")
        .join(filename)
}
