/// `cortex_mesh_discover` — scan a base directory (up to `max_depth`) for git
/// repositories that also contain a project manifest (`Cargo.toml`, `package.json`,
/// `go.mod`, Java/Kotlin build files, C/C++ build files, PHP/Ruby manifests,
/// C# solution/project files, or a Python indicator) and return names, paths,
/// and project kind.
use serde_json::{json, Value};
use std::path::Path;

pub fn run(args: &Value) -> Result<String, String> {
    let base_dir = args["base_dir"]
        .as_str()
        .ok_or_else(|| "Missing required field: base_dir".to_string())?;

    let max_depth = args["max_depth"].as_u64().unwrap_or(3).min(5) as usize;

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

    serde_json::to_string_pretty(&result).map_err(|e| format!("JSON serialization failed: {e}"))
}

/// Python project indicators (any one of these files marks a Python repo).
const PYTHON_MARKERS: &[&str] = &[
    "pyproject.toml",
    "setup.py",
    "setup.cfg",
    "requirements.txt",
    "main.py",
];

/// Java build markers (any one of these files marks a Java repo).
const JAVA_MARKERS: &[&str] = &["pom.xml", "build.gradle", "build.gradle.kts"];

/// C/C++ build markers.
const CPP_MARKERS: &[&str] = &["CMakeLists.txt", "Makefile"];

/// PHP/Ruby markers.
const PHP_MARKERS: &[&str] = &["composer.json"];
const RUBY_MARKERS: &[&str] = &["Gemfile"];

/// Recursively walk `dir`.  When a directory contains `.git/` and at least one
/// project manifest, it is a project root — we record it and stop descending
/// (nested git repos are independent).
fn scan_dir(dir: &Path, depth: usize, max_depth: usize, out: &mut Vec<Value>) {
    if depth > max_depth {
        return;
    }

    let has_git = dir.join(".git").is_dir();
    let cargo_path = dir.join("Cargo.toml");
    let pkg_path = dir.join("package.json");
    let go_mod_path = dir.join("go.mod");

    let has_cargo = cargo_path.is_file();
    let has_node = pkg_path.is_file();
    let has_go = go_mod_path.is_file();
    let has_java = JAVA_MARKERS.iter().any(|m| dir.join(m).is_file());
    let has_cpp = CPP_MARKERS.iter().any(|m| dir.join(m).is_file());
    let has_php = PHP_MARKERS.iter().any(|m| dir.join(m).is_file());
    let has_ruby = RUBY_MARKERS.iter().any(|m| dir.join(m).is_file());
    let has_csharp = has_csharp_manifest(dir);
    let has_python = PYTHON_MARKERS.iter().any(|m| dir.join(m).is_file());

    if has_git
        && (has_cargo
            || has_node
            || has_go
            || has_java
            || has_cpp
            || has_php
            || has_ruby
            || has_csharp
            || has_python)
    {
        let kind = if has_cargo {
            "rust"
        } else if has_node {
            "node"
        } else if has_go {
            "go"
        } else if has_java {
            "java"
        } else if has_cpp {
            "cpp"
        } else if has_php {
            "php"
        } else if has_ruby {
            "ruby"
        } else if has_csharp {
            "csharp"
        } else {
            "python"
        };

        let name = if has_cargo {
            parse_cargo_name(&cargo_path)
        } else if has_node {
            parse_node_name(&pkg_path)
        } else if has_go {
            parse_go_module_name(&go_mod_path)
        } else if has_java {
            parse_java_name(dir)
        } else if has_csharp {
            parse_csharp_name(dir)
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
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut children: Vec<_> = entries.flatten().collect();
    children.sort_by_key(|e| e.file_name());

    for entry in children {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("");

        if SKIP_DIRS.contains(&fname) || fname.starts_with('.') {
            continue;
        }

        scan_dir(&path, depth + 1, max_depth, out);
    }
}

const SKIP_DIRS: &[&str] = &[
    "target",
    "node_modules",
    ".git",
    "dist",
    "build",
    "out",
    "__pycache__",
    ".venv",
    "venv",
    ".cargo",
    ".rustup",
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

/// Pull module name from a `go.mod`.
fn parse_go_module_name(go_mod_path: &Path) -> Option<String> {
    let content = std::fs::read_to_string(go_mod_path).ok()?;
    for line in content.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("module ") {
            let module = rest.trim();
            if !module.is_empty() {
                return Some(module.to_string());
            }
        }
    }
    None
}

/// Pull Java project name from `pom.xml` artifactId when present.
fn parse_java_name(dir: &Path) -> Option<String> {
    let pom = dir.join("pom.xml");
    if !pom.is_file() {
        return None;
    }
    let content = std::fs::read_to_string(pom).ok()?;

    let start = content.find("<artifactId>")? + "<artifactId>".len();
    let end_rel = content[start..].find("</artifactId>")?;
    let artifact = content[start..start + end_rel].trim();
    if artifact.is_empty() {
        None
    } else {
        Some(artifact.to_string())
    }
}

/// Pull C# project name from `.sln` or `.csproj` (filename stem).
fn parse_csharp_name(dir: &Path) -> Option<String> {
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            continue;
        };
        if (ext.eq_ignore_ascii_case("sln") || ext.eq_ignore_ascii_case("csproj"))
            && path.file_stem().is_some()
        {
            return path
                .file_stem()
                .map(|s| s.to_string_lossy().to_string());
        }
    }
    None
}

/// Detect C# manifests by extension in the current directory.
fn has_csharp_manifest(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let path = entry.path();
        path.is_file()
            && path
                .extension()
                .and_then(|e| e.to_str())
                .map(|ext| ext.eq_ignore_ascii_case("sln") || ext.eq_ignore_ascii_case("csproj"))
                .unwrap_or(false)
    })
}

/// Pull `workspace.members` list (if the Cargo.toml is a workspace root).
fn parse_workspace_members(cargo_path: &Path) -> Vec<String> {
    let Ok(content) = std::fs::read_to_string(cargo_path) else {
        return vec![];
    };
    let Ok(table): Result<toml::Value, _> = toml::from_str(&content) else {
        return vec![];
    };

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
