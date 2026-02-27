//! `cortex_mesh_refresh_map` — prune stale entries and re-scan the workspace.
//!
//! Two-phase operation:
//! 1. **Prune** — iterate every path in `known_projects`; delete rows whose
//!    directories no longer exist on disk.
//! 2. **Scan** — run a fresh `cortex_mesh_discover` over `base_dir` (defaults
//!    to the parent of the current working directory) and upsert every found
//!    project with `is_manual = false`.  Manual entries keep their flag.

use serde_json::{json, Value};
use std::path::Path;

pub fn run(args: &Value) -> Result<String, String> {
    let pool = cortex_db::SqlitePool::open_default()
        .map_err(|e| format!("Failed to open DB: {e}"))?;
    cortex_db::migrate::run_migrations(&pool)
        .map_err(|e| format!("Migration failed: {e}"))?;

    // ── Phase 1: prune missing paths ──────────────────────────────────────
    let all_paths = cortex_db::project_store::list_paths(&pool)
        .map_err(|e| format!("Failed to list projects: {e}"))?;

    let mut removed: Vec<String> = Vec::new();
    for path in &all_paths {
        if !Path::new(path).is_dir() {
            cortex_db::project_store::delete(&pool, path)
                .map_err(|e| format!("Failed to prune {path}: {e}"))?;
            removed.push(path.clone());
        }
    }

    // ── Phase 2: fresh discover + upsert ─────────────────────────────────
    let base = args["base_dir"]
        .as_str()
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::current_dir()
                .ok()
                .and_then(|p| p.parent().map(|pp| pp.to_path_buf()))
        })
        .unwrap_or_else(|| std::path::PathBuf::from("."));

    let max_depth = args["max_depth"].as_u64().unwrap_or(3);

    let discover_args = json!({
        "base_dir":  base.to_string_lossy(),
        "max_depth": max_depth,
    });

    let json_str = super::discover::run(&discover_args)
        .map_err(|e| format!("Discover scan failed: {e}"))?;

    let discovered: Value = serde_json::from_str(&json_str)
        .map_err(|e| format!("Failed to parse discover result: {e}"))?;

    let mut upserted: Vec<String> = Vec::new();
    if let Some(projects) = discovered["projects"].as_array() {
        for proj in projects {
            let path = proj["path"].as_str().unwrap_or("");
            let name = proj["project_name"].as_str().unwrap_or("");
            if !path.is_empty() {
                cortex_db::project_store::upsert(&pool, path, name, false)
                    .map_err(|e| format!("DB upsert failed for {path}: {e}"))?;
                upserted.push(path.to_string());
            }
        }
    }

    serde_json::to_string_pretty(&json!({
        "status":          "refreshed",
        "pruned":          removed,
        "scanned_base":    base.to_string_lossy(),
        "upserted":        upserted,
    }))
    .map_err(|e| format!("JSON error: {e}"))
}
