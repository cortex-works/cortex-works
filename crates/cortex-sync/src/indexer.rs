//! # Background Code Indexer — cortex-sync
//!
//! Receives [`IndexEvent`]s, then for each changed file uses the **cortex-ast
//! tree-sitter engine** (the same parser powering `cortex_code_explorer`) to
//! accurately extract symbol metadata — no regex guessing.
//!
//! ## Events
//!
//! | Variant | Description |
//! |---------|-------------|
//! | `FileModified` | Re-index a single source file (debounced 5 s). |
//! | `ScanProject`  | Walk an entire workspace and re-index every source file. Used for the initial cold-start sweep and when a new project is tracked. |
//!
//! ## Skip-unchanged optimisation
//! A sentinel row (`symbol_name = ""`, `kind = "file"`) stores the MD5 of
//! the whole file.  If the hash matches the stored value the file is skipped.
//!
//! ## Shutdown
//! The indexer task exits cleanly when:
//! * `shutdown_rx` becomes `true`, or
//! * every [`IndexerHandle`] sender is dropped.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

use tokio::sync::{mpsc, watch};
use tokio::time::{Duration, timeout};

use cortex_db::LanceDb;
use cortex_db::code_store::{CodeNode, delete_file_nodes, get_content_hash, upsert_code_nodes};
use cortex_db::embed::embed_code_node;

/// Rule-file names that trigger self-healing when deleted or modified.
/// Checked as **relative paths from the project root** to avoid false positives
/// on files like `docs/CLAUDE.md` that are unrelated to IDE rules.
const RULE_FILES_REL: &[&str] = &[
    ".cursorrules",
    ".windsurfrules",
    ".clinerules",
    ".droidrules",
    ".antigravityrules",
    ".github/copilot-instructions.md",
    "CLAUDE.md",
    "AGENTS.md",
    "GEMINI.md",
    ".trae/rules/project_rules.md",
];

