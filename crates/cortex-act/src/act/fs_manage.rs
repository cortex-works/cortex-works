//! cortex_fs_manage — unified physical file-system tool.
//!
//! Single entry-point for ALL file-system mutations. Fires Vector DB
//! tombstone/re-index events so cortex-sync stays consistent.
//!
//! ## Supported actions
//! | action   | required params              | effect                                    |
//! |----------|------------------------------|-------------------------------------------|
//! | `write`  | `paths[0]`, `content`        | Create/overwrite file; auto-creates dirs. |
//! | `patch`  | `paths[0]`, `type`, `target`, `action` | Key-value patch (.env / .ini / kv). |
//! | `mkdir`  | `paths[]`                    | Create directory tree(s) (like mkdir -p). |
//! | `delete` | `paths[]`                    | Remove file/dir(s); tombstone each path.  |
//! | `rename` | `paths[0]`, `paths[1]`       | Rename in-place; tombstone old, index new.|
//! | `move`   | `paths[0]`, `paths[1]`       | Same as rename (can cross directories).   |
//! | `copy`   | `paths[0]`, `paths[1]`       | Duplicate; queue index of destination.    |
//!
//! Backward compatibility: legacy `path` + `new_path` is still accepted.

use anyhow::{Context, Result};
use serde_json::Value;

fn extract_paths(args: &Value) -> Vec<String> {
    let mut out = Vec::new();

    if let Some(arr) = args.get("paths").and_then(|v| v.as_array()) {
        for item in arr {
            if let Some(path) = item.as_str() {
                if !path.trim().is_empty() {
                    out.push(path.to_string());
                }
            }
        }
    }

    if out.is_empty() {
        if let Some(path) = args.get("path").and_then(|v| v.as_str()) {
            if !path.trim().is_empty() {
                out.push(path.to_string());
            }
        }
    }

    out
}

fn require_primary_path(args: &Value, action: &str) -> Result<String> {
    extract_paths(args)
        .into_iter()
        .next()
        .ok_or_else(|| anyhow::anyhow!("'paths' required for {action} (for single-file ops, use paths[0])"))
}

fn require_src_dst_paths(args: &Value, action: &str) -> Result<(String, String)> {
    let paths = extract_paths(args);
    if paths.len() >= 2 {
        return Ok((paths[0].clone(), paths[1].clone()));
    }

    let src = args
        .get("path")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("'{action}' requires paths[0] and paths[1] (or legacy path/new_path)"))?;

    let dst = args
        .get("new_path")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("'{action}' requires paths[0] and paths[1] (or legacy path/new_path)"))?;

    Ok((src.to_string(), dst.to_string()))
}

/// Entry point called by `dispatch.rs`.
pub fn run(args: &Value) -> Result<String> {
    let action = args
        .get("action")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("'action' required (write | patch | mkdir | delete | rename | move | copy)"))?;

    match action {
        "write"          => handle_write(args),
        "patch"          => handle_patch(args),
        "mkdir"          => handle_mkdir(args),
        "delete"         => handle_delete(args),
        "rename" | "move" => handle_rename(args),
        "copy"           => handle_copy(args),
        other => Err(anyhow::anyhow!(
            "Unknown action '{}'. Supported: write, patch, mkdir, delete, rename, move, copy",
            other
        )),
    }
}

// ── write ─────────────────────────────────────────────────────────────────────

fn handle_write(args: &Value) -> Result<String> {
    let path_str = require_primary_path(args, "write")?;

    let content = args
        .get("content")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("'content' required for write"))?;

    let path = std::path::Path::new(&path_str);
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() && !parent.exists() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("Cannot create parent dir '{}'", parent.display()))?;
        }
    }
    std::fs::write(path, content)
        .with_context(|| format!("Failed to write '{}'", path_str))?;

    tracing::info!("[fs_manage] Wrote {} bytes to: {}", content.len(), path_str);

    // Queue index of the new/updated file.
    let project = find_project_root(path);
    crate::fire_index_modified(project, path_str.clone());

    Ok(format!("Written {} bytes to `{}`", content.len(), path_str))
}

// ── patch (.env / .ini / kv) ─────────────────────────────────────────────────

