//! # cortex-sync — HTTP Dashboard + Memory Endpoint
//!
//! Provides a local-only `axum` HTTP server on port 47474 that serves:
//! - `GET /`                    — Single-page timeline dashboard (HTML inlined at compile time)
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
//! The HTML dashboard is embedded via `include_str!` at compile time — zero runtime
//! file-system dependencies.  The pause flag is an `Arc<AtomicBool>` shared between
//! this module and the file watcher.

use std::{
    convert::Infallible,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock, RwLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

use axum::{
    Json, Router,
    extract::{Path as AxumPath, Query, State},
    http::StatusCode,
    response::sse::{Event, KeepAlive, Sse},
    response::{Html, IntoResponse},
    routing::{delete, get, post, put},
};
use chrono::{DateTime, TimeZone, Utc};
use futures_util::stream::{self, Stream};
use serde::{Deserialize, Serialize};
use std::fs::OpenOptions;
use std::io::Write;
use tokio::sync::broadcast;
use tower_http::cors::{Any, CorsLayer};
use uuid::Uuid;

use crate::bootstrapper;
use crate::config;
use crate::db_util;
use crate::events::{self, SyncEvent};
use crate::fleet_binary_provider;
use crate::rules_compiler;
use crate::schema::{
    FleetProfileCreate, FleetProfileUpdate, HeavyArtifact, MemoryEntry, SourceIde, TopicEntry,
    TopicMessage,
};
use crate::settings_sync;
use crate::storage_client::client as storage_client;
use crate::storage_client::proto::{
    ClearJournalMemoryRequest, CountJournalMemoryRequest, DeleteJournalMemoryByProjectRequest,
    DeleteJournalMemoryRequest, GetJournalMemoryRequest, ListJournalMemoryRequest,
    SearchJournalRequest, UpdateJournalMemoryRequest,
};
use crate::writer::JournalWriter;

// ─────────────────────────────────────────────────────────────────────────────
// Compile-time asset embedding
// ─────────────────────────────────────────────────────────────────────────────

/// The dashboard HTML, embedded into the binary at compile time.
/// Serving it as a `&'static str` costs zero heap allocation at runtime.
static DASHBOARD_HTML: &str = include_str!("../assets/dashboard.html");

#[derive(Clone)]
struct ProjectGraphCacheEntry {
    fingerprint: u64,
    payload: serde_json::Value,
}

static PROJECT_GRAPH_CACHE: OnceLock<RwLock<Option<ProjectGraphCacheEntry>>> = OnceLock::new();

fn project_graph_cache() -> &'static RwLock<Option<ProjectGraphCacheEntry>> {
    PROJECT_GRAPH_CACHE.get_or_init(|| RwLock::new(None))
}

// ─────────────────────────────────────────────────────────────────────────────
// Dashboard port
// ─────────────────────────────────────────────────────────────────────────────

/// Port the dashboard server binds to.
pub const DASHBOARD_PORT: u16 = 47474;
pub const DASHBOARD_BASE_URL: &str = "http://127.0.0.1:47474";
const FLEET_COMMANDER_BASE_URL: &str = "http://127.0.0.1:47476";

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

#[derive(Deserialize)]
struct NormalizePromptPayload {
    text: String,
    timeout_seconds: Option<u64>,
    system_prompt: Option<String>,
    think_mode: Option<bool>,
}

#[derive(Deserialize)]
struct NormalizeBenchmarkPayload {
    text: String,
    models: Vec<String>,
    timeout_seconds: Option<u64>,
    system_prompt: Option<String>,
    think_mode: Option<bool>,
    provider: Option<String>,
    url: Option<String>,
    api_key: Option<String>,
}

#[derive(Serialize)]
struct NormalizePromptResponse {
    ok: bool,
    normalized: String,
    provider: String,
    model: String,
}

#[derive(Serialize)]
struct NormalizeBenchmarkResult {
    model: String,
    ok: bool,
    normalized: Option<String>,
    error: Option<String>,
    duration_ms: u64,
    temperature: f32,
    think_mode: bool,
    skipped_inference: bool,
    total_duration_ms: Option<u64>,
    load_duration_ms: Option<u64>,
    eval_duration_ms: Option<u64>,
    prompt_eval_duration_ms: Option<u64>,
    eval_count: Option<u64>,
    prompt_eval_count: Option<u64>,
    model_size_bytes: Option<u64>,
    loaded_size_bytes: Option<u64>,
    vram_usage_bytes: Option<u64>,
}

#[derive(Serialize)]
struct NormalizeBenchmarkResponse {
    ok: bool,
    results: Vec<NormalizeBenchmarkResult>,
}

#[derive(Default)]
struct OllamaMemoryStats {
    model_size_bytes: Option<u64>,
    loaded_size_bytes: Option<u64>,
    vram_usage_bytes: Option<u64>,
}

struct InferenceRunResult {
    normalized: String,
    raw_value: serde_json::Value,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct InferenceSettings {
    pub provider: String, // "ollama" | "lmstudio" | "openai"
    pub url: String,
    pub api_key: String,
    pub model: String,
}

#[derive(Serialize, Deserialize, Clone)]
struct GlobalSettingsPayload {
    anthropic_api_key: String,
    openai_api_key: String,
    ollama_base_url: String,
    default_global_model: String,
    default_provider: String,
}

#[derive(Serialize, Deserialize, Clone)]
struct GlobalRulesPayload {
    super_global_enabled: bool,
    super_global_content: String,
    super_global_json: String,
    super_global_dual: bool,
}

fn default_inference_settings() -> InferenceSettings {
    InferenceSettings {
        provider: "ollama".into(),
        url: "http://127.0.0.1:11434".into(),
        api_key: String::new(),
        model: "llama3".into(),
    }
}

fn load_inference_settings() -> InferenceSettings {
    let path = inference_settings_path();
    if path.exists() {
        match std::fs::read_to_string(&path) {
            Ok(raw) => serde_json::from_str::<InferenceSettings>(&raw)
                .unwrap_or_else(|_| default_inference_settings()),
            Err(_) => default_inference_settings(),
        }
    } else {
        default_inference_settings()
    }
}

fn default_global_settings() -> GlobalSettingsPayload {
    GlobalSettingsPayload {
        anthropic_api_key: String::new(),
        openai_api_key: String::new(),
        ollama_base_url: "http://127.0.0.1:11434".to_string(),
        default_global_model: "gpt-5.4".to_string(),
        default_provider: "openai".to_string(),
    }
}

fn default_global_rules() -> GlobalRulesPayload {
    GlobalRulesPayload {
        super_global_enabled: true,
        super_global_content: "# SUPER GLOBAL RULES\n[FORMAT]: Robot-only.\n[FIRST]: memory_retriever -> cortex_get_rules -> code_explorer(map_overview).\n[ROUTE]: symbol=>act_edit_ast ; data=>act_edit_data_graph ; markup=>act_edit_markup ; env/docs=>patch_file.\n[SAFE]: blast_radius+chronos before destructive refactor.\n[VERIFY]: run_diagnostics after edits.\n[END]: summarize outcomes in final response.".to_string(),
        super_global_json: String::new(),
        super_global_dual: false,
    }
}

fn global_settings_path() -> PathBuf {
    config::cortexast_dir().join("global_settings.json")
}

fn secure_write_json<T: Serialize>(path: &Path, payload: &T) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("create_dir_all failed: {error}"))?;
    }

    let data = serde_json::to_string_pretty(payload)
        .map_err(|error| format!("serialize failed: {error}"))?;

    std::fs::write(path, data).map_err(|error| format!("write failed: {error}"))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let permissions = std::fs::Permissions::from_mode(0o600);
        std::fs::set_permissions(path, permissions)
            .map_err(|error| format!("set_permissions failed: {error}"))?;
    }

    Ok(())
}

