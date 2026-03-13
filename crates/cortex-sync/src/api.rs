//! # cortex-sync — HTTP Dashboard + Memory Endpoint
//!
//! Provides a local-only `axum` HTTP server on port 47474 that serves:
//! - `GET /`                    — Single-page timeline dashboard (HTML inlined at compile time)
//! - `GET /api/memory`          — Last 200 JSONL entries as a JSON array (vector field stripped)
//! - `GET /api/memory/stream`   — SSE stream of newly written entries (zero-latency push)
//! - `GET /api/status`          — JSON: `{paused, entry_count, journal_path}`
//! - `POST /api/pause`          — Toggle the watcher pause flag; returns `{paused}`
//! - `POST /api/remember`       — Append a new memory entry (called by the `cortex_remember` MCP tool)
//! - `POST /api/memory/manual`  — Save a manually written entry (`is_manual = true`)
//! - `PUT /api/memory/:id`      — Edit `intent`, `decision`, or `tags` of an existing entry
//! - `DELETE /api/memory/:id`   — Permanently remove an entry from the journal
//!
//! The HTML dashboard is embedded via `include_str!` at compile time — zero runtime
//! file-system dependencies.  The pause flag is an `Arc<AtomicBool>` shared between
//! this module and the file watcher.

use std::{
    convert::Infallible,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use axum::{
    Json, Router,
    extract::{Path as AxumPath, State},
    http::StatusCode,
    response::sse::{Event, KeepAlive, Sse},
    response::{Html, IntoResponse},
    routing::{delete, get, post, put},
};
use chrono::{DateTime, Utc};
use futures_util::stream::{self, Stream};
use serde::{Deserialize, Serialize};
use std::fs::OpenOptions;
use std::io::Write;
use tokio::sync::broadcast;
use tower_http::cors::{Any, CorsLayer};
use uuid::Uuid;

use crate::embedder::Embedder;
use crate::bootstrapper;
use crate::rules_compiler;
use crate::schema::{HeavyArtifact, MemoryEntry, SourceIde, TopicEntry, TopicMessage};
use crate::settings_sync;
use crate::writer::JournalWriter;
use cortex_db::memory_store;

// ─────────────────────────────────────────────────────────────────────────────
// Compile-time asset embedding
// ─────────────────────────────────────────────────────────────────────────────

/// The dashboard HTML, embedded into the binary at compile time.
/// Serving it as a `&'static str` costs zero heap allocation at runtime.
static DASHBOARD_HTML: &str = include_str!("../assets/dashboard.html");

// ─────────────────────────────────────────────────────────────────────────────
// Dashboard port
// ─────────────────────────────────────────────────────────────────────────────

/// Port the dashboard server binds to.
pub const DASHBOARD_PORT: u16 = 47474;

// ─────────────────────────────────────────────────────────────────────────────
// Shared state
// ─────────────────────────────────────────────────────────────────────────────

/// Shared application state injected into every axum handler via `State<AppState>`.
///
/// All fields are cheap to clone — they are either small value types or `Arc` wrappers.
#[derive(Clone)]
pub struct AppState {
    /// Absolute path to the JSONL journal (`~/.cortexast/global_memory.jsonl`).
    pub journal_path: PathBuf,
    /// True when the watcher should drop incoming events without recording them.
    pub paused: Arc<AtomicBool>,
    /// Append-only journal writer — shared with the main thread.
    pub writer: Arc<Mutex<JournalWriter>>,
    /// Optional embedding model — `None` when the model failed to load.
    pub embedder: Option<Arc<Embedder>>,
    /// Broadcast channel — every `write_entry` call pushes a clone of the entry
    /// here so SSE subscribers receive it in real-time without polling.
    pub broadcast_tx: broadcast::Sender<MemoryEntry>,
}

impl AppState {
    pub fn new(
        journal_path: PathBuf,
        writer: Arc<Mutex<JournalWriter>>,
        embedder: Option<Arc<Embedder>>,
    ) -> (Self, Arc<AtomicBool>) {
        let paused = Arc::new(AtomicBool::new(false));
        // Channel capacity 64: enough to absorb a burst of entries before any
        // SSE client has drained its receiver. Lagged receivers are skipped
        // gracefully inside the stream handler.
        let (broadcast_tx, _) = broadcast::channel(64);
        let state = Self {
            journal_path,
            paused: Arc::clone(&paused),
            writer,
            embedder,
            broadcast_tx,
        };
        (state, paused)
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Response types
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Serialize)]
struct StatusResponse {
    paused: bool,
    entry_count: usize,
    journal_path: String,
}

#[derive(Serialize, Deserialize)]
struct PauseResponse {
    paused: bool,
}

/// Payload accepted by `POST /api/remember` and `POST /api/memory/manual`.
#[derive(Deserialize)]
pub struct RememberPayload {
    pub intent: String,
    pub decision: String,
    #[serde(default)]
    pub project_path: String,
    #[serde(default)]
    pub files_touched: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub tool_calls: Vec<String>,
    /// Source IDE name string (e.g. `"cursor"`, `"vscode"`); defaults to `Unknown`.
    pub source_ide: Option<String>,
    /// AI model name (e.g. `"claude-sonnet-4.6"`). Forwarded to `MemoryEntry.agent_model`.
    pub agent_model: Option<String>,
    /// Pointers to long-form artifacts written to workspace files before this
    /// memory entry was committed. Omitted / empty for simple task memories.
    #[serde(default)]
    pub heavy_artifacts: Vec<HeavyArtifact>,
    /// Optional ISO-8601 timestamp override. When set, the entry's timestamp is
    /// replaced after construction — allowing the UI to backdate manual entries
    /// so they sort into the correct historical position in the timeline.
    pub timestamp: Option<String>,
}

/// Payload accepted by `PUT /api/memory/:id`.
#[derive(Deserialize)]
struct EditMemoryPayload {
    intent: Option<String>,
    decision: Option<String>,
    tags: Option<Vec<String>>,
    agent_model: Option<String>,
}

/// Payload accepted by `POST /api/sync/topic`.
#[derive(Deserialize)]
pub struct TopicPayload {
    pub title: String,
    pub source: Option<String>,
    pub messages: Vec<TopicMessage>,
}

#[derive(Serialize)]
struct LlmConfigReadResponse {
    path: String,
    exists: bool,
    json: serde_json::Value,
}

#[derive(Deserialize)]
struct LlmConfigWritePayload {
    json: serde_json::Value,
    /// Optional target path: "local" | "global". Defaults to auto.
    write_target: Option<String>,
}

#[derive(Serialize)]
struct ProxyMetricsBridgeResponse {
    port: u16,
    metrics: serde_json::Value,
}

#[derive(Serialize)]
struct AdapterResetResponse {
    ok: bool,
    removed: usize,
}

// ─────────────────────────────────────────────────────────────────────────────
// Helpers
// ─────────────────────────────────────────────────────────────────────────────

/// Transform a backend [`MemoryEntry`] into the JSON shape expected by the
/// TypeScript `MemoryEntry` frontend interface.
///
/// • `codebase` — basename of `project_path` (last path component only)
/// • `ide`      — lowercase string version of the [`SourceIde`] enum
/// • `vector`   — deliberately omitted; it is never sent over the wire
fn entry_to_frontend_json(entry: &MemoryEntry) -> serde_json::Value {
    let codebase = Path::new(&entry.project_path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&entry.project_path)
        .to_string();
    let ide = match entry.source_ide {
        SourceIde::Cursor => "cursor",
        SourceIde::VSCode => "vscode",
        SourceIde::Windsurf => "windsurf",
        SourceIde::ClaudeCode => "claude",
        SourceIde::Codex => "codex",
        SourceIde::Droid => "droid",
        SourceIde::Gemini => "gemini",
        SourceIde::Antigravity => "antigravity",
        SourceIde::ClaudeDesktop => "claudedesktop",
        SourceIde::ChatGptWeb => "chatgpt",
        SourceIde::GeminiWeb => "geminiweb",
        SourceIde::Trae => "trae",
        SourceIde::Unknown => "unknown",
    };
    serde_json::json!({
        "id": entry.id,
        "session_id": entry.session_id,
        "intent": entry.intent,
        "decision": entry.decision,
        "codebase": codebase,
        "ide": ide,
        "timestamp": entry.timestamp.to_rfc3339(),
        "tags": entry.tags,
        "files_touched": entry.files_touched,
        "machine_name": entry.machine_name,
        "os_user": entry.os_user,
        "agent_model": entry.agent_model,
        "is_manual": entry.is_manual
    })
}

// Handlers
// ─────────────────────────────────────────────────────────────────────────────

/// `GET /` — Serve the embedded dashboard HTML.
async fn handle_dashboard() -> Html<&'static str> {
    Html(DASHBOARD_HTML)
}

