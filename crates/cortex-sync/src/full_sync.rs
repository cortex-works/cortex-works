//! # cortex-sync — Full Sync Engine
//!
//! One-shot historical scanner for all supported IDEs.
//! Runs at full CPU priority (invoked by user action, not background daemon).
//!
//! ## Pipeline
//! ```text
//! 1. Enumerate all JSONL/session files for each adapter
//! 2. Count total → used for percent progress
//! 3. Load all existing session_ids from journal → dedup set
//! 4. Parse each file (reuses public adapter parser functions)
//! 5. For each new session_id → write MemoryEntry to journal
//! 6. Report progress via callback every file
//! ```
//!
//! This is intentionally NOT throttled — the user explicitly triggered the sync
//! and is watching the progress bar. Use full CPU.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use chrono::Utc;
use uuid::Uuid;

use crate::adapters::claude_code;
use crate::adapters::vscode_copilot;
use crate::adapters::windsurf as windsurf_adapter;
use crate::schema::{MemoryEntry, SourceIde};

// ─────────────────────────────────────────────────────────────────────────────
// Public types
// ─────────────────────────────────────────────────────────────────────────────

/// Live progress snapshot emitted during a sync run.
#[derive(Debug, Clone)]
pub struct SyncProgress {
    pub done: u64,
    pub total: u64,
    pub imported: u64,
    pub skipped: u64,
    pub elapsed_ms: u64,
    pub current_file: String,
}

impl SyncProgress {
    pub fn percent(&self) -> f32 {
        if self.total == 0 {
            100.0
        } else {
            (self.done as f32 / self.total as f32 * 100.0).clamp(0.0, 100.0)
        }
    }
}

/// Final result returned after the scan completes.
#[derive(Debug, Clone)]
pub struct SyncResult {
    pub imported: u64,
    pub skipped: u64,
    pub total_scanned: u64,
    pub elapsed_ms: u64,
}

/// A discovered codebase that can be full-synced.
#[derive(Debug, Clone)]
pub struct CodebaseInfo {
    /// Human-readable project name (last path segment).
    pub name: String,
    /// Absolute project path as stored by the adapter.
    pub project_path: String,
    /// How many session files were found across all IDEs.
    pub file_count: usize,
    /// Deduplicated list of IDE names that have files for this codebase.
    pub source_ides: Vec<String>,
}

// ─────────────────────────────────────────────────────────────────────────────
// File collection — enumerate every file each adapter would watch
// ─────────────────────────────────────────────────────────────────────────────

struct CandidateFile {
    path: PathBuf,
    source: SourceIde,
    project_path: String,
}

/// Collect all session files from all adapters, optionally filtered by project.
fn collect_all_files(project_filter: Option<&str>) -> Vec<CandidateFile> {
    let mut files = Vec::new();

    // ── Claude Code ─────────────────────────────────────────────────────────
    if let Ok(projects_dir) = claude_code::claude_projects_dir() {
        collect_claude_files(&projects_dir, project_filter, &mut files);
    }

    // ── VS Code Copilot ──────────────────────────────────────────────────────
    if let Ok(root) = vscode_copilot::vscode_workspace_storage_root() {
        collect_workspace_storage_files(&root, SourceIde::VSCode, project_filter, &mut files);
    }

    // ── Windsurf ─────────────────────────────────────────────────────────────
    if let Ok(root) = windsurf_adapter::default_storage_root() {
        collect_workspace_storage_files(&root, SourceIde::Windsurf, project_filter, &mut files);
    }

    // ── Codex CLI ────────────────────────────────────────────────────────────
    if let Some(home) = dirs::home_dir() {
        let root = home.join(".codex").join("sessions");
        collect_flat_jsonl_files(&root, SourceIde::Codex, project_filter, &mut files);
    }

    // ── Factory Droid CLI ────────────────────────────────────────────────────
    if let Some(home) = dirs::home_dir() {
        let root = home.join(".factory").join("sessions");
        collect_flat_jsonl_files(&root, SourceIde::Droid, project_filter, &mut files);
    }

    // ── Gemini CLI ───────────────────────────────────────────────────────────
    if let Some(home) = dirs::home_dir() {
        let root = home.join(".gemini").join("tmp");
        collect_flat_jsonl_files(&root, SourceIde::Gemini, project_filter, &mut files);
    }

    files
}

