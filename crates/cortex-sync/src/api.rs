//! # cortex-sync — HTTP Dashboard + Memory Endpoint
//!
//! Provides a local-only `axum` HTTP server on port 47474 that serves:
//! - `GET /api/memory`          — Last 200 JSONL entries as a JSON array (vector field stripped)
//! - `POST /api/memory/timeline/query` — Filtered timeline query with pagination
//! - `GET /api/memory/stream`   — SSE stream of newly written entries (zero-latency push)
//! - `GET /api/events`          — Global SSE stream of reactive UI events for Studio/extensions
//! - `POST /api/internal/events/fire` — Internal localhost bridge to publish a `SyncEvent`
//! - `GET /api/status`          — JSON: `{paused, entry_count, journal_path}`
//! - `POST /api/pause`          — Toggle the watcher pause flag; returns `{paused}`
//! - `POST /api/remember`       — Append a new memory entry (legacy compatibility endpoint)
//! - `POST /api/memory/manual`  — Save a manually written entry (`is_manual = true`)
//! - `PUT /api/memory/:id`      — Edit `intent`, `decision`, or `tags` of an existing entry
//! - `DELETE /api/memory/:id`   — Permanently remove an entry from the journal
//!
//! The pause flag is an `Arc<AtomicBool>` shared between this module and the file watcher.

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
    extract::{Path as AxumPath, Query, State},
    http::StatusCode,
    response::sse::{Event, KeepAlive, Sse},
    response::IntoResponse,
    routing::{delete, get, post, put},
};
use chrono::{DateTime, TimeZone, Utc};
use futures_util::stream::{self, Stream};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use tower_http::cors::{Any, CorsLayer};
use uuid::Uuid;

use crate::db_util;
use crate::events::{self, SyncEvent};
use crate::schema::{
    HeavyArtifact, MemoryEntry, SourceIde, TopicMessage,
};
use crate::storage_client::client as storage_client;
use crate::storage_client::proto::{
    CountJournalMemoryRequest, DeleteJournalMemoryRequest, GetJournalMemoryRequest,
    ListJournalMemoryRequest, SearchJournalRequest, UpdateJournalMemoryRequest,
};
use crate::writer::JournalWriter;

// ─────────────────────────────────────────────────────────────────────────────
// Dashboard port
// ─────────────────────────────────────────────────────────────────────────────

/// Port the dashboard server binds to.
pub const DASHBOARD_PORT: u16 = 47474;
pub const DASHBOARD_BASE_URL: &str = "http://127.0.0.1:47474";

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
    /// Broadcast channel — every `write_entry` call pushes a clone of the entry
    /// here so SSE subscribers receive it in real-time without polling.
    pub broadcast_tx: broadcast::Sender<MemoryEntry>,
}