fn load_global_settings() -> GlobalSettingsPayload {
    let path = global_settings_path();
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|content| serde_json::from_str::<GlobalSettingsPayload>(&content).ok())
        .unwrap_or_else(default_global_settings)
}

fn sync_inference_settings_from_global(payload: &GlobalSettingsPayload) -> Result<(), String> {
    let provider = payload.default_provider.trim().to_lowercase();
    let api_key = match provider.as_str() {
        "anthropic" => payload.anthropic_api_key.clone(),
        "openai" => payload.openai_api_key.clone(),
        "ollama" => String::new(),
        other => return Err(format!("unsupported default_provider: {other}")),
    };

    let url = match provider.as_str() {
        "anthropic" => "https://api.anthropic.com/v1".to_string(),
        "openai" => "https://api.openai.com/v1".to_string(),
        "ollama" => payload.ollama_base_url.trim().to_string(),
        _ => unreachable!(),
    };

    let inference = InferenceSettings {
        provider,
        url,
        api_key,
        model: payload.default_global_model.trim().to_string(),
    };

    secure_write_json(&inference_settings_path(), &inference)
}

fn load_global_rules() -> GlobalRulesPayload {
    let path = config::rules_engine_state_path();
    let fallback = default_global_rules();

    let Some(content) = std::fs::read_to_string(&path).ok() else {
        return fallback;
    };

    let Ok(json) = serde_json::from_str::<serde_json::Value>(&content) else {
        return fallback;
    };

    GlobalRulesPayload {
        super_global_enabled: json
            .get("super_global_enabled")
            .and_then(|value| value.as_bool())
            .unwrap_or(fallback.super_global_enabled),
        super_global_content: json
            .get("super_global_content")
            .and_then(|value| value.as_str())
            .unwrap_or(&fallback.super_global_content)
            .to_string(),
        super_global_json: json
            .get("super_global_json")
            .and_then(|value| value.as_str())
            .unwrap_or(&fallback.super_global_json)
            .to_string(),
        super_global_dual: json
            .get("super_global_dual")
            .and_then(|value| value.as_bool())
            .unwrap_or(fallback.super_global_dual),
    }
}

fn save_global_rules(payload: &GlobalRulesPayload) -> Result<(), String> {
    let path = config::rules_engine_state_path();
    let defaults = default_global_rules();
    let mut json = std::fs::read_to_string(&path)
        .ok()
        .and_then(|content| serde_json::from_str::<serde_json::Value>(&content).ok())
        .filter(|value| value.is_object())
        .unwrap_or_else(|| {
            serde_json::json!({
                "rules_engine_enabled": true,
                "super_global_enabled": defaults.super_global_enabled,
                "super_global_content": defaults.super_global_content,
                "super_global_json": defaults.super_global_json,
                "super_global_dual": defaults.super_global_dual,
                "ide_data": {},
                "codebases": [],
            })
        });

    let Some(object) = json.as_object_mut() else {
        return Err("rules engine state root must be a JSON object".to_string());
    };

    object.insert(
        "super_global_enabled".to_string(),
        serde_json::Value::Bool(payload.super_global_enabled),
    );
    object.insert(
        "super_global_content".to_string(),
        serde_json::Value::String(payload.super_global_content.clone()),
    );
    object.insert(
        "super_global_json".to_string(),
        serde_json::Value::String(payload.super_global_json.clone()),
    );
    object.insert(
        "super_global_dual".to_string(),
        serde_json::Value::Bool(payload.super_global_dual),
    );

    secure_write_json(&path, &json)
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
struct ChatHistoryQuery {
    project: Option<String>,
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

#[derive(Deserialize)]
struct SyncChatHistoryPayload {
    decision: String,
    source_ide: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    files_touched: Vec<String>,
    active_file: Option<String>,
    language_id: Option<String>,
    agent_model: Option<String>,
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

fn validate_fleet_profile_payload(payload: &FleetProfileCreate) -> Result<(), String> {
    if payload.node_name.trim().is_empty() {
        return Err("node_name is required".to_string());
    }
    if payload.ip_address.trim().is_empty() {
        return Err("ip_address is required".to_string());
    }
    if payload.username.trim().is_empty() {
        return Err("username is required".to_string());
    }
    if payload.auth_method.trim().is_empty() {
        return Err("auth_method is required".to_string());
    }
    if payload.auth_secret.trim().is_empty()
        && !payload.auth_method.trim().eq_ignore_ascii_case("ssh_key")
    {
        return Err("auth_secret is required".to_string());
    }
    if let Some(env_vars) = &payload.env_vars
        && !env_vars.is_object()
    {
        return Err("env_vars must be a JSON object of key-value pairs".to_string());
    }
    Ok(())
}

fn validate_fleet_profile_update_payload(payload: &FleetProfileUpdate) -> Result<(), String> {
    if let Some(env_vars) = &payload.env_vars
        && !env_vars.is_object()
    {
        return Err("env_vars must be a JSON object of key-value pairs".to_string());
    }
    Ok(())
}

/// `GET /api/fleet/profiles` — list all fleet machine profiles.
async fn handle_list_fleet_profiles() -> impl IntoResponse {
    match db_util::list_fleet_profiles() {
        Ok(profiles) => (StatusCode::OK, Json(profiles)).into_response(),
        Err(error) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "ok": false, "error": error.to_string() })),
        )
            .into_response(),
    }
}

/// `GET /api/fleet/profiles/:id` — fetch one fleet machine profile.
async fn handle_get_fleet_profile(AxumPath(id): AxumPath<i64>) -> impl IntoResponse {
    match db_util::get_fleet_profile(id) {
        Ok(Some(profile)) => (StatusCode::OK, Json(profile)).into_response(),
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({
                "ok": false,
                "error": format!("fleet profile id={} not found", id),
            })),
        )
            .into_response(),
        Err(error) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "ok": false, "error": error.to_string() })),
        )
            .into_response(),
    }
}

/// `POST /api/fleet/profiles` — create a fleet machine profile.
async fn handle_create_fleet_profile(Json(payload): Json<FleetProfileCreate>) -> impl IntoResponse {
    if let Err(error) = validate_fleet_profile_payload(&payload) {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": error })),
        )
            .into_response();
    }

    match db_util::create_fleet_profile(&payload) {
        Ok(profile) => (StatusCode::CREATED, Json(profile)).into_response(),
        Err(error) => {
            let msg = error.to_string();
            let friendly = if msg.to_lowercase().contains("unique constraint") {
                format!(
                    "A machine named '{}' already exists. Use the Edit action to update it.",
                    payload.node_name
                )
            } else {
                msg
            };
            (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "ok": false, "error": friendly })),
            )
                .into_response()
        }
    }
}

