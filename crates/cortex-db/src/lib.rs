//! # cortex-db
//!
//! Shared database layer for the Cortex-Works monorepo.
//!
//! Provides a single place to manage SQLite (via `rusqlite`) and DuckDB
//! connection pools, schema migrations, and common query helpers — so every
//! sibling crate (`cortex-sync`, `cortex-act`, `cortex-ast`) can share the
//! same connection pool and schema without duplication or circular deps.
//!
//! ## Quick Usage
//! ```no_run
//! use cortex_db::{SqlitePool, DuckPool};
//!
//! let sqlite = SqlitePool::open_default()?;
//! let duck   = DuckPool::open_default()?;
//! # Ok::<(), anyhow::Error>(())
//! ```

pub mod duck;
pub mod memory_store;
pub mod migrate;
pub mod project_store;
pub mod sqlite;

pub use duck::DuckPool;
pub use sqlite::SqlitePool;