impl AppState {
    pub fn new(
        journal_path: PathBuf,
        writer: Arc<Mutex<JournalWriter>>,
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

#[derive(Serialize)]
struct HealthResponse {
    status: &'static str,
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

#[derive(Serialize, Deserialize, Clone)]
pub struct InferenceSettings {
    pub provider: String, // "ollama" | "lmstudio" | "openai"
    pub url: String,
    pub api_key: String,
    pub model: String,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct PendingQueueItem {
    pub id: String,
    pub intent: String,
    #[serde(default)]
    pub normalized: String,
    pub project_path: String,
    pub active_file: String,
    pub language_id: String,
    #[serde(default)]
    pub origin_language: String,
    pub timestamp_ms: i64,
    pub decision: String,
    #[serde(default)]
    pub source_ide: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default = "default_auto_inject_prompt")]
    pub auto_inject_prompt: bool,
    #[serde(default)]
    pub agent_model: Option<String>,
}

fn default_auto_inject_prompt() -> bool {
    true
}

#[derive(Serialize, Deserialize, Clone)]
pub struct ChatHistoryEntry {
    pub id: String,
    pub intent: String,
    pub normalized: String,
    pub project_path: String,
    pub timestamp_ms: i64,
    #[serde(default)]
    pub active_file: String,
    #[serde(default)]
    pub language_id: String,
    #[serde(default)]
    pub origin_language: String,
    #[serde(default)]
    pub decision: String,
    #[serde(default)]
    pub source_ide: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub agent_model: Option<String>,
    #[serde(default)]
    pub memory_entry_id: Option<String>,
    #[serde(default)]
    pub synced_at_ms: Option<i64>,
}

#[derive(Deserialize)]
struct MemorySearchQuery {
    q: Option<String>,
    limit: Option<u32>,
}

#[derive(Deserialize, Default)]
struct TimelineQueryPayload {
    #[serde(default, alias = "query_text")]
    keyword: String,
    #[serde(default)]
    source_ides: Vec<String>,
    #[serde(default)]
    project_paths: Vec<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(alias = "start_date")]
    date_from: Option<String>,
    #[serde(alias = "end_date")]
    date_to: Option<String>,
    limit: Option<u32>,
    offset: Option<u32>,
}

#[derive(Serialize)]
struct TimelineQueryResponse {
    items: Vec<serde_json::Value>,
    total: usize,
    limit: u32,
    offset: u32,
    has_more: bool,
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
    let ide = source_ide_slug(&entry.source_ide);
    serde_json::json!({
        "id": entry.id,
        "session_id": entry.session_id,
        "intent": entry.intent,
        "decision": entry.decision,
        "project_path": entry.project_path,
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

fn source_ide_slug(source: &SourceIde) -> &'static str {
    match source {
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
        SourceIde::Manual => "manual",
        SourceIde::Unknown => "unknown",
    }
}

fn normalize_source_ide_filter(value: &str) -> String {
    match value.trim().to_lowercase().as_str() {
        "claude_code" | "claudecode" | "claude" => "claude".to_string(),
        "vscode_copilot" | "vscode" => "vscode".to_string(),
        "chatgpt" | "chat_gpt_web" | "chatgpt_web" => "chatgpt".to_string(),
        "gemini_web" | "geminiweb" => "geminiweb".to_string(),
        "manual" => "manual".to_string(),
        other => other.to_string(),
    }
}

fn parse_datetime_filter(raw: Option<&str>) -> Result<Option<DateTime<Utc>>, String> {
    let Some(value) = raw.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };

    if let Ok(ts_ms) = value.parse::<i64>() {
        let dt = Utc
            .timestamp_millis_opt(ts_ms)
            .single()
            .ok_or_else(|| format!("invalid timestamp millis: {value}"))?;
        return Ok(Some(dt));
    }

    DateTime::parse_from_rfc3339(value)
        .map(|dt| Some(dt.with_timezone(&Utc)))
        .map_err(|_| format!("invalid RFC3339 datetime: {value}"))
}

// Handlers
// ─────────────────────────────────────────────────────────────────────────────

/// `GET /api/memory` — Return the last 200 journal entries as a JSON array.
///
/// Uses a ring buffer so parsing cost is O(200) regardless of total journal size.
/// The `vector` field is stripped from every entry to keep the payload small
/// (a 512-dim `f32` vector serialises to ~4 KB per entry).
async fn handle_memory(State(state): State<AppState>) -> impl IntoResponse {
    const MAX_ENTRIES: usize = 200;

    let _ = state;
    let rows = list_journal_memory_json(MAX_ENTRIES as u32)
        .await
        .unwrap_or_default();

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

async fn handle_memory_search(
    State(state): State<AppState>,
    Query(query): Query<MemorySearchQuery>,
) -> impl IntoResponse {
    let _ = state;
    let limit = query.limit.map(|value| value.clamp(1, 100)).unwrap_or(25);
    let needle = query.q.unwrap_or_default();
    if needle.trim().is_empty() {
        return Json(
            list_journal_memory_json(limit)
                .await
                .unwrap_or_default()
                .into_iter()
                .filter_map(|line| serde_json::from_str::<MemoryEntry>(&line).ok())
                .map(|entry| entry_to_frontend_json(&entry))
                .collect::<Vec<_>>(),
        )
        .into_response();
    }

    Json(
        semantic_search_journal_json(needle.trim(), limit)
            .await
            .unwrap_or_default()
            .into_iter()
            .filter_map(|line| serde_json::from_str::<MemoryEntry>(&line).ok())
            .map(|entry| entry_to_frontend_json(&entry))
            .collect::<Vec<_>>(),
    )
    .into_response()
}

async fn handle_memory_timeline_query(
    State(state): State<AppState>,
    Json(payload): Json<TimelineQueryPayload>,
) -> impl IntoResponse {
    let _ = state;

    const MAX_FETCH: u32 = 5000;
    let limit = payload.limit.map(|value| value.clamp(1, 200)).unwrap_or(50);
    let offset = payload.offset.unwrap_or(0);

    let date_from = match parse_datetime_filter(payload.date_from.as_deref()) {
        Ok(value) => value,
        Err(error) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "ok": false, "error": error })),
            )
                .into_response();
        }
    };
    let date_to = match parse_datetime_filter(payload.date_to.as_deref()) {
        Ok(value) => value,
        Err(error) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "ok": false, "error": error })),
            )
                .into_response();
        }
    };

    if let (Some(from), Some(to)) = (date_from, date_to)
        && from > to
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "ok": false,
                "error": "date_from must be less than or equal to date_to"
            })),
        )
            .into_response();
    }

    let total_entries = count_entries().await as u32;
    if total_entries == 0 {
        return Json(TimelineQueryResponse {
            items: vec![],
            total: 0,
            limit,
            offset,
            has_more: false,
        })
        .into_response();
    }

    let requested_window = limit.saturating_add(offset).min(MAX_FETCH);
    let fetch_limit = total_entries.min(MAX_FETCH).max(requested_window);
    let rows = list_journal_memory_json(fetch_limit)
        .await
        .unwrap_or_default();

    let keyword = payload.keyword.trim().to_lowercase();
    let source_filters: std::collections::HashSet<String> = payload
        .source_ides
        .iter()
        .map(|value| normalize_source_ide_filter(value))
        .filter(|value| !value.is_empty())
        .collect();
    let project_filters: std::collections::HashSet<String> = payload
        .project_paths
        .iter()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .collect();
    let tag_filters: std::collections::HashSet<String> = payload
        .tags
        .iter()
        .map(|value| value.trim().to_lowercase())
        .filter(|value| !value.is_empty())
        .collect();

    let mut filtered: Vec<MemoryEntry> = rows
        .into_iter()
        .filter_map(|line| serde_json::from_str::<MemoryEntry>(&line).ok())
        .filter(|entry| {
            if !keyword.is_empty() {
                let intent = entry.intent.to_lowercase();
                let decision = entry.decision.to_lowercase();
                if !intent.contains(&keyword) && !decision.contains(&keyword) {
                    return false;
                }
            }

            if !source_filters.is_empty() {
                let source = source_ide_slug(&entry.source_ide);
                if !source_filters.contains(source) {
                    return false;
                }
            }

            if !project_filters.is_empty() {
                let codebase = Path::new(&entry.project_path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(&entry.project_path);
                let matches_project = project_filters.contains(&entry.project_path);
                let matches_codebase = project_filters.contains(codebase);
                if !matches_project && !matches_codebase {
                    return false;
                }
            }

            if !tag_filters.is_empty() {
                let has_match = entry
                    .tags
                    .iter()
                    .any(|tag| tag_filters.contains(&tag.to_lowercase()));
                if !has_match {
                    return false;
                }
            }

            if let Some(from) = date_from
                && entry.timestamp < from
            {
                return false;
            }

            if let Some(to) = date_to
                && entry.timestamp > to
            {
                return false;
            }

            true
        })
        .collect();

    filtered.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));

    let total = filtered.len();
    let items = filtered
        .into_iter()
        .skip(offset as usize)
        .take(limit as usize)
        .map(|entry| entry_to_frontend_json(&entry))
        .collect::<Vec<_>>();

    Json(TimelineQueryResponse {
        has_more: (offset as usize + items.len()) < total,
        items,
        total,
        limit,
        offset,
    })
    .into_response()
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