/// `PUT /api/fleet/profiles/:id` — update selected fields on one profile.
async fn handle_update_fleet_profile(
    AxumPath(id): AxumPath<i64>,
    Json(payload): Json<FleetProfileUpdate>,
) -> impl IntoResponse {
    if let Err(error) = validate_fleet_profile_update_payload(&payload) {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": error })),
        )
            .into_response();
    }

    match db_util::update_fleet_profile(id, &payload) {
        Ok(Some(profile)) => (StatusCode::OK, Json(profile)).into_response(),
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({
                "ok": false,
                "error": format!("fleet profile id={} not found", id),
            })),
        )
            .into_response(),
        Err(error) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": error.to_string() })),
        )
            .into_response(),
    }
}

/// `DELETE /api/fleet/profiles/:id` — remove one profile.
async fn handle_delete_fleet_profile(AxumPath(id): AxumPath<i64>) -> impl IntoResponse {
    match db_util::delete_fleet_profile(id) {
        Ok(true) => (StatusCode::OK, Json(serde_json::json!({ "ok": true }))).into_response(),
        Ok(false) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({
                "ok": false,
                "error": format!("fleet profile id={} not found", id),
            })),
        )
            .into_response(),
        Err(error) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "ok": false, "error": error.to_string() })),
        )
            .into_response(),
    }
}

/// `POST /api/fleet/verify` — dry-run SSH connectivity + workspace path probe.
async fn handle_verify_fleet_connection(
    Json(payload): Json<serde_json::Value>,
) -> impl IntoResponse {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(25))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new());

    let url = format!("{FLEET_COMMANDER_BASE_URL}/fleet/verify");
    let response = match client.post(url).json(&payload).send().await {
        Ok(res) => res,
        Err(error) => {
            return (
                StatusCode::BAD_GATEWAY,
                Json(serde_json::json!({
                    "ok": false,
                    "status": "fleet_unreachable",
                    "message": format!("Fleet Commander unreachable: {error}"),
                })),
            )
                .into_response();
        }
    };

    let status = response.status();
    match response.json::<serde_json::Value>().await {
        Ok(body) => {
            let status = StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::OK);
            (status, Json(body)).into_response()
        }
        Err(error) => (
            StatusCode::BAD_GATEWAY,
            Json(serde_json::json!({
                "ok": false,
                "status": "fleet_response_invalid",
                "message": format!("invalid Fleet Commander response: {error}"),
            })),
        )
            .into_response(),
    }
}

/// `GET /api/fleet/binaries/:os_type` — resolve a local cortex-remote binary.
async fn handle_get_fleet_binary(AxumPath(os_type): AxumPath<String>) -> impl IntoResponse {
    let lookup = fleet_binary_provider::lookup_binary_for_os(&os_type);
    if let Some(asset) = lookup.asset {
        return (
            StatusCode::OK,
            Json(serde_json::json!({
                "ok": true,
                "asset": asset,
                "searched_dirs": lookup.searched_dirs,
                "expected_filenames": lookup.expected_filenames,
            })),
        )
            .into_response();
    }

    (
        StatusCode::NOT_FOUND,
        Json(serde_json::json!({
            "ok": false,
            "error": format!("No local cortex-remote binary found for os_type='{}'", os_type),
            "searched_dirs": lookup.searched_dirs,
            "expected_filenames": lookup.expected_filenames,
        })),
    )
        .into_response()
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

fn dedupe_strings(values: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for value in values {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            continue;
        }
        let normalized = trimmed.to_string();
        if !out.iter().any(|existing| existing == &normalized) {
            out.push(normalized);
        }
    }
    out
}

fn upsert_chat_history(items: &mut Vec<ChatHistoryEntry>, item: ChatHistoryEntry) {
    if let Some(existing) = items.iter_mut().find(|existing| existing.id == item.id) {
        *existing = item;
    } else {
        items.push(item);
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

fn project_leaf_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .and_then(|v| v.to_str())
        .unwrap_or(path)
        .to_string()
}

fn shared_prefix_depth(a: &str, b: &str) -> usize {
    let mut depth = 0usize;
    for (left, right) in a.split('/').zip(b.split('/')) {
        if left.is_empty() || right.is_empty() {
            continue;
        }
        if left == right {
            depth += 1;
        } else {
            break;
        }
    }
    depth
}

fn fingerprint_project_map(project_map: &serde_json::Value) -> u64 {
    let canonical = serde_json::to_string(project_map).unwrap_or_default();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    canonical.hash(&mut hasher);
    hasher.finish()
}

fn empty_project_graph_payload() -> serde_json::Value {
    serde_json::json!({
        "ok": true,
        "nodes": [],
        "edges": [],
        "stats": {
            "node_count": 0,
            "edge_count": 0,
            "pinned_count": 0,
        }
    })
}

fn build_project_graph_payload(project_map: &serde_json::Value) -> serde_json::Value {
    let Some(projects) = project_map
        .get("projects")
        .and_then(|value| value.as_array())
    else {
        return empty_project_graph_payload();
    };

    let mut nodes: Vec<serde_json::Value> = Vec::new();
    let mut paths: Vec<String> = Vec::new();
    let mut pinned_count = 0usize;

    for project in projects {
        let path = project
            .get("path")
            .and_then(|value| value.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if path.is_empty() {
            continue;
        }

        let is_manual = project
            .get("is_manual")
            .and_then(|value| value.as_bool())
            .unwrap_or(false);
        if is_manual {
            pinned_count += 1;
        }

        let name = project
            .get("name")
            .and_then(|value| value.as_str())
            .filter(|value| !value.trim().is_empty())
            .map(|value| value.to_string())
            .unwrap_or_else(|| project_leaf_name(&path));

        nodes.push(serde_json::json!({
            "id": path,
            "name": name,
            "path": project.get("path").cloned().unwrap_or(serde_json::Value::String(path.clone())),
            "is_manual": is_manual,
            "last_scanned_at": project.get("last_scanned_at").cloned().unwrap_or(serde_json::Value::Null),
            "group": if is_manual { "pinned" } else { "auto" },
            "radius": if is_manual { 22 } else { 17 },
        }));
        paths.push(path);
    }

    let mut edges: Vec<serde_json::Value> = Vec::new();
    for i in 0..paths.len() {
        for j in (i + 1)..paths.len() {
            let depth = shared_prefix_depth(&paths[i], &paths[j]);
            if depth >= 2 {
                let weight = (depth as f32 / 5.0).min(1.0);
                edges.push(serde_json::json!({
                    "source": paths[i],
                    "target": paths[j],
                    "weight": weight,
                    "relation": "shared_root",
                }));
            }
        }
    }

    if edges.is_empty() && paths.len() > 1 {
        let mut sorted = paths.clone();
        sorted.sort();
        for index in 1..sorted.len() {
            edges.push(serde_json::json!({
                "source": sorted[index - 1],
                "target": sorted[index],
                "weight": 0.25,
                "relation": "sequence",
            }));
        }
    }

    serde_json::json!({
        "ok": true,
        "nodes": nodes,
        "edges": edges,
        "stats": {
            "node_count": nodes.len(),
            "edge_count": edges.len(),
            "pinned_count": pinned_count,
        }
    })
}

/// `GET /api/ast/project-graph` — node/edge graph for project map visualization.
async fn handle_get_project_graph() -> impl IntoResponse {
    let task = tokio::task::spawn_blocking(|| -> Result<serde_json::Value, String> {
        let db = cortex_db::LanceDb::open_default_sync()
            .map_err(|error| format!("failed to open project store: {error}"))?;
        let project_map = cortex_db::project_store::list_all(&db)
            .map_err(|error| format!("failed to load project map: {error}"))?;

        let fingerprint = fingerprint_project_map(&project_map);
        if let Ok(guard) = project_graph_cache().read() {
            if let Some(entry) = &*guard {
                if entry.fingerprint == fingerprint {
                    return Ok(entry.payload.clone());
                }
            }
        }

        let payload = build_project_graph_payload(&project_map);
        if let Ok(mut guard) = project_graph_cache().write() {
            *guard = Some(ProjectGraphCacheEntry {
                fingerprint,
                payload: payload.clone(),
            });
        }
        Ok(payload)
    });

    match task.await {
        Ok(Ok(payload)) => (StatusCode::OK, Json(payload)).into_response(),
        Ok(Err(error)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({
                "ok": false,
                "error": error,
            })),
        )
            .into_response(),
        Err(error) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({
                "ok": false,
                "error": format!("project graph worker failed: {error}"),
            })),
        )
            .into_response(),
    }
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
    let _ = state;
    match delete_journal_memory_by_project(&path).await {
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, "SQLite unavailable").into_response(),
        Ok(deleted) => {
            events::publish(SyncEvent::MemoryUpdated {
                action: "project_purged".to_string(),
                id: None,
                project_path: Some(path.clone()),
            });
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
        Ok(_) => {
            events::publish(SyncEvent::RuleUpdated {
                scope: format!("compiled:{}", payload.ide),
            });
            Json(serde_json::json!({
                "ok": true,
                "msg": format!("Successfully compiled {} rules for {}", mode, payload.ide)
            }))
            .into_response()
        }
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
        Ok(_) => {
            events::publish(SyncEvent::RuleUpdated {
                scope: "bootstrap_settings".to_string(),
            });
            Json(serde_json::json!({ "ok": true, "settings": payload })).into_response()
        }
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
    let _ = state;
    match clear_journal_memory().await {
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, "SQLite unavailable").into_response(),
        Ok(()) => {
            events::publish(SyncEvent::MemoryUpdated {
                action: "cleared".to_string(),
                id: None,
                project_path: None,
            });
            Json(serde_json::json!({ "ok": true })).into_response()
        }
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

    events::publish(SyncEvent::TopicUpdated {
        id: entry.id.to_string(),
    });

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
    let global = crate::config::prefer_primary_or_legacy_path(
        crate::config::llm_config_path(),
        crate::config::legacy_llm_config_path(),
    );
    (local, global)
}