/// Return `true` iff `file_path` (absolute) is exactly one of the known IDE
/// rule files relative to `project_path`.
#[inline]
fn is_rule_file(project_path: &str, file_path: &str) -> bool {
    let rel = std::path::Path::new(file_path)
        .strip_prefix(project_path)
        .ok()
        .map(|r| r.to_string_lossy().to_string());
    match rel {
        Some(r) => RULE_FILES_REL.contains(&r.as_str()),
        // Fallback: filename-only check for paths that don’t share the prefix.
        None => {
            let name = std::path::Path::new(file_path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("");
            matches!(
                name,
                ".cursorrules" | ".windsurfrules" | ".clinerules" | "copilot-instructions.md"
            )
        }
    }
}

// ─── Public types ─────────────────────────────────────────────────────────────

/// Events accepted by the background indexer.
#[derive(Debug, Clone)]
pub enum IndexEvent {
    /// Re-index a single source file.
    ///
    /// `project_path` — absolute workspace root.
    /// `file_path`    — absolute path to the changed file.
    FileModified {
        project_path: String,
        file_path: String,
    },

    /// Walk the entire `project_path` directory tree and re-index every
    /// source file supported by cortex-ast.  Respects `.gitignore` files
    /// and skips `target/`, `node_modules/`, `.git/`, etc.
    ScanProject(String),

    /// A file was removed from the workspace.  Purge all `code_nodes` rows
    /// for this file immediately (no debounce needed — the file is gone).
    FileDeleted {
        /// Absolute workspace root.
        project_path: String,
        /// Absolute (or relative) path of the deleted file.
        file_path: String,
    },
}

/// Owned handle to the background indexer task.
///
/// Push [`IndexEvent`]s through `tx`.  The task stays alive as long as this
/// handle (or any clone of `tx`) remains in scope.
pub struct IndexerHandle {
    pub tx: mpsc::Sender<IndexEvent>,
}

/// Process-global clone of the indexer's sender channel.
///
/// Set once by [`spawn_indexer`] and readable from any thread (including the
/// synchronous MCP main thread) without entering an async context.
/// `cortex-mcp` uses this to wire `cortex_fs_manage` tombstone events directly
/// into the indexer without going through the HTTP dashboard API.
pub static GLOBAL_INDEXER_TX: std::sync::OnceLock<mpsc::Sender<IndexEvent>> =
    std::sync::OnceLock::new();

// ─── Spawn ────────────────────────────────────────────────────────────────────

/// Spawn the background indexer and return its handle.
pub fn spawn_indexer(db: LanceDb, shutdown_rx: watch::Receiver<bool>) -> IndexerHandle {
    let (tx, rx) = mpsc::channel::<IndexEvent>(512);
    // Publish the sender globally so cortex-act (fs_manage) can fire
    // tombstone / re-index events from the synchronous MCP main thread.
    let _ = GLOBAL_INDEXER_TX.set(tx.clone());
    tokio::spawn(async move {
        indexer_loop(db, rx, shutdown_rx).await;
    });
    IndexerHandle { tx }
}

// ─── Core loop ────────────────────────────────────────────────────────────────

/// Debounce window before flushing accumulated `FileModified` events.
const DEBOUNCE_SECS: u64 = 5;

async fn indexer_loop(
    db: LanceDb,
    mut rx: mpsc::Receiver<IndexEvent>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    // Dedup map for FileModified events: (project_path, file_path) → ()
    let mut pending: HashMap<(String, String), ()> = HashMap::new();

    loop {
        tokio::select! {
            biased;

            // ── Shutdown signal ────────────────────────────────────────────
            Ok(()) = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    break;
                }
            }

            // ── Incoming event ────────────────────────────────────────────
            evt = rx.recv() => {
                let e = match evt {
                    Some(e) => e,
                    None => break, // all senders dropped
                };

                match e {
                    // ── Full project scan (no debounce) ───────────────────
                    IndexEvent::ScanProject(project_path) => {
                        if is_disallowed_project_root(&project_path) {
                            tracing::warn!("[indexer] Skip full scan for disallowed project root: {project_path}");
                            continue;
                        }
                        tracing::info!("[indexer] Starting full scan: {project_path}");
                        scan_project(&db, &project_path);
                        purge_excluded_nodes(&db, &project_path);
                        tracing::info!("[indexer] Full scan complete: {project_path}");
                        // Headless fallback: bootstrap all known rule files for
                        // projects scanned without an IDE open.  The in-memory
                        // HashSet guard in bootstrapper ensures this is a no-op
                        // when an IDE adapter already fired for this project.
                        crate::bootstrapper::run_for_project(
                            std::path::Path::new(&project_path),
                        );
                    }

                    // ── File deleted (no debounce — purge immediately) ────
                    IndexEvent::FileDeleted { project_path, file_path } => {
                        // VIP bypass: rule files skip ALL filters so dotfile
                        // exclusions cannot suppress self-healing events.
                        if is_rule_file(&project_path, &file_path) {
                            tracing::info!("[indexer] Self-healing triggered for rule file: {file_path}");
                            let p = std::path::Path::new(&project_path);
                            crate::bootstrapper::clear_cache(p);
                            crate::bootstrapper::run_for_project(p);
                            continue; // do NOT embed rule files in the vector DB
                        }
                        if is_disallowed_project_root(&project_path) {
                            continue;
                        }
                        if is_hard_excluded_path(std::path::Path::new(&file_path)) {
                            continue;
                        }
                        let rel = rel_path(&project_path, &file_path);
                        match delete_file_nodes(&db, &project_path, &rel) {
                            Ok(_) => tracing::debug!("[indexer] Tombstoned: {rel}"),
                            Err(e) => tracing::warn!("[indexer] Tombstone failed for {rel}: {e}"),
                        }
                    }

                    // ── Single-file change (debounced) ────────────────────
                    IndexEvent::FileModified { project_path, file_path } => {
                        // VIP bypass: rule files skip ALL filters so dotfile
                        // exclusions cannot suppress self-healing events.
                        if is_rule_file(&project_path, &file_path) {
                            tracing::info!("[indexer] Self-healing triggered for rule file: {file_path}");
                            let p = std::path::Path::new(&project_path);
                            crate::bootstrapper::clear_cache(p);
                            crate::bootstrapper::run_for_project(p);
                            continue; // do NOT embed rule files in the vector DB
                        }
                        if is_disallowed_project_root(&project_path) {
                            continue;
                        }
                        if is_hard_excluded_path(std::path::Path::new(&file_path)) {
                            continue;
                        }
                        pending.insert((project_path, file_path), ());

                        // Drain additional events within the quiet window.
                        let deadline = tokio::time::Instant::now()
                            + Duration::from_secs(DEBOUNCE_SECS);
                        loop {
                            let remaining = deadline
                                .saturating_duration_since(tokio::time::Instant::now());
                            if remaining.is_zero() {
                                break;
                            }
                            match timeout(remaining, rx.recv()).await {
                                Ok(Some(IndexEvent::FileModified { project_path: p, file_path: f })) => {
                                    pending.insert((p, f), ());
                                }
                                Ok(Some(IndexEvent::ScanProject(proj))) => {
                                    if is_disallowed_project_root(&proj) {
                                        continue;
                                    }
                                    // Scan arrived mid-debounce — handle immediately.
                                    tracing::info!("[indexer] Starting full scan (mid-debounce): {proj}");
                                    scan_project(&db, &proj);
                                    purge_excluded_nodes(&db, &proj);
                                    tracing::info!("[indexer] Full scan complete: {proj}");
                                    crate::bootstrapper::run_for_project(
                                        std::path::Path::new(&proj),
                                    );
                                }
                                Ok(Some(IndexEvent::FileDeleted { project_path, file_path })) => {
                                    if is_disallowed_project_root(&project_path) {
                                        continue;
                                    }
                                    if is_hard_excluded_path(std::path::Path::new(&file_path)) {
                                        continue;
                                    }
                                    // Tombstone immediately — no deferral.
                                    let rel = rel_path(&project_path, &file_path);
                                    let _ = delete_file_nodes(&db, &project_path, &rel);
                                    tracing::debug!("[indexer] Tombstoned (mid-debounce): {rel}");
                                }
                                _ => break,
                            }
                        }

                        // Flush the deduplicated batch.
                        for ((proj, file), _) in pending.drain() {
                            process_file(&db, &proj, &file);
                        }
                    }
                }
            }
        }
    }
    tracing::info!("[indexer] Shutdown complete.");
}