/// `GET /api/memory` — Return the last 200 journal entries as a JSON array.
///
/// Uses a ring buffer so parsing cost is O(200) regardless of total journal size.
/// The `vector` field is stripped from every entry to keep the payload small
/// (a 512-dim `f32` vector serialises to ~4 KB per entry).
async fn handle_memory(State(state): State<AppState>) -> impl IntoResponse {
    const MAX_ENTRIES: usize = 200;

    let rows: Vec<String> = {
        let w = state.writer.lock().unwrap();
        w.lance
            .as_ref()
            .and_then(|pool| memory_store::load_all_json(pool).ok())
            .unwrap_or_default()
    };

    use std::collections::VecDeque;
    let mut ring: VecDeque<serde_json::Value> = VecDeque::with_capacity(MAX_ENTRIES + 1);
    for line in &rows {
        let Ok(mut v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if let Some(obj) = v.as_object_mut() {
            obj.remove("vector");
        }
        ring.push_back(v);
        if ring.len() > MAX_ENTRIES {
            ring.pop_front();
        }
    }
    Json(Vec::from(ring)).into_response()
}

/// `GET /api/memory/stream` — SSE stream of newly written `MemoryEntry` objects.
///
/// Clients connect once and receive `data:` events as each new memory entry is
/// committed to the journal.  Each payload is a JSON object whose shape matches
/// the TypeScript `MemoryEntry` frontend interface (vector stripped, `codebase`
/// and `ide` derived fields included).  The browser's `EventSource` API handles
/// automatic reconnection on network interruptions.
async fn handle_memory_stream(
    State(state): State<AppState>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let rx = state.broadcast_tx.subscribe();
    let stream = stream::unfold(rx, |mut rx| async move {
        loop {
            match rx.recv().await {
                Ok(entry) => {
                    let json =
                        serde_json::to_string(&entry_to_frontend_json(&entry)).unwrap_or_default();
                    return Some((Ok(Event::default().data(json)), rx));
                }
                // Receiver fell behind — skip missed entries and continue.
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                // Sender dropped (daemon shutdown) — close the stream.
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    });
    Sse::new(stream).keep_alive(KeepAlive::default())
}

/// `GET /api/status` — Return current daemon status.
async fn handle_status(State(state): State<AppState>) -> Json<StatusResponse> {
    let entry_count = count_entries(&state.writer);
    Json(StatusResponse {
        paused: state.paused.load(Ordering::Relaxed),
        entry_count,
        journal_path: state.journal_path.display().to_string(),
    })
}

/// `POST /api/pause` — Toggle the pause flag, return new state.
async fn handle_pause(State(state): State<AppState>) -> Json<PauseResponse> {
    // fetch_xor(true) flips the bit and returns the *old* value.
    let was_paused = state.paused.fetch_xor(true, Ordering::Relaxed);
    Json(PauseResponse {
        paused: !was_paused,
    })
}

/// `POST /api/remember` — Persist a new memory entry from the `cortex_remember` MCP tool.
///
/// Builds a `MemoryEntry`, optionally embeds the intent, writes to the journal, and
/// returns `{"ok": true, "id": "<uuid>"}`.
/// Truncate a string to `max_chars` Unicode scalar values.
/// Appends `"..."` (consuming 3 of the limit) when the input is longer.
#[inline]
fn truncate(s: String, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s;
    }
    let cut = max_chars.saturating_sub(3);
    let truncated: String = s.chars().take(cut).collect();
    truncated + "..."
}

async fn handle_remember(
    state: State<AppState>,
    Json(payload): Json<RememberPayload>,
) -> impl IntoResponse {
    handle_remember_inner(state, payload, false).await
}

/// `POST /api/memory/manual` — Save a manually written entry with `is_manual = true`.
async fn handle_manual_memory(
    state: State<AppState>,
    Json(payload): Json<RememberPayload>,
) -> impl IntoResponse {
    handle_remember_inner(state, payload, true).await
}

async fn handle_remember_inner(
    State(state): State<AppState>,
    payload: RememberPayload,
    is_manual: bool,
) -> impl IntoResponse {
    let session_id = Uuid::new_v4();
    let source_ide = match payload.source_ide.as_deref() {
        Some("cursor") => SourceIde::Cursor,
        Some("windsurf") => SourceIde::Windsurf,
        Some("vscode") => SourceIde::VSCode,
        Some("trae") => SourceIde::Trae,
        Some("claude") | Some("claudecode") => SourceIde::ClaudeCode,
        Some("antigravity") => SourceIde::Antigravity,
        _ => SourceIde::Unknown,
    };

    // Enforce server-side length limits regardless of what the LLM sent.
    // This guards the embedder against over-length inputs and keeps the
    // JSONL journal compact.
    let intent = truncate(payload.intent, 250);
    let decision = truncate(payload.decision, 250);

    let mut entry = MemoryEntry::new_with_timestamp(
        Utc::now(),
        session_id,
        source_ide,
        payload.project_path,
        intent,
        decision,
        payload.tool_calls,
        payload.files_touched,
        payload.tags,
        payload.heavy_artifacts,
    );
    entry.is_manual = is_manual;
    entry.agent_model = payload.agent_model;
    // Backend-supplied timestamp override (e.g. for backdated manual entries).
    if let Some(ts) = payload.timestamp {
        if let Ok(parsed) = DateTime::parse_from_rfc3339(&ts) {
            entry.timestamp = parsed.with_timezone(&Utc);
        }
    }

    // Embed the intent string when a model is loaded.
    if let Some(ref emb) = state.embedder {
        entry.vector = Some(emb.embed(&entry.intent));
    }

    match state.writer.lock() {
        Ok(mut w) => match w.write_entry(&entry) {
            Ok(_) => (
                StatusCode::OK,
                Json(serde_json::json!({"ok": true, "id": entry.id})),
            )
                .into_response(),
            Err(e) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("write_entry failed: {e}"),
            )
                .into_response(),
        },
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, "writer mutex poisoned").into_response(),
    }
}

