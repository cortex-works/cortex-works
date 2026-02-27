/// `cortex_mesh_discover` — scan a base directory (up to `max_depth`) for git
/// repositories that also contain a project manifest (`Cargo.toml`, `package.json`,
/// or a Python indicator) and return their names, paths, and project kind.
use serde_json::{json, Value};
use std::path::Path;

pub fn run(args: &Value) -> Result<String, String> {
    let base_dir = args["base_dir"]
        .as_str()
        .ok_or_else(|| "Missing required field: base_dir".to_string())?;

    let max_depth = args["max_depth"]
        .as_u64()
        .unwrap_or(3)
        .min(5) as usize;

    let base = Path::new(base_dir);
    if !base.exists() {
        return Err(format!("Directory not found: {base_dir}"));
    }
    if !base.is_dir() {
        return Err(format!("Not a directory: {base_dir}"));
    }

    let mut projects: Vec<Value> = Vec::new();
    scan_dir(base, 0, max_depth, &mut projects);

    // Sort by project name for deterministic output
    projects.sort_by(|a, b| {
        a["project_name"]
            .as_str()
            .unwrap_or("")
            .cmp(b["project_name"].as_str().unwrap_or(""))
    });

    let result = json!({
        "base_dir":   base_dir,
        "max_depth":  max_depth,
        "count":      projects.len(),
        "projects":   projects
    });

    serde_json::to_string_pretty(&result)
        .map_err(|e| format!("JSON serialization failed: {e}"))
}

/// Python project indicators (any one of these files marks a Python repo).
const PYTHON_MARKERS: &[&str] = &[
    "pyproject.toml",
    "setup.py",
    "setup.cfg",
    "requirements.txt",
    "main.py",
];

/// Recursively walk `dir`.  When a directory contains `.git/` and at least one
/// project manifest (Cargo.toml / package.json / python marker) it is a project
/// root — we record it and stop descending (nested git repos are independent).
fn scan_dir(dir: &Path, depth: usize, max_depth: usize, out: &mut Vec<Value>) {
    if depth > max_depth {
        return;
    }

    let has_git    = dir.join(".git").is_dir();
    let cargo_path = dir.join("Cargo.toml");
    let pkg_path   = dir.join("package.json");
    let has_cargo  = cargo_path.is_file();
    let has_node   = pkg_path.is_file();
    let has_python = PYTHON_MARKERS.iter().any(|m| dir.join(m).is_file());

    if has_git && (has_cargo || has_node || has_python) {
        let kind = if has_cargo { "rust" } else if has_node { "node" } else { "python" };

        let name = if has_cargo {
            parse_cargo_name(&cargo_path)
        } else if has_node {
            parse_node_name(&pkg_path)
        } else {
            None
        }
        .unwrap_or_else(|| dir_name(dir));

        let mut entry = json!({
            "project_name": name,
            "path":         dir.to_string_lossy(),
            "kind":         kind,
        });

        // Best-effort: workspace members for Rust workspace roots
        if has_cargo {
            let workspace_members = parse_workspace_members(&cargo_path);
            if !workspace_members.is_empty() {
                entry["workspace_members"] = json!(workspace_members);
            }
        }

        out.push(entry);
        // Do not descend further — nested git repos handled at their own depth
        return;
    }

    // Recurse into sub-directories (skip hidden dirs and common noise folders)
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut children: Vec<_> = entries.flatten().collect();
    children.sort_by_key(|e| e.file_name()); // deterministic order

    for entry in children {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let fname = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("");

        // Skip irrelevant directories
        if SKIP_DIRS.contains(&fname) || fname.starts_with('.') {
            continue;
        }

        scan_dir(&path, depth + 1, max_depth, out);
    }
}

const SKIP_DIRS: &[&str] = &[
    "target", "node_modules", ".git", "dist", "build", "out",
    "__pycache__", ".venv", "venv", ".cargo", ".rustup",
];

/// Pull `name` from a `package.json` (Node.js projects).
fn parse_node_name(pkg_path: &Path) -> Option<String> {
    let content = std::fs::read_to_string(pkg_path).ok()?;
    let val: serde_json::Value = serde_json::from_str(&content).ok()?;
    val.get("name")?.as_str().map(|s| s.to_string())
}

/// Pull `package.name` from a `Cargo.toml`.
fn parse_cargo_name(cargo_path: &Path) -> Option<String> {
    let content = std::fs::read_to_string(cargo_path).ok()?;
    let table: toml::Value = toml::from_str(&content).ok()?;
    table
        .get("package")?
        .get("name")?
        .as_str()
        .map(|s| s.to_string())
}

/// Pull `workspace.members` list (if the Cargo.toml is a workspace root).
fn parse_workspace_members(cargo_path: &Path) -> Vec<String> {
    let Ok(content) = std::fs::read_to_string(cargo_path) else { return vec![] };
    let Ok(table): Result<toml::Value, _> = toml::from_str(&content) else { return vec![] };

    table
        .get("workspace")
        .and_then(|ws| ws.get("members"))
        .and_then(|m| m.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default()
}

/// Fallback name: use the directory's filename.
fn dir_name(dir: &Path) -> String {
    dir.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| dir.to_string_lossy().into_owned())
}