// ─── Full-project walk ────────────────────────────────────────────────────────

/// Walk `project_path` with `ignore::WalkBuilder` (respects `.gitignore`,
/// skips `target/`, `node_modules/`, `.git/`, hidden files) and call
/// [`process_file`] for every source file cortex-ast can parse.
fn scan_project(db: &LanceDb, project_path: &str) {
    let walker = ignore::WalkBuilder::new(project_path)
        .standard_filters(true) // honour .gitignore + skip .git/
        .hidden(true) // skip dot-prefixed files/dirs
        .filter_entry(|dent| !is_hard_excluded_path(dent.path()))
        .build();

    for entry_result in walker {
        let entry = match entry_result {
            Ok(e) => e,
            Err(e) => {
                tracing::warn!("[indexer] walk error: {e}");
                continue;
            }
        };
        let path = entry.path();
        if is_hard_excluded_path(path) {
            continue;
        }
        if path.is_file() && is_indexable_extension(path) {
            process_file(db, project_path, &path.to_string_lossy());
        }
    }
}

// ─── Post-scan cleanup ────────────────────────────────────────────────────────

/// Purge any `code_nodes` rows whose `file_path` falls under a hard-excluded
/// directory (e.g. `target/`, `node_modules/`, `dist/`, `build/`, `out/`).
///
/// Runs once at the end of every full scan to evict stale rows that were
/// indexed before the exclusion rules were tightened.
fn purge_excluded_nodes(db: &LanceDb, project_path: &str) {
    use cortex_db::code_store::purge_excluded_file_paths;
    match purge_excluded_file_paths(db, project_path) {
        Ok(0) => {} // nothing to clean up — normal path, stay quiet
        Ok(n) => tracing::info!("[indexer] Purged {n} excluded row(s) from '{project_path}'"),
        Err(e) => tracing::warn!("[indexer] purge_excluded_nodes failed for '{project_path}': {e}"),
    }
}