fn handle_patch(args: &Value) -> Result<String> {
    let file = require_primary_path(args, "patch")?;

    let patch_type = args
        .get("type")
        .and_then(|v| v.as_str())
        .unwrap_or("env");

    let action = args
        .get("action")
        .and_then(|v| v.as_str())
        .unwrap_or("set");

    let target = args
        .get("target")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("'target' (key name) required for patch"))?;

    let value_as_string: Option<String> = args.get("value").map(|v| {
        if let Some(s) = v.as_str() {
            s.to_string()
        } else if let Some(n) = v.as_i64() {
            n.to_string()
        } else if let Some(n) = v.as_f64() {
            n.to_string()
        } else if let Some(b) = v.as_bool() {
            b.to_string()
        } else {
            v.to_string()
        }
    });

    match patch_type {
        "env" | "ini" | "kv" => {
            crate::act::env_patcher::patch_env(&file, action, target, value_as_string.as_deref())
                .map_err(|e| anyhow::anyhow!("patch({patch_type}) failed: {}", e))
        }
        other => Err(anyhow::anyhow!(
            "Unknown patch type: '{}'. Use: env | ini | kv",
            other
        )),
    }
}

// ── mkdir ─────────────────────────────────────────────────────────────────────

fn handle_mkdir(args: &Value) -> Result<String> {
    let paths = extract_paths(args);
    if paths.is_empty() {
        return Err(anyhow::anyhow!("'paths' required for mkdir"));
    }

    for path_str in &paths {
        std::fs::create_dir_all(path_str)
            .with_context(|| format!("Failed to create directory '{}'", path_str))?;
        tracing::info!("[fs_manage] Created directory: {}", path_str);
    }

    Ok(format!("Created {} directorie(s)", paths.len()))
}

// ── delete ────────────────────────────────────────────────────────────────────

fn handle_delete(args: &Value) -> Result<String> {
    let paths = extract_paths(args);
    if paths.is_empty() {
        return Err(anyhow::anyhow!("'paths' required for delete"));
    }

    let mut deleted = 0usize;
    let mut errors: Vec<String> = Vec::new();

    for path_str in &paths {
        let path = std::path::Path::new(path_str);
        if !path.exists() {
            errors.push(format!("Path does not exist: {}", path_str));
            continue;
        }

        let was_dir = path.is_dir();

        let remove_result = if was_dir {
            std::fs::remove_dir_all(path)
                .with_context(|| format!("Failed to remove directory '{}'", path_str))
        } else {
            std::fs::remove_file(path)
                .with_context(|| format!("Failed to delete '{}'", path_str))
        };

        match remove_result {
            Ok(_) => {
                if was_dir {
                    tracing::info!("[fs_manage] Removed directory: {}", path_str);
                } else {
                    tracing::info!("[fs_manage] Deleted file: {}", path_str);
                }
                let project = find_project_root(path);
                crate::fire_tombstone(project, path_str.to_string());
                deleted += 1;
            }
            Err(e) => errors.push(e.to_string()),
        }
    }

    if !errors.is_empty() {
        return Err(anyhow::anyhow!(
            "Deleted {} path(s), but {} failed: {}",
            deleted,
            errors.len(),
            errors.join(" | ")
        ));
    }

    Ok(format!("Deleted {} path(s)", deleted))
}

// ── rename / move ─────────────────────────────────────────────────────────────

fn handle_rename(args: &Value) -> Result<String> {
    let (src_str, dst_str) = require_src_dst_paths(args, "rename/move")?;

    let src = std::path::Path::new(&src_str);
    let dst = std::path::Path::new(&dst_str);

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
    crate::fire_tombstone(project.clone(), src_str.clone());
    crate::fire_index_modified(project, dst_str.clone());

    Ok(format!("Renamed: `{}` → `{}`", src_str, dst_str))
}

// ── copy ──────────────────────────────────────────────────────────────────────

fn handle_copy(args: &Value) -> Result<String> {
    let (src_str, dst_str) = require_src_dst_paths(args, "copy")?;

    let src = std::path::Path::new(&src_str);
    let dst = std::path::Path::new(&dst_str);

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
    crate::fire_index_modified(project, dst_str.clone());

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