/// `GET /api/events` — global reactive event stream for UI clients.
async fn handle_events() -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let rx = events::subscribe();
    let stream = stream::unfold(rx, |mut rx| async move {
        loop {
            match rx.recv().await {
                Ok(sync_event) => {
                    let json =
                        serde_json::to_string(&sync_event).unwrap_or_else(|_| "{}".to_string());
                    let event = Event::default().event(sync_event.event_name()).data(json);
                    return Some((Ok::<Event, Infallible>(event), rx));
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    });
    Sse::new(stream).keep_alive(KeepAlive::default())
}

/// `POST /api/internal/events/fire` — localhost bridge for direct MCP-side mutations.
async fn handle_internal_fire_event(Json(event): Json<SyncEvent>) -> StatusCode {
    events::publish(event);
    StatusCode::OK
}

/// `GET /api/status` — Return current daemon status.
async fn handle_status(State(state): State<AppState>) -> Json<StatusResponse> {
    let entry_count = count_entries().await;
    Json(StatusResponse {
        paused: state.paused.load(Ordering::Relaxed),
        entry_count,
        journal_path: state.journal_path.display().to_string(),
    })
}

/// `GET /api/health` — fast readiness probe for startup orchestrators.
async fn handle_health() -> Json<HealthResponse> {
    Json(HealthResponse { status: "ok" })
}

/// `POST /api/pause` — Toggle the pause flag, return new state.
async fn handle_pause(State(state): State<AppState>) -> Json<PauseResponse> {
    // fetch_xor(true) flips the bit and returns the *old* value.
    let was_paused = state.paused.fetch_xor(true, Ordering::Relaxed);
    Json(PauseResponse {
        paused: !was_paused,
    })
}

/// `POST /api/remember` — Persist a new memory entry (legacy compatibility).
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

fn parse_source_ide(value: Option<&str>) -> SourceIde {
    match value {
        Some("cursor") => SourceIde::Cursor,
        Some("windsurf") => SourceIde::Windsurf,
        Some("vscode") => SourceIde::VSCode,
        Some("trae") => SourceIde::Trae,
        Some("claude") | Some("claudecode") => SourceIde::ClaudeCode,
        Some("antigravity") => SourceIde::Antigravity,
        Some("manual") => SourceIde::Manual,
        _ => SourceIde::Unknown,
    }
}

fn save_history_memory_entry(
    state: &AppState,
    payload: RememberPayload,
    is_manual: bool,
) -> Result<String, String> {
    let session_id = Uuid::new_v4();
    let source_ide = parse_source_ide(payload.source_ide.as_deref());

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
    if let Some(ts) = payload.timestamp {
        if let Ok(parsed) = DateTime::parse_from_rfc3339(&ts) {
            entry.timestamp = parsed.with_timezone(&Utc);
        }
    }

    match state.writer.lock() {
        Ok(mut w) => match w.write_entry(&entry) {
            Ok(_) => {
                events::publish(SyncEvent::MemoryUpdated {
                    action: if is_manual {
                        "manual_created"
                    } else {
                        "created"
                    }
                    .to_string(),
                    id: Some(entry.id.to_string()),
                    project_path: Some(entry.project_path.clone()),
                });
                Ok::<String, String>(format!("{}", entry.id))
            }
            Err(e) => Err(format!("write_entry failed: {e}")),
        },
        Err(_) => Err("writer mutex poisoned".to_string()),
    }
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
    match save_history_memory_entry(&state, payload, is_manual) {
        Ok(id) => (
            StatusCode::OK,
            Json(serde_json::json!({"ok": true, "id": id})),
        )
            .into_response(),
        Err(error) => (StatusCode::INTERNAL_SERVER_ERROR, error).into_response(),
    }
}

/// `DELETE /api/memory/:id` — Permanently remove one entry from the journal.
async fn handle_delete_memory(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> impl IntoResponse {
    let _ = state;
    match delete_journal_memory(&id).await {
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, "SQLite unavailable").into_response(),
        Ok(false) => (StatusCode::NOT_FOUND, format!("entry {id} not found")).into_response(),
        Ok(true) => {
            events::publish(SyncEvent::MemoryUpdated {
                action: "deleted".to_string(),
                id: Some(id.clone()),
                project_path: None,
            });
            Json(serde_json::json!({"ok": true, "deleted": id})).into_response()
        }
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
    let _ = state;
    let existing = get_journal_memory(&id).await.unwrap_or(None);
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
    match update_journal_memory(&id, &new_json).await {
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, "SQLite unavailable").into_response(),
        Ok(_) => {
            let project_path = v
                .get("project_path")
                .and_then(|value| value.as_str())
                .map(|value| value.to_string());
            events::publish(SyncEvent::MemoryUpdated {
                action: "updated".to_string(),
                id: Some(id.clone()),
                project_path,
            });
            Json(serde_json::json!({"ok": true, "updated": id})).into_response()
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Codebase Manager — ~/.cortexast/tracked_codebases.json
// ─────────────────────────────────────────────────────────────────────────────

/// Absolute path to the tracked-codebases config file.
fn tracked_codebases_path() -> PathBuf {
    crate::config::prefer_primary_or_legacy_path(
        crate::config::tracked_codebases_path(),
        crate::config::legacy_tracked_codebases_path(),
    )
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

    if let Err(error) = db_util::init_fleet_profiles_schema() {
        tracing::warn!(
            target: "cortex_sync::api",
            "failed to initialize fleet profile schema: {error}"
        );
    }

    Router::new()
        .route("/api/memory", get(handle_memory))
        .route(
            "/api/memory/timeline/query",
            post(handle_memory_timeline_query),
        )
        .route("/api/memory/search", get(handle_memory_search))
        .route("/api/memory/stream", get(handle_memory_stream))
        .route("/api/events", get(handle_events))
        .route(
            "/api/internal/events/fire",
            post(handle_internal_fire_event),
        )
        .route("/api/memory/manual", post(handle_manual_memory))
        .route("/api/memory/{id}", put(handle_edit_memory))
        .route("/api/memory/{id}", delete(handle_delete_memory))
        .route("/api/health", get(handle_health))
        .route("/api/status", get(handle_status))
        .route("/api/pause", post(handle_pause))
        .route("/api/remember", post(handle_remember))
        .nest("/api/work", crate::project_api::router())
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

async fn list_journal_memory_json(limit: u32) -> Result<Vec<String>, String> {
    let mut client = storage_client();
    client
        .list_journal_memory(ListJournalMemoryRequest {
            limit,
            project_path: String::new(),
        })
        .await
        .map(|resp| {
            resp.into_inner()
                .entries
                .into_iter()
                .map(|entry| entry.data_json)
                .collect()
        })
        .map_err(|e| e.to_string())
}

async fn semantic_search_journal_json(query: &str, limit: u32) -> Result<Vec<String>, String> {
    let mut client = storage_client();
    client
        .semantic_search_journal(SearchJournalRequest {
            query: query.to_string(),
            top_k: limit,
            distance_threshold: 1.5,
        })
        .await
        .map(|resp| {
            resp.into_inner()
                .entries
                .into_iter()
                .map(|entry| entry.data_json)
                .collect()
        })
        .map_err(|e| e.to_string())
}

async fn get_journal_memory(id: &str) -> Result<Option<String>, String> {
    let mut client = storage_client();
    client
        .get_journal_memory(GetJournalMemoryRequest { id: id.to_string() })
        .await
        .map(|resp| resp.into_inner().entry.map(|entry| entry.data_json))
        .map_err(|e| e.to_string())
}

async fn update_journal_memory(id: &str, data_json: &str) -> Result<bool, String> {
    let mut client = storage_client();
    client
        .update_journal_memory(UpdateJournalMemoryRequest {
            id: id.to_string(),
            data_json: data_json.to_string(),
        })
        .await
        .map(|resp| resp.into_inner().updated)
        .map_err(|e| e.to_string())
}

async fn delete_journal_memory(id: &str) -> Result<bool, String> {
    let mut client = storage_client();
    client
        .delete_journal_memory(DeleteJournalMemoryRequest { id: id.to_string() })
        .await
        .map(|resp| resp.into_inner().deleted)
        .map_err(|e| e.to_string())
}

/// Count memory entries by querying cortex-db over gRPC.
async fn count_entries() -> usize {
    let mut client = storage_client();
    client
        .count_journal_memory(CountJournalMemoryRequest {})
        .await
        .map(|resp| resp.into_inner().count as usize)
        .unwrap_or(0)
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
        AppState::new(path, wrtr).0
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
