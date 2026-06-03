//! # Antigravity Chat Adapter
//!
//! Extracts chat sessions from Antigravity (Google's Go-based AI coding IDE)
//! by reading `*.metadata.json` files stored in the Antigravity brain directory.
//!
//! ## Storage layout (macOS)
//!
//! ```text
//! ~/.gemini/antigravity/brain/
//!   └── <session-uuid>/
//!       ├── task.md.metadata.json              ← {"summary":"..."}  ← intent
//!       ├── implementation_plan.md.metadata.json ← {"summary":"..."}  ← decision (preferred)
//!       ├── walkthrough.md.metadata.json        ← {"summary":"..."}  ← decision (fallback)
//!       ├── task.md                             ← markdown with file:/// links → project path
//!       ├── implementation_plan.md
//!       └── walkthrough.md
//! ```
//!
//! ## Change-detection strategy
//!
//! Event-driven via `notify::RecommendedWatcher` (kqueue on macOS, inotify on
//! Linux).  Watches `~/.gemini/antigravity/brain/` recursively; fires on any
//! `*.metadata.json` Create/Modify event.  A 3-second silence debounce prevents
//! duplicate journal entries.  A startup scan emits any sessions not yet committed.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::Result;
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use super::AdapterEvent;
use crate::schema::SourceIde;

// ─────────────────────────────────────────────────────────────────────────────
// Debounce state types
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Serialize, Deserialize, Clone, Default)]
struct SessionState {
    committed_hash: String,
    /// Best intent we've seen for this session — preserved across generic overwrites
    /// such as "Updated task" that Antigravity writes during phase transitions.
    #[serde(default)]
    sticky_intent: Option<String>,
    /// Best project path we've seen — preserved even if Antigravity stops writing
    /// `file:///` markers in later updates to the brain files.
    #[serde(default)]
    sticky_project_path: Option<String>,
}

#[derive(Clone)]
struct PendingEvent {
    hash: String,
    event: AdapterEvent,
    first_seen: Instant,
}

// ─────────────────────────────────────────────────────────────────────────────
// Persistent state (config::cortexast_dir()/state/antigravity_state.json)
// ─────────────────────────────────────────────────────────────────────────────

fn state_path() -> PathBuf {
    crate::config::prefer_primary_or_legacy_path(
        crate::config::cortexast_dir()
            .join("state")
            .join("antigravity_state.json"),
        crate::config::legacy_cortexast_dir()
            .join("state")
            .join("antigravity_state.json"),
    )
}

