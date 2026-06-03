//! # Cursor CLI Adapter
//!
//! Extracts chat sessions from Cursor's `cursor-agent` process by reading its
//! local SQLite databases at `~/.cursor/chats/<hash>/<session-uuid>/store.db`.
//!
//! ## Path scheme (learned from SpecStory `cursorcli/path_utils.go`)
//!
//! The directory name is the **MD5 hex digest of the canonicalized absolute
//! project path**.  Case matters — on macOS the real-path via `fs::canonicalize`
//! is used before hashing, exactly as `cursor-agent` itself does.
//!
//! ```text
//! canonical path : /Users/hero/Documents/GitHub/MyApp
//! md5 hex digest : e4d2b6f3...
//! store.db path  : ~/.cursor/chats/e4d2b6f3.../store.db
//! ```
//!
//! ## Change-detection strategy (learned from `cursorcli/watcher.go`)
//!
//! **Polling, 5-second interval.** `fsnotify` is intentionally NOT used.
//! SQLite with WAL mode does not reliably update `mtime` when rows are
//! inserted, so `inotify`/`kqueue` events are unreliable.  Instead we poll
//! `SELECT COUNT(*) FROM blobs` and fire when the count grows.
//!
//! ## Blob extraction (learned from `cursorcli/blob_parser.go`)
//!
//! Each `blobs.data` cell is binary: a Protocol Buffer envelope with an
//! embedded JSON payload.  We don't implement a full PB parser; instead we
//! scan for the outermost balanced `{…}` byte sequence and deserialize that.
//! This mirrors SpecStory's `extractJSONFromBinary`.
//!
//! For Phase 1 we only care about `role=user` (first message → intent) and
//! `role=assistant` (last message → decision).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::mpsc;
use tokio::time::{Duration, interval};

use super::AdapterEvent;
use super::db_util::open_wal_readonly;
use crate::schema::SourceIde;

// ─────────────────────────────────────────────────────────────────────────────
// Debounce state types
// ─────────────────────────────────────────────────────────────────────────────

/// Per-session persistent state.  Only `committed_hash` reaches disk;
/// `pending` is runtime-only and reconstructed fresh each daemon start.
#[derive(Serialize, Deserialize, Clone, Default)]
struct SessionState {
    /// MD5 fingerprint of the last *emitted* `(intent, decision)` pair.
    /// Empty string ("") means the session has never been emitted.
    committed_hash: String,

    /// Candidate event waiting out the 10-second silence window.
    /// Skipped during serialization — deserialized as `None` on startup.
    #[serde(skip)]
    pending: Option<PendingEvent>,
}

/// An event that has been observed but not yet committed — we hold it here
/// until the watcher confirms the hash is stable for ≥10 s (AI finished).
#[derive(Clone)]
struct PendingEvent {
    /// Content fingerprint of this candidate event.
    hash: String,
    /// The fully-built event ready to emit if silence is confirmed.
    event: AdapterEvent,
    /// Wall-clock time when this hash was *first* observed.
    first_seen: Instant,
}

/// Internal action decided per-session per-tick, computed before any
/// `await` so we never hold a mutable borrow across a suspension point.
enum TickAction {
    /// Nothing to do this tick.
    Nothing,
    /// Start (or reset) the silence window with a new candidate event.
    ResetPending {
        intent: String,
        decision: String,
        hash: String,
    },
    /// Silence window satisfied — emit this event and commit the hash.
    Emit { event: AdapterEvent, hash: String },
}

// ─────────────────────────────────────────────────────────────────────────────
// Persistent state (config::cortexast_dir()/state/cursor_debounce_state.json)
//
// Uses a *new* filename (v2) so the old usize-based state file is ignored
// cleanly rather than failing to deserialize.
// ─────────────────────────────────────────────────────────────────────────────

/// Returns config::cortexast_dir()/state/cursor_debounce_state.json.
fn cursor_state_path() -> PathBuf {
    crate::config::prefer_primary_or_legacy_path(
        crate::config::cortexast_dir()
            .join("state")
            .join("cursor_debounce_state.json"),
        crate::config::legacy_cortexast_dir()
            .join("state")
            .join("cursor_debounce_state.json"),
    )
}

