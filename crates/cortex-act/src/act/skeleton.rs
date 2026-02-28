//! # cortex_generate_skeleton — Project Constitution Generator
//!
//! Scans a project and produces an ultra-compressed YAML "skeleton" containing
//! ONLY struct/class names and function signatures — all bodies, comments, and
//! blank lines are stripped.  This gives the agent instant architectural
//! understanding without consuming massive tokens.
//!
//! ## Parameters
//! | Name         | Type    | Required | Description                                     |
//! |--------------|---------|----------|-------------------------------------------------|
//! | project_path | string  | no       | Root directory to scan (defaults to cwd)        |
//! | max_files    | integer | no       | Max files to include (default 200, cap 500)     |
//! | extensions   | array   | no       | File extensions to include (default: all supported) |
//!
//! ## Output (compressed YAML)
//! ```yaml
//! src/main.rs:
//!   fn: [main(), setup_db(url: &str) -> Result<()>]
//!   struct: [Config, AppState]
//! src/lib.rs:
//!   fn: [run(cfg: Config)]
//! ```

use anyhow::Result;
use ignore::WalkBuilder;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const MAX_FILES_DEFAULT: usize = 200;
const MAX_FILES_CAP: usize = 500;

/// Supported extensions (must match what cortex-ast's tree-sitter drivers handle).
const SUPPORTED_EXTENSIONS: &[&str] = &[
    "rs", "ts", "tsx", "js", "jsx", "py", "go", "java", "cs", "cpp", "c",
    "h", "hpp", "rb", "php", "dart", "swift", "kt",
];

pub fn run(args: &Value) -> Result<String> {
    // ── Parse params ──────────────────────────────────────────────────────────
    let project_path: PathBuf = args
        .get("project_path")
        .and_then(|v| v.as_str())
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));

    let max_files = args
        .get("max_files")
        .and_then(|v| v.as_u64())
        .map(|n| (n as usize).min(MAX_FILES_CAP))
        .unwrap_or(MAX_FILES_DEFAULT);

    let ext_filter: Vec<String> = args
        .get("extensions")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|e| e.as_str())
                .map(|s| s.trim_start_matches('.').to_lowercase())
                .collect()
        })
        .unwrap_or_default();

    // ── Walk project ──────────────────────────────────────────────────────────
    // BTreeMap keeps file paths sorted for deterministic output.
    let mut file_symbols: BTreeMap<String, FileSkeleton> = BTreeMap::new();
    let mut files_processed = 0usize;

    for entry in WalkBuilder::new(&project_path)
        .hidden(false)
        .git_ignore(true)
        .git_global(true)
        .build()
    {
        let entry = match entry {
            Ok(e) => e,
            Err(_) => continue,
        };
        if entry.file_type().map(|t| !t.is_file()).unwrap_or(true) {
            continue;
        }

        let path = entry.path().to_path_buf();
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_lowercase())
            .unwrap_or_default();

        let kept_ext = if ext_filter.is_empty() {
            SUPPORTED_EXTENSIONS.contains(&ext.as_str())
        } else {
            ext_filter.contains(&ext)
        };
        if !kept_ext {
            continue;
        }

        let rel = path
            .strip_prefix(&project_path)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| path.to_string_lossy().into_owned());

        // Read source for symbol extraction.
        let source = match std::fs::read_to_string(&path) {
            Ok(s) => s,
            Err(_) => continue,
        };

        let symbols = cortexast::inspector::extract_symbols_from_source(&path, &source);
        if symbols.is_empty() {
            continue;
        }

        let rel_lower = rel.to_lowercase();

        let mut skel = FileSkeleton::default();
        for sym in &symbols {
            // Extract raw body bytes for tag analysis.
            let sym_text: &str = if sym.end_byte > sym.start_byte
                && sym.end_byte <= source.len()
            {
                &source[sym.start_byte..sym.end_byte]
            } else {
                sym.signature.as_deref().unwrap_or(sym.name.as_str())
            };

            // ── Orphan tag detection (mirrors indexer.rs logic) ────────────
            let mut tag_parts: Vec<&str> = Vec::new();
            if sym_text.contains("todo!()")
                || sym_text.contains("todo! ()")
                || sym_text.contains("unimplemented!()")
                || sym_text.contains("// TODO")
                || sym_text.contains("pass")          // Python stub pattern
            {
                tag_parts.push("INCOMPLETE");
            }
            if rel_lower.contains("mock")
                || rel_lower.contains("stub")
                || rel_lower.contains("test_helper")
                || sym.name.to_lowercase().contains("mock")
                || sym.name.to_lowercase().contains("stub")
            {
                tag_parts.push("MOCK");
            }
            let tag_suffix = if tag_parts.is_empty() {
                String::new()
            } else {
                format!(" <{}>", tag_parts.join(","))
            };

            // Use the signature if available, fall back to bare name.
            let display = sym
                .signature
                .as_deref()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| sym.name.clone());

            match sym.kind.as_str() {
                "function" | "method" => {
                    skel.fns.push(format!("{}{}", display, tag_suffix));
                }
                "struct" | "class"
                | "interface" | "enum"
                | "trait" | "type" => {
                    skel.structs.push(format!("{}{}", sym.name, tag_suffix));
                }
                _ => {}
            }
        }

        if !skel.fns.is_empty() || !skel.structs.is_empty() {
            file_symbols.insert(rel, skel);
            files_processed += 1;
        }

        if files_processed >= max_files {
            break;
        }
    }

    if file_symbols.is_empty() {
        return Ok(format!(
            "*No supported source files found in `{}`.*",
            project_path.display()
        ));
    }

    // ── Render YAML ───────────────────────────────────────────────────────────
    let mut out = format!(
        "# Project Skeleton — `{}`\n\
         # Files: {}  (cap: {})\n\n",
        project_path.display(),
        files_processed,
        max_files,
    );

    for (file, skel) in &file_symbols {
        out.push_str(&format!("{}:\n", file));
        if !skel.fns.is_empty() {
            out.push_str(&format!("  fn: [{}]\n", skel.fns.join(", ")));
        }
        if !skel.structs.is_empty() {
            out.push_str(&format!("  struct: [{}]\n", skel.structs.join(", ")));
        }
    }

    let total_lines = out.lines().count();
    if total_lines > 2000 {
        // Hard truncate with note to avoid blowing the context window.
        let truncated: String = out.lines().take(2000).collect::<Vec<_>>().join("\n");
        Ok(format!(
            "{}\n# ... (truncated at 2000 lines / {} total)",
            truncated, total_lines
        ))
    } else {
        Ok(out)
    }
}

// ─── Internal ─────────────────────────────────────────────────────────────────

#[derive(Default)]
struct FileSkeleton {
    fns:     Vec<String>,
    structs: Vec<String>,
}