fn load_state() -> HashMap<String, SessionState> {
    let p = state_path();
    if let Some(parent) = p.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut states: HashMap<String, SessionState> = std::fs::read_to_string(&p)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();

    // ── Migration: purge bad sticky_intent values ─────────────────────────
    // If a previous run incorrectly saved a phase-transition label as
    // sticky_intent (e.g. "Updating completed tasks."), clear it AND reset
    // committed_hash so the session re-emits with refreshed metadata.
    let mut migrated = false;
    for state in states.values_mut() {
        if let Some(ref si) = state.sticky_intent.clone() {
            if is_generic_intent(si) {
                tracing::info!(
                    "[antigravity] migration: clearing bad sticky_intent {:?}",
                    si
                );
                state.sticky_intent = None;
                state.committed_hash = String::new(); // force re-emit
                migrated = true;
            }
        }
    }
    if migrated {
        save_state(&states);
    }

    states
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
// Path + hash utilities
// ─────────────────────────────────────────────────────────────────────────────

/// Returns `~/.gemini/antigravity/brain` — the directory that contains one
/// sub-directory per Antigravity chat session.
///
/// This path is platform-independent (Antigravity is CLI-first and always
/// writes to `~/.gemini/` on all operating systems).
pub fn antigravity_brain_root() -> Result<PathBuf> {
    crate::platform::antigravity_brain_root()
}

#[inline]
fn compute_hash(intent: &str, decision: &str) -> String {
    let clean = format!("{}\0{}", intent.trim(), decision.trim());
    let digest = md5::compute(clean.as_bytes());
    format!("{:x}", digest)
}

// ─────────────────────────────────────────────────────────────────────────────
// Brain metadata extraction
// ─────────────────────────────────────────────────────────────────────────────

#[derive(serde::Deserialize, Default)]
struct MetadataFile {
    summary: Option<String>,
}

fn read_metadata(path: &Path) -> Option<MetadataFile> {
    let raw = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

// ─────────────────────────────────────────────────────────────────────────────
// Intent classification
// ─────────────────────────────────────────────────────────────────────────────

/// Returns `true` when the summary looks like a phase-transition placeholder
/// Antigravity writes when switching between tasks.  These must never overwrite
/// a previously captured meaningful intent.
///
/// Detection layers:
///   1. Very short (< 15 chars) — always generic.
///   2. Exact match / prefix of known multi-word labels.
///   3. Starts with a phase-transition verb AND the whole string is short (< 50 chars).
fn is_generic_intent(s: &str) -> bool {
    let lower = s.to_lowercase();
    let trimmed = lower.trim();
    let char_count = trimmed.chars().count();

    // Layer 1: too short to be meaningful.
    if char_count < 15 {
        return true;
    }

    // Layer 2: exact match or prefix of known phase-transition labels.
    const GENERIC_PREFIXES: &[&str] = &[
        "updated task",
        "updating task",
        "updating completed",
        "update task",
        "new task",
        "task update",
        "planning",
        "in progress",
        "task completed",
        "completed task",
        "implementation",
        "working on task",
    ];
    if GENERIC_PREFIXES
        .iter()
        .any(|p| trimmed == *p || trimmed.starts_with(p))
    {
        return true;
    }

    // Layer 3: short strings that START with a phase-transition verb.
    // e.g. "Updating completed tasks." (25 chars) — generic.
    // Long strings like "Updating the auth module to support OAuth2" (44 chars) — keep.
    if char_count < 40 {
        const PHASE_VERBS: &[&str] = &[
            "updating",
            "updated",
            "update",
            "completing",
            "completed",
            "implementing",
            "implemented",
            "planning",
            "planned",
        ];
        let first_word = trimmed.split_whitespace().next().unwrap_or("");
        if PHASE_VERBS.contains(&first_word) {
            return true;
        }
    }

    false
}

// ─────────────────────────────────────────────────────────────────────────────
// Aggressive path extraction
// ─────────────────────────────────────────────────────────────────────────────

/// Common Unix/macOS root prefixes used to detect bare absolute paths.
const ABS_PREFIXES: &[&str] = &[
    "/Users/",
    "/home/",
    "/opt/",
    "/var/",
    "/mnt/",
    "/srv/",
    "/workspace/",
    "/projects/",
    "/repos/",
    "/code/",
];

/// Resolve a path candidate: prefer an existing directory, then the parent of
/// an existing file, and finally accept any plausible absolute path as-is (it
/// may exist on a different machine that wrote the session file).
fn resolve_candidate(candidate: &str) -> Option<String> {
    let p = Path::new(candidate);
    if p.is_dir() {
        return Some(candidate.to_string());
    }
    if p.is_file() {
        if let Some(parent) = p.parent() {
            let s = parent.to_string_lossy().to_string();
            if !s.is_empty() && s != "/" {
                return Some(s);
            }
        }
    }
    // Not on this disk — accept if the path looks structurally valid.
    if candidate.starts_with('/') && candidate.len() > 3 {
        return Some(candidate.to_string());
    }
    None
}

/// Two-pass extraction:
/// 1. Explicit `file:///` URIs (most reliable, used by older Antigravity versions)
/// 2. Bare absolute paths starting with known macOS/Linux root prefixes
pub fn extract_project_path(content: &str) -> Option<String> {
    // ── Pass 1: file:/// URIs ────────────────────────────────────────────────
    for fragment in content.split("file:///").skip(1) {
        let raw: String = fragment
            .chars()
            .take_while(|c| !matches!(c, ' ' | '\n' | '\r' | '\t' | '"' | ')' | ']' | '`' | '\''))
            .collect();
        if raw.is_empty() {
            continue;
        }
        let candidate = format!("/{}", raw);
        if let Some(p) = resolve_candidate(&candidate) {
            return Some(p);
        }
    }
    // ── Pass 2: bare absolute paths ──────────────────────────────────────────
    for prefix in ABS_PREFIXES {
        let mut search_start = 0;
        while let Some(rel) = content[search_start..].find(prefix) {
            let abs_start = search_start + rel;
            let candidate: String = content[abs_start..]
                .chars()
                .take_while(|c| {
                    !matches!(c, ' ' | '\n' | '\r' | '\t' | '"' | ')' | ']' | '`' | '\'')
                })
                .collect();
            let candidate = candidate.trim_end_matches('/');
            if candidate.len() > prefix.len() {
                if let Some(p) = resolve_candidate(candidate) {
                    return Some(p);
                }
            }
            search_start = abs_start + prefix.len();
        }
    }
    None
}

struct BrainSession {
    session_id: String,
    intent: String,
    decision: String,
    project_path: String,
}

/// Extract a `BrainSession` from a brain sub-directory.
///
/// `sticky_intent` and `sticky_project_path` are the best values seen in
/// previous runs for this session.  They act as fallbacks *and* guards:
/// - If `task.md.metadata.json` contains a generic phase-transition label
///   (e.g. "Updated task"), `sticky_intent` is used instead.
/// - If no `file:///` URI or bare absolute path can be found in the markdown
///   files, `sticky_project_path` is used so we never lose a path once found.
fn read_brain_session(
    brain_dir: &Path,
    sticky_intent: Option<&str>,
    sticky_project_path: Option<&str>,
) -> Option<BrainSession> {
    let session_id = brain_dir.file_name()?.to_string_lossy().to_string();

    // intent: try task.md.metadata.json first, then implementation_plan, then
    // walkthrough — so sessions that only have an implementation_plan (no task.md)
    // are still captured rather than silently skipped.
    let raw_intent = read_metadata(&brain_dir.join("task.md.metadata.json"))
        .and_then(|m| m.summary.filter(|s| !s.is_empty()))
        .or_else(|| {
            read_metadata(&brain_dir.join("implementation_plan.md.metadata.json"))
                .and_then(|m| m.summary.filter(|s| !s.is_empty()))
        })
        .or_else(|| {
            read_metadata(&brain_dir.join("walkthrough.md.metadata.json"))
                .and_then(|m| m.summary.filter(|s| !s.is_empty()))
        })
        .unwrap_or_else(|| "Antigravity session".to_string());

    // Preserve the best intent: if the new value looks generic and we have a
    // richer sticky intent from a previous read, keep the sticky one.
    // If neither is available, fall back to the H1 heading of task.md or
    // implementation_plan.md.
    let intent = if is_generic_intent(&raw_intent) {
        sticky_intent
            .map(|s| s.to_string())
            .or_else(|| {
                // Extract first Markdown H1 heading from task.md as a meaningful fallback.
                std::fs::read_to_string(brain_dir.join("task.md"))
                    .ok()
                    .and_then(|c| {
                        c.lines()
                            .find(|l| l.starts_with("# ") && l.len() > 3)
                            .map(|l| l[2..].trim().to_string())
                            .filter(|t| !t.is_empty() && !is_generic_intent(t))
                    })
            })
            .or_else(|| {
                // Also try implementation_plan.md H1 if task.md has no heading.
                std::fs::read_to_string(brain_dir.join("implementation_plan.md"))
                    .ok()
                    .and_then(|c| {
                        c.lines()
                            .find(|l| l.starts_with("# ") && l.len() > 3)
                            .map(|l| l[2..].trim().to_string())
                            .filter(|t| !t.is_empty() && !is_generic_intent(t))
                    })
            })
            .unwrap_or(raw_intent)
    } else {
        raw_intent
    };

    let decision = {
        let mut parts = Vec::new();

        if let Ok(task) = std::fs::read_to_string(brain_dir.join("task.md")) {
            let t = task.trim();
            if !t.is_empty() {
                parts.push(format!("## Task\n{}", t));
            }
        }

        if let Ok(plan) = std::fs::read_to_string(brain_dir.join("implementation_plan.md")) {
            let t = plan.trim();
            if !t.is_empty() {
                parts.push(format!("## Plan\n{}", t));
            }
        } else if let Some(plan_meta) =
            read_metadata(&brain_dir.join("implementation_plan.md.metadata.json"))
                .and_then(|m| m.summary.filter(|s| !s.is_empty()))
        {
            parts.push(format!("## Plan\n{}", plan_meta));
        }

        if let Ok(wt) = std::fs::read_to_string(brain_dir.join("walkthrough.md")) {
            let t = wt.trim();
            if !t.is_empty() {
                parts.push(format!("## Walkthrough\n{}", t));
            }
        } else if let Some(wt_meta) = read_metadata(&brain_dir.join("walkthrough.md.metadata.json"))
            .and_then(|m| m.summary.filter(|s| !s.is_empty()))
        {
            parts.push(format!("## Walkthrough\n{}", wt_meta));
        }

        parts.join("\n\n")
    };
    if decision.is_empty() {
        return None;
    }

    // Aggressive multi-file path scan: task.md, context.md, implementation_plan.md, walkthrough.md.
    // Falls back to the persisted sticky_project_path if none found in current files.
    let project_path = None
        .or_else(|| {
            extract_project_path(
                &std::fs::read_to_string(brain_dir.join("task.md")).unwrap_or_default(),
            )
        })
        .or_else(|| {
            extract_project_path(
                &std::fs::read_to_string(brain_dir.join("context.md")).unwrap_or_default(),
            )
        })
        .or_else(|| {
            extract_project_path(
                &std::fs::read_to_string(brain_dir.join("implementation_plan.md"))
                    .unwrap_or_default(),
            )
        })
        .or_else(|| {
            extract_project_path(
                &std::fs::read_to_string(brain_dir.join("walkthrough.md")).unwrap_or_default(),
            )
        })
        .or_else(|| sticky_project_path.map(|s| s.to_string()))
        .unwrap_or_else(|| "Unknown Project".to_string());

    Some(BrainSession {
        session_id,
        intent,
        decision,
        project_path,
    })
}

// ─────────────────────────────────────────────────────────────────────────────
// AntigravityWatcher — brain-directory watcher
// ─────────────────────────────────────────────────────────────────────────────

/// Monitors `~/.gemini/antigravity/brain/` for new/modified `*.metadata.json`
/// files. Each sub-directory is one Antigravity session; intent + decision are
/// extracted from `task.md.metadata.json` and `implementation_plan.md.metadata.json`.
pub struct AntigravityWatcher {
    tx: mpsc::Sender<AdapterEvent>,
    brain_root: PathBuf,
}

impl AntigravityWatcher {
    pub fn new(tx: mpsc::Sender<AdapterEvent>) -> Result<Self> {
        let brain_root = antigravity_brain_root()?;
        Ok(Self { tx, brain_root })
    }

    pub fn run_blocking(self, shutdown_rx: tokio::sync::watch::Receiver<bool>) {
        let root = &self.brain_root;
        if !root.exists() {
            tracing::info!("[antigravity] brain root not found: {root:?} — idle.");
            while !*shutdown_rx.borrow() {
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
            return;
        }

        let mut states: HashMap<String, SessionState> = load_state();
        let mut pending: HashMap<String, PendingEvent> = HashMap::new();

        // Startup scan — emit any sessions not yet committed.
        if let Ok(entries) = std::fs::read_dir(root) {
            for entry in entries.filter_map(|e| e.ok()) {
                let dir = entry.path();
                if dir.is_dir() {
                    Self::process_dir(&self.tx, &dir, &mut states, &mut pending);
                }
            }
        }
        Self::flush_pending(&self.tx, &mut pending, &mut states);

        // Set up OS watcher.
        let (fs_tx, fs_rx) = std::sync::mpsc::channel();
        let mut watcher: RecommendedWatcher =
            notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
                if let Ok(ev) = res {
                    let _ = fs_tx.send(ev);
                }
            })
            .expect("antigravity: failed to create watcher");

        if let Err(e) = watcher.watch(root, RecursiveMode::Recursive) {
            tracing::warn!("[antigravity] cannot watch {root:?}: {e}");
            return;
        }
        tracing::info!(
            "[antigravity] Watching {root:?} — event-driven (no polling). \
             Loaded {} persisted session(s).",
            states.len()
        );
        tracing::info!(
            "[antigravity] Active — OS events only (kqueue/inotify). Zero CPU between writes."
        );

        loop {
            if *shutdown_rx.borrow() {
                tracing::info!("[antigravity] Shutdown — saving state.");
                save_state(&states);
                break;
            }

            let mut changed: std::collections::HashSet<String> = Default::default();
            loop {
                match fs_rx.try_recv() {
                    Ok(ev) => {
                        if !matches!(ev.kind, EventKind::Create(_) | EventKind::Modify(_)) {
                            continue;
                        }
                        for path in &ev.paths {
                            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                            if !name.ends_with(".metadata.json") {
                                continue;
                            }
                            if let Some(session_dir) = path.parent() {
                                if session_dir.parent().as_deref() == Some(root.as_path()) {
                                    if let Some(uuid) =
                                        session_dir.file_name().and_then(|n| n.to_str())
                                    {
                                        changed.insert(uuid.to_string());
                                    }
                                }
                            }
                        }
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(_) => break,
                }
            }

            for uuid in changed {
                Self::process_dir(&self.tx, &root.join(&uuid), &mut states, &mut pending);
            }
            Self::flush_pending(&self.tx, &mut pending, &mut states);

            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    }

    fn process_dir(
        _tx: &mpsc::Sender<AdapterEvent>,
        session_dir: &Path,
        states: &mut HashMap<String, SessionState>,
        pending: &mut HashMap<String, PendingEvent>,
    ) {
        // Look up persisted sticky values before reading fresh from disk.
        let session_id_raw = session_dir
            .file_name()
            .map(|n| n.to_str().unwrap_or("").to_string())
            .unwrap_or_default();
        let (sticky_intent, sticky_project_path) = {
            let s = states.get(&session_id_raw);
            (
                // Discard any sticky_intent that turns out to be generic under the
                // current (possibly updated) classification rules.
                s.and_then(|s| s.sticky_intent.as_deref())
                    .filter(|si| !is_generic_intent(si))
                    .map(|s| s.to_string()),
                s.and_then(|s| s.sticky_project_path.clone()),
            )
        };

        let Some(session) = read_brain_session(
            session_dir,
            sticky_intent.as_deref(),
            sticky_project_path.as_deref(),
        ) else {
            return;
        };

        // Bootstrap .antigravityrules for this project whenever we first see
        // it.  The OnceLock HashSet makes subsequent calls zero-cost.
        #[cfg(not(test))]
        if session.project_path != "Unknown Project" {
            crate::bootstrapper::run_for_project_with_ide(
                std::path::Path::new(&session.project_path),
                Some("antigravity"),
            );
        }

        let hash = compute_hash(&session.intent, &session.decision);

        if states
            .get(&session.session_id)
            .map_or(false, |s| s.committed_hash == hash)
        {
            return;
        }
        if pending
            .get(&session.session_id)
            .map_or(false, |p| p.hash == hash)
        {
            return;
        }

        // Persist updated sticky values immediately so they survive a restart
        // even before the debounce fires.
        {
            let entry = states.entry(session.session_id.clone()).or_default();
            if !is_generic_intent(&session.intent) {
                entry.sticky_intent = Some(session.intent.clone());
            }
            if session.project_path != "Unknown Project" {
                entry.sticky_project_path = Some(session.project_path.clone());
            }
        }

        pending.insert(
            session.session_id.clone(),
            PendingEvent {
                hash: hash.clone(),
                first_seen: Instant::now(),
                event: AdapterEvent {
                    source: SourceIde::Antigravity,
                    session_id: session.session_id.clone(),
                    project_path: session.project_path,
                    intent: session.intent,
                    decision: session.decision,
                    files_touched: vec![],
                    tags: vec!["antigravity".to_string(), "auto_captured".to_string()],
                },
            },
        );
    }

    fn flush_pending(
        tx: &mpsc::Sender<AdapterEvent>,
        pending: &mut HashMap<String, PendingEvent>,
        states: &mut HashMap<String, SessionState>,
    ) {
        let debounce = std::time::Duration::from_secs(3);
        let now = Instant::now();
        let to_commit: Vec<String> = pending
            .iter()
            .filter(|(_, p)| now.duration_since(p.first_seen) >= debounce)
            .map(|(k, _)| k.clone())
            .collect();

        if to_commit.is_empty() {
            return;
        }

        for sid in to_commit {
            if let Some(pev) = pending.remove(&sid) {
                #[cfg(not(test))]
                {
                    if tx.blocking_send(pev.event).is_err() {
                        continue;
                    }
                }
                tracing::info!("[antigravity] emitted session: {sid}");
                // Update committed_hash while PRESERVING sticky values set by process_dir.
                let entry = states.entry(sid.clone()).or_default();
                entry.committed_hash = pev.hash;
            }
        }
        save_state(states);
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Tests
// ─────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::TempDir;

    fn write_file(dir: &std::path::Path, name: &str, content: &str) {
        let mut f = std::fs::File::create(dir.join(name)).unwrap();
        f.write_all(content.as_bytes()).unwrap();
    }

    #[test]
    fn test_full_brain_session() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path();
        write_file(
            dir,
            "task.md.metadata.json",
            r#"{"summary":"Build smart parcel system"}"#,
        );
        write_file(
            dir,
            "task.md",
            "# Smart Parcel\nSee file:///Users/hero/parcel for project.",
        );
        write_file(
            dir,
            "implementation_plan.md.metadata.json",
            r#"{"summary":"Migrating to pgvector"}"#,
        );
        let s = read_brain_session(dir, None, None).unwrap();
        assert_eq!(s.intent, "Build smart parcel system");
        assert_eq!(
            s.decision,
            "## Task\n# Smart Parcel\nSee file:///Users/hero/parcel for project.\n\n## Plan\nMigrating to pgvector"
        );
        assert_eq!(s.project_path, "/Users/hero/parcel");
    }

    #[test]
    fn test_artifact_fusion_with_full_files() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path();
        write_file(
            dir,
            "task.md.metadata.json",
            r#"{"summary":"Primary Intent"}"#,
        );
        write_file(dir, "task.md", "# Task\nDo something.");
        write_file(dir, "implementation_plan.md", "Full detailed plan content.");
        write_file(dir, "walkthrough.md", "Full detailed walkthrough content.");

        let s = read_brain_session(dir, None, None).unwrap();
        assert_eq!(s.intent, "Primary Intent");
        assert_eq!(
            s.decision,
            "## Task\n# Task\nDo something.\n\n## Plan\nFull detailed plan content.\n\n## Walkthrough\nFull detailed walkthrough content."
        );
    }

    #[test]
    fn test_walkthrough_fallback() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path();
        write_file(
            dir,
            "task.md.metadata.json",
            r#"{"summary":"Fix MCP config"}"#,
        );
        write_file(dir, "task.md", "Remove type property.");
        write_file(
            dir,
            "walkthrough.md.metadata.json",
            r#"{"summary":"Removed type field"}"#,
        );
        let s = read_brain_session(dir, None, None).unwrap();
        assert_eq!(
            s.decision,
            "## Task\nRemove type property.\n\n## Walkthrough\nRemoved type field"
        );
        assert_eq!(s.project_path, "Unknown Project");
    }

    #[test]
    fn test_no_task_metadata_extracts_from_markdown() {
        let tmp = TempDir::new().unwrap();
        write_file(tmp.path(), "task.md", "Some task");
        let s = read_brain_session(tmp.path(), None, None).unwrap();
        assert_eq!(s.decision, "## Task\nSome task");
        assert_eq!(s.intent, "Antigravity session");
    }

    #[test]
    fn test_compute_hash_stable() {
        assert_eq!(compute_hash("a", "b"), compute_hash("a", "b"));
        assert_ne!(compute_hash("a", "b"), compute_hash("a", "c"));
    }

    #[test]
    fn test_generic_intent_classification() {
        // The exact strings that caused the regression: short phase-transition
        // labels that are > 15 chars but should still be classified as generic.
        assert!(is_generic_intent("Updating completed tasks."));
        assert!(is_generic_intent("Updated task checklist"));
        assert!(is_generic_intent("Updating tasks for the refactor"));
        assert!(is_generic_intent("Completed the implementation"));
        assert!(is_generic_intent("Planning next steps"));
        // Short strings always generic.
        assert!(is_generic_intent("New task"));
        assert!(is_generic_intent("Updated task"));
        // Meaningful, long strings should NOT be generic.
        assert!(!is_generic_intent(
            "Build a real-time analytics dashboard with Flutter"
        ));
        assert!(!is_generic_intent(
            "Refactor authentication to support OAuth2 PKCE flow"
        ));
        // Borderline: starts with update verb but > 40 chars → NOT generic.
        assert!(!is_generic_intent(
            "Updating the authentication module to support OAuth2 PKCE"
        ));
    }

    #[test]
    fn test_h1_heading_fallback_when_metadata_generic() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path();
        // Metadata is a generic phase-transition label.
        write_file(
            dir,
            "task.md.metadata.json",
            r#"{"summary":"Updating completed tasks."}"#,
        );
        // task.md has a meaningful H1 heading.
        write_file(
            dir,
            "task.md",
            "# Smart Parcel System Development\nSome content about the project.",
        );
        write_file(
            dir,
            "implementation_plan.md.metadata.json",
            r#"{"summary":"Migrate backend to pgvector"}"#,
        );
        let s = read_brain_session(dir, None, None).unwrap();
        // Should extract the H1 heading, NOT the generic metadata summary.
        assert_eq!(s.intent, "Smart Parcel System Development");
        assert_eq!(
            s.decision,
            "## Task\n# Smart Parcel System Development\nSome content about the project.\n\n## Plan\nMigrate backend to pgvector"
        );
    }

    #[test]
    fn test_migration_logic_clears_generic_sticky() {
        // Verify that the migration logic correctly identifies bad sticky_intent
        // values (stored by old versions) using the updated is_generic_intent.
        let bad_stickies = [
            "Updating completed tasks.",
            "Updated task checklist",
            "Updating tasks in progress",
        ];
        for s in &bad_stickies {
            assert!(
                is_generic_intent(s),
                "{s:?} should be classified as generic"
            );
        }
        let good_stickies = [
            "Build smart parcel frontend with Flutter and pgvector",
            "Refactor database schema for multi-branch warehouse support",
        ];
        for s in &good_stickies {
            assert!(
                !is_generic_intent(s),
                "{s:?} should NOT be classified as generic"
            );
        }
    }

    #[test]
    fn test_sticky_intent_preserves_on_generic_overwrite() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path();
        // Simulate Antigravity overwriting with a generic phase label.
        write_file(
            dir,
            "task.md.metadata.json",
            r#"{"summary":"Updated task"}"#,
        );
        write_file(dir, "task.md", "Some task.");
        write_file(
            dir,
            "implementation_plan.md.metadata.json",
            r#"{"summary":"Switched to Redis cache"}"#,
        );
        let s = read_brain_session(dir, Some("Build real-time analytics dashboard"), None).unwrap();
        // Generic raw intent "Updated task" (< 15 chars triggers generic) → sticky kept.
        assert_eq!(s.intent, "Build real-time analytics dashboard");
    }

    #[test]
    fn test_sticky_project_path_fallback() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path();
        write_file(
            dir,
            "task.md.metadata.json",
            r#"{"summary":"Refactor auth module"}"#,
        );
        // No file:/// or bare path in any markdown.
        write_file(dir, "task.md", "Refactor the authentication module.");
        write_file(
            dir,
            "implementation_plan.md.metadata.json",
            r#"{"summary":"Split into middleware layers"}"#,
        );
        let s = read_brain_session(dir, None, Some("/Users/hero/myapp")).unwrap();
        assert_eq!(s.project_path, "/Users/hero/myapp");
    }

    #[test]
    fn test_aggressive_bare_path_extraction() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path();
        write_file(
            dir,
            "task.md.metadata.json",
            r#"{"summary":"Optimize DB queries"}"#,
        );
        // Bare absolute path — no file:/// prefix.
        write_file(
            dir,
            "task.md",
            "Working on /Users/hero/cortex_sync to improve performance.",
        );
        write_file(
            dir,
            "implementation_plan.md.metadata.json",
            r#"{"summary":"Add index to events table"}"#,
        );
        let s = read_brain_session(dir, None, None).unwrap();
        assert_eq!(s.project_path, "/Users/hero/cortex_sync");
    }
}