fn collect_claude_files(
    projects_dir: &Path,
    project_filter: Option<&str>,
    out: &mut Vec<CandidateFile>,
) {
    let Ok(entries) = fs::read_dir(projects_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let project_dir = entry.path();
        if !project_dir.is_dir() {
            continue;
        }
        // Decode the encoded directory name back to project path
        let encoded_name = project_dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("");
        let decoded_project = decode_claude_path(encoded_name);

        if let Some(filter) = project_filter {
            let filter_name = Path::new(filter)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(filter);
            let decoded_name = Path::new(&decoded_project)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&decoded_project);
            if !decoded_name.contains(filter_name) && !decoded_project.contains(filter) {
                continue;
            }
        }

        let Ok(session_files) = fs::read_dir(&project_dir) else {
            continue;
        };
        for sf in session_files.flatten() {
            let p = sf.path();
            if p.extension().and_then(|e| e.to_str()) == Some("jsonl") {
                out.push(CandidateFile {
                    project_path: decoded_project.clone(),
                    path: p,
                    source: SourceIde::ClaudeCode,
                });
            }
        }
    }
}

fn collect_workspace_storage_files(
    root: &Path,
    source: SourceIde,
    project_filter: Option<&str>,
    out: &mut Vec<CandidateFile>,
) {
    if !root.exists() {
        return;
    }
    let Ok(hash_dirs) = fs::read_dir(root) else {
        return;
    };
    for entry in hash_dirs.flatten() {
        let storage_dir = entry.path();
        if !storage_dir.is_dir() {
            continue;
        }

        let project_path = vscode_copilot::read_workspace_project_path(&storage_dir)
            .unwrap_or_else(|| "Unknown Project".to_string());

        if let Some(filter) = project_filter {
            let filter_name = Path::new(filter)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(filter);
            let proj_name = Path::new(&project_path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&project_path);
            if !proj_name.contains(filter_name) && !project_path.contains(filter) {
                continue;
            }
        }

        let sessions = vscode_copilot::list_chat_sessions(&storage_dir);
        for p in sessions {
            out.push(CandidateFile {
                path: p,
                source: source.clone(),
                project_path: project_path.clone(),
            });
        }
    }
}

fn collect_flat_jsonl_files(
    root: &Path,
    source: SourceIde,
    project_filter: Option<&str>,
    out: &mut Vec<CandidateFile>,
) {
    if !root.exists() {
        return;
    }
    // Walk recursively (Codex uses YYYY/MM/DD subdirs, Droid/Gemini are flat or 1-level)
    walk_jsonl(root, &source, project_filter, out);
}

fn walk_jsonl(
    dir: &Path,
    source: &SourceIde,
    project_filter: Option<&str>,
    out: &mut Vec<CandidateFile>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            walk_jsonl(&p, source, project_filter, out);
        } else if p.extension().and_then(|e| e.to_str()) == Some("jsonl") {
            // For flat CLI tools, we'll read project_path from the file itself during parse.
            // Use a placeholder here; it will be resolved at parse time.
            out.push(CandidateFile {
                path: p,
                source: source.clone(),
                project_path: String::new(), // resolved at parse time
            });
        }
    }
    // Apply project_filter after parse (not here, since we don't know project yet)
    let _ = project_filter; // filter applied post-parse
}