fn default_llm_config_json() -> serde_json::Value {
    serde_json::json!({
        "active_profile": "primary",
        "profiles": {
            "primary": {
                "base_url": "https://api.openai.com/v1",
                "model": "gpt-4o-mini",
                "api_key_env": ""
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

// ─── File-path helpers ────────────────────────────────────────────────────────

fn inference_settings_path() -> std::path::PathBuf {
    crate::config::inference_settings_path()
}

fn pending_queue_path() -> std::path::PathBuf {
    crate::config::pending_queue_path()
}

// ─── Inference Settings handlers ─────────────────────────────────────────────

/// GET /api/inference/settings
async fn handle_get_inference_settings() -> impl IntoResponse {
    Json(load_inference_settings()).into_response()
}

/// POST /api/inference/settings
async fn handle_set_inference_settings(
    Json(payload): Json<InferenceSettings>,
) -> impl IntoResponse {
    let path = inference_settings_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    match serde_json::to_string_pretty(&payload) {
        Ok(json) => match std::fs::write(&path, json) {
            Ok(_) => {
                events::publish(SyncEvent::RuleUpdated {
                    scope: "inference_settings".to_string(),
                });
                (StatusCode::OK, Json(serde_json::json!({ "ok": true }))).into_response()
            }
            Err(e) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "ok": false, "error": format!("{e}") })),
            )
                .into_response(),
        },
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "ok": false, "error": format!("{e}") })),
        )
            .into_response(),
    }
}

async fn handle_get_global_settings() -> impl IntoResponse {
    Json(load_global_settings()).into_response()
}

async fn handle_set_global_settings(
    Json(payload): Json<GlobalSettingsPayload>,
) -> impl IntoResponse {
    if payload.default_global_model.trim().is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "ok": false,
                "error": "default_global_model is required"
            })),
        )
            .into_response();
    }

    if let Err(error) = secure_write_json(&global_settings_path(), &payload) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "ok": false, "error": error })),
        )
            .into_response();
    }

    if let Err(error) = sync_inference_settings_from_global(&payload) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "ok": false, "error": error })),
        )
            .into_response();
    }

    events::publish(SyncEvent::RuleUpdated {
        scope: "global_settings".to_string(),
    });

    (StatusCode::OK, Json(serde_json::json!({ "ok": true }))).into_response()
}

async fn handle_get_global_rules() -> impl IntoResponse {
    Json(load_global_rules()).into_response()
}

async fn handle_set_global_rules(Json(payload): Json<GlobalRulesPayload>) -> impl IntoResponse {
    match save_global_rules(&payload) {
        Ok(_) => {
            events::publish(SyncEvent::RuleUpdated {
                scope: "global_rules".to_string(),
            });
            (StatusCode::OK, Json(serde_json::json!({ "ok": true }))).into_response()
        }
        Err(error) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "ok": false, "error": error })),
        )
            .into_response(),
    }
}

// ── helper: extract context_length from an Ollama /api/show response ──────────
fn extract_context_length(val: &serde_json::Value) -> Option<u64> {
    // model_info keys look like "llama.context_length", "qwen2.context_length", etc.
    if let Some(model_info) = val.get("model_info").and_then(|v| v.as_object()) {
        for (key, v) in model_info {
            if key.ends_with(".context_length") {
                if let Some(n) = v.as_u64() {
                    return Some(n);
                }
            }
        }
    }
    // Fall back to "parameters" text block: "num_ctx 8192"
    if let Some(params) = val.get("parameters").and_then(|v| v.as_str()) {
        for line in params.lines() {
            let mut parts = line.split_whitespace();
            if parts.next() == Some("num_ctx") {
                if let Some(n) = parts.next().and_then(|s| s.parse::<u64>().ok()) {
                    return Some(n);
                }
            }
        }
    }
    None
}

