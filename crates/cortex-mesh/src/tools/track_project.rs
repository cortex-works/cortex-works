//! `cortex_mesh_track_project` — manually register an external project path.
//!
//! Reads `Cargo.toml` (or `package.json`) at the given directory to derive the
//! project name, then upserts it into `cortex-db` with `is_manual = true`.
//! Manual entries are **sticky**: a subsequent background scan will never
//! downgrade `is_manual` back to `false`.

use serde_json::{json, Value};
use std::path::Path;

pub fn run(args: &Value) -> Result<String, String> {
    let path_str = args["path"]
        .as_str()
        .ok_or_else(|| "Missing required field: path".to_string())?;

    let dir = Path::new(path_str);
    if !dir.is_dir() {
        return Err(format!(
            "Path does not exist or is not a directory: {path_str}"
        ));
    }

    // Derive name from Cargo.toml → package.json → directory basename
    let name = read_project_name(dir).unwrap_or_else(|| {
        dir.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path_str.to_string())
    });

    let pool = cortex_db::SqlitePool::open_default()
        .map_err(|e| format!("Failed to open DB: {e}"))?;
    cortex_db::migrate::run_migrations(&pool)
        .map_err(|e| format!("Migration failed: {e}"))?;
    cortex_db::project_store::upsert(&pool, path_str, &name, true)
        .map_err(|e| format!("DB upsert failed: {e}"))?;

    serde_json::to_string_pretty(&json!({
        "status":    "tracked",
        "path":      path_str,
        "name":      name,
        "is_manual": true,
    }))
    .map_err(|e| format!("JSON error: {e}"))
}

/// Try to read the project name from a `Cargo.toml` or `package.json` at `dir`.
fn read_project_name(dir: &Path) -> Option<String> {
    // Cargo workspace or package
    let cargo = dir.join("Cargo.toml");
    if cargo.is_file() {
        let content = std::fs::read_to_string(&cargo).ok()?;
        let table: toml::Value = toml::from_str(&content).ok()?;
        // Prefer [package].name; for workspaces fall back to dir name
        return table
            .get("package")
            .and_then(|p| p.get("name"))
            .and_then(|n| n.as_str())
            .map(|s| s.to_string());
    }
    // Node.js / JS / TS project
    let pkg = dir.join("package.json");
    if pkg.is_file() {
        let content = std::fs::read_to_string(&pkg).ok()?;
        let val: serde_json::Value = serde_json::from_str(&content).ok()?;
        return val
            .get("name")
            .and_then(|n| n.as_str())
            .map(|s| s.to_string());
    }
    None
}