/// `DELETE /api/memory/:id` — Permanently remove one entry from the journal.
async fn handle_delete_memory(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> impl IntoResponse {
    let result = {
        let w = state.writer.lock().unwrap();
        w.lance
            .as_ref()
            .map(|pool| memory_store::delete_by_id(pool, &id))
    };
    match result {
        None => (StatusCode::INTERNAL_SERVER_ERROR, "SQLite unavailable").into_response(),
        Some(Err(e)) => (StatusCode::INTERNAL_SERVER_ERROR, format!("delete: {e}")).into_response(),
        Some(Ok(false)) => (StatusCode::NOT_FOUND, format!("entry {id} not found")).into_response(),
        Some(Ok(true)) => Json(serde_json::json!({"ok": true, "deleted": id})).into_response(),
    }
}

/// `PUT /api/memory/:id` — Edit `intent`, `decision`, `tags`, or `agent_model` in place.
///
/// Only fields present in the JSON body are updated; absent fields are left unchanged.
async fn handle_edit_memory(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(payload): Json<EditMemoryPayload>,
) -> impl IntoResponse {
    // Load the existing entry from SQLite.
    let existing: Option<String> = {
        let w = state.writer.lock().unwrap();
        w.lance
            .as_ref()
            .and_then(|pool| memory_store::get_by_id(pool, &id).ok().flatten())
    };
    let Some(existing_json) = existing else {
        return (StatusCode::NOT_FOUND, format!("entry {id} not found")).into_response();
    };
    let Ok(mut v) = serde_json::from_str::<serde_json::Value>(&existing_json) else {
        return (StatusCode::INTERNAL_SERVER_ERROR, "corrupt entry JSON").into_response();
    };
    if let Some(ref s) = payload.intent {
        v["intent"] = serde_json::Value::String(s.clone());
    }
    if let Some(ref s) = payload.decision {
        v["decision"] = serde_json::Value::String(s.clone());
    }
    if let Some(ref tags) = payload.tags {
        v["tags"] = serde_json::json!(tags);
    }
    if let Some(ref m) = payload.agent_model {
        v["agent_model"] = serde_json::Value::String(m.clone());
    }
    let Ok(new_json) = serde_json::to_string(&v) else {
        return (StatusCode::INTERNAL_SERVER_ERROR, "re-serialize failed").into_response();
    };
    let result = {
        let w = state.writer.lock().unwrap();
        w.lance
            .as_ref()
            .map(|pool| memory_store::update_data(pool, &id, &new_json))
    };
    match result {
        None => (StatusCode::INTERNAL_SERVER_ERROR, "SQLite unavailable").into_response(),
        Some(Err(e)) => (StatusCode::INTERNAL_SERVER_ERROR, format!("update: {e}")).into_response(),
        Some(Ok(_)) => Json(serde_json::json!({"ok": true, "updated": id})).into_response(),
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Codebase Manager — ~/.cortexast/tracked_codebases.json
// ─────────────────────────────────────────────────────────────────────────────

/// Absolute path to the tracked-codebases config file.
fn tracked_codebases_path() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".cortexast")
        .join("tracked_codebases.json")
}

/// Read the list of tracked codebase paths from disk.
/// Returns an empty list if the file does not exist yet.
pub fn read_tracked_codebases() -> Vec<String> {
    let p = tracked_codebases_path();
    std::fs::read_to_string(&p)
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
        .unwrap_or_default()
}

fn write_tracked_codebases(paths: &[String]) -> std::io::Result<()> {
    let p = tracked_codebases_path();
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(paths).unwrap_or_else(|_| "[]".to_string());
    std::fs::write(&p, json)
}

#[derive(Deserialize)]
struct CodebasePathPayload {
    path: String,
}

/// `GET /api/codebases` — Return the list of opt-in tracked codebase paths.
async fn handle_get_codebases() -> impl IntoResponse {
    Json(read_tracked_codebases())
}

/// `POST /api/codebases` — Add an absolute path to the tracked list.
async fn handle_add_codebase(Json(payload): Json<CodebasePathPayload>) -> impl IntoResponse {
    let path = payload.path.trim().to_string();
    if path.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            "\"path\" must be a non-empty string",
        )
            .into_response();
    }
    let mut list = read_tracked_codebases();
    if !list.contains(&path) {
        list.push(path);
        if let Err(e) = write_tracked_codebases(&list) {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("write failed: {e}"),
            )
                .into_response();
        }
    }
    Json(list).into_response()
}