// ─── Per-file processing ──────────────────────────────────────────────────────

/// Index a single file using the cortex-ast tree-sitter engine.
///
/// # Steps
/// 1. Read source content; on `ENOENT` delete stale rows and return.
/// 2. Compute a whole-file MD5 hash and compare against the sentinel row.
///    Skip entirely if unchanged.
/// 3. Delete all existing symbol rows for this file.
/// 4. Call `cortexast::inspector::extract_symbols_from_source` — full
///    tree-sitter parse, returns typed `Symbol` structs with exact byte ranges.
/// 5. Embed each symbol with `embed_code_node` and upsert the batch.
fn process_file(db: &LanceDb, project_path: &str, file_path: &str) {
    let content = match std::fs::read_to_string(file_path) {
        Ok(c) => c,
        Err(e) => {
            // File deleted or unreadable — remove any stale index rows.
            let rel = rel_path(project_path, file_path);
            let _ = delete_file_nodes(db, project_path, &rel);
            tracing::debug!("[indexer] Cannot read {file_path}: {e}");
            return;
        }
    };

    // ── Skip if file unchanged ─────────────────────────────────────────────
    let file_hash = format!("{:x}", md5::compute(content.as_bytes()));
    let rel = rel_path(project_path, file_path);
    let sentinel_id = make_id(project_path, &rel, "");

    match get_content_hash(db, &sentinel_id) {
        Ok(Some(stored)) if stored == file_hash => return,
        _ => {}
    }

    // ── Delete stale symbol rows ───────────────────────────────────────────
    if let Err(e) = delete_file_nodes(db, project_path, &rel) {
        tracing::warn!("[indexer] delete_file_nodes failed for {rel}: {e}");
    }

    // ── Extract symbols via cortex-ast tree-sitter engine ─────────────────
    //
    // Returns [] for unsupported extensions, minified files, or parse errors.
    // We still persist the sentinel row so the file is not retried every time.
    let path = PathBuf::from(file_path);
    let symbols = cortexast::inspector::extract_symbols_from_source(&path, &content);

    // ── Build upsert batch ────────────────────────────────────────────────
    let mut nodes: Vec<CodeNode> = Vec::with_capacity(symbols.len() + 1);

    // Sentinel — carries only the file-level hash for skip-unchanged logic.
    nodes.push(CodeNode {
        id: sentinel_id,
        project_path: project_path.to_string(),
        file_path: rel.clone(),
        symbol_name: String::new(),
        kind: "file".to_string(),
        content_hash: file_hash,
        tags: String::new(),
        vector: vec![0.0_f32; 512],
    });

    // One row per tree-sitter symbol.
    for sym in &symbols {
        // Hash the exact symbol source bytes for per-symbol accuracy.
        let sym_text: &str = if sym.end_byte > sym.start_byte && sym.end_byte <= content.len() {
            &content[sym.start_byte..sym.end_byte]
        } else {
            sym.signature.as_deref().unwrap_or(sym.name.as_str())
        };
        let sym_hash = format!("{:x}", md5::compute(sym_text.as_bytes()));

        let sig = sym.signature.as_deref().unwrap_or("");
        let vec = embed_code_node(project_path, &rel, &sym.kind, &sym.name, "", sig)
            .unwrap_or_else(|| vec![0.0_f32; 512]);

        // ── Orphan Tracker ────────────────────────────────────────────────
        // Tag symbols that contain incomplete stubs or live in test/mock files.
        let mut tag_set: Vec<&str> = Vec::new();
        if sym_text.contains("todo!")
            || sym_text.contains("unimplemented!")
            || sym_text.contains("// TODO")
        {
            tag_set.push("incomplete");
        }
        let rel_lower = rel.to_lowercase();
        if rel_lower.contains("mock") || rel_lower.contains("stub") || rel_lower.contains("test") {
            tag_set.push("mock");
        }
        let tags = tag_set.join(",");

        nodes.push(CodeNode {
            id: make_id(project_path, &rel, &sym.name),
            project_path: project_path.to_string(),
            file_path: rel.clone(),
            symbol_name: sym.name.clone(),
            kind: sym.kind.clone(),
            content_hash: sym_hash,
            tags,
            vector: vec,
        });
    }

    match upsert_code_nodes(db, &nodes) {
        Ok(_) => tracing::debug!("[indexer] Indexed {} symbol(s) in {rel}", symbols.len(),),
        Err(e) => tracing::warn!("[indexer] upsert failed for {rel}: {e}"),
    }
}