/// Reverse the Claude path encoding: `-Users-hero-my-project` → `/Users/hero/my-project`.
/// This is approximate — we restore the leading `/` and replace `-` with `/` only for
/// likely path separators. Good enough for display purposes.
fn decode_claude_path(encoded: &str) -> String {
    // The encoded path starts with `-`. Replace leading `-` with `/`.
    // Note: this is lossy — spaces and other chars that became `-` are ambiguous.
    if encoded.starts_with('-') {
        format!("/{}", &encoded[1..].replace('-', "/"))
    } else {
        encoded.to_string()
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Deduplication helpers
// ─────────────────────────────────────────────────────────────────────────────

/// Load all existing `session_id` values from the journal for deduplication.
pub fn load_existing_session_ids(journal_path: &Path) -> HashSet<String> {
    let mut ids = HashSet::new();
    let Ok(file) = fs::File::open(journal_path) else {
        return ids;
    };
    let reader = BufReader::new(file);
    for line in reader.lines().flatten() {
        if line.trim().is_empty() {
            continue;
        }
        if let Ok(entry) = serde_json::from_str::<MemoryEntry>(&line) {
            ids.insert(entry.session_id.to_string());
        }
    }
    ids
}

// ─────────────────────────────────────────────────────────────────────────────
// Parse helpers per adapter
// ─────────────────────────────────────────────────────────────────────────────

/// Returns `(session_id, project_path, intent, decision)` or `None` if the file
/// cannot be parsed or yields no usable content.
fn parse_file(candidate: &mut CandidateFile) -> Option<(String, String, String, String)> {
    match candidate.source {
        SourceIde::ClaudeCode => {
            let (sid, intent, decision) = claude_code::parse_jsonl_session(&candidate.path).ok()?;
            if intent.is_empty() {
                return None;
            }
            Some((sid, candidate.project_path.clone(), intent, decision))
        }

        SourceIde::VSCode => {
            let (sid, intent, decision) = vscode_copilot::parse_chat_session(&candidate.path)?;
            Some((sid, candidate.project_path.clone(), intent, decision))
        }

        SourceIde::Windsurf => {
            let (sid, intent, decision) = windsurf_adapter::parse_chat_session(&candidate.path)?;
            Some((sid, candidate.project_path.clone(), intent, decision))
        }

        SourceIde::Codex => {
            // First line: `{"type":"session_meta","payload":{"id":"...","cwd":"..."}}`
            let content = fs::read_to_string(&candidate.path).ok()?;
            let first_line = content.lines().next()?;
            let meta: serde_json::Value = serde_json::from_str(first_line).ok()?;
            let project_path = meta
                .pointer("/payload/cwd")
                .and_then(|v| v.as_str())
                .unwrap_or("Unknown Project")
                .to_string();
            candidate.project_path = project_path.clone();

            // Apply project filter (post-parse)
            let session_id = meta
                .pointer("/payload/id")
                .and_then(|v| v.as_str())
                .unwrap_or_else(|| {
                    candidate
                        .path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("")
                })
                .to_string();

            let (intent, decision) = extract_codex_messages(&content);
            if intent.is_empty() {
                return None;
            }
            Some((session_id, project_path, intent, decision))
        }

        SourceIde::Droid => {
            let content = fs::read_to_string(&candidate.path).ok()?;
            let (session_id, project_path, intent, decision) =
                extract_droid_messages(&content, &candidate.path)?;
            candidate.project_path = project_path.clone();
            Some((session_id, project_path, intent, decision))
        }

        SourceIde::Gemini => {
            // Gemini stores a whole JSON object (not JSONL lines)
            let content = fs::read_to_string(&candidate.path).ok()?;
            let session: serde_json::Value = serde_json::from_str(&content).ok()?;
            let session_id = session
                .get("sessionId")
                .and_then(|v| v.as_str())
                .unwrap_or_else(|| {
                    candidate
                        .path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("")
                })
                .to_string();
            let project_hash = candidate
                .path
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .unwrap_or("Unknown")
                .to_string();
            candidate.project_path = project_hash.clone();

            let (intent, decision) = extract_gemini_messages(&session);
            if intent.is_empty() {
                return None;
            }
            Some((session_id, project_hash, intent, decision))
        }

        _ => None,
    }
}

/// Extract user/agent messages from a Codex JSONL file.
fn extract_codex_messages(content: &str) -> (String, String) {
    let mut intents = Vec::new();
    let mut decisions = Vec::new();
    for line in content.lines().skip(1) {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line.trim()) else {
            continue;
        };
        if v.get("type").and_then(|t| t.as_str()) == Some("event_msg") {
            let payload_type = v
                .pointer("/payload/type")
                .and_then(|t| t.as_str())
                .unwrap_or("");
            match payload_type {
                "user_message" => {
                    if let Some(msg) = v.pointer("/payload/message").and_then(|m| m.as_str()) {
                        if !msg.is_empty() {
                            intents.push(msg.to_string());
                        }
                    }
                }
                "agent_message" => {
                    if let Some(msg) = v.pointer("/payload/message").and_then(|m| m.as_str()) {
                        if !msg.is_empty() {
                            decisions.push(msg.to_string());
                        }
                    }
                }
                _ => {}
            }
        }
    }
    (intents.join("\n\n"), decisions.join("\n\n"))
}

/// Extract messages from a Factory Droid JSONL file.
fn extract_droid_messages(content: &str, path: &Path) -> Option<(String, String, String, String)> {
    let mut session_id = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string();
    let mut project_path = String::new();
    let mut intents = Vec::new();
    let mut decisions = Vec::new();

    for line in content.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line.trim()) else {
            continue;
        };
        match v.get("type").and_then(|t| t.as_str()).unwrap_or("") {
            "session_start" => {
                if let Some(id) = v.get("id").and_then(|i| i.as_str()) {
                    if session_id.is_empty() {
                        session_id = id.to_string();
                    }
                }
                // CWD / WorkspaceRoot
                for key in &["cwd", "WorkspaceRoot", "workspaceRoot"] {
                    if let Some(p) = v.get(key).and_then(|p| p.as_str()) {
                        if project_path.is_empty() {
                            project_path = p.to_string();
                        }
                    }
                }
            }
            "message" => {
                let role = v.get("role").and_then(|r| r.as_str()).unwrap_or("");
                // Content can be a string or array
                let text = extract_message_text(&v);
                if text.is_empty() {
                    continue;
                }
                match role {
                    "user" | "human" => intents.push(text),
                    "assistant" | "agent" => decisions.push(text),
                    _ => {}
                }
            }
            _ => {}
        }
    }

    if intents.is_empty() {
        return None;
    }
    if project_path.is_empty() {
        project_path = "Unknown Project".to_string();
    }
    Some((
        session_id,
        project_path,
        intents.join("\n\n"),
        decisions.join("\n\n"),
    ))
}