/// GET /api/inference/models — fetch available models from configured provider.
/// Supports Ollama (/api/tags), OpenAI-compatible (/v1/models), and Anthropic (hardcoded).
async fn handle_list_inference_models() -> impl IntoResponse {
    let settings = load_inference_settings();
    let provider = settings.provider.trim().to_ascii_lowercase();

    // Anthropic: no public model listing API, return known models
    if provider == "anthropic" {
        return Json(serde_json::json!({
            "ok": true,
            "provider": settings.provider,
            "models": [
                "claude-opus-4-5",
                "claude-sonnet-4-5",
                "claude-3-7-sonnet-20250219",
                "claude-3-5-haiku-20241022",
                "claude-3-5-sonnet-20241022",
                "claude-3-opus-20240229",
            ]
        }))
        .into_response();
    }

    let base = settings.url.trim().trim_end_matches('/');
    if base.is_empty() {
        return Json(serde_json::json!({
            "ok": false,
            "error": "No URL configured. Set Base URL in Settings first.",
            "models": []
        }))
        .into_response();
    }

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(8))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new());

    if provider == "ollama" {
        let ollama_base = base.strip_suffix("/api/chat").unwrap_or(base);
        let tags_url = format!("{ollama_base}/api/tags");
        match client.get(&tags_url).send().await {
            Ok(resp) if resp.status().is_success() => {
                if let Ok(val) = resp.json::<serde_json::Value>().await {
                    let models: Vec<String> = val
                        .get("models")
                        .and_then(|m| m.as_array())
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|m| {
                                    m.get("name")
                                        .and_then(|n| n.as_str())
                                        .map(|s| s.to_string())
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    return Json(serde_json::json!({ "ok": true, "provider": settings.provider, "models": models }))
                        .into_response();
                }
            }
            Ok(resp) => {
                let status = resp.status();
                return Json(serde_json::json!({ "ok": false, "error": format!("HTTP {status}"), "models": [] }))
                    .into_response();
            }
            Err(e) => {
                return Json(serde_json::json!({ "ok": false, "error": format!("Connection failed: {e}"), "models": [] }))
                    .into_response();
            }
        }
    }

    // OpenAI-compatible (lmstudio, jan, gpt4all, llamafile, openai, groq, openrouter, custom)
    let v1_base = if base.ends_with("/v1") || base.contains("/v1/") {
        base.to_string()
    } else {
        format!("{base}/v1")
    };
    let models_url = format!("{v1_base}/models");
    let mut req = client.get(&models_url).header("Accept", "application/json");
    if !settings.api_key.trim().is_empty() {
        req = req.bearer_auth(settings.api_key.trim());
    }
    match req.send().await {
        Ok(resp) if resp.status().is_success() => {
            if let Ok(val) = resp.json::<serde_json::Value>().await {
                let models: Vec<String> = val
                    .get("data")
                    .and_then(|d| d.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|m| {
                                m.get("id")
                                    .and_then(|id| id.as_str())
                                    .map(|s| s.to_string())
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                return Json(serde_json::json!({ "ok": true, "provider": settings.provider, "models": models }))
                    .into_response();
            }
        }
        Ok(resp) => {
            let status = resp.status();
            return Json(
                serde_json::json!({ "ok": false, "error": format!("HTTP {status}"), "models": [] }),
            )
            .into_response();
        }
        Err(e) => {
            return Json(serde_json::json!({ "ok": false, "error": format!("Connection failed: {e}"), "models": [] }))
                .into_response();
        }
    }

    Json(serde_json::json!({ "ok": false, "error": "Unexpected error", "models": [] }))
        .into_response()
}

#[derive(Deserialize, Default)]
struct ProbeOverride {
    model: Option<String>,
    url: Option<String>,
    provider: Option<String>,
}

/// POST /api/inference/probe — query running model for context window size and
/// return auto-tuned chunking recommendations.
/// Accepts optional JSON body { model?, url?, provider? } to override saved settings.
async fn handle_inference_probe(body: Option<Json<ProbeOverride>>) -> impl IntoResponse {
    let saved = load_inference_settings();
    let ov = body.map(|b| b.0).unwrap_or_default();
    let model = ov
        .model
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(&saved.model);
    let url = ov
        .url
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(&saved.url);
    let prov = ov
        .provider
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(&saved.provider);
    let provider = prov.trim().to_ascii_lowercase();

    if provider == "ollama" {
        let base = url.trim().trim_end_matches('/');
        // Strip /api/chat suffix if present so we can reach /api/show
        let ollama_base = if let Some(b) = base.strip_suffix("/api/chat") {
            b
        } else {
            base
        };
        let show_url = format!("{ollama_base}/api/show");
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        if let Ok(resp) = client
            .post(&show_url)
            .json(&serde_json::json!({ "name": model }))
            .send()
            .await
        {
            if resp.status().is_success() {
                if let Ok(val) = resp.json::<serde_json::Value>().await {
                    let ctx = extract_context_length(&val).unwrap_or(8192);
                    // chunk chars: 20% of ctx window ÷ 3 tokens-per-Thai-char, clamped
                    let chunk_chars = ((ctx as f64 * 0.20) / 3.0) as u64;
                    let chunk_chars = chunk_chars.clamp(400, 8000);
                    // max output: half the context, clamped to avoid runaway
                    let max_output = (ctx / 2).clamp(512, 4096);
                    return Json(serde_json::json!({
                        "ok": true,
                        "context_length": ctx,
                        "suggested_chunk_chars": chunk_chars,
                        "suggested_max_output_tokens": max_output,
                        "model": model,
                        "provider": prov,
                    }))
                    .into_response();
                }
            }
        }
    }

    // Non-Ollama or probe failed — return sensible defaults
    Json(serde_json::json!({
        "ok": true,
        "context_length": 8192,
        "suggested_chunk_chars": 600,
        "suggested_max_output_tokens": 1024,
        "model": model,
        "provider": prov,
        "note": "Could not probe model; using conservative defaults"
    }))
    .into_response()
}

fn resolve_inference_endpoint(settings: &InferenceSettings) -> Option<String> {
    let base = settings.url.trim().trim_end_matches('/');
    if base.is_empty() {
        return None;
    }

    let provider = settings.provider.trim().to_ascii_lowercase();

    Some(if provider == "ollama" {
        if base.ends_with("/api/chat") || base.contains("/api/chat?") {
            base.to_string()
        } else {
            format!("{base}/api/chat")
        }
    } else if base.ends_with("/v1") || base.contains("/v1/") {
        format!("{base}/chat/completions")
    } else {
        format!("{base}/v1/chat/completions")
    })
}

fn normalize_system_prompt(custom_prompt: Option<&str>) -> String {
    custom_prompt
        .map(str::trim)
        .filter(|prompt| !prompt.is_empty())
        .map(|prompt| prompt.to_string())
        .unwrap_or_else(|| {
            "You are a token-compression engine. Translate to absolute minimum English keywords for a coding AI. Drop filler, politeness, pronouns, and articles. Keep tech terms exact. Output ONLY compressed text.".to_string()
        })
}

fn deterministic_temperature() -> f32 {
    0.0
}

fn maybe_map_short_input(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.chars().count() >= 15 {
        return None;
    }

    if trimmed.is_ascii() {
        return Some(trimmed.to_string());
    }

    let compact = trimmed.split_whitespace().collect::<String>();
    let mapped = match compact.as_str() {
        "สวัสดี" | "สวัสดีครับ" | "สวัสดีค่ะ" | "หวัดดี" => {
            "hello"
        }
        "ขอบคุณ" | "ขอบคุณครับ" | "ขอบคุณค่ะ" => {
            "thanks"
        }
        "โอเค" | "ตกลง" => "ok",
        "ใช่" => "yes",
        "ไม่" => "no",
        _ => return None,
    };

    Some(mapped.to_string())
}

fn sanitize_inference_text(value: &str) -> Option<String> {
    let trimmed = value.trim();
    let extracted = if let Some(idx) = trimmed.rfind("</think>") {
        &trimmed[idx + "</think>".len()..]
    } else {
        trimmed
    };
    let cleaned = extracted
        .replace("<think>", "")
        .replace("</think>", "")
        .trim()
        .to_string();
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

fn extract_inference_text(value: &serde_json::Value) -> Option<String> {
    fn first_non_empty(value: Option<&str>) -> Option<String> {
        value.and_then(sanitize_inference_text)
    }

    first_non_empty(
        value["choices"]
            .get(0)
            .and_then(|choice| choice["message"]["content"].as_str()),
    )
    .or_else(|| {
        first_non_empty(
            value["choices"]
                .get(0)
                .and_then(|choice| choice["text"].as_str()),
        )
    })
    .or_else(|| first_non_empty(value["message"]["content"].as_str()))
    .or_else(|| first_non_empty(value["response"].as_str()))
}

async fn normalize_prompt_via_inference(
    settings: &InferenceSettings,
    text: &str,
    timeout_seconds: u64,
    system_prompt: &str,
    think_mode: bool,
) -> Result<InferenceRunResult, String> {
    let endpoint = resolve_inference_endpoint(settings).ok_or_else(|| {
        "Inference URL is empty. Configure /api/inference/settings first.".to_string()
    })?;
    let provider = settings.provider.trim().to_ascii_lowercase();
    let temperature = deterministic_temperature();

    // Scale output budget to input size: Thai/CJK text uses ~3 subword tokens per char.
    // Clamp between 256 (minimum reasonable output) and 4096 (avoid runaway).
    let estimated_output_tokens = ((text.len() as u64).saturating_mul(3)).clamp(256, 4096);

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(timeout_seconds))
        .build()
        .map_err(|e| format!("http client build failed: {e}"))?;

    let mut body = if provider == "ollama" {
        serde_json::json!({
            "model": settings.model,
            "messages": [
                { "role": "system", "content": system_prompt },
                { "role": "user", "content": text }
            ],
            "stream": false,
            "options": {
                "temperature": temperature,
                "num_predict": estimated_output_tokens
            }
        })
    } else {
        serde_json::json!({
            "model": settings.model,
            "messages": [
                { "role": "system", "content": system_prompt },
                { "role": "user", "content": text }
            ],
            "temperature": temperature,
            "max_tokens": estimated_output_tokens
        })
    };

    if provider == "ollama" && !think_mode {
        body["think"] = serde_json::json!(false);
    }

    let mut request = client
        .post(endpoint)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .json(&body);

    if !settings.api_key.trim().is_empty() {
        request = request.bearer_auth(settings.api_key.trim());
    }

    let response = request
        .send()
        .await
        .map_err(|e| format!("inference request failed: {e}"))?;

    if !response.status().is_success() {
        let status = response.status();
        let error_body = response.text().await.unwrap_or_default();
        return Err(format!("inference HTTP {status}: {error_body}"));
    }

    let value = response
        .json::<serde_json::Value>()
        .await
        .map_err(|e| format!("inference response parse failed: {e}"))?;

    let normalized = extract_inference_text(&value).ok_or_else(|| {
        format!(
            "inference response missing text payload (expected choices[0].message.content, message.content, or response): {value}"
        )
    })?;

    Ok(InferenceRunResult {
        normalized,
        raw_value: value,
    })
}

fn parse_duration_ms(value: &serde_json::Value, key: &str) -> Option<u64> {
    value.get(key)?.as_u64().map(|ns| ns / 1_000_000)
}

async fn fetch_ollama_memory_stats(
    client: &reqwest::Client,
    settings: &InferenceSettings,
    model: &str,
) -> OllamaMemoryStats {
    let provider = settings.provider.trim().to_ascii_lowercase();
    if provider != "ollama" {
        return OllamaMemoryStats::default();
    }

    let mut base = settings.url.trim().trim_end_matches('/').to_string();
    if let Some(stripped) = base.strip_suffix("/api/chat") {
        base = stripped.to_string();
    }

    let mut stats = OllamaMemoryStats::default();

    if let Ok(response) = client.get(format!("{base}/api/tags")).send().await {
        if let Ok(value) = response.json::<serde_json::Value>().await {
            if let Some(found) = value["models"].as_array().and_then(|items| {
                items.iter().find(|item| {
                    item["name"].as_str() == Some(model) || item["model"].as_str() == Some(model)
                })
            }) {
                stats.model_size_bytes = found["size"].as_u64();
            }
        }
    }

    if let Ok(response) = client.get(format!("{base}/api/ps")).send().await {
        if let Ok(value) = response.json::<serde_json::Value>().await {
            if let Some(found) = value["models"].as_array().and_then(|items| {
                items.iter().find(|item| {
                    item["name"].as_str() == Some(model) || item["model"].as_str() == Some(model)
                })
            }) {
                stats.loaded_size_bytes = found["size"].as_u64();
                stats.vram_usage_bytes = found["size_vram"].as_u64();
            }
        }
    }

    stats
}

/// POST /api/chat/normalize
async fn handle_normalize_prompt(Json(payload): Json<NormalizePromptPayload>) -> impl IntoResponse {
    let text = payload.text.trim();
    let timeout_seconds = payload.timeout_seconds.unwrap_or(30).clamp(5, 180);
    let think_mode = payload.think_mode.unwrap_or(false);
    let system_prompt = normalize_system_prompt(payload.system_prompt.as_deref());
    if text.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "ok": false,
                "error": "text must be non-empty"
            })),
        )
            .into_response();
    }

    if let Some(mapped) = maybe_map_short_input(text) {
        return (
            StatusCode::OK,
            Json(NormalizePromptResponse {
                ok: true,
                normalized: mapped,
                provider: "builtin".into(),
                model: "short-input-map".into(),
            }),
        )
            .into_response();
    }

    let settings = load_inference_settings();

    match normalize_prompt_via_inference(
        &settings,
        text,
        timeout_seconds,
        &system_prompt,
        think_mode,
    )
    .await
    {
        Ok(result) => {
            // Phase 50: push-based RAG — append relevant memories to the
            // normalised prompt before it reaches the LLM. Failure is
            // silently ignored so the chat flow is never broken.
            let context = crate::rag::fetch_relevant_memory(text).await;
            let normalized = match context {
                Some(ctx) => format!("{}{ctx}", result.normalized),
                None => result.normalized,
            };
            (
                StatusCode::OK,
                Json(NormalizePromptResponse {
                    ok: true,
                    normalized,
                    provider: settings.provider,
                    model: settings.model,
                }),
            )
                .into_response()
        }
        Err(error) => (
            StatusCode::BAD_GATEWAY,
            Json(serde_json::json!({
                "ok": false,
                "error": error,
                "provider": settings.provider,
                "model": settings.model
            })),
        )
            .into_response(),
    }
}

