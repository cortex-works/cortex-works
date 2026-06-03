//! # VS Code Copilot Chat Adapter
//!
//! Extracts chat sessions from VS Code's Copilot Chat extension by reading
//! `chatSessions/*.jsonl` files stored in VS Code's `workspaceStorage`.
//!
//! ## Storage layout (macOS)
//!
//! ```text
//! ~/Library/Application Support/Code/User/workspaceStorage/
//!   └── <workspace-hash>/
//!       ├── workspace.json          ← {"folder":"file:///real/path"}
//!       └── chatSessions/
//!           └── <session-uuid>.jsonl   ← full conversation snapshot
//! ```
//!
//! ## Change-detection strategy
//!
//! Event-driven via `notify::RecommendedWatcher` (kqueue on macOS, inotify on
//! Linux).  The watcher is registered once on the `workspaceStorage` root and
//! fires for every Create/Modify event inside any `chatSessions/` directory.
//! Only new bytes since the last processed offset are read (O(delta) I/O).
//! A 7-second silence debounce prevents duplicate journal entries.
//!
//! ## JSONL format
//!
//! Each file contains one JSON line per tick. Only the first line (kind==0)
//! is relevant. Key fields:
//! - `v.customTitle`         — session title → used as `intent`
//! - `v.requests[*].message.text` — first user message → fallback intent
//! - `v.requests[last].response[*]` where `kind` is absent → assistant text → `decision`
//! - `v.sessionId`           — session UUID

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::Result;
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::mpsc;

use super::AdapterEvent;
use crate::schema::SourceIde;

// ─────────────────────────────────────────────────────────────────────────────
// Debounce state types
// ─────────────────────────────────────────────────────────────────────────────

/// Per-session persistent state.
///
/// **Incremental reading**: `last_offset` is the byte position up to which
/// we have already parsed the `.jsonl` file.  On every tick we seek there
/// instead of re-reading the entire (potentially 100 MB+) file, giving O(delta)
/// I/O regardless of session length.
///
/// All fields except `pending` are persisted to disk.
#[derive(Serialize, Deserialize, Clone, Default)]
struct SessionState {
    /// Last known byte size of the `.jsonl` file — used as the fast-skip guard.
    last_size: u64,
    /// Byte offset of the next unread byte.  Set to `file_size` after each
    /// successful incremental read.
    last_offset: u64,
    /// Accumulated `sessionId` (filename stem until kind=0/1 provides a real id).
    session_id: String,
    /// Accumulated intent string (updated by every incremental tick).
    current_intent: String,
    /// Accumulated decision string (updated by every incremental tick).
    current_decision: String,
    /// MD5 fingerprint of the last *emitted* `(intent, decision)` pair.
    committed_hash: String,
    /// Candidate event waiting out the silence window.
    /// Skipped during serialization — always `None` after deserialization.
    #[serde(skip)]
    pending: Option<PendingEvent>,
}

/// An event observed but not yet committed — held until the hash is stable
/// for ≥10 s (AI finished streaming).
#[derive(Clone)]
struct PendingEvent {
    hash: String,
    event: AdapterEvent,
    first_seen: Instant,
}

// ─────────────────────────────────────────────────────────────────────────────
// Persistent state (config::cortexast_dir()/state/vscode_copilot_state.json)
// ─────────────────────────────────────────────────────────────────────────────

fn state_path() -> PathBuf {
    crate::config::prefer_primary_or_legacy_path(
        crate::config::cortexast_dir()
            .join("state")
            .join("vscode_copilot_state.json"),
        crate::config::legacy_cortexast_dir()
            .join("state")
            .join("vscode_copilot_state.json"),
    )
}

