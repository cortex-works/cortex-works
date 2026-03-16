//! # cortex-act — library surface
//!
//! Exposes the full `act` module tree so `cortex-mcp` (and tests) can call
//! `cortex_act::act::dispatch::execute_single(name, args, workspace_roots, workspace_names)` directly without
//! going through the stdio MCP loop.
//!
//! The standalone binary (`src/main.rs`) is still available via
//! `cargo run -p cortex-act --features standalone`.

pub mod act;

use serde::{Deserialize, Serialize};
use std::sync::{Arc, OnceLock};

/// Public parameter model for shell execution requests.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ShellExecParams {
    pub command: Option<String>,
    pub cwd: Option<String>,
    pub timeout_secs: Option<u64>,
    pub run_diagnostics: Option<bool>,
    pub problem_matcher: Option<String>,
}

// ─── Tombstone / re-index bridge ──────────────────────────────────────────────
//
// cortex-mcp registers these two callbacks at startup so that cortex_fs_manage
// can notify cortex-sync immediately after a file delete / rename without
// cortex-act needing a direct compile-time dependency on cortex-sync.

type FsCallback = Arc<dyn Fn(String, String) + Send + Sync + 'static>;

static TOMBSTONE_CB:   OnceLock<FsCallback> = OnceLock::new();
static INDEX_MOD_CB:   OnceLock<FsCallback> = OnceLock::new();

/// Register the callback that purges a deleted/renamed file from the Vector DB.
/// Called once by cortex-mcp on startup.
pub fn set_tombstone_callback(cb: FsCallback) {
    let _ = TOMBSTONE_CB.set(cb);
}

/// Register the callback that queues a new/renamed file for (re-)indexing.
/// Called once by cortex-mcp on startup.
pub fn set_index_modified_callback(cb: FsCallback) {
    let _ = INDEX_MOD_CB.set(cb);
}

/// Fire the tombstone callback (silently no-op if not registered).
#[inline]
pub fn fire_tombstone(project_path: String, file_path: String) {
    if let Some(cb) = TOMBSTONE_CB.get() {
        cb(project_path, file_path);
    }
}

/// Fire the index-modified callback (silently no-op if not registered).
#[inline]
pub fn fire_index_modified(project_path: String, file_path: String) {
    if let Some(cb) = INDEX_MOD_CB.get() {
        cb(project_path, file_path);
    }
}