async fn handle_normalize_benchmark(
    Json(payload): Json<NormalizeBenchmarkPayload>,
) -> impl IntoResponse {
    let text = payload.text.trim();
    let timeout_seconds = payload.timeout_seconds.unwrap_or(30).clamp(5, 180);
    let think_mode = payload.think_mode.unwrap_or(false);
    let system_prompt = normalize_system_prompt(payload.system_prompt.as_deref());

    if text.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": "text must be non-empty" })),
        )
            .into_response();
    }

    let models: Vec<String> = payload
        .models
        .into_iter()
        .map(|model| model.trim().to_string())
        .filter(|model| !model.is_empty())
        .collect();

    if models.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": "models must contain at least one non-empty model id" })),
        )
            .into_response();
    }

    let base = load_inference_settings();
    let provider = payload.provider.unwrap_or(base.provider);
    let url = payload.url.unwrap_or(base.url);
    let api_key = payload.api_key.unwrap_or(base.api_key);
    let temperature = deterministic_temperature();
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(timeout_seconds))
        .build();

    let mut results = Vec::new();

    for model in models {
        let started = Instant::now();
        let settings = InferenceSettings {
            provider: provider.clone(),
            url: url.clone(),
            api_key: api_key.clone(),
            model: model.clone(),
        };

        if let Some(mapped) = maybe_map_short_input(text) {
            results.push(NormalizeBenchmarkResult {
                model,
                ok: true,
                normalized: Some(mapped),
                error: None,
                duration_ms: started.elapsed().as_millis() as u64,
                temperature,
                think_mode,
                skipped_inference: true,
                total_duration_ms: None,
                load_duration_ms: None,
                eval_duration_ms: None,
                prompt_eval_duration_ms: None,
                eval_count: None,
                prompt_eval_count: None,
                model_size_bytes: None,
                loaded_size_bytes: None,
                vram_usage_bytes: None,
            });
            continue;
        }

        match normalize_prompt_via_inference(
            &settings,
            text,
            timeout_seconds,
            &system_prompt,
            think_mode,
        )
        .await
        {
            Ok(run) => {
                let stats = if let Ok(ref ready_client) = client {
                    fetch_ollama_memory_stats(ready_client, &settings, &model).await
                } else {
                    OllamaMemoryStats::default()
                };

                results.push(NormalizeBenchmarkResult {
                    model,
                    ok: true,
                    normalized: Some(run.normalized),
                    error: None,
                    duration_ms: started.elapsed().as_millis() as u64,
                    temperature,
                    think_mode,
                    skipped_inference: false,
                    total_duration_ms: parse_duration_ms(&run.raw_value, "total_duration"),
                    load_duration_ms: parse_duration_ms(&run.raw_value, "load_duration"),
                    eval_duration_ms: parse_duration_ms(&run.raw_value, "eval_duration"),
                    prompt_eval_duration_ms: parse_duration_ms(
                        &run.raw_value,
                        "prompt_eval_duration",
                    ),
                    eval_count: run.raw_value["eval_count"].as_u64(),
                    prompt_eval_count: run.raw_value["prompt_eval_count"].as_u64(),
                    model_size_bytes: stats.model_size_bytes,
                    loaded_size_bytes: stats.loaded_size_bytes,
                    vram_usage_bytes: stats.vram_usage_bytes,
                });
            }
            Err(error) => {
                let stats = if let Ok(ref ready_client) = client {
                    fetch_ollama_memory_stats(ready_client, &settings, &model).await
                } else {
                    OllamaMemoryStats::default()
                };

                results.push(NormalizeBenchmarkResult {
                    model,
                    ok: false,
                    normalized: None,
                    error: Some(error),
                    duration_ms: started.elapsed().as_millis() as u64,
                    temperature,
                    think_mode,
                    skipped_inference: false,
                    total_duration_ms: None,
                    load_duration_ms: None,
                    eval_duration_ms: None,
                    prompt_eval_duration_ms: None,
                    eval_count: None,
                    prompt_eval_count: None,
                    model_size_bytes: stats.model_size_bytes,
                    loaded_size_bytes: stats.loaded_size_bytes,
                    vram_usage_bytes: stats.vram_usage_bytes,
                });
            }
        }
    }

    (
        StatusCode::OK,
        Json(NormalizeBenchmarkResponse { ok: true, results }),
    )
        .into_response()
}