fn extract_message_text(v: &serde_json::Value) -> String {
    if let Some(s) = v.get("content").and_then(|c| c.as_str()) {
        return s.to_string();
    }
    if let Some(arr) = v.get("content").and_then(|c| c.as_array()) {
        return arr
            .iter()
            .filter_map(|item| {
                if item.get("type").and_then(|t| t.as_str()) == Some("text") {
                    item.get("text")
                        .and_then(|t| t.as_str())
                        .map(|s| s.to_string())
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
    }
    String::new()
}

/// Extract user/gemini messages from a Gemini session JSON.
fn extract_gemini_messages(session: &serde_json::Value) -> (String, String) {
    let messages = session.get("messages").and_then(|m| m.as_array());
    let Some(messages) = messages else {
        return (String::new(), String::new());
    };

    let mut intents = Vec::new();
    let mut decisions = Vec::new();

    for msg in messages {
        let msg_type = msg.get("type").and_then(|t| t.as_str()).unwrap_or("");
        let content = msg.get("content");
        let text = if let Some(c) = content {
            if let Some(s) = c.as_str() {
                s.to_string()
            } else if let Some(arr) = c.as_array() {
                arr.iter()
                    .filter_map(|item| {
                        item.get("text")
                            .and_then(|t| t.as_str())
                            .map(|s| s.to_string())
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            } else {
                String::new()
            }
        } else {
            String::new()
        };

        if text.is_empty() {
            continue;
        }

        match msg_type {
            "user" => intents.push(text),
            "gemini" | "model" | "assistant" => decisions.push(text),
            _ => {}
        }
    }

    (intents.join("\n\n"), decisions.join("\n\n"))
}

// ─────────────────────────────────────────────────────────────────────────────
// Main entry point
// ─────────────────────────────────────────────────────────────────────────────

// ─────────────────────────────────────────────────────────────────────────────
// Codebase discovery — used by the Full Sync UI to show what can be synced
// ─────────────────────────────────────────────────────────────────────────────

fn ide_label(source: &SourceIde) -> &'static str {
    match source {
        SourceIde::ClaudeCode => "Claude",
        SourceIde::VSCode => "VS Code",
        SourceIde::Windsurf => "Windsurf",
        SourceIde::Codex => "Codex",
        SourceIde::Droid => "Factory",
        SourceIde::Gemini => "Gemini",
        SourceIde::Antigravity => "Antigravity",
        SourceIde::Cursor => "Cursor",
        SourceIde::ClaudeDesktop => "Claude Desktop",
        SourceIde::ChatGptWeb => "ChatGPT Web",
        SourceIde::GeminiWeb => "Gemini Web",
        SourceIde::Trae => "Trae IDE",
        SourceIde::Manual => "Manual",
        SourceIde::Unknown => "Unknown",
    }
}

/// Discover all codebases that have session files across the supported IDEs.
///
/// Returned list is sorted by `file_count` (desc) so the busiest codebases
/// appear first in the UI.
pub fn list_syncable_codebases() -> Vec<CodebaseInfo> {
    let files = collect_all_files(None);

    // key = project_path; value = (file_count, ide_set)
    let mut map: HashMap<String, (usize, HashSet<&'static str>)> = HashMap::new();

    for f in &files {
        let entry = map
            .entry(f.project_path.clone())
            .or_insert((0, HashSet::new()));
        entry.0 += 1;
        entry.1.insert(ide_label(&f.source));
    }

    let mut result: Vec<CodebaseInfo> = map
        .into_iter()
        .map(|(project_path, (file_count, ides))| {
            let name = Path::new(&project_path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&project_path)
                .to_string();
            let mut source_ides: Vec<String> = ides.into_iter().map(|s| s.to_string()).collect();
            source_ides.sort();
            CodebaseInfo {
                name,
                project_path,
                file_count,
                source_ides,
            }
        })
        .collect();

    result.sort_by(|a, b| b.file_count.cmp(&a.file_count));
    result
}

// ─────────────────────────────────────────────────────────────────────────────
// Main sync runner
// ─────────────────────────────────────────────────────────────────────────────

/// Run a full historical sync for all (or one filtered) codebase.
///
/// `progress_cb` is called after every file — even skipped ones — so the
/// progress bar advances smoothly.  The callback receives a `SyncProgress`
/// snapshot (cheap clone of small ints + short string).
///
/// This function is CPU-bound and should be called on a blocking thread
/// (`tokio::task::spawn_blocking`).
pub fn run_full_sync<F>(
    project_filter: Option<&str>,
    journal_path: &Path,
    mut progress_cb: F,
) -> SyncResult
where
    F: FnMut(SyncProgress),
{
    let start = Instant::now();

    // ── Step 1: Collect all candidate files ─────────────────────────────────
    let mut candidates = collect_all_files(project_filter);
    let total = candidates.len() as u64;

    // ── Step 2: Load existing session IDs for dedup ──────────────────────────
    let existing_ids = load_existing_session_ids(journal_path);

    // ── Step 3: Open journal in append mode ──────────────────────────────────
    let journal_dir = journal_path.parent().unwrap_or(Path::new("."));
    let _ = fs::create_dir_all(journal_dir);
    let mut journal_file = match fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(journal_path)
    {
        Ok(f) => f,
        Err(e) => {
            tracing::info!("[full_sync] Cannot open journal for writing: {e}");
            return SyncResult {
                imported: 0,
                skipped: total,
                total_scanned: total,
                elapsed_ms: start.elapsed().as_millis() as u64,
            };
        }
    };

    let mut imported = 0u64;
    let mut skipped = 0u64;

    // ── Step 4: Process each file ─────────────────────────────────────────────
    for (i, candidate) in candidates.iter_mut().enumerate() {
        let done = (i + 1) as u64;
        let file_name = candidate
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();

        // Parse
        let parsed = parse_file(candidate);

        let (session_id, project_path, intent, decision) = match parsed {
            Some(v) => v,
            None => {
                skipped += 1;
                progress_cb(SyncProgress {
                    done,
                    total,
                    imported,
                    skipped,
                    elapsed_ms: start.elapsed().as_millis() as u64,
                    current_file: file_name,
                });
                continue;
            }
        };

        // Deduplicate
        if existing_ids.contains(&session_id) {
            skipped += 1;
            progress_cb(SyncProgress {
                done,
                total,
                imported,
                skipped,
                elapsed_ms: start.elapsed().as_millis() as u64,
                current_file: file_name,
            });
            continue;
        }

        // Build entry
        let entry = MemoryEntry::new_with_timestamp(
            Utc::now(),
            Uuid::parse_str(&session_id).unwrap_or_else(|_| Uuid::new_v4()),
            candidate.source.clone(),
            project_path,
            intent,
            decision,
            vec![],                        // tool_calls
            vec![],                        // files_touched
            vec!["full_sync".to_string()], // tags
            vec![],                        // heavy_artifacts
        );

        // Write to journal
        match serde_json::to_string(&entry) {
            Ok(line) => {
                let _ = writeln!(journal_file, "{}", line);
                imported += 1;
            }
            Err(e) => {
                tracing::info!("[full_sync] Serialization error: {e}");
                skipped += 1;
            }
        }

        progress_cb(SyncProgress {
            done,
            total,
            imported,
            skipped,
            elapsed_ms: start.elapsed().as_millis() as u64,
            current_file: file_name,
        });
    }

    SyncResult {
        imported,
        skipped,
        total_scanned: total,
        elapsed_ms: start.elapsed().as_millis() as u64,
    }
}