// ─── Helpers ──────────────────────────────────────────────────────────────────

fn make_id(project: &str, file: &str, name: &str) -> String {
    format!("{project}::{file}::{name}")
}

fn rel_path(project_path: &str, file_path: &str) -> String {
    Path::new(file_path)
        .strip_prefix(project_path)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| file_path.to_string())
}

fn is_disallowed_project_root(project_path: &str) -> bool {
    let normalized = project_path
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_string();

    if normalized.is_empty() || normalized == "/" {
        return true;
    }

    if let Ok(home) = std::env::var("HOME") {
        let home_norm = home.replace('\\', "/").trim_end_matches('/').to_string();
        if !home_norm.is_empty() && normalized == home_norm {
            return true;
        }
    }

    false
}

/// Returns `true` for any path component-level check. Exported so the
/// notify-watcher in `lib.rs` can reuse the same predicate.
pub(crate) fn is_hard_excluded_path(path: &Path) -> bool {
    let normalized = path.to_string_lossy().replace('\\', "/").to_lowercase();
    if normalized.contains("/usr/local/")
        || normalized.contains("/library/")
        || normalized.contains("/.cargo/")
        || normalized.contains("/.rustup/")
        || normalized.contains("/.vscode/")
    {
        return true;
    }

    for comp in path.components() {
        let Component::Normal(seg) = comp else {
            continue;
        };
        let seg = seg.to_string_lossy().to_lowercase();
        // Skip any hidden directory (starts with '.') except '.vscode' and '.github'.
        if seg.starts_with('.') && !matches!(seg.as_str(), ".vscode" | ".github") {
            return true;
        }
        if matches!(
            seg.as_str(),
            "orbstack"
                | "docker"
                | "node_modules"
                | ".venv"
                | "venv"
                | "__pycache__"
                | ".git"
                | "library"
                | "target"
                | "dist"
                | "build"
                | "out"
        ) {
            return true;
        }
    }

    false
}

/// Return `true` for extensions cortex-ast's tree-sitter drivers handle.
///
/// Keeping this conservative avoids feeding binaries through the UTF-8 reader.
/// `extract_symbols_from_source` returns `[]` for unsupported types anyway, but
/// this guard avoids unnecessary I/O on e.g. lock files or compiled artefacts.
fn is_indexable_extension(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()).unwrap_or(""),
        "rs" | "ts"
            | "tsx"
            | "js"
            | "jsx"
            | "py"
            | "go"
            | "java"
            | "kt"
            | "cs"
            | "cpp"
            | "c"
            | "h"
            | "rb"
            | "php"
            | "dart"
            | "swift"
            | "scala"
            | "toml"
            | "yaml"
            | "yml"
    )
}
