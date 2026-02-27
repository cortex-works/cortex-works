//! DuckDB connection pool backed by the bundled `duckdb` crate.

use anyhow::Result;
use dirs::home_dir;
use duckdb::Connection;
use std::path::PathBuf;

/// Thin wrapper around a `duckdb::Connection`.
pub struct DuckPool {
    pub conn: Connection,
}

impl DuckPool {
    /// Open (or create) the default Cortex-Works DuckDB database at
    /// `~/.cortexast/data/cortex.duckdb`.
    pub fn open_default() -> Result<Self> {
        let path = db_path("cortex.duckdb");
        std::fs::create_dir_all(path.parent().unwrap())?;
        let conn = Connection::open(&path)?;
        Ok(Self { conn })
    }

    /// Open an in-memory DuckDB instance (useful for tests and data pipelines).
    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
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