// ─── Chat History handlers ─────────────────────────────────────────────────────

fn chat_history_path() -> std::path::PathBuf {
    crate::config::cortex_home_dir().join("chat_history.json")
}

fn load_chat_history() -> Vec<ChatHistoryEntry> {
    let path = chat_history_path();
    if !path.exists() {
        return Vec::new();
    }
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_chat_history(items: &[ChatHistoryEntry]) -> Result<(), String> {
    let path = chat_history_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let json = serde_json::to_string_pretty(items).map_err(|e| e.to_string())?;
    std::fs::write(&path, json).map_err(|e| e.to_string())
}

/// `GET /api/chat/history` — Return chat history, optionally filtered by project path.
async fn handle_get_chat_history(Query(q): Query<ChatHistoryQuery>) -> impl IntoResponse {
    let mut items = load_chat_history();
    if let Some(proj) = q.project.as_deref() {
        let proj = proj.trim();
        if !proj.is_empty() {
            items.retain(|i| i.project_path == proj);
        }
    }
    items.reverse(); // newest first
    Json(items).into_response()
}

/// `POST /api/chat/history` — Save a new chat history entry.
async fn handle_add_chat_history(Json(item): Json<ChatHistoryEntry>) -> impl IntoResponse {
    let mut items = load_chat_history();
    let history_id = item.id.clone();
    upsert_chat_history(&mut items, item);
    // Retain last 500 entries to keep file small
    if items.len() > 500 {
        items.drain(..items.len() - 500);
    }
    match save_chat_history(&items) {
        Ok(_) => {
            events::publish(SyncEvent::ChatHistoryUpdated {
                action: "upserted".to_string(),
                id: Some(history_id),
            });
            (StatusCode::CREATED, Json(serde_json::json!({ "ok": true }))).into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "ok": false, "error": e })),
        )
            .into_response(),
    }
}

/// `POST /api/chat/history/:id/sync` — Persist one chat history entry into the
/// main memory DB and mark the history row as synced.
async fn handle_sync_chat_history(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(payload): Json<SyncChatHistoryPayload>,
) -> impl IntoResponse {
    if payload.decision.trim().is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": "decision must be non-empty" })),
        )
            .into_response();
    }

    let mut items = load_chat_history();
    let Some(item) = items.iter_mut().find(|entry| entry.id == id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "ok": false, "error": "entry not found" })),
        )
            .into_response();
    };

    if !payload
        .active_file
        .as_deref()
        .unwrap_or("")
        .trim()
        .is_empty()
    {
        item.active_file = payload.active_file.clone().unwrap_or_default();
    }
    if !payload
        .language_id
        .as_deref()
        .unwrap_or("")
        .trim()
        .is_empty()
    {
        item.language_id = payload.language_id.clone().unwrap_or_default();
    }
    if let Some(source_ide) = payload.source_ide.clone() {
        if !source_ide.trim().is_empty() {
            item.source_ide = source_ide;
        }
    }
    if let Some(agent_model) = payload.agent_model.clone() {
        item.agent_model = Some(agent_model);
    }

    item.decision = payload.decision.trim().to_string();
    item.tags = dedupe_strings(
        item.tags
            .clone()
            .into_iter()
            .chain(payload.tags.clone().into_iter())
            .chain(std::iter::once("auto_captured".to_string()))
            .collect(),
    );

    let files_touched = if !payload.files_touched.is_empty() {
        dedupe_strings(payload.files_touched.clone())
    } else if !item.active_file.trim().is_empty() {
        vec![item.active_file.clone()]
    } else {
        Vec::new()
    };

    let timestamp = Utc
        .timestamp_millis_opt(item.timestamp_ms)
        .single()
        .map(|ts| ts.to_rfc3339());

    let remember_payload = RememberPayload {
        intent: item.intent.clone(),
        decision: item.decision.clone(),
        project_path: item.project_path.clone(),
        files_touched,
        tags: item.tags.clone(),
        tool_calls: Vec::new(),
        source_ide: Some(if item.source_ide.trim().is_empty() {
            "vscode".to_string()
        } else {
            item.source_ide.clone()
        }),
        agent_model: item.agent_model.clone(),
        heavy_artifacts: Vec::new(),
        timestamp,
    };

    let memory_entry_id = if let Some(existing_id) = item.memory_entry_id.clone() {
        existing_id
    } else {
        match save_history_memory_entry(&state, remember_payload, false) {
            Ok(memory_entry_id) => memory_entry_id,
            Err(error) => {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(serde_json::json!({ "ok": false, "error": error })),
                )
                    .into_response();
            }
        }
    };

    item.memory_entry_id = Some(memory_entry_id.clone());
    item.synced_at_ms = Some(Utc::now().timestamp_millis());
    let history_id = item.id.clone();

    match save_chat_history(&items) {
        Ok(_) => {
            events::publish(SyncEvent::ChatHistoryUpdated {
                action: "synced".to_string(),
                id: Some(history_id.clone()),
            });
            (
                StatusCode::OK,
                Json(serde_json::json!({
                    "ok": true,
                    "id": history_id,
                    "memory_entry_id": memory_entry_id
                })),
            )
                .into_response()
        }
        Err(error) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "ok": false, "error": error })),
        )
            .into_response(),
    }
}