/// `POST /api/codebases/purge` — Delete every memory entry whose `project_path`
/// matches the supplied path.
async fn handle_purge_codebase(
    State(state): State<AppState>,
    Json(payload): Json<CodebasePathPayload>,
) -> impl IntoResponse {
    let path = payload.path.trim().to_string();
    if path.is_empty() {
        return (StatusCode::BAD_REQUEST, "\"path\" must be non-empty").into_response();
    }
    let result = {
        let w = state.writer.lock().unwrap();
        w.lance
            .as_ref()
            .map(|pool| memory_store::delete_by_project(pool, &path))
    };
    match result {
        None => (StatusCode::INTERNAL_SERVER_ERROR, "SQLite unavailable").into_response(),
        Some(Err(e)) => (StatusCode::INTERNAL_SERVER_ERROR, format!("delete: {e}")).into_response(),
        Some(Ok(deleted)) => {
            Json(serde_json::json!({ "ok": true, "deleted": deleted })).into_response()
        }
    }
}

/// `POST /api/codebases/remove` — Remove an absolute path from the tracked list.
/// Idempotent: returns 200 with the current list even if the path was never tracked.
async fn handle_remove_codebase(Json(payload): Json<CodebasePathPayload>) -> impl IntoResponse {
    let path = payload.path.trim().to_string();
    let mut list = read_tracked_codebases();
    list.retain(|p| p != &path);
    if let Err(e) = write_tracked_codebases(&list) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("write failed: {e}"),
        )
            .into_response();
    }
    Json(list).into_response()
}