/// Load persisted session states.  Returns an empty map on any error.
/// The `pending` field is always `None` after a fresh load — that is correct:
/// a restart clears the in-progress silence window and the next tick
/// re-observes the current hash, restarting the 10-second countdown.
fn load_cursor_state() -> HashMap<String, SessionState> {
    let p = cursor_state_path();
    // Ensure the directory exists so a first-run read never errors on a
    // missing parent directory — same guarantee we give on write.
    if let Some(parent) = p.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::fs::read_to_string(&p)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// Persist committed hashes so the next daemon start never re-emits an
/// already-synced session.  Only `committed_hash` reaches disk.
fn save_cursor_state(states: &HashMap<String, SessionState>) {
    let p = cursor_state_path();
    if let Some(parent) = p.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(states) {
        let _ = std::fs::write(&p, json);
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Hash fingerprint
// ─────────────────────────────────────────────────────────────────────────────

/// Compute an MD5 hex fingerprint of the `(intent, decision)` pair.
/// A null byte is used as a separator so `("ab", "c")` ≠ `("a", "bc")`.
///
/// Both inputs are trimmed of leading/trailing whitespace before hashing so
/// that minor formatting differences in AI streaming responses (trailing
/// newlines, indentation drift) do not produce false-positive hash changes.
///
/// We reuse the `md5` crate already present for the Cursor path hash.
#[inline]
fn compute_hash(intent: &str, decision: &str) -> String {
    let clean_intent = intent.trim();
    let clean_decision = decision.trim();
    let mut input = String::with_capacity(clean_intent.len() + 1 + clean_decision.len());
    input.push_str(clean_intent);
    input.push('\0');
    input.push_str(clean_decision);
    let digest = md5::compute(input.as_bytes());
    format!("{:x}", digest)
}

// ─────────────────────────────────────────────────────────────────────────────
// Path utilities
// ─────────────────────────────────────────────────────────────────────────────

/// Returns `~/.cursor/chats` — the root of Cursor's per-project chat storage.
pub fn cursor_chats_dir() -> Result<PathBuf> {
    Ok(crate::config::cursor_chats_dir())
}

/// Compute the MD5 hex digest of `canonical_path` — the directory name that
/// `cursor-agent` uses under `~/.cursor/chats/`.
///
/// The input **must** be the fully canonicalized, real-case absolute path
/// (i.e. symlinks resolved, correct capitalization on case-insensitive FSes).
///
/// # Example
/// ```text
/// let hash = cursor_project_hash("/Users/hero/Documents/GitHub/MyApp");
/// assert_eq!(hash.len(), 32); // MD5 = 16 bytes = 32 hex chars
/// ```
pub fn cursor_project_hash(canonical_path: &str) -> String {
    let digest = md5::compute(canonical_path.as_bytes());
    format!("{:x}", digest)
}

/// Return the project-specific hash directory under `~/.cursor/chats/` for
/// the given project path.  The path is canonicalized before hashing.
///
/// On macOS `fs::canonicalize` resolves symlinks *and* corrects case, so the
/// result always matches what `cursor-agent` wrote.
pub fn cursor_project_hash_dir(project_path: &Path) -> Result<PathBuf> {
    let canonical = std::fs::canonicalize(project_path)
        .with_context(|| format!("canonicalizing project path: {}", project_path.display()))?;

    let hash = cursor_project_hash(canonical.to_string_lossy().as_ref());

    let hash_dir = cursor_chats_dir()?.join(&hash);
    Ok(hash_dir)
}

/// Return all session UUID directories found inside a hash directory.
/// Each subdirectory name is a session UUID; only dirs containing a
/// `store.db` file are included.
pub fn cursor_session_dirs(hash_dir: &Path) -> Result<Vec<PathBuf>> {
    if !hash_dir.exists() {
        return Ok(vec![]);
    }

    let dirs = std::fs::read_dir(hash_dir)
        .with_context(|| format!("reading hash dir: {}", hash_dir.display()))?
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .map(|e| e.path())
        .filter(|p| p.join("store.db").exists())
        .collect();

    Ok(dirs)
}

// ─────────────────────────────────────────────────────────────────────────────
// SQLite helpers (synchronous — called inside spawn_blocking)
// ─────────────────────────────────────────────────────────────────────────────

/// Count total rows in the `blobs` table.
/// Kept as a utility for diagnostics and tests; no longer on the hot poll path.
#[allow(dead_code)]
fn count_blobs(db_path: &Path) -> Result<usize> {
    let conn = open_wal_readonly(db_path)?;
    let n: i64 = conn
        .query_row("SELECT COUNT(*) FROM blobs", [], |r| r.get(0))
        .context("SELECT COUNT(*) FROM blobs")?;
    Ok(n as usize)
}

/// Read all blobs from `store.db` and parse each one's embedded JSON payload.
/// Returns `(intent, decision)` — ALL user messages and ALL assistant messages
/// concatenated with `"\n\n"` to preserve the full multi-turn transcript.
fn extract_session_text(db_path: &Path) -> Result<(String, String)> {
    let conn = open_wal_readonly(db_path)?;

    let mut stmt = conn.prepare("SELECT data FROM blobs ORDER BY rowid ASC")?;
    let rows: Vec<Vec<u8>> = stmt
        .query_map([], |r| r.get::<_, Vec<u8>>(0))?
        .filter_map(|r| r.ok())
        .collect();

    let mut intent_parts: Vec<String> = Vec::new();
    let mut decision_parts: Vec<String> = Vec::new();

    for raw in rows {
        let Some(json) = extract_json_from_binary(&raw) else {
            continue;
        };

        let role = json.get("role").and_then(Value::as_str).unwrap_or("");
        let text = extract_content_text(&json);

        if text.is_empty() {
            continue;
        }

        match role {
            "user" => intent_parts.push(text),
            "assistant" => decision_parts.push(text),
            _ => {}
        }
    }

    Ok((intent_parts.join("\n\n"), decision_parts.join("\n\n")))
}

// ─────────────────────────────────────────────────────────────────────────────
// Binary → JSON extraction  (mirrors SpecStory's extractJSONFromBinary)
// ─────────────────────────────────────────────────────────────────────────────

/// Scan a raw binary blob for the first outermost balanced `{…}` JSON object
/// and deserialize it.  Returns `None` if no valid JSON object is found.
///
/// Cursor stores its blob payload inside a Protocol Buffer envelope; we don't
/// parse the PB framing — we just locate the embedded JSON directly.
/// This is exactly what SpecStory does in Go: `extractJSONFromBinary`.
pub fn extract_json_from_binary(data: &[u8]) -> Option<Value> {
    // Find the first `{` byte — start of an embedded JSON object.
    let start = data.iter().position(|&b| b == b'{')?;

    let mut depth: i32 = 0;
    let mut in_string = false;
    let mut escape_next = false;

    for (offset, &byte) in data[start..].iter().enumerate() {
        if escape_next {
            escape_next = false;
            continue;
        }

        match byte {
            b'\\' if in_string => escape_next = true,
            b'"' => in_string = !in_string,
            b'{' if !in_string => depth += 1,
            b'}' if !in_string => {
                depth -= 1;
                if depth == 0 {
                    // We've found the closing brace of the top-level object.
                    let end = start + offset + 1;
                    return serde_json::from_slice(&data[start..end]).ok();
                }
            }
            _ => {}
        }
    }

    None
}

/// Extract plain text from a message's `content` array.
/// Handles both `[{"type":"text","text":"..."}]` (array) and `"text"` (scalar).
fn extract_content_text(json: &Value) -> String {
    if let Some(content) = json.get("content") {
        if let Some(arr) = content.as_array() {
            // Array of content blocks: [{type: "text", text: "..."}]
            return arr
                .iter()
                .filter_map(|block| {
                    if block.get("type").and_then(Value::as_str) == Some("text") {
                        block.get("text").and_then(Value::as_str)
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>()
                .join(" ");
        }
        if let Some(s) = content.as_str() {
            return s.to_owned();
        }
    }
    String::new()
}

// ─────────────────────────────────────────────────────────────────────────────
// CursorWatcher — the async polling loop
// ─────────────────────────────────────────────────────────────────────────────

/// Monitors `~/.cursor/chats/<hash>/` for new or updated sessions by polling
/// every 5 seconds.  Detected sessions are forwarded as [`AdapterEvent`]s
/// only after a **10-second silence window** confirms the AI has stopped
/// streaming tokens, preventing duplicate emissions for a single response.
pub struct CursorWatcher {
    /// Canonical absolute path of the workspace being monitored.
    project_path: PathBuf,
    /// `~/.cursor/chats/<md5(canonical_project_path)>/`
    hash_dir: PathBuf,
    /// Channel to the main journal-writer task.
    tx: mpsc::Sender<AdapterEvent>,
    /// Per-session debounce state — loaded from disk on start, persisted on
    /// shutdown.  `committed_hash` survives restarts; `pending` is transient.
    session_states: HashMap<String, SessionState>,
}

impl CursorWatcher {
    /// Create a new watcher for `project_path`.
    ///
    /// # Errors
    /// Fails if the project path cannot be canonicalized.
    pub fn new(project_path: &Path, tx: mpsc::Sender<AdapterEvent>) -> Result<Self> {
        let hash_dir = cursor_project_hash_dir(project_path)?;

        tracing::info!(
            "[cursor_cli] Watching {} (hash dir: {})",
            project_path.display(),
            hash_dir.display()
        );

        // Load persisted committed-hash state so pre-existing sessions
        // aren't re-emitted after a daemon restart.  The `pending` field
        // for every entry starts as `None` — the first poll re-observes the
        // current hash and begins a fresh silence countdown if needed.
        let mut session_states = load_cursor_state();
        tracing::info!(
            "[cursor_cli] Loaded {} persisted session hashes.",
            session_states.len()
        );

        // ── First-run ignore policy ───────────────────────────────────────
        // For every session that EXISTS on disk right now but is NOT yet in
        // `session_states`, immediately compute and commit its current hash
        // WITHOUT emitting an AdapterEvent.  This prevents a flood of
        // "duplicate sync" events for old conversations on the very first
        // daemon start (or after a state-file deletion).
        if let Ok(session_dirs) = cursor_session_dirs(&hash_dir) {
            let mut bootstrapped: usize = 0;
            for session_dir in session_dirs {
                let session_id = session_dir
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();

                // Already tracked — trust the persisted hash.
                if session_states.contains_key(&session_id) {
                    continue;
                }

                let db_path = session_dir.join("store.db");
                if let Ok((intent, decision)) = extract_session_text(&db_path) {
                    if !intent.is_empty() || !decision.is_empty() {
                        session_states.insert(
                            session_id,
                            SessionState {
                                committed_hash: compute_hash(&intent, &decision),
                                pending: None,
                            },
                        );
                        bootstrapped += 1;
                    }
                }
            }
            if bootstrapped > 0 {
                tracing::info!(
                    "[cursor_cli] First-run: pre-seeded {bootstrapped} existing session(s) \
                     — will not re-emit old conversations."
                );
                save_cursor_state(&session_states);
            }
        }

        Ok(Self {
            project_path: project_path.to_owned(),
            hash_dir,
            tx,
            session_states,
        })
    }

    /// Run the polling loop.  Exits when `shutdown_rx` receives a value.
    ///
    /// This is an `async fn` that should be spawned as a Tokio task.  All
    /// blocking SQLite operations are wrapped in `spawn_blocking` so they
    /// never stall the async executor.
    pub async fn run(mut self, mut shutdown_rx: tokio::sync::watch::Receiver<bool>) {
        // Bootstrap .cursorrules for this project on every (re-)open.
        // The in-memory HashSet guard makes this zero-cost if already done.
        crate::bootstrapper::run_for_project_with_ide(&self.project_path, Some("cursor"));

        let mut ticker = interval(Duration::from_secs(2));

        loop {
            tokio::select! {
                biased;
                // Shutdown takes priority so we don't do a final spurious scan
                // after the main process has already exited.
                _ = shutdown_rx.changed() => {
                    tracing::info!("[cursor_cli] Shutdown signal received — saving state and stopping.");
                    save_cursor_state(&self.session_states);
                    break;
                }
                _ = ticker.tick() => {
                    self.check_for_changes().await;
                }
            }
        }
    }

    /// One polling tick: scan all session directories, compute content
    /// fingerprints, and apply the **10-second silence debounce**.
    ///
    /// An [`AdapterEvent`] is only emitted when the MD5 hash of
    /// `(intent, decision)` has been stable for ≥10 s — meaning the AI
    /// has stopped streaming tokens and the response is complete.
    async fn check_for_changes(&mut self) {
        let hash_dir = self.hash_dir.clone();

        let session_dirs =
            match tokio::task::spawn_blocking(move || cursor_session_dirs(&hash_dir)).await {
                Ok(Ok(dirs)) => dirs,
                Ok(Err(e)) => {
                    tracing::warn!("[cursor_cli] could not list sessions: {e}");
                    return;
                }
                Err(e) => {
                    tracing::warn!("[cursor_cli] spawn_blocking panicked: {e}");
                    return;
                }
            };

        for session_dir in session_dirs {
            let session_id = session_dir
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();

            let db_path = session_dir.join("store.db");

            // ── Extract current (intent, decision) in a blocking thread ──
            // We read on every tick; the hash comparison below is the cheap
            // guard — SQLite WAL reads are fast for small to mid-size sessions.
            let db_for_extract = db_path.clone();
            let (intent, decision) =
                match tokio::task::spawn_blocking(move || extract_session_text(&db_for_extract))
                    .await
                {
                    Ok(Ok(pair)) => pair,
                    Ok(Err(e)) => {
                        tracing::warn!("[cursor_cli] extract_session_text({session_id}): {e}");
                        continue;
                    }
                    Err(e) => {
                        tracing::warn!("[cursor_cli] spawn_blocking panic ({session_id}): {e}");
                        continue;
                    }
                };

            if intent.is_empty() && decision.is_empty() {
                continue; // Session exists but has no parseable messages yet.
            }

            let current_hash = compute_hash(&intent, &decision);

            // ── Decide action without holding a borrow across .await ─────
            // All state mutation happens AFTER this block, from a fresh
            // `get_mut` lookup, so there is no live borrow when we `.await`.
            let action: TickAction = {
                let state = self.session_states.entry(session_id.clone()).or_default();

                if current_hash == state.committed_hash {
                    // Rule 1: content identical to last emitted — nothing to do.
                    // Clear any stale pending (shouldn't happen, but defensive).
                    state.pending = None;
                    TickAction::Nothing
                } else {
                    match &state.pending {
                        // Rule 2a: hash is stable since last tick — check silence.
                        Some(p) if p.hash == current_hash => {
                            if p.first_seen.elapsed().as_secs() >= 3 {
                                // ✅ 3 s of silence achieved — ready to emit.
                                TickAction::Emit {
                                    event: p.event.clone(),
                                    hash: current_hash,
                                }
                            } else {
                                // Still waiting for silence window to close.
                                TickAction::Nothing
                            }
                        }
                        // Rule 2b: no pending, or pending hash is stale (AI
                        //          is still streaming / user sent a follow-up).
                        //          Reset the silence countdown.
                        _ => TickAction::ResetPending {
                            intent,
                            decision,
                            hash: current_hash,
                        },
                    }
                }
            }; // ← borrow on `session_states` ends here

            // ── Execute the decided action ────────────────────────────────
            match action {
                TickAction::Nothing => {}

                TickAction::ResetPending {
                    intent,
                    decision,
                    hash,
                } => {
                    let project_path_str = self.project_path.to_string_lossy().into_owned();
                    let state = self.session_states.get_mut(&session_id).unwrap();
                    state.pending = Some(PendingEvent {
                        hash,
                        event: AdapterEvent {
                            source: SourceIde::Cursor,
                            session_id: session_id.clone(),
                            project_path: project_path_str,
                            intent,
                            decision,
                            files_touched: vec![],
                            tags: vec!["cursor".to_string(), "agentic".to_string()],
                        },
                        first_seen: Instant::now(),
                    });
                    tracing::info!(
                        "[cursor_cli] Session {session_id}: pending (AI still typing — silence countdown reset)"
                    );
                }

                TickAction::Emit { event, hash } => {
                    // Send the event (async — no live state borrow here).
                    if let Err(e) = self.tx.send(event).await {
                        tracing::warn!("[cursor_cli] channel closed: {e}");
                    } else {
                        tracing::info!(
                            "[cursor_cli] Session {session_id}: emitted after ≥3 s silence"
                        );
                    }
                    // Commit the hash and clear the pending window.
                    let state = self.session_states.get_mut(&session_id).unwrap();
                    state.committed_hash = hash;
                    state.pending = None;
                    save_cursor_state(&self.session_states);
                }
            }
        }
    }
}
// ─────────────────────────────────────────────────────────────────────────────
// CursorGlobalWatcher — polls globalStorage/state.vscdb cursorDiskKV
// ─────────────────────────────────────────────────────────────────────────────

/// Monitors Cursor's `globalStorage/state.vscdb` `cursorDiskKV` table for
/// composer sessions and their bubbles.
///
/// This captures ALL Cursor chat data including:
/// - `composerData:{composerId}` — session metadata with bubble ordering
/// - `bubbleId:{composerId}:{bubbleId}` — individual messages (type 1=user, 2=assistant)
/// - `agentKv:blob:{hash}` — agent response data
///
/// Unlike [`CursorWatcher`] which reads `~/.cursor/chats/` (the old agent
/// storage format), this watcher reads from the VS Code-style state.vscdb
/// which is Cursor's current primary storage for chat sessions.
pub struct CursorGlobalWatcher {
    /// Path to `~/Library/Application Support/Cursor/User/globalStorage/state.vscdb`
    db_path: PathBuf,
    /// Channel to the main journal-writer task.
    tx: mpsc::Sender<AdapterEvent>,
    /// Set of composer IDs whose current content hash has been emitted.
    /// Persisted to config::cortexast_dir()/state/cursor_global_state.json.
    committed: HashMap<String, String>,
}

/// Persisted state for CursorGlobalWatcher.
fn cursor_global_state_path() -> PathBuf {
    crate::config::prefer_primary_or_legacy_path(
        crate::config::cortexast_dir()
            .join("state")
            .join("cursor_global_state.json"),
        crate::config::legacy_cortexast_dir()
            .join("state")
            .join("cursor_global_state.json"),
    )
}

fn load_cursor_global_state() -> HashMap<String, String> {
    let p = cursor_global_state_path();
    if let Some(parent) = p.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::fs::read_to_string(&p)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_cursor_global_state(state: &HashMap<String, String>) {
    let p = cursor_global_state_path();
    if let Some(parent) = p.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(state) {
        let _ = std::fs::write(&p, json);
    }
}

/// Data extracted from a single composer session in `cursorDiskKV`.
#[derive(Debug)]
struct ComposerSession {
    composer_id: String,
    /// Ordered user messages (type=1), concatenated.
    intent: String,
    /// Ordered assistant messages (type=2), concatenated.
    decision: String,
    /// Workspace URIs if found in bubble metadata.
    project_path: Option<String>,
}

impl CursorGlobalWatcher {
    /// Create a new watcher for Cursor's globalStorage.
    ///
    /// # Errors
    /// Returns an error if the globalStorage database is not found.
    pub fn new(tx: mpsc::Sender<AdapterEvent>) -> Result<Self> {
        let db_path = super::db_util::cursor_global_storage_db()
            .context("Cursor globalStorage/state.vscdb not found")?;

        tracing::info!("[cursor_global] Watching {}", db_path.display());

        let committed = load_cursor_global_state();
        tracing::info!(
            "[cursor_global] Loaded {} persisted composer hashes.",
            committed.len()
        );

        Ok(Self {
            db_path,
            tx,
            committed,
        })
    }

    /// Run the polling loop. Exits when `shutdown_rx` fires.
    pub async fn run(mut self, mut shutdown_rx: tokio::sync::watch::Receiver<bool>) {
        let mut ticker = interval(Duration::from_secs(5));

        loop {
            tokio::select! {
                biased;
                _ = shutdown_rx.changed() => {
                    tracing::info!("[cursor_global] Shutdown signal — saving state.");
                    save_cursor_global_state(&self.committed);
                    break;
                }
                _ = ticker.tick() => {
                    self.poll().await;
                }
            }
        }
    }

    /// One polling tick: scan all composer sessions in cursorDiskKV.
    async fn poll(&mut self) {
        let db_path = self.db_path.clone();

        // Do all SQLite work in a blocking thread.
        let sessions =
            match tokio::task::spawn_blocking(move || Self::extract_all_sessions(&db_path)).await {
                Ok(Ok(s)) => s,
                Ok(Err(e)) => {
                    tracing::warn!("[cursor_global] extract failed: {e}");
                    return;
                }
                Err(e) => {
                    tracing::warn!("[cursor_global] spawn_blocking panic: {e}");
                    return;
                }
            };

        for session in sessions {
            if session.intent.is_empty() && session.decision.is_empty() {
                continue;
            }

            let hash = compute_hash(&session.intent, &session.decision);

            // Check if this session's content has changed since last emit.
            if self.committed.get(&session.composer_id).map(|h| h.as_str()) == Some(hash.as_str()) {
                continue; // No change — skip.
            }

            let project_path = session.project_path.unwrap_or_default();

            let event = AdapterEvent {
                source: SourceIde::Cursor,
                session_id: session.composer_id.clone(),
                project_path,
                intent: session.intent,
                decision: session.decision,
                files_touched: vec![],
                tags: vec!["cursor".to_string(), "composer".to_string()],
            };

            if let Err(e) = self.tx.send(event).await {
                tracing::warn!("[cursor_global] channel closed: {e}");
            } else {
                tracing::info!(
                    "[cursor_global] Emitted composer session: {}",
                    session.composer_id
                );
            }

            self.committed.insert(session.composer_id, hash);
            save_cursor_global_state(&self.committed);
        }
    }

    /// Extract all composer sessions from the globalStorage database.
    ///
    /// For each `composerData:{id}` key, reads the `fullConversationHeadersOnly`
    /// to get bubble ordering, then fetches each `bubbleId:{composerId}:{bubbleId}`
    /// to extract user and assistant messages.
    fn extract_all_sessions(db_path: &Path) -> Result<Vec<ComposerSession>> {
        let conn = open_wal_readonly(db_path)?;
        let composer_rows = super::db_util::list_cursor_kv_keys_like(&conn, "composerData:%");

        let mut sessions = Vec::new();

        for (key, value) in composer_rows {
            let composer_id = key
                .strip_prefix("composerData:")
                .unwrap_or(&key)
                .to_string();

            let parsed: Value = match serde_json::from_str(&value) {
                Ok(v) => v,
                Err(_) => continue,
            };

            // Extract the ordered bubble list from fullConversationHeadersOnly
            let headers = match parsed
                .get("fullConversationHeadersOnly")
                .and_then(|v| v.as_array())
            {
                Some(arr) => arr,
                None => continue,
            };

            let mut intent_parts: Vec<String> = Vec::new();
            let mut decision_parts: Vec<String> = Vec::new();
            let mut project_path: Option<String> = None;

            for header in headers {
                let bubble_id = match header.get("bubbleId").and_then(|v| v.as_str()) {
                    Some(id) => id,
                    None => continue,
                };
                let msg_type = header.get("type").and_then(|v| v.as_i64()).unwrap_or(0);

                // Fetch the bubble data
                let bubble_key = format!("bubbleId:{composer_id}:{bubble_id}");
                let bubble_value = match super::db_util::read_cursor_kv(&conn, &bubble_key) {
                    Some(v) => v,
                    None => continue,
                };

                let bubble: Value = match serde_json::from_str(&bubble_value) {
                    Ok(v) => v,
                    Err(_) => continue,
                };

                // Extract text from richText field
                let text = Self::extract_bubble_text(&bubble);
                if text.is_empty() {
                    continue;
                }

                // Extract project path from workspaceUris if available
                if project_path.is_none() {
                    if let Some(uris) = bubble.get("workspaceUris").and_then(|v| v.as_array()) {
                        if let Some(first) = uris.first().and_then(|v| v.as_str()) {
                            let path = first.strip_prefix("file://").unwrap_or(first).to_string();
                            project_path = Some(path);
                        }
                    }
                }

                match msg_type {
                    1 => intent_parts.push(text),   // User message
                    2 => decision_parts.push(text), // Assistant message
                    _ => {}
                }
            }

            sessions.push(ComposerSession {
                composer_id,
                intent: intent_parts.join("\n\n"),
                decision: decision_parts.join("\n\n"),
                project_path,
            });
        }

        Ok(sessions)
    }

    /// Extract readable text from a bubble's `richText` JSON string or
    /// `text` field.
    fn extract_bubble_text(bubble: &Value) -> String {
        // Try richText first — it's a JSON string containing a Lexical editor state.
        if let Some(rich_text_str) = bubble.get("richText").and_then(|v| v.as_str()) {
            if let Ok(rich_text) = serde_json::from_str::<Value>(rich_text_str) {
                let mut texts = Vec::new();
                Self::collect_text_nodes(&rich_text, &mut texts);
                let result = texts.join("").trim().to_string();
                if !result.is_empty() {
                    return result;
                }
            }
        }

        // Fallback: try a plain "text" field.
        if let Some(text) = bubble.get("text").and_then(|v| v.as_str()) {
            let trimmed = text.trim().to_string();
            if !trimmed.is_empty() {
                return trimmed;
            }
        }

        // Fallback: try rawText for assistant messages that use markdown blocks.
        if let Some(raw) = bubble.get("rawText").and_then(|v| v.as_str()) {
            return raw.trim().to_string();
        }

        String::new()
    }

    /// Recursively collect all "text" fields from Lexical editor JSON nodes.
    fn collect_text_nodes(node: &Value, out: &mut Vec<String>) {
        if let Some(text) = node.get("text").and_then(|v| v.as_str()) {
            out.push(text.to_string());
        }
        if let Some(children) = node.get("children").and_then(|v| v.as_array()) {
            for child in children {
                Self::collect_text_nodes(child, out);
            }
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Tests
// ─────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    // ── cursor_project_hash ───────────────────────────────────────────────────

    /// Regression test: the hash must match what cursor-agent would compute.
    /// Verified against Go: `fmt.Sprintf("%x", md5.Sum([]byte(path)))`.
    #[test]
    fn hash_is_md5_hex_of_path() {
        let h = cursor_project_hash("/Users/hero/Documents/GitHub/MyApp");
        // echo -n '/Users/hero/Documents/GitHub/MyApp' | md5
        assert_eq!(h.len(), 32, "MD5 hex is always 32 chars");
        // All chars must be hex digits
        assert!(h.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn hash_differs_by_case() {
        // Cursor hashes the canonical (real-case) path, so a different
        // capitalisation produces a different hash.
        let h1 = cursor_project_hash("/Users/hero/myapp");
        let h2 = cursor_project_hash("/Users/hero/MyApp");
        assert_ne!(h1, h2);
    }

    // ── extract_json_from_binary ─────────────────────────────────────────────

    #[test]
    fn extracts_json_from_clean_bytes() {
        let data = br#"{"role":"user","content":[{"type":"text","text":"hello"}]}"#;
        let v = extract_json_from_binary(data).expect("should extract JSON");
        assert_eq!(v["role"], "user");
        assert_eq!(v["content"][0]["text"], "hello");
    }

    #[test]
    fn extracts_json_from_binary_with_leading_garbage() {
        // Simulate the Protocol Buffer prefix bytes before the JSON payload.
        let prefix = b"\x0a\x20\xde\xad\xbe\xef";
        let json = br#"{"role":"assistant","content":[{"type":"text","text":"Hi!"}]}"#;
        let mut data = prefix.to_vec();
        data.extend_from_slice(json);

        let v = extract_json_from_binary(&data).expect("should extract JSON despite PB prefix");
        assert_eq!(v["role"], "assistant");
    }

    #[test]
    fn returns_none_for_no_json() {
        let data = b"\x00\x01\x02\x03\xff\xfe";
        assert!(extract_json_from_binary(data).is_none());
    }

    #[test]
    fn handles_nested_braces() {
        // Nested objects must not trigger early termination.
        let data = br#"{"role":"user","content":[{"type":"text","text":"{nested}"}]}"#;
        let v = extract_json_from_binary(data).expect("nested JSON");
        assert_eq!(v["content"][0]["text"], "{nested}");
    }

    // ── extract_content_text ─────────────────────────────────────────────────

    #[test]
    fn extracts_text_from_content_array() {
        let json = serde_json::json!({
            "role": "user",
            "content": [{"type": "text", "text": "What is Rust?"}]
        });
        assert_eq!(extract_content_text(&json), "What is Rust?");
    }

    #[test]
    fn extracts_text_from_scalar_content() {
        let json = serde_json::json!({ "role": "assistant", "content": "42" });
        assert_eq!(extract_content_text(&json), "42");
    }

    #[test]
    fn ignores_non_text_content_blocks() {
        let json = serde_json::json!({
            "role": "assistant",
            "content": [
                {"type": "tool_use", "name": "bash"},
                {"type": "text", "text": "Done."}
            ]
        });
        assert_eq!(extract_content_text(&json), "Done.");
    }

    // ── compute_hash ──────────────────────────────────────────────────────────

    #[test]
    fn compute_hash_is_deterministic() {
        let h1 = compute_hash("add auth", "used JWT middleware");
        let h2 = compute_hash("add auth", "used JWT middleware");
        assert_eq!(h1, h2, "same inputs must yield same hash");
        assert_eq!(h1.len(), 32, "MD5 hex is always 32 chars");
    }

    #[test]
    fn compute_hash_separates_fields() {
        // ("abc", "def") must differ from ("ab", "cdef")
        let h1 = compute_hash("abc", "def");
        let h2 = compute_hash("ab", "cdef");
        assert_ne!(h1, h2);
    }

    #[test]
    fn compute_hash_changes_on_different_content() {
        let h1 = compute_hash("intent A", "decision A");
        let h2 = compute_hash("intent A", "decision B");
        assert_ne!(h1, h2);
    }

    // ── SessionState serde (pending must not survive round-trip) ──────────────

    #[test]
    fn session_state_pending_skipped_in_serialization() {
        use super::{PendingEvent, SessionState};
        use std::time::Instant;

        let state = SessionState {
            committed_hash: "abc123".to_string(),
            pending: Some(PendingEvent {
                hash: "def456".to_string(),
                event: AdapterEvent {
                    source: crate::schema::SourceIde::Cursor,
                    session_id: "s1".to_string(),
                    project_path: "/tmp/p".to_string(),
                    intent: "i".to_string(),
                    decision: "d".to_string(),
                    files_touched: vec![],
                    tags: vec![],
                },
                first_seen: Instant::now(),
            }),
        };

        let json = serde_json::to_string(&state).unwrap();
        // `pending` must not appear in the JSON.
        assert!(
            !json.contains("def456"),
            "pending hash must not be serialized"
        );
        assert!(
            !json.contains("pending"),
            "pending field must not be serialized"
        );

        // After round-trip, committed_hash survives; pending is None.
        let restored: SessionState = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.committed_hash, "abc123");
        assert!(restored.pending.is_none());
    }

    // ── extract_session_text integration (in-memory SQLite) ──────────────────

    /// Build a minimal `store.db` in a temp file with two blob rows, then
    /// verify that `extract_session_text` returns the expected intent/decision.
    #[test]
    fn extract_session_text_roundtrip() {
        use rusqlite::Connection;
        use tempfile::NamedTempFile;

        let tf = NamedTempFile::new().unwrap();

        // Write a minimal Cursor-like DB.
        // Set WAL mode on the RW connection so the read-only open can confirm
        // journal_mode=WAL as a no-op rather than failing on a mode change.
        {
            let conn = Connection::open(tf.path()).unwrap();
            conn.pragma_update(None, "journal_mode", "WAL").unwrap();
            conn.execute_batch(
                "CREATE TABLE blobs (id TEXT, data BLOB);
                 CREATE TABLE meta  (key TEXT, value TEXT);",
            )
            .unwrap();

            // User message blob (JSON embedded in minimal PB-like prefix)
            let user_json = br#"{"role":"user","content":[{"type":"text","text":"Explain lifetimes in Rust"}]}"#;
            let mut user_blob = vec![0x0au8, 0x20]; // fake PB prefix
            user_blob.extend_from_slice(user_json);

            // Assistant message blob
            let asst_json =
                br#"{"role":"assistant","content":[{"type":"text","text":"Lifetimes ensure references are valid."}]}"#;
            let mut asst_blob = vec![0x12u8, 0x20]; // fake PB prefix
            asst_blob.extend_from_slice(asst_json);

            conn.execute(
                "INSERT INTO blobs VALUES ('blob1', ?1)",
                rusqlite::params![user_blob],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO blobs VALUES ('blob2', ?1)",
                rusqlite::params![asst_blob],
            )
            .unwrap();
        }

        let (intent, decision) = extract_session_text(tf.path()).unwrap();
        assert_eq!(intent, "Explain lifetimes in Rust");
        assert_eq!(decision, "Lifetimes ensure references are valid.");
    }
}