/// `DELETE /api/chat/history/:id` — Remove a chat history entry.
async fn handle_delete_chat_history(AxumPath(id): AxumPath<String>) -> impl IntoResponse {
    let mut items = load_chat_history();
    let before = items.len();
    items.retain(|i| i.id != id);
    if items.len() == before {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "ok": false, "error": "entry not found" })),
        )
            .into_response();
    }
    match save_chat_history(&items) {
        Ok(_) => {
            events::publish(SyncEvent::ChatHistoryUpdated {
                action: "deleted".to_string(),
                id: Some(id),
            });
            Json(serde_json::json!({ "ok": true })).into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "ok": false, "error": e })),
        )
            .into_response(),
    }
}

// ─── Pending Queue handlers ───────────────────────────────────────────────────

fn load_queue() -> Vec<PendingQueueItem> {
    let path = pending_queue_path();
    if !path.exists() {
        return Vec::new();
    }
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_queue(items: &[PendingQueueItem]) -> Result<(), String> {
    let path = pending_queue_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let json = serde_json::to_string_pretty(items).map_err(|e| e.to_string())?;
    std::fs::write(&path, json).map_err(|e| e.to_string())
}

/// GET /api/queue
async fn handle_get_queue() -> impl IntoResponse {
    Json(load_queue()).into_response()
}

/// POST /api/queue
async fn handle_add_queue_item(Json(item): Json<PendingQueueItem>) -> impl IntoResponse {
    let mut items = load_queue();
    let queue_id = item.id.clone();
    items.push(item);
    match save_queue(&items) {
        Ok(_) => {
            events::publish(SyncEvent::QueueUpdated {
                action: "created".to_string(),
                id: Some(queue_id),
            });
            (StatusCode::CREATED, Json(serde_json::json!({ "ok": true }))).into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "ok": false, "error": e })),
        )
            .into_response(),
    }
}

/// DELETE /api/queue/:id
async fn handle_delete_queue_item(AxumPath(id): AxumPath<String>) -> impl IntoResponse {
    let mut items = load_queue();
    let before = items.len();
    items.retain(|i| i.id != id);
    if items.len() == before {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "ok": false, "error": "item not found" })),
        )
            .into_response();
    }
    match save_queue(&items) {
        Ok(_) => {
            events::publish(SyncEvent::QueueUpdated {
                action: "deleted".to_string(),
                id: Some(id),
            });
            (StatusCode::OK, Json(serde_json::json!({ "ok": true }))).into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "ok": false, "error": e })),
        )
            .into_response(),
    }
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
        .route("/", get(handle_dashboard))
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
        // ── Fleet Vault (Zero-Knowledge machine profiles) ───────────
        .route("/api/fleet/profiles", get(handle_list_fleet_profiles))
        .route("/api/fleet/profiles", post(handle_create_fleet_profile))
        .route("/api/fleet/profiles/{id}", get(handle_get_fleet_profile))
        .route("/api/fleet/profiles/{id}", put(handle_update_fleet_profile))
        .route(
            "/api/fleet/profiles/{id}",
            delete(handle_delete_fleet_profile),
        )
        .route("/api/fleet/verify", post(handle_verify_fleet_connection))
        .route(
            "/api/fleet/binaries/{os_type}",
            get(handle_get_fleet_binary),
        )
        // ── Codebase Manager ────────────────────────────────────────        // Non-Codebase Chat Sync Engine
        .route("/api/sync/topic", post(handle_sync_topic))
        // Settings Layer
        .route("/api/codebases", get(handle_get_codebases))
        .route("/api/codebases", post(handle_add_codebase))
        .route("/api/codebases/remove", post(handle_remove_codebase))
        .route("/api/codebases/purge", post(handle_purge_codebase))
        .route("/api/ast/project-graph", get(handle_get_project_graph))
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
        .route("/api/rules/global", get(handle_get_global_rules))
        .route("/api/rules/global", post(handle_set_global_rules))
        // ── Settings ────────────────────────────────────────────────
        .route("/api/settings/format", post(handle_format_journal))
        .route("/api/settings", get(handle_get_studio_settings))
        .route("/api/settings", post(handle_set_studio_settings))
        .route("/api/settings/global-llm", get(handle_get_global_settings))
        .route("/api/settings/global-llm", post(handle_set_global_settings))
        .route(
            "/api/settings/reset-adapters",
            post(handle_reset_adapter_states),
        )
        .route("/api/llm-config", get(handle_get_llm_config))
        .route("/api/llm-config", post(handle_set_llm_config))
        // ── Inference Settings (IDE extension thin-client) ──────────
        .route(
            "/api/inference/settings",
            get(handle_get_inference_settings),
        )
        .route(
            "/api/inference/settings",
            post(handle_set_inference_settings),
        )
        .route("/api/inference/models", get(handle_list_inference_models))
        .nest("/api/work", crate::project_api::router())
        .route("/api/inference/probe", post(handle_inference_probe))
        .route("/api/chat/normalize", post(handle_normalize_prompt))
        .route("/api/chat/benchmark", post(handle_normalize_benchmark))
        // ── Chat History ─────────────────────────────────────────────
        .route("/api/chat/history", get(handle_get_chat_history))
        .route("/api/chat/history", post(handle_add_chat_history))
        .route(
            "/api/chat/history/{id}/sync",
            post(handle_sync_chat_history),
        )
        .route("/api/chat/history/{id}", delete(handle_delete_chat_history))
        // ── Pending Queue ────────────────────────────────────────────
        .route("/api/queue", get(handle_get_queue))
        .route("/api/queue", post(handle_add_queue_item))
        .route("/api/queue/{id}", delete(handle_delete_queue_item))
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

async fn delete_journal_memory_by_project(path: &str) -> Result<u32, String> {
    let mut client = storage_client();
    client
        .delete_journal_memory_by_project(DeleteJournalMemoryByProjectRequest {
            project_path: path.to_string(),
        })
        .await
        .map(|resp| resp.into_inner().deleted)
        .map_err(|e| e.to_string())
}

async fn clear_journal_memory() -> Result<(), String> {
    let mut client = storage_client();
    client
        .clear_journal_memory(ClearJournalMemoryRequest {})
        .await
        .map(|_| ())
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
