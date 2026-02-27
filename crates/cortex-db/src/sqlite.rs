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
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        Ok(Self { conn })
    }

    /// Open a named database file under `~/.cortexast/data/`.
    pub fn open(name: &str) -> Result<Self> {
        let path = db_path(name);
        std::fs::create_dir_all(path.parent().unwrap())?;
        let conn = Connection::open(&path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        Ok(Self { conn })
    }
}

fn db_path(filename: &str) -> PathBuf {
    home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".cortexast")
        .join("data")
        .join(filename)
}
