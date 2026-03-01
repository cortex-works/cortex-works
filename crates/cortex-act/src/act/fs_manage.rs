//! cortex_fs_manage — safe Rust-native file-system operations.
//!
//! Every operation is implemented with `std::fs` (no shell subprocess) and
//! automatically fires a tombstone event to cortex-sync so the Vector DB
//! stays consistent without manual intervention.
//!
//! ## Supported actions
//! | action   | required params         | effect                                   |
//! |----------|-------------------------|------------------------------------------|
//! | `delete` | `path`                  | Remove file or directory; tombstone DB.  |
//! | `rename` | `path`, `new_path`      | Rename in-place; tombstone old, index new. |
//! | `move`   | `path`, `new_path`      | Same as rename (alias).                  |
//! | `copy`   | `path`, `new_path`      | Duplicate; queue index of destination.   |

use anyhow::{Context, Result};
use serde_json::Value;

/// Entry point called by `dispatch.rs`.
pub fn run(args: &Value) -> Result<String> {
    let action = args
        .get("action")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("'action' required (delete | rename | move | copy)"))?;

    match action {
        "delete" => handle_delete(args),
        "rename" | "move" => handle_rename(args),
        "copy" => handle_copy(args),
        other => Err(anyhow::anyhow!(
            "Unknown action '{}'. Supported: delete, rename, move, copy",
            other
        )),
    }
}

// ── delete ────────────────────────────────────────────────────────────────────

fn handle_delete(args: &Value) -> Result<String> {
    let path_str = args
        .get("path")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("'path' required for delete"))?;

    let path = std::path::Path::new(path_str);
    if !path.exists() {
        return Err(anyhow::anyhow!("Path does not exist: {}", path_str));
    }

    if path.is_dir() {
        std::fs::remove_dir_all(path)
            .with_context(|| format!("Failed to remove directory '{}'", path_str))?;
        tracing::info!("[fs_manage] Removed directory: {}", path_str);
    } else {
        std::fs::remove_file(path)
            .with_context(|| format!("Failed to delete '{}'", path_str))?;
        tracing::info!("[fs_manage] Deleted file: {}", path_str);
    }

    // Tombstone: purge all code_nodes rows for this path from the Vector DB.
    let project = find_project_root(path);
    crate::fire_tombstone(project, path_str.to_string());

    Ok(format!("Deleted: `{}`", path_str))
}

// ── rename / move ─────────────────────────────────────────────────────────────

fn handle_rename(args: &Value) -> Result<String> {
    let src_str = args
        .get("path")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("'path' (source) required for rename/move"))?;

    let dst_str = args
        .get("new_path")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("'new_path' (destination) required for rename/move"))?;

    let src = std::path::Path::new(src_str);
    let dst = std::path::Path::new(dst_str);

    if !src.exists() {
        return Err(anyhow::anyhow!("Source does not exist: {}", src_str));
    }

    // Auto-create destination parent directories if they don't exist.
    if let Some(parent) = dst.parent() {
        if !parent.as_os_str().is_empty() && !parent.exists() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("Cannot create parent dir '{}'", parent.display()))?;
        }
    }

    std::fs::rename(src, dst)
        .with_context(|| format!("Failed to rename '{}' → '{}'", src_str, dst_str))?;
    tracing::info!("[fs_manage] Renamed: '{}' → '{}'", src_str, dst_str);

    // Tombstone the old path, then queue index of the new path.
    let project = find_project_root(src);
    crate::fire_tombstone(project.clone(), src_str.to_string());
    crate::fire_index_modified(project, dst_str.to_string());

    Ok(format!("Renamed: `{}` → `{}`", src_str, dst_str))
}

// ── copy ──────────────────────────────────────────────────────────────────────

fn handle_copy(args: &Value) -> Result<String> {
    let src_str = args
        .get("path")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("'path' (source) required for copy"))?;

    let dst_str = args
        .get("new_path")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("'new_path' (destination) required for copy"))?;

    let src = std::path::Path::new(src_str);
    let dst = std::path::Path::new(dst_str);

    if !src.exists() {
        return Err(anyhow::anyhow!("Source does not exist: {}", src_str));
    }

    if let Some(parent) = dst.parent() {
        if !parent.as_os_str().is_empty() && !parent.exists() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("Cannot create parent dir '{}'", parent.display()))?;
        }
    }

    std::fs::copy(src, dst)
        .with_context(|| format!("Failed to copy '{}' → '{}'", src_str, dst_str))?;
    tracing::info!("[fs_manage] Copied: '{}' → '{}'", src_str, dst_str);

    // Queue index of the new copy so it appears in the Vector DB.
    let project = find_project_root(src);
    crate::fire_index_modified(project, dst_str.to_string());

    Ok(format!("Copied: `{}` → `{}`", src_str, dst_str))
}

// ── Helper: project root detection ───────────────────────────────────────────

/// Walk upward from `path` to find the first directory containing `.git` or
/// `.cortexast.json`.  Falls back to the file's parent directory.
fn find_project_root(path: &std::path::Path) -> String {
    let mut dir = if path.is_file() || !path.exists() {
        match path.parent() {
            Some(p) => p.to_path_buf(),
            None => return String::new(),
        }
    } else {
        path.to_path_buf()
    };

    loop {
        if dir.join(".git").exists() || dir.join(".cortexast.json").exists() {
            return dir.to_string_lossy().to_string();
        }
        if !dir.pop() {
            // No marker found — fall back to direct parent.
            return path
                .parent()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default();
        }
    }
}