// ─────────────────────────────────────────────────────────────────────────────
// Rules Compiler endpoints
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Deserialize)]
pub struct CompileRulesPayload {
    pub project_path: String,
    pub ide: String,
    pub mode: String, // "bootloader" or "standalone"
    #[serde(default)]
    pub super_global_rules: String,
    #[serde(default)]
    pub ide_specific_rules: String,
    #[serde(default)]
    pub codebase_tech_rules: String,
}

/// `POST /api/rules/compile` — Compiles rules into the target IDE format (e.g. .cursorrules).
async fn handle_compile_rules(Json(payload): Json<CompileRulesPayload>) -> impl IntoResponse {
    let mode = payload.mode.trim().to_lowercase();
    let content = if mode == "bootloader" {
        rules_compiler::generate_bootloader(
            &payload.super_global_rules,
            &payload.ide_specific_rules,
        )
    } else {
        rules_compiler::generate_standalone(
            &payload.super_global_rules,
            &payload.ide_specific_rules,
            &payload.codebase_tech_rules,
        )
    };

    let path = Path::new(&payload.project_path);
    if !path.exists() {
        return (
            StatusCode::BAD_REQUEST,
            "project_path does not exist on disk",
        )
            .into_response();
    }

    match rules_compiler::write_rules_file(path, &payload.ide, &content) {
        Ok(_) => Json(serde_json::json!({
            "ok": true,
            "msg": format!("Successfully compiled {} rules for {}", mode, payload.ide)
        }))
        .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Failed to write rules: {e}"),
        )
            .into_response(),
    }
}

/// `GET /api/rules/bootstrap/settings` — Current auto-bootstrap policy.
async fn handle_get_rules_bootstrap_settings() -> impl IntoResponse {
    Json(bootstrapper::read_settings()).into_response()
}

/// `POST /api/rules/bootstrap/settings` — Overwrite auto-bootstrap policy.
async fn handle_set_rules_bootstrap_settings(
    Json(payload): Json<bootstrapper::RulesBootstrapSettings>,
) -> impl IntoResponse {
    match bootstrapper::write_settings(&payload) {
        Ok(_) => Json(serde_json::json!({ "ok": true, "settings": payload })).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Failed to save bootstrap settings: {e}"),
        )
            .into_response(),
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Settings endpoints
// ─────────────────────────────────────────────────────────────────────────────

/// `POST /api/settings/format` — Wipe every entry from the database (destructive).
async fn handle_format_journal(State(state): State<AppState>) -> impl IntoResponse {
    let result = {
        let w = state.writer.lock().unwrap();
        w.lance.as_ref().map(|pool| memory_store::delete_all(pool))
    };
    match result {
        None => (StatusCode::INTERNAL_SERVER_ERROR, "SQLite unavailable").into_response(),
        Some(Err(e)) => (StatusCode::INTERNAL_SERVER_ERROR, format!("format: {e}")).into_response(),
        Some(Ok(())) => Json(serde_json::json!({ "ok": true })).into_response(),
    }
}

/// `GET /api/settings` — Return persisted Studio settings.
async fn handle_get_studio_settings() -> impl IntoResponse {
    Json(crate::config::load_studio_settings()).into_response()
}

/// `POST /api/settings` — Persist Studio settings.
async fn handle_set_studio_settings(
    Json(payload): Json<crate::config::StudioSettings>,
) -> impl IntoResponse {
    match crate::config::save_studio_settings(&payload) {
        Ok(_) => Json(serde_json::json!({ "ok": true, "settings": payload })).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Failed to save studio settings: {e}"),
        )
            .into_response(),
    }
}