fn load_state() -> HashMap<String, SessionState> {
    let p = state_path();
    if let Some(parent) = p.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::fs::read_to_string(&p)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_state(states: &HashMap<String, SessionState>) {
    let p = state_path();
    if let Some(parent) = p.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(states) {
        let _ = std::fs::write(&p, json);
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Hash fingerprint (identical to cursor_cli)
// ─────────────────────────────────────────────────────────────────────────────

/// MD5 hex fingerprint of the `(intent, decision)` pair.
/// Both inputs are trimmed so whitespace drift from streaming doesn't cause
/// false hash changes.
#[inline]
fn compute_hash(intent: &str, decision: &str) -> String {
    let clean_intent = intent.trim();
    let clean_decision = decision.trim();
    let mut buf = String::with_capacity(clean_intent.len() + 1 + clean_decision.len());
    buf.push_str(clean_intent);
    buf.push('\0');
    buf.push_str(clean_decision);
    let digest = md5::compute(buf.as_bytes());
    format!("{:x}", digest)
}

// ─────────────────────────────────────────────────────────────────────────────
// Path utilities
// ─────────────────────────────────────────────────────────────────────────────

/// Returns the VS Code `workspaceStorage` root for the current OS.
///
/// | OS | Path |
/// |----|------|
/// | macOS | `~/Library/Application Support/Code/User/workspaceStorage` |
/// | Linux | `~/.config/Code/User/workspaceStorage` |
/// | Windows | `%APPDATA%\Code\User\workspaceStorage` |
pub fn vscode_workspace_storage_root() -> Result<PathBuf> {
    crate::platform::workspace_storage_root(crate::platform::IdeApp::VsCode)
}

/// Read `workspace.json` inside a workspaceStorage directory and return the
/// project folder path (stripping the `file://` URI scheme prefix).
///
/// Resolution order:
///   1. `workspace.json` → `folder` field (standard case)
///      - If `folder` points to another `workspaceStorage` dir, follow that
///        link and attempt resolution #2 there (handles VS Code "embedded WS" case).
///   2. `meta.json` → `name` field (VS Code unnamed / temp workspaces, e.g.
///      workspaces opened via `code .` without an explicit .code-workspace file)
pub fn read_workspace_project_path(storage_dir: &Path) -> Option<String> {
    // ── 1. workspace.json ───────────────────────────────────────────────────
    if let Some(path) = try_workspace_json(storage_dir) {
        return Some(path);
    }
    // ── 2. meta.json (unnamed workspace fallback) ───────────────────────────
    try_meta_json_name(storage_dir)
}

/// Enumerate all project paths currently visible in VS Code workspaceStorage.
///
/// This lets cortex-sync bootstrap rules immediately at daemon startup even
/// before the first chat-session event is emitted.
pub fn list_workspace_project_paths() -> Vec<String> {
    let root = match vscode_workspace_storage_root() {
        Ok(r) => r,
        Err(_) => return vec![],
    };
    let entries = match std::fs::read_dir(root) {
        Ok(v) => v,
        Err(_) => return vec![],
    };

    let mut out = Vec::new();
    for entry in entries.flatten() {
        if !entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            continue;
        }
        if let Some(path) = read_workspace_project_path(&entry.path()) {
            if !path.is_empty() {
                out.push(path);
            }
        }
    }
    out
}
/// Returns `true` if `s` is an opaque workspace identifier that carries no
/// useful project context.
///
/// Two cases are treated as opaque:
/// - `"Unknown Project"` — placeholder emitted when `workspace.json` is absent.
/// - A 32-character lowercase hex string — the raw MD5 hash VS Code uses as
///   the workspace storage directory name before a `workspace.json` is written.
///
/// Events with opaque paths are dropped before entering the pending queue to
/// prevent hash-path bloat in the memory journal.
#[inline]
fn is_opaque_path(s: &str) -> bool {
    s == "Unknown Project" || (s.len() == 32 && s.chars().all(|c| c.is_ascii_hexdigit()))
}
/// Try reading the `workspace.json` `folder` field.  If the resolved path
/// points to another workspaceStorage directory, follow it once and try
/// `meta.json` there.
///
/// Also handles multi-root workspaces where VS Code stores a `workspace` field
/// pointing to a `.code-workspace` file instead of a `folder` field.
fn try_workspace_json(storage_dir: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(storage_dir.join("workspace.json")).ok()?;
    let v: Value = serde_json::from_str(&raw).ok()?;

    // ── Case A: single-folder workspace ─────────────────────────────────────
    if let Some(folder) = v.get("folder").and_then(Value::as_str) {
        let path = decode_file_uri_to_path(folder);

        if !path.is_empty() {
            // If the folder *itself* points into another workspaceStorage dir
            // (VS Code "embedded" workspace), follow the link once.
            if path.contains("workspaceStorage") {
                let linked = std::path::Path::new(&path);
                if linked.is_dir() {
                    if let Some(name) = try_meta_json_name(linked) {
                        return Some(name);
                    }
                }
            }
            return Some(path);
        }
    }

    // ── Case B: multi-root / .code-workspace ────────────────────────────────
    // VS Code stores `{"workspace": "file:///path/to/project.code-workspace"}`
    // for multi-root workspaces.  We use the *directory* that contains the
    // `.code-workspace` file as the effective project root, optionally reading
    // the workspace file itself to surface the first folder it lists.
    if let Some(ws_uri) = v.get("workspace").and_then(Value::as_str) {
        let ws_path = decode_file_uri_to_path(ws_uri);
        if !ws_path.is_empty() {
            // Try to read the .code-workspace JSON and return the first "path"
            // from its "folders" array as the effective root.
            if let Ok(ws_raw) = std::fs::read_to_string(&ws_path) {
                if let Ok(ws_val) = serde_json::from_str::<Value>(&ws_raw) {
                    if let Some(first_folder) = ws_val
                        .get("folders")
                        .and_then(Value::as_array)
                        .and_then(|arr| arr.first())
                        .and_then(|f| f.get("path"))
                        .and_then(Value::as_str)
                    {
                        let ws_dir = std::path::Path::new(&ws_path)
                            .parent()
                            .unwrap_or(std::path::Path::new("/"));
                        // "path" entries in .code-workspace can be relative or absolute.
                        let resolved = if std::path::Path::new(first_folder).is_absolute() {
                            first_folder.to_string()
                        } else {
                            ws_dir.join(first_folder).to_string_lossy().to_string()
                        };
                        if !resolved.is_empty() {
                            let resolved_path = PathBuf::from(&resolved);
                            if let Ok(canonical) = resolved_path.canonicalize() {
                                return Some(canonical.to_string_lossy().to_string());
                            }
                            return Some(resolved);
                        }
                    }
                }
            }
            // Fallback: use the directory of the .code-workspace file itself.
            if let Some(parent) = std::path::Path::new(&ws_path).parent() {
                let s = parent.to_string_lossy().to_string();
                if !s.is_empty() {
                    return Some(s);
                }
            }
        }
    }

    None
}

/// Try reading the `meta.json` `name` field (VS Code unnamed workspace).
fn try_meta_json_name(storage_dir: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(storage_dir.join("meta.json")).ok()?;
    let v: Value = serde_json::from_str(&raw).ok()?;
    let name = v.get("name").and_then(Value::as_str)?.trim();
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

/// Minimal URI percent-decode — handles the characters that commonly appear
/// in `file://` workspace paths on macOS / Windows.
///
/// Also exported as `decode_uri_component_pub` for use by sibling modules.
pub fn decode_uri_component_pub(s: &str) -> String {
    decode_uri_component(s)
}

fn decode_uri_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            ) {
                out.push((h * 16 + l) as u8 as char);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}

fn decode_file_uri_to_path(uri: &str) -> String {
    let decoded = decode_uri_component(uri);
    let Some(rest) = decoded.strip_prefix("file://") else {
        return decoded;
    };

    #[cfg(unix)]
    {
        // Normalize accidental file:////... into /... while preserving absolute paths.
        let mut normalized = rest.to_string();
        while normalized.starts_with("//") {
            normalized.remove(0);
        }
        if normalized.starts_with('/') {
            normalized
        } else {
            format!("/{normalized}")
        }
    }

    #[cfg(not(unix))]
    {
        rest.to_string()
    }
}

/// Best-effort fallback when `workspace.json` / `meta.json` are missing.
///
/// Scans the chat session JSONL payload for the first `file://` URI and
/// derives a stable local project root from it.
fn infer_project_path_from_chat_session(jsonl_path: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(jsonl_path).ok()?;
    let uri = extract_first_file_uri(&raw)?;
    let raw_path = decode_file_uri_to_path(&uri);
    if raw_path.is_empty() {
        return None;
    }

    let mut path = PathBuf::from(raw_path);
    if path.extension().is_some_and(|e| e == "code-workspace") || path.is_file() {
        path = path.parent()?.to_path_buf();
    }
    if !path.is_absolute() {
        return None;
    }

    Some(derive_project_root(path).to_string_lossy().to_string())
}

fn extract_first_file_uri(text: &str) -> Option<String> {
    let marker = "file://";
    let start = text.find(marker)?;
    let tail = &text[start..];
    let end = tail
        .find(|c: char| matches!(c, '"' | '\'' | '\n' | '\r' | ' ' | ')' | ']' | '}' | ','))
        .unwrap_or(tail.len());
    Some(tail[..end].to_string())
}

fn derive_project_root(path: PathBuf) -> PathBuf {
    let mut current = path.as_path();
    loop {
        if current.join(".git").exists()
            || current.join("Cargo.toml").exists()
            || current.join("package.json").exists()
            || current.join("pyproject.toml").exists()
            || current.join("go.mod").exists()
        {
            return current.to_path_buf();
        }
        if let Some(parent) = current.parent() {
            current = parent;
        } else {
            break;
        }
    }
    path
}

/// Return all `<storage_dir>/chatSessions/*.jsonl` file paths.
pub fn list_chat_sessions(storage_dir: &Path) -> Vec<PathBuf> {
    let chat_dir = storage_dir.join("chatSessions");
    if !chat_dir.exists() {
        return vec![];
    }

    std::fs::read_dir(&chat_dir)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("jsonl"))
        .collect()
}

// ─────────────────────────────────────────────────────────────────────────────
// JSONL parsing
// ─────────────────────────────────────────────────────────────────────────────

/// Extract ALL user messages (concatenated as intent) and ALL assistant
/// response parts (concatenated as decision) from a `requests` array.
/// Turns are joined with `"\n\n"` to preserve per-turn boundaries.
/// Updates the output vars in-place, appending to any existing content.
fn extract_from_requests(requests: &[Value], intent: &mut String, decision: &mut String) {
    for req in requests {
        // Every user message contributes to the intent transcript.
        if let Some(text) = req
            .get("message")
            .and_then(|m| m.get("text"))
            .and_then(Value::as_str)
        {
            if !text.is_empty() {
                if !intent.is_empty() {
                    intent.push_str("\n\n");
                }
                intent.push_str(text);
            }
        }

        // Every assistant response part where `kind` is absent / null contributes
        // to the decision transcript — forward order preserves natural flow.
        if let Some(response) = req.get("response").and_then(Value::as_array) {
            for part in response {
                let kind_missing = part.get("kind").map(Value::is_null).unwrap_or(true);
                if kind_missing {
                    if let Some(val) = part.get("value").and_then(Value::as_str) {
                        if !val.is_empty() {
                            if !decision.is_empty() {
                                decision.push_str("\n\n");
                            }
                            decision.push_str(val);
                        }
                    }
                }
            }
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Core delta-line processor (shared between full-parse and incremental reads)
// ─────────────────────────────────────────────────────────────────────────────

/// Apply a stream of JSONL delta lines to the running `(session_id, intent,
/// decision)` state.
///
/// The caller passes the *current* accumulated values as mutable references so
/// incremental ticks carry forward results from previous ticks without needing
/// to re-read the entire file.  On the very first read (`last_offset == 0`) the
/// mutable refs start as empty strings and are populated from scratch.
fn apply_delta_lines<R: std::io::BufRead>(
    reader: R,
    session_id: &mut String,
    intent: &mut String,
    decision: &mut String,
) {
    // Carry-forward values so incremental patches update rather than reset.
    let mut custom_title = intent.clone();
    let mut last_assistant = decision.clone();
    let mut first_user_msg = String::new();
    let mut any_content = false;

    for line in reader.lines() {
        let line = match line {
            Ok(l) => l,
            Err(_) => break, // I/O error on a seek boundary — stop safely
        };
        if line.trim().is_empty() {
            continue;
        }

        let obj: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(_) => continue, // partial write or corrupt line — skip
        };
        any_content = true;

        match obj.get("kind").and_then(Value::as_i64) {
            // ── kind=0: initial snapshot ──────────────────────────────────
            Some(0) => {
                let v = match obj.get("v") {
                    Some(v) if v.is_object() => v,
                    _ => continue,
                };
                if let Some(sid) = v.get("sessionId").and_then(Value::as_str) {
                    if !sid.is_empty() {
                        *session_id = sid.to_string();
                    }
                }
                if let Some(t) = v.get("customTitle").and_then(Value::as_str) {
                    if !t.is_empty() {
                        custom_title = t.to_string();
                    }
                }
                if let Some(reqs) = v.get("requests").and_then(Value::as_array) {
                    extract_from_requests(reqs, &mut first_user_msg, &mut last_assistant);
                }
            }
            // ── kind=1: set operation ──────────────────────────────────────
            Some(1) => {
                let k = obj.get("k").and_then(Value::as_array);
                let v = obj.get("v");
                if let (Some(k), Some(v)) = (k, v) {
                    let path_keys: Vec<&str> = k.iter().filter_map(Value::as_str).collect();
                    match path_keys.as_slice() {
                        ["customTitle"] => {
                            if let Some(t) = v.as_str() {
                                if !t.is_empty() {
                                    custom_title = t.to_string();
                                }
                            }
                        }
                        ["sessionId"] => {
                            if let Some(sid) = v.as_str() {
                                *session_id = sid.to_string();
                            }
                        }
                        _ => {}
                    }
                }
            }
            // ── kind=2: array-append operation ────────────────────────────
            Some(2) => {
                let k = obj.get("k").and_then(Value::as_array);
                let v = obj.get("v").and_then(Value::as_array);
                if let (Some(k), Some(v)) = (k, v) {
                    let path_keys: Vec<&str> = k.iter().filter_map(Value::as_str).collect();
                    if matches!(path_keys.as_slice(), ["requests"] | ["requests", ..]) {
                        extract_from_requests(v, &mut first_user_msg, &mut last_assistant);
                    }
                }
            }
            _ => {}
        }
    }

    if !any_content && intent.is_empty() && decision.is_empty() {
        return; // nothing in this batch and nothing accumulated yet
    }

    // Resolve intent: customTitle → first user message → assistant prefix
    let final_intent = if !custom_title.is_empty() {
        custom_title
    } else if !first_user_msg.is_empty() {
        first_user_msg
    } else if !last_assistant.is_empty() {
        last_assistant.clone()
    } else {
        return; // session has lines but nothing useful yet
    };

    *intent = final_intent;
    *decision = last_assistant;
}

/// Incremental O(delta) reader.  Opens `path`, seeks to `from_offset`, reads
/// only the new lines, and updates the running state in-place.
///
/// Returns `new_file_size` as the new offset (store it as `last_offset`).  On
/// any I/O failure the *original* `from_offset` is returned unchanged so the
/// next tick retries from the same position.
fn read_new_lines(
    path: &Path,
    from_offset: u64,
    new_file_size: u64,
    session_id: &mut String,
    intent: &mut String,
    decision: &mut String,
) -> u64 {
    use std::io::{BufReader, Seek, SeekFrom};

    let mut file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(_) => return from_offset,
    };
    if from_offset > 0 {
        if file.seek(SeekFrom::Start(from_offset)).is_err() {
            return from_offset;
        }
    }
    // Seed session_id from filename stem when not yet known.
    if session_id.is_empty() {
        *session_id = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
    }
    apply_delta_lines(BufReader::new(file), session_id, intent, decision);
    new_file_size
}

/// Parse a VS Code Copilot chat session JSONL file **from scratch**.
///
/// **Used during first-run bootstrap and in unit tests only.**
/// The live watcher calls [`read_new_lines`] for incremental O(delta) reads.
///
/// The JSONL uses an incremental-delta log format:
/// - **kind=0** — initial snapshot
/// - **kind=1** — set operation: `{k: ["field"], v: newValue}`
/// - **kind=2** — array-append operation: `{k: ["field"], v: [items…]}`
///
/// Returns `(session_id, intent, decision)`.
pub fn parse_chat_session(path: &Path) -> Option<(String, String, String)> {
    use std::io::BufReader;
    let file = std::fs::File::open(path).ok()?;
    let mut session_id = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string();
    let mut intent = String::new();
    let mut decision = String::new();
    apply_delta_lines(
        BufReader::new(file),
        &mut session_id,
        &mut intent,
        &mut decision,
    );
    if intent.is_empty() && decision.is_empty() {
        return None;
    }
    Some((session_id, intent, decision))
}

// ─────────────────────────────────────────────────────────────────────────────
// VSCodeCopilotWatcher — OS-level file watching, no interval polling
// ─────────────────────────────────────────────────────────────────────────────

/// Monitors `workspaceStorage` using OS filesystem events (kqueue / inotify /
/// ReadDirectoryChangesW) instead of interval polling.
///
/// **Architecture:**
/// - `notify::RecommendedWatcher` watches the entire `workspaceStorage` root
///   recursively at near-zero CPU cost between events.
/// - Only `*.jsonl` files whose path contains a `chatSessions` component are
///   processed — everything else is dropped in the filter.
/// - State is only allocated for files that *actually receive write events*
///   while the daemon is running (“Lazy Sync”). No startup directory scan.
/// - Debounce: a 3-second silence window is checked each time the 1-second
///   `recv_timeout` fires.  This iterates only the small in-memory
///   `session_states` map, never touching the filesystem.
pub struct VSCodeCopilotWatcher {
    storage_root: PathBuf,
    tx: mpsc::Sender<AdapterEvent>,
    /// Per-session state.  Only populated on first write-event for each file.
    /// `committed_hash` and `last_offset` survive restarts via the state file.
    session_states: HashMap<String, SessionState>,
}

impl VSCodeCopilotWatcher {
    pub fn new(tx: mpsc::Sender<AdapterEvent>) -> Result<Self> {
        let storage_root = vscode_workspace_storage_root()?;
        let session_states = load_state();
        tracing::info!(
            "[vscode_copilot] Watching {} — event-driven (no polling). \
             Loaded {} persisted session offset(s).",
            storage_root.display(),
            session_states.len()
        );
        Ok(Self {
            storage_root,
            tx,
            session_states,
        })
    }

    fn bootstrap_existing_sessions(&mut self) {
        let entries = match std::fs::read_dir(&self.storage_root) {
            Ok(entries) => entries,
            Err(error) => {
                tracing::info!(
                    "[vscode_copilot] startup scan skipped for {}: {error}",
                    self.storage_root.display()
                );
                return;
            }
        };

        let mut scanned = 0usize;
        for entry in entries.flatten() {
            let storage_dir = entry.path();
            if !storage_dir.is_dir() {
                continue;
            }

            self.maybe_bootstrap_from_path(&storage_dir);

            for session in list_chat_sessions(&storage_dir) {
                scanned += 1;
                self.handle_file_event(&session);
            }
        }

        if scanned > 0 {
            tracing::info!(
                "[vscode_copilot] startup scan queued {} existing Copilot session(s)",
                scanned
            );
        }
    }

    /// Run the watcher synchronously.  Call from `tokio::task::spawn_blocking`.
    pub fn run_blocking(mut self, shutdown_rx: tokio::sync::watch::Receiver<bool>) {
        let (notify_tx, notify_rx) = std::sync::mpsc::channel();
        let mut watcher = match RecommendedWatcher::new(
            notify_tx,
            notify::Config::default().with_poll_interval(std::time::Duration::from_secs(2)),
        ) {
            Ok(w) => w,
            Err(e) => {
                tracing::error!("[vscode_copilot] cannot create watcher: {e}");
                return;
            }
        };

        if let Err(e) = watcher.watch(&self.storage_root, RecursiveMode::Recursive) {
            tracing::info!(
                "[vscode_copilot] cannot watch {}: {e}",
                self.storage_root.display()
            );
            // Fall through — caller already logged the error; daemon continues for other adapters.
            return;
        }
        tracing::info!(
            "[vscode_copilot] Active — OS events only (kqueue/inotify). Zero CPU between writes."
        );

        self.bootstrap_existing_sessions();

        loop {
            // Check shutdown before blocking on the channel.
            if *shutdown_rx.borrow() {
                tracing::info!("[vscode_copilot] Shutdown — saving state.");
                save_state(&self.session_states);
                break;
            }

            // Block for up to 1 second. The 1-second cadence drives the
            // debounce timeout check without any separate timer task.
            match notify_rx.recv_timeout(std::time::Duration::from_secs(1)) {
                Ok(Ok(event)) => match event.kind {
                    EventKind::Modify(_) | EventKind::Create(_) => {
                        for path in event.paths {
                            self.maybe_bootstrap_from_path(&path);
                            if self.is_copilot_jsonl(&path) {
                                self.handle_file_event(&path);
                            }
                        }
                    }
                    _ => {}
                },
                Ok(Err(e)) => tracing::warn!("[vscode_copilot] notify error: {e}"),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {} // normal
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    tracing::info!("[vscode_copilot] Notify channel disconnected.");
                    break;
                }
            }

            // ── Debounce timeout sweep (O(active-sessions), no disk I/O) ────────
            self.check_debounce_timeouts();
        }
    }

    // ─────────────────────────────────────────────────────────────────────────────
    // Helpers
    // ─────────────────────────────────────────────────────────────────────────────

    /// Return `true` iff `path` is a `.jsonl` file inside a `chatSessions/`
    /// directory — the only files VS Code Copilot Chat ever writes.
    #[inline]
    fn is_copilot_jsonl(&self, path: &Path) -> bool {
        path.extension().and_then(|e| e.to_str()) == Some("jsonl")
            && path.components().any(|c| c.as_os_str() == "chatSessions")
    }

    fn maybe_bootstrap_from_path(&self, path: &Path) {
        let storage_dir = if self.is_copilot_jsonl(path) {
            path.parent().and_then(|p| p.parent())
        } else {
            path.parent()
        };

        let Some(storage_dir) = storage_dir else {
            return;
        };
        let Some(project_path) = read_workspace_project_path(storage_dir) else {
            return;
        };

        // The bootstrapper itself holds the zero-cost OnceLock HashSet guard.
        crate::bootstrapper::run_for_project_with_ide(
            std::path::Path::new(&project_path),
            Some("vscode"),
        );
    }

    /// Handle a single FS write/create event for a `.jsonl` session file.
    ///
    /// 1. Reads only the *new* bytes since `last_offset` (O(delta) I/O).
    /// 2. Updates the accumulated `current_intent` / `current_decision`.
    /// 3. Computes a hash fingerprint and sets/resets the pending debounce entry.
    fn handle_file_event(&mut self, jsonl_path: &Path) {
        let key = jsonl_path.to_string_lossy().into_owned();
        let filename = jsonl_path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();

        let file_size = match std::fs::metadata(jsonl_path) {
            Ok(m) => m.len(),
            Err(_) => return,
        };
        if file_size == 0 {
            return;
        }

        // Clone out the fields we need to pass to read_new_lines.
        let (from_offset, mut rn_sid, mut rn_intent, mut rn_dec) = {
            let s = self.session_states.entry(key.clone()).or_default();
            (
                s.last_offset,
                s.session_id.clone(),
                s.current_intent.clone(),
                s.current_decision.clone(),
            )
        };

        // O(delta) incremental read — only new bytes are processed.
        let new_offset = read_new_lines(
            jsonl_path,
            from_offset,
            file_size,
            &mut rn_sid,
            &mut rn_intent,
            &mut rn_dec,
        );

        // Write results back into state.
        {
            let s = self.session_states.get_mut(&key).unwrap();
            s.last_size = file_size;
            s.last_offset = new_offset;
            if !rn_sid.is_empty() {
                s.session_id = rn_sid.clone();
            }
            s.current_intent = rn_intent.clone();
            s.current_decision = rn_dec.clone();
        }

        if rn_intent.is_empty() && rn_dec.is_empty() {
            return; // Nothing parseable in this session yet.
        }

        let current_hash = compute_hash(&rn_intent, &rn_dec);

        // Already emitted this exact content — suppress.
        if self
            .session_states
            .get(&key)
            .map_or(false, |s| s.committed_hash == current_hash)
        {
            self.session_states.get_mut(&key).unwrap().pending = None;
            return;
        }

        // Resolve project_path from workspace.json two levels up the path.
        // Path layout: <storageRoot>/<hash>/chatSessions/<uuid>.jsonl
        let project_path = jsonl_path
            .parent() // chatSessions/
            .and_then(|p| p.parent()) // <hash>/
            .and_then(|ws| read_workspace_project_path(ws))
            .or_else(|| infer_project_path_from_chat_session(jsonl_path))
            // Fallback: the storage dir basename is an opaque MD5 hash.
            // Show "Unknown Project" rather than leaking the ugly hash string.
            .unwrap_or_else(|| "Unknown Project".to_string());

        // Drop events with opaque paths (MD5 hash dir names or "Unknown Project").
        // These carry no useful codebase context and pollute the timeline.
        if is_opaque_path(&project_path) {
            tracing::info!(
                "[vscode_copilot] {filename}: dropping event — opaque path {project_path:?}"
            );
            return;
        }

        let session_id = if rn_sid.is_empty() {
            jsonl_path
                .file_stem()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_string()
        } else {
            rn_sid
        };

        let state = self.session_states.get_mut(&key).unwrap();
        match &state.pending {
            // Same hash as the current pending — still within silence window.
            Some(p) if p.hash == current_hash => {
                // `check_debounce_timeouts` will emit when 7 s have elapsed.
                tracing::info!("[vscode_copilot] {filename}: hash stable, awaiting 3 s silence…");
            }
            // New or changed hash — reset the silence countdown.
            _ => {
                state.pending = Some(PendingEvent {
                    hash: current_hash,
                    event: AdapterEvent {
                        source: SourceIde::VSCode,
                        session_id,
                        project_path,
                        intent: rn_intent,
                        decision: rn_dec,
                        files_touched: vec![],
                        tags: vec!["vscode_copilot".to_string(), "auto_captured".to_string()],
                    },
                    first_seen: Instant::now(),
                });
                tracing::info!("[vscode_copilot] {filename}: pending (silence countdown reset)");
            }
        }
    }

    /// Sweep all in-memory sessions and emit any whose pending hash has been
    /// stable for ≥7 seconds.  Runs every ~1 second, touches no files.
    fn check_debounce_timeouts(&mut self) {
        let mut to_emit: Vec<(String, AdapterEvent, String)> = vec![];

        for (key, state) in &self.session_states {
            if let Some(ref p) = state.pending {
                if p.first_seen.elapsed().as_secs() >= 3 {
                    to_emit.push((key.clone(), p.event.clone(), p.hash.clone()));
                }
            }
        }

        if to_emit.is_empty() {
            return;
        }

        for (key, event, hash) in to_emit {
            let fname = PathBuf::from(&key);
            let fname = fname.file_name().unwrap_or_default().to_string_lossy();
            if let Err(e) = self.tx.blocking_send(event) {
                tracing::warn!("[vscode_copilot] channel closed: {e}");
            } else {
                tracing::info!("[vscode_copilot] {fname}: emitted after ≥3 s silence");
            }
            if let Some(s) = self.session_states.get_mut(&key) {
                s.committed_hash = hash;
                s.pending = None;
            }
        }
        save_state(&self.session_states);
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Tests
// ─────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::NamedTempFile;

    /// Write a single kind=0 session snapshot JSONL with title and one request.
    fn write_kind0_session(title: &str, user_msg: &str, assistant_reply: &str) -> NamedTempFile {
        let mut f = NamedTempFile::new().unwrap();
        let session = serde_json::json!({
            "kind": 0,
            "v": {
                "sessionId": "test-session-uuid",
                "customTitle": title,
                "requests": [{
                    "message": { "text": user_msg },
                    "response": [
                        { "kind": "thinking", "value": "thinking..." },
                        { "value": assistant_reply }
                    ]
                }]
            }
        });
        writeln!(f, "{}", session).unwrap();
        f
    }

    #[test]
    fn parse_extracts_title_and_assistant_reply() {
        let f = write_kind0_session("My session title", "user question", "assistant answer");
        let (sid, intent, decision) = parse_chat_session(f.path()).unwrap();
        assert_eq!(sid, "test-session-uuid");
        assert_eq!(intent, "My session title");
        assert_eq!(decision, "assistant answer");
    }

    #[test]
    fn parse_falls_back_to_user_message_when_no_title() {
        let f = write_kind0_session("", "fallback user intent", "some reply");
        let (sid, intent, decision) = parse_chat_session(f.path()).unwrap();
        assert_eq!(sid, "test-session-uuid");
        assert_eq!(intent, "fallback user intent");
        assert_eq!(decision, "some reply");
    }

    #[test]
    fn parse_skips_thinking_parts() {
        let mut f = NamedTempFile::new().unwrap();
        let session = serde_json::json!({
            "kind": 0,
            "v": {
                "sessionId": "s1",
                "customTitle": "T",
                "requests": [{
                    "message": { "text": "q" },
                    "response": [
                        { "kind": "thinking", "value": "intermediate" },
                        { "kind": "thinking", "value": "" },
                        { "value": "final answer" }
                    ]
                }]
            }
        });
        writeln!(f, "{}", session).unwrap();
        let (_, _, decision) = parse_chat_session(f.path()).unwrap();
        assert_eq!(decision, "final answer");
    }

    #[test]
    fn parse_incremental_format_kind1_title_kind2_requests() {
        // Simulates the large-session format: sparse kind=0, then delta updates.
        let mut f = NamedTempFile::new().unwrap();
        let init = serde_json::json!({ "kind": 0, "v": { "version": 3 } });
        let title_update = serde_json::json!({
            "kind": 1, "k": ["customTitle"], "v": "Incremental session title"
        });
        let req_append = serde_json::json!({
            "kind": 2, "k": ["requests"], "v": [{
                "message": { "text": "incremental user msg" },
                "response": [{ "value": "incremental reply" }]
            }]
        });
        writeln!(f, "{}", init).unwrap();
        writeln!(f, "{}", title_update).unwrap();
        writeln!(f, "{}", req_append).unwrap();
        let (_, intent, decision) = parse_chat_session(f.path()).unwrap();
        assert_eq!(intent, "Incremental session title");
        assert_eq!(decision, "incremental reply");
    }

    #[test]
    fn parse_returns_none_for_empty_file() {
        let f = NamedTempFile::new().unwrap();
        assert!(parse_chat_session(f.path()).is_none());
    }

    /// When there is no title or user message but there IS an assistant reply,
    /// the reply is used as the intent (filter disabled — capture everything with content).
    #[test]
    fn parse_uses_assistant_reply_as_intent_fallback() {
        let f = write_kind0_session("", "", "assistant reply fallback");
        let (_, intent, decision) = parse_chat_session(f.path()).unwrap();
        assert_eq!(intent, "assistant reply fallback");
        assert_eq!(decision, "assistant reply fallback");
    }

    #[test]
    fn workspace_project_path_strips_file_uri() {
        let dir = tempfile::tempdir().unwrap();
        let wj = dir.path().join("workspace.json");
        std::fs::write(&wj, r#"{"folder":"file:///Users/hero/myproject"}"#).unwrap();
        let path = read_workspace_project_path(dir.path()).unwrap();
        assert_eq!(path, "/Users/hero/myproject");
    }

    #[test]
    fn workspace_project_path_from_code_workspace_uri() {
        let dir = tempfile::tempdir().unwrap();
        let ws_dir = tempfile::tempdir().unwrap();
        let ws_file = ws_dir.path().join("demo.code-workspace");
        std::fs::write(&ws_file, r#"{"folders":[{"path":"."}]}"#).unwrap();
        let wj = dir.path().join("workspace.json");
        std::fs::write(
            &wj,
            format!("{{\"workspace\":\"file://{}\"}}", ws_file.to_string_lossy()),
        )
        .unwrap();

        let path = read_workspace_project_path(dir.path()).unwrap();
        let got = std::path::PathBuf::from(path).canonicalize().unwrap();
        let expected = ws_dir.path().canonicalize().unwrap();
        assert_eq!(got, expected);
    }

    #[test]
    fn infer_project_path_from_chat_session_file_uri() {
        let repo = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(repo.path().join(".git")).unwrap();
        let nested = repo.path().join("src").join("main.rs");
        std::fs::create_dir_all(nested.parent().unwrap()).unwrap();

        let mut f = NamedTempFile::new().unwrap();
        writeln!(
            f,
            "{{\"kind\":2,\"k\":[\"requests\",1,\"response\"],\"v\":[{{\"value\":\"Read file:///{}\"}}]}}",
            nested.to_string_lossy()
        )
        .unwrap();

        let path = infer_project_path_from_chat_session(f.path()).unwrap();
        let got = std::path::PathBuf::from(path).canonicalize().unwrap();
        let expected = repo.path().canonicalize().unwrap();
        assert_eq!(got, expected);
    }
}