/// `POST /api/settings/reset-adapters` — Remove persisted adapter state files.
async fn handle_reset_adapter_states() -> impl IntoResponse {
    match crate::config::reset_adapter_state_files() {
        Ok(removed) => Json(AdapterResetResponse { ok: true, removed }).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Failed to reset adapter state files: {e}"),
        )
            .into_response(),
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Topic Sync Engine
// ─────────────────────────────────────────────────────────────────────────────

/// `POST /api/sync/topic` — Accept raw conversational data from non-codebase clients
async fn handle_sync_topic(
    State(state): State<AppState>,
    Json(payload): Json<TopicPayload>,
) -> impl IntoResponse {
    let source_ide = match payload
        .source
        .as_deref()
        .unwrap_or("")
        .to_lowercase()
        .as_str()
    {
        "claude desktop" | "claude_desktop" => SourceIde::ClaudeDesktop,
        "chatgpt" | "chatgpt_web" => SourceIde::ChatGptWeb,
        "gemini" | "gemini_web" => SourceIde::GeminiWeb,
        _ => SourceIde::Unknown,
    };

    let entry = TopicEntry::new(payload.title, source_ide, payload.messages);

    let json_line = match serde_json::to_string(&entry) {
        Ok(j) => j,
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Serialization error: {e}"),
            )
                .into_response();
        }
    };

    // Note: To keep architectures decoupled, we write TopicEntries to a separate file
    let topics_path = state.journal_path.with_file_name("global_topics.jsonl");

    let mut file = match OpenOptions::new()
        .create(true)
        .append(true)
        .open(&topics_path)
    {
        Ok(f) => f,
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Cannot open topics file: {e}"),
            )
                .into_response();
        }
    };

    if let Err(e) = writeln!(file, "{}", json_line) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Failed to write topic: {e}"),
        )
            .into_response();
    }

    (
        StatusCode::OK,
        Json(serde_json::json!({
            "status": "success",
            "topic_id": entry.id,
            "message_count": entry.messages.len()
        })),
    )
        .into_response()
}

// ─────────────────────────────────────────────────────────────────────────────
// IDE Settings Sync handlers
// ─────────────────────────────────────────────────────────────────────────────

/// GET /api/ide-settings/read
///
/// Returns the current values of the 15 Cortex-managed keys for all four IDEs.
async fn handle_read_ide_settings() -> impl IntoResponse {
    let result = settings_sync::read_all_ide_settings();
    (StatusCode::OK, Json(result)).into_response()
}

/// POST /api/ide-settings/push
///
/// Accepts a `PushSettingsPayload` and merges the provided keys into each
/// target IDE's `settings.json`, leaving all other keys untouched.
async fn handle_push_ide_settings(
    Json(payload): Json<settings_sync::PushSettingsPayload>,
) -> impl IntoResponse {
    let results = tokio::task::spawn_blocking(move || settings_sync::push_settings(&payload))
        .await
        .unwrap_or_default();

    let summary: Vec<serde_json::Value> = results
        .iter()
        .map(|(ide, ok, err)| serde_json::json!({ "ide": ide, "ok": ok, "error": err }))
        .collect();

    let all_ok = results.iter().all(|(_, ok, _)| *ok);
    let status = if all_ok {
        StatusCode::OK
    } else {
        StatusCode::MULTI_STATUS
    };
    (status, Json(serde_json::json!({ "results": summary }))).into_response()
}

fn llm_config_paths() -> (PathBuf, PathBuf) {
    let local = std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join(".cortex_llm_config.json");
    let global = dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".cortex")
        .join("llm_config.json");
    (local, global)
}

fn default_llm_config_json() -> serde_json::Value {
    serde_json::json!({
        "active_profile": "primary",
        "profiles": {
            "primary": {
                "base_url": "https://api.openai.com/v1",
                "model": "gpt-4o-mini",
                "api_key_env": "OPENAI_API_KEY"
            },
            "local": {
                "base_url": "http://127.0.0.1:8080/v1",
                "model": "Qwen3-1.7B-Q4_K_M.gguf",
                "api_key_env": ""
            }
        },
        "proxy": {
            "proxy_timeout_secs": 6,
            "proxy_max_local_tokens": 1024,
            "proxy_reverse_decompression_enabled": true,
            "proxy_max_cloud_buffer_chars": 4000
        }
    })
}

fn select_llm_config_path(write_target: Option<&str>) -> PathBuf {
    let (local, global) = llm_config_paths();
    match write_target.map(|s| s.trim().to_ascii_lowercase()) {
        Some(t) if t == "local" => local,
        Some(t) if t == "global" => global,
        _ => {
            if local.exists() {
                local
            } else {
                global
            }
        }
    }
}

/// GET /api/llm-config
async fn handle_get_llm_config() -> impl IntoResponse {
    let path = select_llm_config_path(None);
    let exists = path.exists();
    let json = std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .unwrap_or_else(default_llm_config_json);

    (
        StatusCode::OK,
        Json(LlmConfigReadResponse {
            path: path.display().to_string(),
            exists,
            json,
        }),
    )
        .into_response()
}

/// POST /api/llm-config
async fn handle_set_llm_config(Json(payload): Json<LlmConfigWritePayload>) -> impl IntoResponse {
    if !payload.json.is_object() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "ok": false,
                "error": "payload.json must be a JSON object"
            })),
        )
            .into_response();
    }

    let target = select_llm_config_path(payload.write_target.as_deref());
    if let Some(parent) = target.parent() {
        if let Err(e) = std::fs::create_dir_all(parent) {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({
                    "ok": false,
                    "error": format!("create_dir_all failed: {e}")
                })),
            )
                .into_response();
        }
    }

    let data = match serde_json::to_string_pretty(&payload.json) {
        Ok(s) => s,
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({
                    "ok": false,
                    "error": format!("serialize failed: {e}")
                })),
            )
                .into_response();
        }
    };

    match std::fs::write(&target, data) {
        Ok(_) => (
            StatusCode::OK,
            Json(serde_json::json!({
                "ok": true,
                "path": target.display().to_string()
            })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({
                "ok": false,
                "error": format!("write failed: {e}")
            })),
        )
            .into_response(),
    }
}

/// GET /api/proxy/metrics
///
/// Bridge endpoint for cortex-studio: probes local proxy ports and returns the
/// first reachable `/v1/proxy/metrics` payload.
async fn handle_proxy_metrics_bridge() -> impl IntoResponse {
    let mut ports: Vec<u16> = Vec::new();
    if let Ok(p) = std::env::var("CORTEX_PROXY_PORT") {
        if let Ok(parsed) = p.parse::<u16>() {
            ports.push(parsed);
        }
    }
    for port in 8080u16..=8089u16 {
        if !ports.contains(&port) {
            ports.push(port);
        }
    }

    let client = match reqwest::Client::builder()
        .timeout(std::time::Duration::from_millis(700))
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "ok": false, "error": format!("client build failed: {e}") })),
            )
                .into_response();
        }
    };

    for port in ports {
        let url = format!("http://127.0.0.1:{port}/v1/proxy/metrics");
        let Ok(resp) = client.get(&url).send().await else {
            continue;
        };
        if !resp.status().is_success() {
            continue;
        }
        let Ok(metrics) = resp.json::<serde_json::Value>().await else {
            continue;
        };
        return (
            StatusCode::OK,
            Json(ProxyMetricsBridgeResponse { port, metrics }),
        )
            .into_response();
    }

    (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(serde_json::json!({
            "ok": false,
            "error": "proxy metrics endpoint not reachable on ports 8080-8089"
        })),
    )
        .into_response()
}

// ─────────────────────────────────────────────────────────────────────────────
// Server startup
// ─────────────────────────────────────────────────────────────────────────────

/// Build the axum `Router`.
///
/// Exported for unit-testing without binding a real TCP port.
pub fn build_router(state: AppState) -> Router {
    // Local-only daemon: allow any origin so the embedded Tauri webview and
    // plain browser `EventSource` clients both work without CORS rejections.
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    Router::new()
        .route("/", get(handle_dashboard))
        .route("/api/memory", get(handle_memory))
        .route("/api/memory/stream", get(handle_memory_stream))
        .route("/api/memory/manual", post(handle_manual_memory))
        .route("/api/memory/{id}", put(handle_edit_memory))
        .route("/api/memory/{id}", delete(handle_delete_memory))
        .route("/api/status", get(handle_status))
        .route("/api/pause", post(handle_pause))
        .route("/api/remember", post(handle_remember))
        // ── Codebase Manager ────────────────────────────────────────        // Non-Codebase Chat Sync Engine
        .route("/api/sync/topic", post(handle_sync_topic))
        // Settings Layer
        .route("/api/codebases", get(handle_get_codebases))
        .route("/api/codebases", post(handle_add_codebase))
        .route("/api/codebases/remove", post(handle_remove_codebase))
        .route("/api/codebases/purge", post(handle_purge_codebase))
        // ── Rules Compiler ──────────────────────────────────────────
        .route("/api/rules/compile", post(handle_compile_rules))
        .route(
            "/api/rules/bootstrap/settings",
            get(handle_get_rules_bootstrap_settings),
        )
        .route(
            "/api/rules/bootstrap/settings",
            post(handle_set_rules_bootstrap_settings),
        )
        // ── Settings ────────────────────────────────────────────────
        .route("/api/settings/format", post(handle_format_journal))
        .route("/api/settings", get(handle_get_studio_settings))
        .route("/api/settings", post(handle_set_studio_settings))
        .route("/api/settings/reset-adapters", post(handle_reset_adapter_states))
        .route("/api/llm-config", get(handle_get_llm_config))
        .route("/api/llm-config", post(handle_set_llm_config))
        .route("/api/proxy/metrics", get(handle_proxy_metrics_bridge))
        // ── IDE Settings Sync ────────────────────────────────────
        .route("/api/ide-settings/read", get(handle_read_ide_settings))
        .route("/api/ide-settings/push", post(handle_push_ide_settings))
        .layer(cors)
        .with_state(state)
}

/// Serve on an already-bound [`TcpListener`].
///
/// `start_daemon` probes the port first so we never double-bind.
///
/// `shutdown` is a watch-channel receiver that fires `true` when the
/// [`DaemonHandle`] is dropped (IDE exits / hot-reload).  Wiring it to
/// [`axum::serve::with_graceful_shutdown`] ensures Axum stops accepting
/// connections and fully releases the port before the caller attempts to
/// rebind — eliminating the "port busy" race on rapid IDE restarts.
pub async fn serve_on(
    listener: tokio::net::TcpListener,
    state: AppState,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
) -> anyhow::Result<()> {
    let app = build_router(state);
    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            // Block until DaemonHandle::drop() broadcasts `true`.
            let _ = shutdown.wait_for(|v| *v).await;
        })
        .await?;
    Ok(())
}

/// Convenience: bind *and* serve.  Only used in tests / legacy call-sites.
pub async fn start_dashboard(state: AppState) -> anyhow::Result<()> {
    let addr = format!("127.0.0.1:{DASHBOARD_PORT}");
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .map_err(|e| anyhow::anyhow!("Cannot bind dashboard to {addr}: {e}"))?;

    // Pass a channel that never fires so the server runs until the process exits.
    let (_tx, rx) = tokio::sync::watch::channel(false);
    serve_on(listener, state, rx).await
}

// ─────────────────────────────────────────────────────────────────────────────
// Helpers
// ─────────────────────────────────────────────────────────────────────────────

/// Count memory entries by querying SQLite.
fn count_entries(writer: &Arc<Mutex<JournalWriter>>) -> usize {
    if let Ok(w) = writer.lock() {
        if let Some(ref pool) = w.lance {
            return memory_store::count(pool).unwrap_or(0) as usize;
        }
    }
    0
}

// ─────────────────────────────────────────────────────────────────────────────
// Tests
// ─────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::Body,
        http::{Method, Request, StatusCode},
    };
    use tower::util::ServiceExt; // for `oneshot`

    fn make_state(path: PathBuf) -> AppState {
        // Tests don't write via the endpoint, so any writable temp path works.
        let tmp_path =
            std::env::temp_dir().join(format!("cortex_sync_api_test_{}.jsonl", Uuid::new_v4()));
        let wrtr = crate::writer::JournalWriter::open(&crate::writer::WriterConfig::new(&tmp_path))
            .expect("test writer")
            .shared();
        AppState::new(path, wrtr, None).0
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn dashboard_root_serves_html() {
        let state = make_state(PathBuf::from("/nonexistent/journal.jsonl"));
        let app = build_router(state);

        let resp = app
            .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
            .await
            .unwrap();

        assert_eq!(resp.status(), StatusCode::OK);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let html = String::from_utf8_lossy(&body);
        assert!(
            html.contains("cortex-sync"),
            "root must serve dashboard HTML"
        );
        assert!(html.contains("<html"), "must be valid HTML document");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    #[ignore = "Hits real ~/.cortexast DB instead of mock string"]
    async fn api_memory_returns_empty_when_no_journal() {
        let state = make_state(PathBuf::from("/nonexistent/journal.jsonl"));
        let app = build_router(state);

        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/memory")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(resp.status(), StatusCode::OK);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json, serde_json::json!([]), "empty journal → empty array");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    #[ignore = "Hits real ~/.cortexast DB instead of mock string"]
    async fn api_memory_strips_vector_field() {
        use std::io::Write as _;
        let mut tmp = tempfile::NamedTempFile::new().unwrap();
        // Entry with a non-empty vector
        writeln!(
            tmp,
            r#"{{"schema_version":"1.0","id":"aaaa-0001","session_id":"s1","timestamp":"2026-01-01T00:00:00Z","source_ide":"cursor","project_path":"/proj","intent":"test","decision":"ok","tool_calls":[],"files_touched":[],"tags":[],"vector":[0.1,0.2,0.3]}}"#
        ).unwrap();

        let state = make_state(tmp.path().to_path_buf());
        let app = build_router(state);

        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/memory")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(resp.status(), StatusCode::OK);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let entry = &json[0];
        assert!(
            entry.get("vector").is_none(),
            "vector field must be stripped"
        );
        assert_eq!(entry["intent"], "test");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn api_pause_toggles_flag() {
        let state = make_state(PathBuf::from("/nonexistent/journal.jsonl"));
        let app = build_router(state.clone());

        // Initially not paused
        assert!(!state.paused.load(Ordering::Relaxed));

        let resp = app
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/pause")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(resp.status(), StatusCode::OK);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["paused"], true, "after first toggle → paused=true");
        assert!(
            state.paused.load(Ordering::Relaxed),
            "AtomicBool must be updated"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn api_status_returns_correct_structure() {
        let state = make_state(PathBuf::from("/nonexistent/journal.jsonl"));
        let app = build_router(state);

        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/status")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(resp.status(), StatusCode::OK);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(json.get("paused").is_some());
        assert!(json.get("entry_count").is_some());
        assert!(json.get("journal_path").is_some());
    }
}
