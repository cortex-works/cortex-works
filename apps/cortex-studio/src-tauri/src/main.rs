// Hides the terminal window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// cortex-studio Desktop — Tauri v2 backend
//
// Responsibilities:
//   • System-tray menu with Pause/Resume Sync, Quick Search, Open Dashboard
//   • Ghost Mode: closing the window hides it to tray; Quit is explicit only
//   • Tauri command surface for Cortex Studio settings, rules, stats, and import/export
//
// Architecture note:
//   `AppState` is wired as Tauri managed state so every command handler can
//   reach the shared daemon status and UI integration points.

use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
    sync::Arc,
    time::{Duration, Instant},
};

use chrono::{DateTime, Utc};
use cortex_sync::schema::SourceIde;
use mdns_sd::{ServiceDaemon, ServiceEvent};
use rusqlite::{Connection, OpenFlags, params};
use tauri_plugin_autostart::MacosLauncher;
use tauri_plugin_autostart::ManagerExt;
use tauri::{
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, WindowEvent,
};

// ─────────────────────────────────────────────────────────────────────────────
// Shared application state
// ─────────────────────────────────────────────────────────────────────────────

/// Global runtime state — accessible from every Tauri command and event handler
/// via `app.state::<AppState>()`.
pub struct AppState {
    /// `true` while the sync watchers are running.  Toggled by the tray menu.
    pub sync_running: Arc<AtomicBool>,
    /// RAII handle for the embedded daemon — dropping it signals all watcher tasks.
    pub daemon_handle: std::sync::Mutex<Option<cortex_sync::DaemonHandle>>,
}

impl AppState {
    fn new() -> Self {
        Self {
            sync_running: Arc::new(AtomicBool::new(false)),
            daemon_handle: std::sync::Mutex::new(None),
        }
    }
}

fn should_embed_sync_daemon() -> bool {
    std::env::var("CORTEX_STUDIO_EMBED_SYNC")
        .ok()
        .map(|v| {
            let val = v.trim().to_ascii_lowercase();
            matches!(val.as_str(), "1" | "true" | "yes" | "on")
        })
        .unwrap_or(false)
}

// ─────────────────────────────────────────────────────────────────────────────
// DTO sent to the React frontend
// ─────────────────────────────────────────────────────────────────────────────

/// Lightweight serializable entry derived from the raw JSONL schema.
#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub struct FrontendEntry {
    pub id: String,
    pub session_id: String,
    pub intent: String,
    pub decision: String,
    pub codebase: String,
    pub ide: String,
    pub timestamp: String,
    pub tags: Vec<String>,
    pub files_touched: Vec<String>,
    pub machine_name: String,
    pub os_user: String,
    pub agent_model: Option<String>,
    pub is_manual: bool,
}

#[derive(serde::Serialize, Clone)]
pub struct ChronosCheckpointPayload {
    pub id: String,
    pub namespace: String,
    pub tag: String,
    pub file_path: String,
    pub symbol_name: String,
    pub created_at: String,
}

#[derive(serde::Serialize)]
pub struct DiscoveredFleetNodePayload {
    pub instance_name: String,
    pub hostname: String,
    pub ip_address: String,
    pub port: u16,
    pub os: Option<String>,
    pub arch: Option<String>,
    pub version: Option<String>,
    pub username: Option<String>,
}

const CORTEX_SYNC_API_BASE: &str = "http://127.0.0.1:47474";

fn candidate_mcp_paths() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    let file_names = if cfg!(target_os = "windows") {
        vec!["cortex-mcp.exe", "cortex_mcp.exe"]
    } else {
        vec!["cortex-mcp", "cortex_mcp"]
    };

    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for name in &file_names {
                candidates.push(dir.join(name));
                candidates.push(dir.join("bin").join(name));
            }
        }
    }

    for name in &file_names {
        candidates.push(cortex_sync::config::cortex_home_dir().join("bin").join(name));
        candidates.push(cortex_sync::config::legacy_cortex_home_dir().join("bin").join(name));
    }

    if let Some(path_env) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_env) {
            for name in &file_names {
                candidates.push(dir.join(name));
            }
        }
    }

    candidates
}

fn resolve_cortex_mcp_command_path() -> Result<PathBuf, String> {
    if let Ok(from_env) = std::env::var("CORTEX_MCP_BIN") {
        let path = PathBuf::from(from_env);
        if path.is_file() {
            return Ok(path);
        }
    }

    for candidate in candidate_mcp_paths() {
        if candidate.is_file() {
            return Ok(candidate);
        }
    }

    Err("Could not locate cortex-mcp. Start CortexDaemon, set CORTEX_MCP_BIN, or install cortex-mcp into PATH.".to_string())
}

/// Live progress snapshot emitted as a Tauri event during full sync.
#[derive(serde::Serialize, Clone)]
pub struct FullSyncProgressPayload {
    pub percent: f32,
    pub done: u64,
    pub total: u64,
    pub imported: u64,
    pub skipped: u64,
    pub elapsed_ms: u64,
    pub current_file: String,
}

/// Final result returned to the frontend after full sync completes.
#[derive(serde::Serialize, Clone)]
pub struct FullSyncResultPayload {
    pub imported: u64,
    pub skipped: u64,
    pub total_scanned: u64,
    pub elapsed_ms: u64,
}

/// Discoverable codebase from the IDE adapters.
#[derive(serde::Serialize, Clone)]
pub struct CodebaseInfoPayload {
    pub name: String,
    pub project_path: String,
    pub file_count: usize,
    pub source_ides: Vec<String>,
}

/// Result of an import operation.
#[derive(serde::Serialize, Clone)]
pub struct ImportResultPayload {
    pub imported: usize,
    pub skipped: usize,
    pub errors: usize,
}

#[derive(serde::Serialize, Clone)]
pub struct AgentRulePayload {
    pub id: String,
    pub scope: String,
    pub rule: String,
    pub ts: String,
}

#[derive(serde::Serialize, Clone)]
pub struct CodebaseSyncSnapshotPayload {
    pub project_path: String,
    pub name: String,
    pub memory_entries: usize,
    pub file_count: usize,
    pub symbol_count: usize,
    pub rule_count: usize,
    pub last_activity: Option<String>,
    pub status: String,
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub struct RulesBootstrapSettingsPayload {
    pub enabled: bool,
    pub disabled_ides: Vec<String>,
    pub disabled_codebases: Vec<String>,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Default)]
pub struct RulesEngineIdeProfilePayload {
    pub content: String,
    pub content_json: String,
    pub is_dual_view: bool,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Default)]
pub struct RulesEngineRuleBlockPayload {
    pub id: String,
    pub category: String,
    pub content: String,
    pub content_json: String,
    pub is_dual_view: bool,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Default)]
pub struct RulesEngineCodebasePayload {
    pub id: String,
    pub name: String,
    pub path: String,
    pub status: String,
    pub template: String,
    pub rule_blocks: Vec<RulesEngineRuleBlockPayload>,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Default)]
pub struct RulesEngineStatePayload {
    pub rules_engine_enabled: bool,
    pub super_global_enabled: bool,
    pub super_global_content: String,
    pub super_global_json: String,
    pub super_global_dual: bool,
    pub ide_data: HashMap<String, RulesEngineIdeProfilePayload>,
    pub codebases: Vec<RulesEngineCodebasePayload>,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Default)]
pub struct StudioSettingsPayload {
    pub offline_mode: bool,
    pub anonymize_paths: bool,
    pub auto_cleanup: bool,
    pub debounce_seconds: u64,
    pub exclude_pattern: String,
    pub launch_on_startup: bool,
}

#[derive(serde::Serialize, Clone)]
pub struct SeedAgentRulesResultPayload {
    pub created: usize,
    pub updated: usize,
}

#[derive(serde::Serialize, Clone)]
pub struct AdapterResetResultPayload {
    pub removed: usize,
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub struct ToolStatPayload {
    pub tool: String,
    pub calls: usize,
    pub sessions: usize,
    pub codebases: usize,
    pub last_used_at: Option<String>,
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub struct ToolStatsSummaryPayload {
    pub tool_count: usize,
    pub total_calls: usize,
    pub total_sessions: usize,
    pub total_codebases: usize,
    pub stats: Vec<ToolStatPayload>,
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub struct SystemBundleMetadata {
    pub memory_entries: usize,
    pub topic_entries: usize,
    pub tracked_codebases: usize,
    pub rules: usize,
    pub code_index_projects: usize,
    pub tools: usize,
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub struct SystemBundleManifest {
    pub version: String,
    pub exported_at: String,
    pub llm_config_location: Option<String>,
    pub included_files: Vec<String>,
    pub metadata: SystemBundleMetadata,
}

#[derive(serde::Serialize, Clone)]
pub struct SystemExportResultPayload {
    pub cancelled: bool,
    pub bundle_path: Option<String>,
    pub manifest: Option<SystemBundleManifest>,
}

#[derive(serde::Serialize, Clone)]
pub struct SystemImportResultPayload {
    pub cancelled: bool,
    pub bundle_path: Option<String>,
    pub backup_path: Option<String>,
    pub restored_files: Vec<String>,
    pub manifest: Option<SystemBundleManifest>,
}

#[derive(serde::Deserialize)]
struct ExternalSyncState {
    running: bool,
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
struct DaemonDependencyStatus {
    name: String,
    required: bool,
    found: bool,
    path: Option<String>,
    hint: String,
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
struct DaemonPreflightStatusPayload {
    available: bool,
    checked_at_ms: Option<u128>,
    ok: bool,
    missing_required: Vec<String>,
    missing_optional: Vec<String>,
    dependencies: Vec<DaemonDependencyStatus>,
}

fn read_external_sync_state() -> Option<bool> {
    let path = cortex_sync::config::prefer_primary_or_legacy_path(
        cortex_sync::config::sync_state_path(),
        cortex_sync::config::legacy_sync_state_path(),
    );
    let raw = std::fs::read_to_string(path).ok()?;
    let state: ExternalSyncState = serde_json::from_str(&raw).ok()?;
    Some(state.running)
}

fn cortexast_dir() -> PathBuf {
    cortex_sync::config::cortexast_dir()
}

fn cortex_data_dir() -> PathBuf {
    cortexast_dir().join("data")
}

fn memory_journal_path() -> PathBuf {
    cortex_sync::config::prefer_primary_or_legacy_path(
        cortex_sync::config::memory_journal_path(),
        cortex_sync::config::legacy_memory_journal_path(),
    )
}

fn chronos_db_path() -> PathBuf {
    cortex_data_dir().join("cortex_ast.db")
}

fn topics_journal_path() -> PathBuf {
    cortex_sync::config::prefer_primary_or_legacy_path(
        cortex_sync::config::topics_journal_path(),
        cortex_sync::config::legacy_topics_journal_path(),
    )
}

fn tracked_codebases_config_path() -> PathBuf {
    cortex_sync::config::prefer_primary_or_legacy_path(
        cortex_sync::config::tracked_codebases_path(),
        cortex_sync::config::legacy_tracked_codebases_path(),
    )
}

fn lance_snapshot_path() -> PathBuf {
    cortex_data_dir().join("cortex_lance")
}

fn import_backup_root() -> PathBuf {
    cortexast_dir().join("import-backups")
}

fn rules_engine_state_path() -> PathBuf {
    cortex_sync::config::rules_engine_state_path()
}

fn studio_settings_path() -> PathBuf {
    cortex_sync::config::studio_settings_path()
}

fn read_text_or_default(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

fn ensure_parent_dir(path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn write_json_file<T: serde::Serialize>(path: &Path, value: &T) -> Result<(), String> {
    ensure_parent_dir(path)?;
    let data = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    fs::write(path, data).map_err(|e| e.to_string())
}

fn copy_dir_all(source: &Path, destination: &Path) -> Result<(), String> {
    fs::create_dir_all(destination).map_err(|e| e.to_string())?;
    for entry in fs::read_dir(source).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let source_path = entry.path();
        let destination_path = destination.join(entry.file_name());
        let file_type = entry.file_type().map_err(|e| e.to_string())?;
        if file_type.is_dir() {
            copy_dir_all(&source_path, &destination_path)?;
        } else {
            ensure_parent_dir(&destination_path)?;
            fs::copy(&source_path, &destination_path).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn backup_existing_path(target: &Path, backup_root: &Path, label: &str) -> Result<(), String> {
    if !target.exists() {
        return Ok(());
    }

    let backup_target = backup_root.join(label);
    if backup_target.exists() {
        if backup_target.is_dir() {
            fs::remove_dir_all(&backup_target).map_err(|e| e.to_string())?;
        } else {
            fs::remove_file(&backup_target).map_err(|e| e.to_string())?;
        }
    }

    ensure_parent_dir(&backup_target)?;
    fs::rename(target, &backup_target).map_err(|e| e.to_string())
}

fn write_string_file(path: &Path, content: &str) -> Result<(), String> {
    ensure_parent_dir(path)?;
    fs::write(path, content).map_err(|e| e.to_string())
}

fn sqlite_value_to_string(row: &rusqlite::Row<'_>, index: usize) -> Result<String, rusqlite::Error> {
    use rusqlite::types::ValueRef;

    match row.get_ref(index)? {
        ValueRef::Null => Ok(String::new()),
        ValueRef::Integer(value) => Ok(value.to_string()),
        ValueRef::Real(value) => Ok(value.to_string()),
        ValueRef::Text(value) => Ok(String::from_utf8_lossy(value).into_owned()),
        ValueRef::Blob(value) => Ok(format!(
            "0x{}",
            value
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        )),
    }
}

fn load_memory_entries() -> Vec<cortex_sync::schema::MemoryEntry> {
    read_text_or_default(&memory_journal_path())
        .lines()
        .filter(|line| !line.trim().is_empty())
        .filter_map(|line| serde_json::from_str::<cortex_sync::schema::MemoryEntry>(line).ok())
        .collect()
}

fn load_topic_entries() -> Vec<cortex_sync::schema::TopicEntry> {
    read_text_or_default(&topics_journal_path())
        .lines()
        .filter(|line| !line.trim().is_empty())
        .filter_map(|line| serde_json::from_str::<cortex_sync::schema::TopicEntry>(line).ok())
        .collect()
}

fn tool_stats_from_entries(
    entries: &[cortex_sync::schema::MemoryEntry],
) -> ToolStatsSummaryPayload {
    #[derive(Default)]
    struct Accumulator {
        calls: usize,
        sessions: HashSet<String>,
        codebases: HashSet<String>,
        last_used_at: Option<DateTime<Utc>>,
    }

    let mut stats: HashMap<String, Accumulator> = HashMap::new();
    let mut total_calls = 0usize;
    let mut total_sessions: HashSet<String> = HashSet::new();
    let mut total_codebases: HashSet<String> = HashSet::new();

    for entry in entries {
        if entry.tool_calls.is_empty() {
            continue;
        }
        total_sessions.insert(entry.session_id.to_string());
        if !entry.project_path.trim().is_empty() {
            total_codebases.insert(entry.project_path.clone());
        }

        for tool in &entry.tool_calls {
            if tool.trim().is_empty() {
                continue;
            }
            total_calls += 1;
            let acc = stats.entry(tool.clone()).or_default();
            acc.calls += 1;
            acc.sessions.insert(entry.session_id.to_string());
            if !entry.project_path.trim().is_empty() {
                acc.codebases.insert(entry.project_path.clone());
            }
            match acc.last_used_at {
                Some(prev) if entry.timestamp <= prev => {}
                _ => acc.last_used_at = Some(entry.timestamp),
            }
        }
    }

    let mut flattened: Vec<ToolStatPayload> = stats
        .into_iter()
        .map(|(tool, acc)| ToolStatPayload {
            tool,
            calls: acc.calls,
            sessions: acc.sessions.len(),
            codebases: acc.codebases.len(),
            last_used_at: acc.last_used_at.map(|ts| ts.to_rfc3339()),
        })
        .collect();

    flattened.sort_by(|a, b| {
        b.calls
            .cmp(&a.calls)
            .then_with(|| b.sessions.cmp(&a.sessions))
            .then_with(|| a.tool.cmp(&b.tool))
    });

    ToolStatsSummaryPayload {
        tool_count: flattened.len(),
        total_calls,
        total_sessions: total_sessions.len(),
        total_codebases: total_codebases.len(),
        stats: flattened,
    }
}

fn import_memories_from_jsonl(jsonl_content: &str) -> Result<ImportResultPayload, String> {
    let journal_path = memory_journal_path();
    let existing = cortex_sync::full_sync::load_existing_session_ids(&journal_path);

    let mut imported = 0usize;
    let mut skipped = 0usize;
    let mut errors = 0usize;
    let mut new_lines: Vec<String> = Vec::new();

    for line in jsonl_content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        match serde_json::from_str::<cortex_sync::schema::MemoryEntry>(trimmed) {
            Ok(entry) => {
                if existing.contains(&entry.session_id.to_string()) {
                    skipped += 1;
                } else if let Ok(serialized) = serde_json::to_string(&entry) {
                    new_lines.push(serialized);
                    imported += 1;
                } else {
                    errors += 1;
                }
            }
            Err(_) => errors += 1,
        }
    }

    if !new_lines.is_empty() {
        ensure_parent_dir(&journal_path)?;
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&journal_path)
            .map_err(|e| e.to_string())?;
        for line in &new_lines {
            writeln!(file, "{line}").map_err(|e| e.to_string())?;
        }
    }

    Ok(ImportResultPayload {
        imported,
        skipped,
        errors,
    })
}

fn llm_config_paths() -> (PathBuf, PathBuf) {
    let local = std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join(".cortex_llm_config.json");
    let global = cortex_sync::config::prefer_primary_or_legacy_path(
        cortex_sync::config::llm_config_path(),
        cortex_sync::config::legacy_llm_config_path(),
    );
    (local, global)
}

fn select_llm_config_path(write_target: Option<&str>) -> PathBuf {
    let (local, global) = llm_config_paths();
    match write_target.map(|value| value.trim().to_ascii_lowercase()) {
        Some(target) if target == "local" => local,
        Some(target) if target == "global" => global,
        _ => {
            if local.exists() {
                local
            } else {
                global
            }
        }
    }
}

fn current_llm_config_location(path: &Path) -> Option<String> {
    let (local, global) = llm_config_paths();
    if path == local {
        Some("local".to_string())
    } else if path == global {
        Some("global".to_string())
    } else {
        None
    }
}

fn default_rules_engine_state() -> RulesEngineStatePayload {
    let mut ide_data = HashMap::new();
    let default_sync_rules = get_default_sync_rules();
    for ide in [
        "Antigravity",
        "Claude Code",
        "Codex",
        "Cursor",
        "Droid",
        "Gemini",
        "VS Code Copilot",
        "Windsurf",
    ] {
        ide_data.insert(
            ide.to_string(),
            RulesEngineIdeProfilePayload {
                content: default_sync_rules.clone(),
                content_json: String::new(),
                is_dual_view: false,
            },
        );
    }

    RulesEngineStatePayload {
        rules_engine_enabled: true,
        super_global_enabled: true,
        super_global_content: "# SUPER GLOBAL RULES\n[FORMAT]: Robot-only.\n[FIRST]: memory_retriever -> cortex_get_rules -> code_explorer(map_overview).\n[ROUTE]: symbol=>act_edit_ast ; data=>act_edit_data_graph ; markup=>act_edit_markup ; env/docs=>patch_file.\n[SAFE]: blast_radius+chronos before destructive refactor.\n[VERIFY]: run_diagnostics after edits.\n[END]: summarize outcomes in final response.".to_string(),
        super_global_json: String::new(),
        super_global_dual: false,
        ide_data,
        codebases: vec![],
    }
}

fn load_rules_engine_state() -> RulesEngineStatePayload {
    let path = rules_engine_state_path();
    fs::read_to_string(&path)
        .ok()
        .and_then(|content| serde_json::from_str::<RulesEngineStatePayload>(&content).ok())
        .unwrap_or_else(default_rules_engine_state)
}

fn save_rules_engine_state(payload: &RulesEngineStatePayload) -> Result<(), String> {
    write_json_file(&rules_engine_state_path(), payload)
}

fn multilingual_agent_rule_defaults() -> [(&'static str, &'static str); 3] {
    [
        (
            "compressor",
            "Multilingual Input To Minimal English\nDetect the source language automatically and rewrite the user prompt into minimal English for a coding assistant. Preserve code, file paths, commands, flags, API names, versions, identifiers, stack traces, and quoted error text exactly. Remove conversational filler and repetition. Do not summarize away technical intent. If the input is already concise English, lightly normalize only. Output plain text only.",
        ),
        (
            "responder",
            "Robot Payload To Natural Language\nConvert Robot Language or compressed technical payloads into clear natural language for the user. Match the user's apparent language when it is obvious from the latest context; otherwise default to clear English. Preserve file names, commands, identifiers, versions, and error text exactly. Do not invent missing facts. Keep formatting compact and readable.",
        ),
        (
            "cloud_enforce",
            "Cloud Model Consumes Minimal English\nTreat the latest user-facing prompt as already normalized into minimal English. Execute the technical intent exactly. Do not spend tokens translating the prompt again. Preserve all code literals, paths, flags, identifiers, and error text exactly. Prefer direct execution, concrete edits, and concise technical responses.",
        ),
    ]
}

// ─────────────────────────────────────────────────────────────────────────────
// Tauri commands
// ─────────────────────────────────────────────────────────────────────────────

/// Read memory entries from the resolved Cortex Sync journal path
/// (primary config path with legacy fallback).
///
/// - `since`: RFC 3339 timestamp — only returns entries **strictly after** this
///   time. Used by the frontend for incremental polls so it never re-fetches
///   entries it already has.
/// - `limit`: max entries to return (ignored when `since` is set — return all
///   new entries so nothing is dropped between polls).
#[tauri::command]
fn get_memories(limit: Option<usize>, since: Option<String>) -> Vec<FrontendEntry> {
    let path = memory_journal_path();

    let Ok(content) = std::fs::read_to_string(&path) else {
        return vec![];
    };

    // Parse the `since` cutoff once — entries with timestamp <= cutoff are skipped.
    let since_ts: Option<DateTime<Utc>> = since.as_deref().and_then(|s| s.parse().ok());

    let all: Vec<cortex_sync::schema::MemoryEntry> = content
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|line| serde_json::from_str(line).ok())
        // Incremental filter: drop anything on-or-before the last known timestamp.
        .filter(|e: &cortex_sync::schema::MemoryEntry| {
            since_ts.map_or(true, |cutoff| e.timestamp > cutoff)
        })
        .collect();

    // Newest-first. When `since` is set return everything (no cap — the caller
    // controls how many entries exist via its own dedup). Otherwise apply limit.
    let cap = if since_ts.is_some() {
        all.len()
    } else {
        limit.unwrap_or(300)
    };

    all.into_iter()
        .rev()
        .take(cap)
        .map(|e| {
            let codebase = std::path::Path::new(&e.project_path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&e.project_path)
                .to_string();

            let ide = match e.source_ide {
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
            }
            .to_string();

            FrontendEntry {
                id: e.id.to_string(),
                session_id: e.session_id.to_string(),
                intent: e.intent,
                decision: e.decision,
                codebase,
                ide,
                timestamp: e.timestamp.to_rfc3339(),
                tags: e.tags,
                files_touched: e.files_touched,
                machine_name: e.machine_name,
                os_user: e.os_user,
                agent_model: e.agent_model,
                is_manual: e.is_manual,
            }
        })
        .collect()
}

#[tauri::command]
fn get_memory_entries(query: Option<String>) -> Result<Vec<FrontendEntry>, String> {
    let trimmed = query
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());

    let response = if let Some(value) = trimmed {
        ureq::get(&format!("{CORTEX_SYNC_API_BASE}/api/memory/search"))
            .query("q", value)
            .query("limit", "100")
            .call()
    } else {
        ureq::get(&format!("{CORTEX_SYNC_API_BASE}/api/memory")).call()
    };

    response
        .map_err(|err| format!("Failed to load memory entries: {err}"))?
        .into_json::<Vec<FrontendEntry>>()
        .map_err(|err| format!("Failed to parse memory entries: {err}"))
}

#[tauri::command]
fn delete_memory_entry(id: String) -> Result<bool, String> {
    let trimmed = id.trim();
    if trimmed.is_empty() {
        return Err("memory id cannot be empty".to_string());
    }

    ureq::delete(&format!("{CORTEX_SYNC_API_BASE}/api/memory/{trimmed}"))
        .call()
        .map(|_| true)
        .map_err(|err| format!("Failed to delete memory entry: {err}"))
}

#[tauri::command]
fn get_chronos_checkpoints(namespace: Option<String>) -> Result<Vec<ChronosCheckpointPayload>, String> {
    let db_path = chronos_db_path();
    if !db_path.exists() {
        return Err(format!("Chronos DB not found at {}", db_path.display()));
    }

    let conn = Connection::open_with_flags(
        &db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("Failed to open Chronos DB: {e}"))?;
    if let Err(e) = conn.pragma_update(None, "journal_mode", "WAL") {
        eprintln!("[studio] Chronos PRAGMA journal_mode=WAL failed (non-fatal): {e}");
    }
    let _ = conn.busy_timeout(std::time::Duration::from_millis(250));
    let query_all = "
        SELECT id, namespace, tag, file_path, symbol_name, created_at
        FROM checkpoints
        ORDER BY tag DESC, created_at DESC
    ";
    let query_ns = "
        SELECT id, namespace, tag, file_path, symbol_name, created_at
        FROM checkpoints
        WHERE namespace = ?1
        ORDER BY tag DESC, created_at DESC
    ";

    let trimmed = namespace.as_deref().map(str::trim).filter(|value| !value.is_empty());
    let mut rows = if let Some(value) = trimmed {
        let mut stmt = conn
            .prepare(query_ns)
            .map_err(|e| format!("Failed to prepare checkpoints query: {e}"))?;
        let mapped = stmt
            .query_map(params![value], |row| {
                Ok(ChronosCheckpointPayload {
                    id: sqlite_value_to_string(row, 0)?,
                    namespace: sqlite_value_to_string(row, 1)?,
                    tag: sqlite_value_to_string(row, 2)?,
                    file_path: sqlite_value_to_string(row, 3)?,
                    symbol_name: sqlite_value_to_string(row, 4)?,
                    created_at: sqlite_value_to_string(row, 5)?,
                })
            })
            .map_err(|e| format!("Failed to query checkpoints: {e}"))?;
        mapped
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Failed to decode checkpoints: {e}"))?
    } else {
        let mut stmt = conn
            .prepare(query_all)
            .map_err(|e| format!("Failed to prepare checkpoints query: {e}"))?;
        let mapped = stmt
            .query_map([], |row| {
                Ok(ChronosCheckpointPayload {
                    id: sqlite_value_to_string(row, 0)?,
                    namespace: sqlite_value_to_string(row, 1)?,
                    tag: sqlite_value_to_string(row, 2)?,
                    file_path: sqlite_value_to_string(row, 3)?,
                    symbol_name: sqlite_value_to_string(row, 4)?,
                    created_at: sqlite_value_to_string(row, 5)?,
                })
            })
            .map_err(|e| format!("Failed to query checkpoints: {e}"))?;
        mapped
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Failed to decode checkpoints: {e}"))?
    };

    rows.shrink_to_fit();
    Ok(rows)
}

/// Retrieve generic chat topics from global_topics.jsonl
#[derive(serde::Serialize, Clone)]
pub struct FrontendTopicEntry {
    pub id: String,
    pub title: String,
    pub source: String,
    pub timestamp: String,
    pub messages: Vec<serde_json::Value>,
}

#[tauri::command]
fn get_topics() -> Vec<FrontendTopicEntry> {
    let path = topics_journal_path();

    let Ok(content) = std::fs::read_to_string(&path) else {
        return vec![];
    };

    let mut all: Vec<FrontendTopicEntry> = content
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|line| {
            let v: serde_json::Value = serde_json::from_str(line).ok()?;
            Some(FrontendTopicEntry {
                id: v["id"].as_str().unwrap_or("").to_string(),
                title: v["title"].as_str().unwrap_or("").to_string(),
                source: v["source"].as_str().unwrap_or("").to_string(),
                timestamp: v["timestamp"].as_str().unwrap_or("").to_string(),
                messages: v["messages"].as_array().unwrap_or(&vec![]).clone(),
            })
        })
        .collect();

    all.reverse();
    all
}

/// Codebase extracted from the memory journal.
#[derive(serde::Serialize, Clone)]
pub struct JournalCodebasePayload {
    pub name: String,
    pub project_path: String,
    pub entry_count: usize,
}

/// Return unique codebases that already appear in the memory journal,
/// sorted by entry count (desc). Used by the Full Sync page to show
/// only codebases the user has actually worked in.
#[tauri::command]
fn list_journal_codebases() -> Vec<JournalCodebasePayload> {
    let path = memory_journal_path();

    let Ok(content) = std::fs::read_to_string(&path) else {
        return vec![];
    };

    let mut map: std::collections::HashMap<String, (String, usize)> =
        std::collections::HashMap::new();
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(entry) = serde_json::from_str::<cortex_sync::schema::MemoryEntry>(line) else {
            continue;
        };
        let name = std::path::Path::new(&entry.project_path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&entry.project_path)
            .to_string();
        let e = map.entry(entry.project_path).or_insert((name, 0));
        e.1 += 1;
    }

    let mut result: Vec<JournalCodebasePayload> = map
        .into_iter()
        .map(
            |(project_path, (name, entry_count))| JournalCodebasePayload {
                name,
                project_path,
                entry_count,
            },
        )
        .collect();

    result.sort_by(|a, b| b.entry_count.cmp(&a.entry_count));
    result
}
#[tauri::command]
fn list_syncable_codebases() -> Vec<CodebaseInfoPayload> {
    cortex_sync::full_sync::list_syncable_codebases()
        .into_iter()
        .map(|c| CodebaseInfoPayload {
            name: c.name,
            project_path: c.project_path,
            file_count: c.file_count,
            source_ides: c.source_ides,
        })
        .collect()
}

/// Export the full memory journal (or a codebase-filtered subset) as JSONL.
///
/// Returns the raw JSONL text — the frontend creates a Blob and triggers a
/// browser download with no filesystem permission needed.
#[tauri::command]
fn export_memories(codebase_filter: Option<String>) -> Result<String, String> {
    let content = read_text_or_default(&memory_journal_path());

    if let Some(filter) = codebase_filter {
        let filtered = content
            .lines()
            .filter(|l| !l.trim().is_empty())
            .filter(|l| {
                serde_json::from_str::<cortex_sync::schema::MemoryEntry>(l)
                    .map(|e| {
                        let name = std::path::Path::new(&e.project_path)
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("")
                            .to_string();
                        name.contains(&filter) || e.project_path.contains(&filter)
                    })
                    .unwrap_or(false)
            })
            .collect::<Vec<_>>()
            .join("\n");
        return Ok(filtered);
    }

    Ok(content)
}

/// Import entries from a JSONL string into the memory journal.
///
/// Each line must be a valid `MemoryEntry` JSON object.  Entries whose
/// `session_id` already exists in the journal are silently skipped.
#[tauri::command]
fn import_memories(jsonl_content: String) -> Result<ImportResultPayload, String> {
    import_memories_from_jsonl(&jsonl_content)
}

/// Compile and push the rules to the project's .cursorrules/etc file
#[tauri::command]
fn compile_rules(
    project_path: String,
    ide: String,
    mode: String,
    super_global_rules: String,
    ide_specific_rules: String,
    codebase_tech_rules: String,
    engine_enabled: bool,
) -> Result<String, String> {
    if !engine_enabled {
        return Ok("Rules Engine is disabled. No rules were pushed.".to_string());
    }

    let ide_key = ide.trim().to_lowercase();
    let bootstrap_settings = cortex_sync::bootstrapper::read_settings();
    if !bootstrap_settings.enabled {
        return Ok("Rules bootstrap sync is globally disabled. No files were pushed.".to_string());
    }
    let ide_disabled = bootstrap_settings.disabled_ides.iter().any(|v| {
        let x = v.trim().to_lowercase();
        x == ide_key
            || (x == "vscode" && ide_key == "vscodecopilot")
            || (x == "vscodecopilot" && ide_key == "vscode")
    });
    if ide_disabled {
        return Ok(format!(
            "IDE '{ide_key}' has sync rules disabled. No files were pushed."
        ));
    }

    let use_bootloader =
        cortex_sync::rules_compiler::is_cortexast_installed(&ide_key) || mode == "bootloader";
    let content = if use_bootloader {
        cortex_sync::rules_compiler::generate_bootloader(&super_global_rules, &ide_specific_rules)
    } else {
        cortex_sync::rules_compiler::generate_standalone(
            &super_global_rules,
            &ide_specific_rules,
            &codebase_tech_rules,
        )
    };

    let selected_path = project_path.trim();
    if selected_path.is_empty() {
        return Err("projectPath is required".to_string());
    }

    let disabled = bootstrap_settings.disabled_codebases.iter().any(|v| {
        let val = v.trim();
        !val.is_empty()
            && (val == selected_path
                || std::path::Path::new(val) == std::path::Path::new(selected_path))
    });
    if disabled {
        return Ok(format!(
            "Codebase '{selected_path}' has sync rules disabled. No files were pushed."
        ));
    }

    let path = std::path::Path::new(selected_path);
    if !path.exists() {
        return Ok(format!(
            "Project path '{selected_path}' does not exist. No files were pushed."
        ));
    }

    let mode_str = if use_bootloader {
        "Bootloader"
    } else {
        "Standalone"
    };
    match cortex_sync::rules_compiler::write_rules_file(path, &ide_key, &content) {
        Ok(_) => Ok(format!(
            "Pushed rules for {} to {} in {} mode",
            ide_key, selected_path, mode_str
        )),
        Err(e) => Ok(format!(
            "Failed to push rules for {} to {} in {} mode: {}",
            ide_key, selected_path, mode_str, e
        )),
    }
}

#[tauri::command]
fn get_rules_bootstrap_settings() -> RulesBootstrapSettingsPayload {
    let settings = cortex_sync::bootstrapper::read_settings();
    RulesBootstrapSettingsPayload {
        enabled: settings.enabled,
        disabled_ides: settings.disabled_ides,
        disabled_codebases: settings.disabled_codebases,
    }
}

#[tauri::command]
fn set_rules_bootstrap_settings(payload: RulesBootstrapSettingsPayload) -> Result<(), String> {
    let settings = cortex_sync::bootstrapper::RulesBootstrapSettings {
        enabled: payload.enabled,
        disabled_ides: payload
            .disabled_ides
            .into_iter()
            .map(|v| v.trim().to_lowercase())
            .filter(|v| !v.is_empty())
            .collect(),
        disabled_codebases: payload
            .disabled_codebases
            .into_iter()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .collect(),
    };
    cortex_sync::bootstrapper::write_settings(&settings).map_err(|e| e.to_string())
}

/// Whether the daemon is currently running (polled by the React sync badge).
#[tauri::command]
fn is_syncing(state: tauri::State<'_, AppState>) -> bool {
    if should_embed_sync_daemon() {
        return state.sync_running.load(Ordering::SeqCst);
    }
    read_external_sync_state().unwrap_or(false)
}

#[tauri::command]
fn list_agent_rules() -> Vec<AgentRulePayload> {
    let Ok(pool) = cortex_db::LanceDb::open_default_sync() else {
        return vec![];
    };
    cortex_db::rules_store::list_all_rules(&pool)
        .unwrap_or_default()
        .into_iter()
        .map(|r| AgentRulePayload {
            id: r.id,
            scope: r.scope,
            rule: r.rule,
            ts: r.ts,
        })
        .collect()
}

#[tauri::command]
fn create_agent_rule(scope: String, rule: String) -> Result<AgentRulePayload, String> {
    let pool = cortex_db::LanceDb::open_default_sync().map_err(|e| e.to_string())?;
    let id = cortex_db::rules_store::insert_rule(&pool, scope.trim(), rule.trim())
        .map_err(|e| e.to_string())?;
    Ok(AgentRulePayload {
        id,
        scope,
        rule,
        ts: chrono::Utc::now().to_rfc3339(),
    })
}

#[tauri::command]
fn update_agent_rule(id: String, scope: String, rule: String) -> Result<AgentRulePayload, String> {
    let pool = cortex_db::LanceDb::open_default_sync().map_err(|e| e.to_string())?;
    cortex_db::rules_store::update_rule(&pool, &id, scope.trim(), rule.trim())
        .map_err(|e| e.to_string())?;
    Ok(AgentRulePayload {
        id,
        scope,
        rule,
        ts: chrono::Utc::now().to_rfc3339(),
    })
}

#[tauri::command]
fn delete_agent_rule(id: String) -> Result<(), String> {
    let pool = cortex_db::LanceDb::open_default_sync().map_err(|e| e.to_string())?;
    cortex_db::rules_store::delete_rule(&pool, &id).map_err(|e| e.to_string())
}

#[tauri::command]
fn seed_multilingual_agent_rules() -> Result<SeedAgentRulesResultPayload, String> {
    let pool = cortex_db::LanceDb::open_default_sync().map_err(|e| e.to_string())?;
    let existing = cortex_db::rules_store::list_all_rules(&pool).map_err(|e| e.to_string())?;

    let mut created = 0usize;
    let mut updated = 0usize;

    for (scope, body) in multilingual_agent_rule_defaults() {
        if let Some(current) = existing.iter().find(|row| row.scope == scope) {
            if current.rule.trim() != body.trim() {
                cortex_db::rules_store::update_rule(&pool, &current.id, scope, body)
                    .map_err(|e| e.to_string())?;
                updated += 1;
            }
        } else {
            cortex_db::rules_store::insert_rule(&pool, scope, body).map_err(|e| e.to_string())?;
            created += 1;
        }
    }

    Ok(SeedAgentRulesResultPayload { created, updated })
}

#[tauri::command]
fn get_codebase_sync_snapshot() -> Vec<CodebaseSyncSnapshotPayload> {
    use std::collections::HashMap;

    let Ok(pool) = cortex_db::LanceDb::open_default_sync() else {
        return vec![];
    };

    let mut project_names: HashMap<String, String> = HashMap::new();
    if let Ok(project_map) = cortex_db::project_store::list_all(&pool) {
        if let Some(projects) = project_map.get("projects").and_then(|v| v.as_array()) {
            for p in projects {
                let path = p
                    .get("path")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                if path.is_empty() {
                    continue;
                }
                let name = p
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or_else(|| {
                        std::path::Path::new(&path)
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("unknown")
                    })
                    .to_string();
                project_names.entry(path).or_insert(name);
            }
        }
    }

    let mut memory_map: HashMap<String, (usize, Option<chrono::DateTime<chrono::Utc>>)> =
        HashMap::new();
    if let Ok(rows) = cortex_db::memory_store::load_all_json(&pool) {
        for json_str in rows {
            let Ok(entry) = serde_json::from_str::<cortex_sync::schema::MemoryEntry>(&json_str)
            else {
                continue;
            };
            let e = memory_map
                .entry(entry.project_path.clone())
                .or_insert((0, None));
            e.0 += 1;
            match e.1 {
                Some(prev) if entry.timestamp <= prev => {}
                _ => e.1 = Some(entry.timestamp),
            }
        }
    }

    let mut code_stats_map: HashMap<String, (usize, usize)> = HashMap::new();
    if let Ok(stats) = cortex_db::code_store::get_index_stats(&pool) {
        for s in stats {
            code_stats_map.insert(s.project_path, (s.file_count, s.symbol_count));
        }
    }

    let mut rules_by_scope: HashMap<String, usize> = HashMap::new();
    if let Ok(rules) = cortex_db::rules_store::list_all_rules(&pool) {
        for r in rules {
            *rules_by_scope.entry(r.scope).or_insert(0) += 1;
        }
    }

    for path in memory_map.keys() {
        project_names.entry(path.clone()).or_insert_with(|| {
            std::path::Path::new(path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("unknown")
                .to_string()
        });
    }
    for path in code_stats_map.keys() {
        project_names.entry(path.clone()).or_insert_with(|| {
            std::path::Path::new(path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("unknown")
                .to_string()
        });
    }

    let stale_after = chrono::Duration::hours(24);
    let now = chrono::Utc::now();

    let mut out: Vec<CodebaseSyncSnapshotPayload> = project_names
        .into_iter()
        .map(|(project_path, name)| {
            let (memory_entries, last_activity_dt) =
                memory_map.get(&project_path).cloned().unwrap_or((0, None));
            let (file_count, symbol_count) =
                code_stats_map.get(&project_path).cloned().unwrap_or((0, 0));

            let rule_count = rules_by_scope
                .get(&project_path)
                .copied()
                .or_else(|| rules_by_scope.get(&name).copied())
                .unwrap_or(0);

            let status = if memory_entries == 0 && symbol_count == 0 {
                "Local Only".to_string()
            } else if last_activity_dt
                .map(|ts| now.signed_duration_since(ts) > stale_after)
                .unwrap_or(false)
            {
                "Stale".to_string()
            } else {
                "Synced".to_string()
            };

            CodebaseSyncSnapshotPayload {
                project_path,
                name,
                memory_entries,
                file_count,
                symbol_count,
                rule_count,
                last_activity: last_activity_dt.map(|d| d.to_rfc3339()),
                status,
            }
        })
        .collect();

    out.sort_by(|a, b| {
        b.memory_entries
            .cmp(&a.memory_entries)
            .then_with(|| b.symbol_count.cmp(&a.symbol_count))
            .then_with(|| a.name.cmp(&b.name))
    });
    out
}

#[tauri::command]
fn optimize_rule_to_json(text: String) -> Result<String, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok("{}".to_string());
    }

    if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(trimmed) {
        return serde_json::to_string_pretty(&parsed).map_err(|e| e.to_string());
    }

    let lines: Vec<String> = trimmed
        .lines()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty())
        .map(|line| line.trim_start_matches('#').trim().to_string())
        .collect();

    let sys = lines
        .first()
        .cloned()
        .unwrap_or_else(|| "rule-set".to_string());
    let banned: Vec<String> = lines
        .iter()
        .filter(|line| {
            let lower = line.to_ascii_lowercase();
            lower.contains("avoid")
                || lower.contains("never")
                || lower.contains("do not")
                || lower.contains("forbid")
        })
        .cloned()
        .collect();
    let required_tools: Vec<String> = lines
        .iter()
        .flat_map(|line| {
            line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
                .filter(|token| token.starts_with("cortex_"))
                .map(|token| token.to_string())
                .collect::<Vec<_>>()
        })
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();

    let json = serde_json::json!({
        "sys": sys,
        "rules": lines,
        "banned": banned,
        "required_tools": required_tools,
    });
    serde_json::to_string_pretty(&json).map_err(|e| e.to_string())
}

#[tauri::command]
fn get_rules_engine_state() -> RulesEngineStatePayload {
    load_rules_engine_state()
}

#[tauri::command]
fn set_rules_engine_state(payload: RulesEngineStatePayload) -> Result<(), String> {
    save_rules_engine_state(&payload)
}

#[tauri::command]
fn get_studio_settings() -> StudioSettingsPayload {
    let settings = cortex_sync::config::load_studio_settings();
    StudioSettingsPayload {
        offline_mode: settings.offline_mode,
        anonymize_paths: settings.anonymize_paths,
        auto_cleanup: settings.auto_cleanup,
        debounce_seconds: settings.debounce_seconds,
        exclude_pattern: settings.exclude_pattern,
        launch_on_startup: settings.launch_on_startup,
    }
}

#[tauri::command]
fn set_studio_settings(payload: StudioSettingsPayload) -> Result<(), String> {
    let settings = cortex_sync::config::StudioSettings {
        offline_mode: payload.offline_mode,
        anonymize_paths: payload.anonymize_paths,
        auto_cleanup: payload.auto_cleanup,
        debounce_seconds: payload.debounce_seconds,
        exclude_pattern: payload.exclude_pattern,
        launch_on_startup: payload.launch_on_startup,
    };
    cortex_sync::config::save_studio_settings(&settings).map_err(|e| e.to_string())
}

#[tauri::command]
fn get_autostart_enabled(app: AppHandle) -> Result<bool, String> {
    app.autolaunch().is_enabled().map_err(|e| e.to_string())
}

#[tauri::command]
fn set_autostart_enabled(app: AppHandle, enabled: bool) -> Result<(), String> {
    if enabled {
        app.autolaunch().enable().map_err(|e| e.to_string())
    } else {
        app.autolaunch().disable().map_err(|e| e.to_string())
    }
}

#[tauri::command]
fn get_daemon_preflight_status() -> Result<DaemonPreflightStatusPayload, String> {
    let path = cortex_sync::config::prefer_primary_or_legacy_path(
        cortex_sync::config::daemon_preflight_path(),
        cortex_sync::config::legacy_daemon_preflight_path(),
    );

    let raw = match fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(_) => {
            return Ok(DaemonPreflightStatusPayload {
                available: false,
                checked_at_ms: None,
                ok: false,
                missing_required: Vec::new(),
                missing_optional: Vec::new(),
                dependencies: Vec::new(),
            });
        }
    };

    let parsed = serde_json::from_str::<serde_json::Value>(&raw).map_err(|e| e.to_string())?;
    let checked_at_ms = parsed
        .get("checked_at_ms")
        .and_then(|value| value.as_u64())
        .map(|value| value as u128);
    let ok = parsed
        .get("ok")
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    let missing_required = parsed
        .get("missing_required")
        .and_then(|value| value.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let missing_optional = parsed
        .get("missing_optional")
        .and_then(|value| value.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let dependencies = parsed
        .get("dependencies")
        .and_then(|value| value.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|item| serde_json::from_value::<DaemonDependencyStatus>(item.clone()).ok())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    Ok(DaemonPreflightStatusPayload {
        available: true,
        checked_at_ms,
        ok,
        missing_required,
        missing_optional,
        dependencies,
    })
}

/// Install a named system dependency using the platform's native package manager.
///
/// The `name` argument is validated to `[A-Za-z0-9\-_]` to prevent injection.
/// Returns the combined stdout+stderr on success, or an error string on failure.
#[tauri::command]
fn install_dependencies(name: String) -> Result<String, String> {
    // Strict allowlist: only alphanumeric, hyphens, underscores.
    let sanitized: String = name
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    if sanitized.is_empty() || sanitized != name {
        return Err(format!("invalid dependency name: {:?}", name));
    }

    #[cfg(target_os = "macos")]
    {
        let out = Command::new("brew")
            .args(["install", &sanitized])
            .output()
            .map_err(|e| format!("failed to run brew: {e}"))?;
        let combined = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr),
        );
        return if out.status.success() { Ok(combined) } else { Err(combined) };
    }

    #[cfg(target_os = "linux")]
    {
        // Detect the first available package manager.
        let pkg_manager = if std::path::Path::new("/usr/bin/apt-get").exists()
            || std::path::Path::new("/usr/bin/apt").exists()
        {
            "apt-get"
        } else if std::path::Path::new("/usr/bin/dnf").exists() {
            "dnf"
        } else if std::path::Path::new("/usr/bin/pacman").exists() {
            "pacman"
        } else {
            return Err(
                "no supported package manager found (apt-get, dnf, or pacman required)"
                    .to_string(),
            );
        };

        let pkg_args: Vec<&str> = match pkg_manager {
            "pacman" => vec![pkg_manager, "-Sy", "--noconfirm", &sanitized],
            _ => vec![pkg_manager, "install", "-y", &sanitized],
        };

        // Use pkexec for a GUI privilege-escalation dialog when available.
        if std::path::Path::new("/usr/bin/pkexec").exists() {
            let out = Command::new("pkexec")
                .args(&pkg_args)
                .output()
                .map_err(|e| format!("failed to run pkexec: {e}"))?;
            let combined = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr),
            );
            return if out.status.success() { Ok(combined) } else { Err(combined) };
        } else {
            return Err(format!(
                "pkexec not found. To install manually run: sudo {} install -y {sanitized}",
                pkg_manager
            ));
        }
    }

    #[cfg(target_os = "windows")]
    {
        let out = Command::new("winget")
            .args([
                "install",
                &sanitized,
                "--accept-source-agreements",
                "--accept-package-agreements",
            ])
            .output()
            .map_err(|e| format!("failed to run winget: {e}"))?;
        let combined = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr),
        );
        return if out.status.success() { Ok(combined) } else { Err(combined) };
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    Err("auto-install is not supported on this platform".to_string())
}

#[tauri::command]
fn reset_adapter_states() -> Result<AdapterResetResultPayload, String> {
    let removed = cortex_sync::config::reset_adapter_state_files().map_err(|e| e.to_string())?;
    Ok(AdapterResetResultPayload { removed })
}

#[tauri::command]
fn get_default_sync_rules() -> String {
    cortex_sync::bootstrapper::read_bootstrap_payload().unwrap_or_else(|e| {
        format!(
            "System Error: Rule not found in DB for scope 'bootstrap_payload'. Please configure it in Cortex Studio. ({e})"
        )
    })
}

#[tauri::command]
fn set_default_sync_rules(content: String) -> Result<(), String> {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return Err("rules content cannot be empty".to_string());
    }

    let final_content = if trimmed.contains("# 🚨 CORTEX SYSTEM BOOTSTRAP") {
        trimmed.to_string()
    } else {
        format!("# 🚨 CORTEX SYSTEM BOOTSTRAP\n{trimmed}")
    };

    cortex_sync::bootstrapper::write_bootstrap_payload(&final_content).map_err(|e| e.to_string())
}

/// Perform a full historical scan of all IDE session files.
///
/// Optionally scoped to a single `project_filter` (codebase name or path).
/// Emits `"full-sync-progress"` events with [`FullSyncProgressPayload`] as it
/// processes each file so the frontend can show a live progress bar.
///
/// Runs at full CPU (no throttling) — user-triggered operation.
#[tauri::command]
async fn full_sync_codebase(
    app: AppHandle,
    project_filter: Option<String>,
) -> Result<FullSyncResultPayload, String> {
    let journal_path = memory_journal_path();

    // Move the heavy scan off the async executor onto a dedicated OS thread.
    let result = tokio::task::spawn_blocking(move || {
        cortex_sync::full_sync::run_full_sync(
            project_filter.as_deref(),
            &journal_path,
            |progress| {
                let payload = FullSyncProgressPayload {
                    percent: progress.percent(),
                    done: progress.done,
                    total: progress.total,
                    imported: progress.imported,
                    skipped: progress.skipped,
                    elapsed_ms: progress.elapsed_ms,
                    current_file: progress.current_file.clone(),
                };
                let _ = app.emit("full-sync-progress", payload);
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?;

    Ok(FullSyncResultPayload {
        imported: result.imported,
        skipped: result.skipped,
        total_scanned: result.total_scanned,
        elapsed_ms: result.elapsed_ms,
    })
}

// ─────────────────────────────────────────────────────────────────────────────
// cortex-db backed commands
// ─────────────────────────────────────────────────────────────────────────────

/// Return the full project map from the cortex-db LanceDB store.
///
/// Shape: `{ "count": N, "projects": [{ "path", "name", "is_manual", "last_scanned_at" }] }`
#[tauri::command]
fn get_project_map() -> Result<serde_json::Value, String> {
    let pool = cortex_db::LanceDb::open_default_sync().map_err(|e| e.to_string())?;
    cortex_db::project_store::list_all(&pool).map_err(|e| e.to_string())
}

/// Return recent memory entries from the cortex-db SQLite store (newest-first).
///
/// Complements `get_memories` (which reads the flat JSONL file) — this reads
/// from the SQLite mirror kept in sync by the cortex-sync daemon.
/// `limit` defaults to 300.
#[tauri::command]
fn get_memory_timeline(limit: Option<usize>) -> Vec<FrontendEntry> {
    let Ok(pool) = cortex_db::LanceDb::open_default_sync() else {
        return vec![];
    };
    let Ok(rows) = cortex_db::memory_store::load_all_json(&pool) else {
        return vec![];
    };
    let cap = limit.unwrap_or(300);
    rows.into_iter()
        .rev()
        .take(cap)
        .filter_map(|json_str| {
            let e: cortex_sync::schema::MemoryEntry = serde_json::from_str(&json_str).ok()?;
            let codebase = std::path::Path::new(&e.project_path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&e.project_path)
                .to_string();
            let ide = match e.source_ide {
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
            }
            .to_string();
            Some(FrontendEntry {
                id: e.id.to_string(),
                session_id: e.session_id.to_string(),
                intent: e.intent,
                decision: e.decision,
                codebase,
                ide,
                timestamp: e.timestamp.to_rfc3339(),
                tags: e.tags,
                files_touched: e.files_touched,
                machine_name: e.machine_name,
                os_user: e.os_user,
                agent_model: e.agent_model,
                is_manual: e.is_manual,
            })
        })
        .collect()
}

#[tauri::command]
fn get_tool_stats() -> ToolStatsSummaryPayload {
    let entries = load_memory_entries();
    tool_stats_from_entries(&entries)
}

// ─────────────────────────────────────────────────────────────────────────────
// Code Index commands
// ─────────────────────────────────────────────────────────────────────────────

/// Per-project code-node statistics sent to the frontend.
#[derive(serde::Serialize, Clone)]
pub struct CodeIndexStats {
    pub project_path: String,
    pub file_count: usize,
    pub symbol_count: usize,
}

/// Return symbol and file counts for every project in the `code_nodes` table.
#[tauri::command]
fn get_code_index_stats() -> Vec<CodeIndexStats> {
    let Ok(db) = cortex_db::LanceDb::open_default_sync() else {
        return vec![];
    };
    cortex_db::code_store::get_index_stats(&db)
        .unwrap_or_default()
        .into_iter()
        .map(|s| CodeIndexStats {
            project_path: s.project_path,
            file_count: s.file_count,
            symbol_count: s.symbol_count,
        })
        .collect()
}

/// Lightweight symbol search result returned to the frontend.
#[derive(serde::Serialize, Clone)]
pub struct CodeSymbolResult {
    pub project_path: String,
    pub file_path: String,
    pub symbol_name: String,
    pub kind: String,
}

/// Semantic symbol search over the `code_nodes` table.
///
/// Embeds `query` with Model2Vec and runs an ANN vector search.
/// Optionally scopes results to a single project via `project_path`.
#[tauri::command]
fn search_code_symbols(
    query: String,
    project_path: Option<String>,
    limit: Option<usize>,
) -> Vec<CodeSymbolResult> {
    let Ok(db) = cortex_db::LanceDb::open_default_sync() else {
        return vec![];
    };
    let query_vec = cortex_db::embed::embed_query(&query).unwrap_or_else(|| vec![0.0_f32; 512]);
    cortex_db::code_store::search_code_semantic(
        &db,
        query_vec,
        project_path.as_deref(),
        limit.unwrap_or(10),
    )
    .unwrap_or_default()
    .into_iter()
    .map(|r| CodeSymbolResult {
        project_path: r.project_path,
        file_path: r.file_path,
        symbol_name: r.symbol_name,
        kind: r.kind,
    })
    .collect()
}

#[tauri::command]
fn export_system_bundle() -> Result<SystemExportResultPayload, String> {
    let Some(destination_root) = rfd::FileDialog::new()
        .set_title("Choose a destination for the Cortex Studio export")
        .pick_folder()
    else {
        return Ok(SystemExportResultPayload {
            cancelled: true,
            bundle_path: None,
            manifest: None,
        });
    };

    let timestamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
    let bundle_dir = destination_root.join(format!("cortex-studio-export-{timestamp}"));
    fs::create_dir_all(&bundle_dir).map_err(|e| e.to_string())?;

    let metadata_dir = bundle_dir.join("metadata");
    fs::create_dir_all(&metadata_dir).map_err(|e| e.to_string())?;

    let memory_entries = load_memory_entries();
    let topic_entries = load_topic_entries();
    let tracked_codebases = cortex_sync::api::read_tracked_codebases();
    let tool_stats = tool_stats_from_entries(&memory_entries);
    let code_index_stats = get_code_index_stats();
    let codebase_snapshots = get_codebase_sync_snapshot();
    let project_map = get_project_map()?;
    let rules = cortex_db::LanceDb::open_default_sync()
        .ok()
        .and_then(|db| cortex_db::rules_store::list_all_rules(&db).ok())
        .unwrap_or_default();

    let mut included_files = Vec::new();

    let memory_path = memory_journal_path();
    if memory_path.exists() {
        fs::copy(&memory_path, bundle_dir.join("global_memory.jsonl"))
            .map_err(|e| e.to_string())?;
        included_files.push("global_memory.jsonl".to_string());
    }

    let topics_path = topics_journal_path();
    if topics_path.exists() {
        fs::copy(&topics_path, bundle_dir.join("global_topics.jsonl"))
            .map_err(|e| e.to_string())?;
        included_files.push("global_topics.jsonl".to_string());
    }

    write_json_file(
        &bundle_dir.join("tracked_codebases.json"),
        &tracked_codebases,
    )?;
    included_files.push("tracked_codebases.json".to_string());

    write_json_file(
        &bundle_dir.join("rules_bootstrap_settings.json"),
        &cortex_sync::bootstrapper::read_settings(),
    )?;
    included_files.push("rules_bootstrap_settings.json".to_string());

    write_string_file(
        &bundle_dir.join("default_sync_rules.md"),
        &get_default_sync_rules(),
    )?;
    included_files.push("default_sync_rules.md".to_string());

    write_json_file(
        &bundle_dir.join("rules_engine_state.json"),
        &load_rules_engine_state(),
    )?;
    included_files.push("rules_engine_state.json".to_string());

    write_json_file(
        &bundle_dir.join("studio_settings.json"),
        &cortex_sync::config::load_studio_settings(),
    )?;
    included_files.push("studio_settings.json".to_string());

    let llm_config_path = select_llm_config_path(None);
    let llm_config_location = current_llm_config_location(&llm_config_path);
    if llm_config_path.exists() {
        fs::copy(&llm_config_path, bundle_dir.join("llm_config.json"))
            .map_err(|e| e.to_string())?;
        included_files.push("llm_config.json".to_string());
    }

    let lance_path = lance_snapshot_path();
    if lance_path.exists() {
        copy_dir_all(&lance_path, &bundle_dir.join("data").join("cortex_lance"))?;
        included_files.push("data/cortex_lance".to_string());
    }

    write_json_file(&metadata_dir.join("project_map.json"), &project_map)?;
    write_json_file(
        &metadata_dir.join("code_index_stats.json"),
        &code_index_stats,
    )?;
    write_json_file(
        &metadata_dir.join("codebase_snapshots.json"),
        &codebase_snapshots,
    )?;
    write_json_file(&metadata_dir.join("tool_stats.json"), &tool_stats)?;
    write_json_file(&metadata_dir.join("rules.json"), &rules)?;
    included_files.push("metadata/project_map.json".to_string());
    included_files.push("metadata/code_index_stats.json".to_string());
    included_files.push("metadata/codebase_snapshots.json".to_string());
    included_files.push("metadata/tool_stats.json".to_string());
    included_files.push("metadata/rules.json".to_string());

    let manifest = SystemBundleManifest {
        version: "1".to_string(),
        exported_at: chrono::Utc::now().to_rfc3339(),
        llm_config_location,
        included_files,
        metadata: SystemBundleMetadata {
            memory_entries: memory_entries.len(),
            topic_entries: topic_entries.len(),
            tracked_codebases: tracked_codebases.len(),
            rules: rules.len(),
            code_index_projects: code_index_stats.len(),
            tools: tool_stats.tool_count,
        },
    };

    write_json_file(&bundle_dir.join("manifest.json"), &manifest)?;

    Ok(SystemExportResultPayload {
        cancelled: false,
        bundle_path: Some(bundle_dir.display().to_string()),
        manifest: Some(manifest),
    })
}

#[tauri::command]
fn import_system_bundle() -> Result<SystemImportResultPayload, String> {
    let Some(bundle_dir) = rfd::FileDialog::new()
        .set_title("Choose a Cortex Studio export folder to import")
        .pick_folder()
    else {
        return Ok(SystemImportResultPayload {
            cancelled: true,
            bundle_path: None,
            backup_path: None,
            restored_files: vec![],
            manifest: None,
        });
    };

    let manifest_path = bundle_dir.join("manifest.json");
    let manifest: SystemBundleManifest =
        serde_json::from_str(&read_text_or_default(&manifest_path))
            .map_err(|e| format!("invalid manifest.json: {e}"))?;

    let timestamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
    let backup_root = import_backup_root().join(format!("restore-{timestamp}"));
    fs::create_dir_all(&backup_root).map_err(|e| e.to_string())?;

    let mut restored_files = Vec::new();

    let restore_file = |source: PathBuf,
                        target: PathBuf,
                        label: &str,
                        restored_files: &mut Vec<String>,
                        backup_root: &Path|
     -> Result<(), String> {
        if !source.exists() {
            return Ok(());
        }
        backup_existing_path(&target, backup_root, label)?;
        ensure_parent_dir(&target)?;
        fs::copy(&source, &target).map_err(|e| e.to_string())?;
        restored_files.push(label.to_string());
        Ok(())
    };

    restore_file(
        bundle_dir.join("global_memory.jsonl"),
        memory_journal_path(),
        "global_memory.jsonl",
        &mut restored_files,
        &backup_root,
    )?;
    restore_file(
        bundle_dir.join("global_topics.jsonl"),
        topics_journal_path(),
        "global_topics.jsonl",
        &mut restored_files,
        &backup_root,
    )?;
    restore_file(
        bundle_dir.join("tracked_codebases.json"),
        tracked_codebases_config_path(),
        "tracked_codebases.json",
        &mut restored_files,
        &backup_root,
    )?;
    restore_file(
        bundle_dir.join("rules_bootstrap_settings.json"),
        cortex_sync::bootstrapper::settings_path(),
        "rules_bootstrap_settings.json",
        &mut restored_files,
        &backup_root,
    )?;
    restore_file(
        bundle_dir.join("rules_engine_state.json"),
        rules_engine_state_path(),
        "rules_engine_state.json",
        &mut restored_files,
        &backup_root,
    )?;
    restore_file(
        bundle_dir.join("studio_settings.json"),
        studio_settings_path(),
        "studio_settings.json",
        &mut restored_files,
        &backup_root,
    )?;

    let rules_source = bundle_dir.join("default_sync_rules.md");
    if rules_source.exists() {
        write_string_file(
            &backup_root.join("default_sync_rules.md"),
            &get_default_sync_rules(),
        )?;
        let restored_rules = read_text_or_default(&rules_source);
        let trimmed = restored_rules.trim();
        let final_content = if trimmed.contains("# 🚨 CORTEX SYSTEM BOOTSTRAP") {
            trimmed.to_string()
        } else {
            format!("# 🚨 CORTEX SYSTEM BOOTSTRAP\n{trimmed}")
        };
        cortex_sync::bootstrapper::write_bootstrap_payload(&final_content)
            .map_err(|e| e.to_string())?;
        restored_files.push("default_sync_rules.md".to_string());
    }

    let llm_config_source = bundle_dir.join("llm_config.json");
    if llm_config_source.exists() {
        let target = select_llm_config_path(manifest.llm_config_location.as_deref());
        let backup_label = match manifest.llm_config_location.as_deref() {
            Some("local") => "local_llm_config.json",
            _ => "global_llm_config.json",
        };
        backup_existing_path(&target, &backup_root, backup_label)?;
        ensure_parent_dir(&target)?;
        fs::copy(&llm_config_source, &target).map_err(|e| e.to_string())?;
        restored_files.push("llm_config.json".to_string());
    }

    let bundle_lance = bundle_dir.join("data").join("cortex_lance");
    if bundle_lance.exists() {
        let target = lance_snapshot_path();
        backup_existing_path(&target, &backup_root, "data/cortex_lance")?;
        copy_dir_all(&bundle_lance, &target)?;
        restored_files.push("data/cortex_lance".to_string());
    }

    Ok(SystemImportResultPayload {
        cancelled: false,
        bundle_path: Some(bundle_dir.display().to_string()),
        backup_path: Some(backup_root.display().to_string()),
        restored_files,
        manifest: Some(manifest),
    })
}

// ─────────────────────────────────────────────────────────────────────────────
// Helpers
// ─────────────────────────────────────────────────────────────────────────────

/// Show and focus the main window — works whether it is hidden or minimized.
fn show_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
    }
}

/// Rebuild the tray menu so "Pause/Resume" reflects the current toggle state.
fn rebuild_tray_menu(app: &AppHandle, running: bool) -> tauri::Result<()> {
    // Status line (non-clickable)
    let status_label = if running { "● Syncing" } else { "○ Paused" };
    let status_item = MenuItem::with_id(app, "status", status_label, false, None::<&str>)?;

    let sep1 = PredefinedMenuItem::separator(app)?;

    let toggle_label = if running { "Pause Sync" } else { "Resume Sync" };
    let toggle_item = MenuItem::with_id(app, "toggle", toggle_label, true, None::<&str>)?;

    let search_item = MenuItem::with_id(app, "search", "Quick Search…", true, Some("CmdOrCtrl+K"))?;
    let open_item = MenuItem::with_id(app, "open", "Open Dashboard", true, None::<&str>)?;

    let sep2 = PredefinedMenuItem::separator(app)?;

    let quit_item = MenuItem::with_id(app, "quit", "Quit cortex-studio", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[
            &status_item,
            &sep1,
            &toggle_item,
            &search_item,
            &open_item,
            &sep2,
            &quit_item,
        ],
    )?;

    // Update every registered tray icon.
    if let Some(tray) = app.tray_by_id("main") {
        tray.set_menu(Some(menu.clone()))?;
    }
    Ok(())
}

// ─────────────────────────────────────────────────────────────────────────────
// Entry point
// ─────────────────────────────────────────────────────────────────────────────

// ─────────────────────────────────────────────────────────────────────────────
// Fleet Command Center
// ─────────────────────────────────────────────────────────────────────────────

/// Fetch the list of `.tar.gz` artifacts from the Fleet Commander artifact gateway.
///
/// Calls `GET http://127.0.0.1:47476/fleet/artifacts`.
/// Each entry has `filename`, `size_bytes`, and `download_url`.
#[tauri::command]
fn get_artifacts() -> Result<Vec<serde_json::Value>, String> {
    const ARTIFACTS_URL: &str = "http://127.0.0.1:47476/fleet/artifacts";
    ureq::get(ARTIFACTS_URL)
        .call()
        .map_err(|e| match e {
            ureq::Error::Transport(t) => {
                format!("Fleet server unavailable (is cortex-mcp running?): {t}")
            }
            other => format!("Artifacts request failed: {other}"),
        })?
        .into_json::<Vec<serde_json::Value>>()
        .map_err(|e| format!("Failed to parse artifacts response: {e}"))
}

/// Trigger a fleet-wide OTA update via the Fleet Commander.
///
/// Calls `POST http://127.0.0.1:47476/fleet/ota` with the given URL template.
/// The template may contain `{os}` and `{arch}` placeholders that are resolved
/// per-node before the download command is dispatched.
#[tauri::command]
fn trigger_ota_update(template: String) -> Result<serde_json::Value, String> {
    const OTA_URL: &str = "http://127.0.0.1:47476/fleet/ota";
    ureq::post(OTA_URL)
        .set("Content-Type", "application/json")
        .send_json(serde_json::json!({ "download_url_template": template }))
        .map_err(|e| match e {
            ureq::Error::Transport(t) => {
                format!("Fleet server unavailable (is cortex-mcp running?): {t}")
            }
            other => format!("OTA request failed: {other}"),
        })?
        .into_json::<serde_json::Value>()
        .map_err(|e| format!("Failed to parse OTA response: {e}"))
}

/// Trigger concurrent zero-touch deploy for multiple Fleet Vault nodes.
///
/// Calls `POST http://127.0.0.1:47476/fleet/batch-bootstrap` with `{ node_names }`.
/// One node failing does not block the others — per-node results are returned.
#[tauri::command]
fn trigger_fleet_multi_bootstrap(node_names: Vec<String>) -> Result<serde_json::Value, String> {
    const BATCH_URL: &str = "http://127.0.0.1:47476/fleet/batch-bootstrap";

    ureq::post(BATCH_URL)
        .set("Content-Type", "application/json")
        .send_json(serde_json::json!({ "node_names": node_names }))
        .map_err(|e| match e {
            ureq::Error::Transport(t) => {
                format!("Fleet server unavailable (is cortex-mcp running?): {t}")
            }
            ureq::Error::Status(code, response) => {
                let body = response.into_string().ok().unwrap_or_default();
                if body.is_empty() {
                    format!("Fleet batch-bootstrap request failed with status code {code}")
                } else {
                    format!("Fleet batch-bootstrap request failed ({code}): {body}")
                }
            }
        })?
        .into_json::<serde_json::Value>()
        .map_err(|e| format!("Failed to parse batch-bootstrap response: {e}"))
}

/// Trigger zero-touch deploy + start for one Fleet Vault node.
///
/// Calls `POST http://127.0.0.1:47476/fleet/bootstrap` with `{ node_name, auth_secret }`.
#[tauri::command]
fn trigger_fleet_bootstrap(
    node_name: String,
    auth_secret_override: Option<String>,
) -> Result<serde_json::Value, String> {
    const BOOTSTRAP_URL: &str = "http://127.0.0.1:47476/fleet/bootstrap";

    fn extract_error_body(response: ureq::Response) -> Option<String> {
        response
            .into_string()
            .ok()
            .map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty())
    }

    ureq::post(BOOTSTRAP_URL)
        .set("Content-Type", "application/json")
        .send_json(serde_json::json!({
            "node_name": node_name,
            "auth_secret": auth_secret_override
                .as_deref()
                .map(str::trim)
                .filter(|secret| !secret.is_empty()),
        }))
        .map_err(|e| match e {
            ureq::Error::Transport(t) => {
                format!("Fleet server unavailable (is cortex-mcp running?): {t}")
            }
            ureq::Error::Status(code, response) => {
                if let Some(body) = extract_error_body(response) {
                    format!("Fleet bootstrap request failed ({code}): {body}")
                } else {
                    format!("Fleet bootstrap request failed with status code {code}")
                }
            }
        })?
        .into_json::<serde_json::Value>()
        .map_err(|e| format!("Failed to parse bootstrap response: {e}"))
}

/// Fetch real-time fleet topology from the cortex-mcp Fleet Commander.
///
/// Calls `GET http://127.0.0.1:47476/fleet/network-map` — the read-only REST
/// endpoint served by the fleet Axum server inside the cortex-mcp process.
///
/// Returns the raw JSON value on success, or an error string when cortex-mcp
/// is not running / the fleet server is not yet listening.
#[tauri::command]
fn get_fleet_network_map() -> Result<serde_json::Value, String> {
    const FLEET_URL: &str = "http://127.0.0.1:47476/fleet/network-map";

    ureq::get(FLEET_URL)
        .call()
        .map_err(|e| match e {
            ureq::Error::Transport(t) => {
                format!("Fleet server unavailable (is cortex-mcp running?): {t}")
            }
            other => format!("Fleet request failed: {other}"),
        })?
        .into_json::<serde_json::Value>()
        .map_err(|e| format!("Failed to parse fleet response: {e}"))
}

/// Phase 103: Discover Fleet nodes via mDNS (_cortex-remote._tcp.local).
#[tauri::command]
fn discover_fleet_nodes(timeout_ms: Option<u64>) -> Result<Vec<DiscoveredFleetNodePayload>, String> {
    const SERVICE_TYPE: &str = "_cortex-remote._tcp.local.";

    let daemon = ServiceDaemon::new()
        .map_err(|e| format!("mDNS daemon init failed: {e}"))?;
    let receiver = daemon
        .browse(SERVICE_TYPE)
        .map_err(|e| format!("mDNS browse failed: {e}"))?;

    let timeout = Duration::from_millis(timeout_ms.unwrap_or(1800).clamp(400, 8000));
    let start = Instant::now();
    let mut discovered: HashMap<String, DiscoveredFleetNodePayload> = HashMap::new();

    while start.elapsed() < timeout {
        let remain = timeout.saturating_sub(start.elapsed());
        let poll = remain.min(Duration::from_millis(250));
        match receiver.recv_timeout(poll) {
            Ok(ServiceEvent::ServiceResolved(info)) => {
                let hostname = info.get_hostname().trim_end_matches('.').to_string();
                let instance_name = info.get_fullname().to_string();
                let os = info.get_property_val_str("os").map(|s| s.to_string());
                let arch = info.get_property_val_str("arch").map(|s| s.to_string());
                let version = info.get_property_val_str("version").map(|s| s.to_string());
                let username = info.get_property_val_str("user").map(|s| s.to_string());

                for addr in info.get_addresses() {
                    if addr.is_ipv4() {
                        let ip = addr.to_string();
                        discovered.insert(
                            ip.clone(),
                            DiscoveredFleetNodePayload {
                                instance_name: instance_name.clone(),
                                hostname: hostname.clone(),
                                ip_address: ip,
                                port: info.get_port(),
                                os: os.clone(),
                                arch: arch.clone(),
                                version: version.clone(),
                                username: username.clone(),
                            },
                        );
                    }
                }
            }
            Ok(ServiceEvent::SearchStopped(_)) => break,
            Ok(_) => {}
            Err(_) => {
                // Timeout and transient receiver states are normal during
                // browse windows; keep polling until deadline.
            }
        }
    }

    let _ = daemon.stop_browse(SERVICE_TYPE);
    let _ = daemon.shutdown();

    let mut rows: Vec<DiscoveredFleetNodePayload> = discovered.into_values().collect();
    rows.sort_by(|a, b| a.hostname.cmp(&b.hostname).then(a.ip_address.cmp(&b.ip_address)));
    Ok(rows)
}

/// Phase 101: Fetch the last N log lines from a Fleet Vault node.
///
/// Calls `POST http://127.0.0.1:47476/fleet/get-logs` with `{ node_name, lines }`.
#[tauri::command]
fn get_fleet_node_logs(
    node_name: String,
    lines: Option<u64>,
) -> Result<serde_json::Value, String> {
    const LOGS_URL: &str = "http://127.0.0.1:47476/fleet/get-logs";

    ureq::post(LOGS_URL)
        .set("Content-Type", "application/json")
        .send_json(serde_json::json!({
            "node_name": node_name,
            "lines": lines.unwrap_or(100),
        }))
        .map_err(|e| match e {
            ureq::Error::Transport(t) => {
                format!("Fleet server unavailable (is cortex-mcp running?): {t}")
            }
            ureq::Error::Status(code, response) => {
                let body = response.into_string().unwrap_or_default();
                format!("get-logs failed ({code}): {body}")
            }
        })?
        .into_json::<serde_json::Value>()
        .map_err(|e| format!("Failed to parse get-logs response: {e}"))
}

/// Force-kill all tracked long-running jobs in cortex-mcp.
///
/// Calls `cortex-mcp job kill-all` and returns command stdout/stderr for UI feedback.
#[tauri::command]
fn force_kill_all_jobs(node_name: Option<String>) -> Result<serde_json::Value, String> {
    let mcp_path = resolve_cortex_mcp_command_path()?;
    let output = Command::new(&mcp_path)
        .arg("job")
        .arg("kill-all")
        .output()
        .map_err(|e| format!("Failed to run '{} job kill-all': {e}", mcp_path.display()))?;

    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let target = node_name.unwrap_or_else(|| "fleet".to_string());

    if output.status.success() {
        Ok(serde_json::json!({
            "ok": true,
            "target": target,
            "message": if stdout.is_empty() { "All jobs force-killed" } else { &stdout },
            "stderr": stderr,
        }))
    } else {
        Err(format!(
            "Force kill failed for target '{target}' (exit: {}). {}{}",
            output.status,
            if stdout.is_empty() { String::new() } else { format!("stdout: {stdout}. ") },
            if stderr.is_empty() { "".to_string() } else { format!("stderr: {stderr}") }
        ))
    }
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            None::<Vec<&'static str>>,
        ))
        .plugin(tauri_plugin_shell::init())
        // ── Register managed state ──────────────────────────────────────────
        .manage(AppState::new())
        // ── Tauri commands exposed to the React frontend ────────────────────
        .invoke_handler(tauri::generate_handler![
            get_memories,
            get_memory_entries,
            delete_memory_entry,
            get_chronos_checkpoints,
            get_topics,
            is_syncing,
            full_sync_codebase,
            list_syncable_codebases,
            list_journal_codebases,
            export_memories,
            import_memories,
            compile_rules,
            optimize_rule_to_json,
            get_rules_engine_state,
            set_rules_engine_state,
            get_project_map,
            get_memory_timeline,
            get_tool_stats,
            get_code_index_stats,
            search_code_symbols,
            export_system_bundle,
            import_system_bundle,
            list_agent_rules,
            create_agent_rule,
            update_agent_rule,
            delete_agent_rule,
            seed_multilingual_agent_rules,
            get_codebase_sync_snapshot,
            get_default_sync_rules,
            set_default_sync_rules,
            get_rules_bootstrap_settings,
            set_rules_bootstrap_settings,
            get_studio_settings,
            set_studio_settings,
            get_autostart_enabled,
            set_autostart_enabled,
            get_daemon_preflight_status,
            install_dependencies,
            reset_adapter_states,
            get_fleet_network_map,
            discover_fleet_nodes,
            get_artifacts,
            trigger_ota_update,
            trigger_fleet_multi_bootstrap,
            trigger_fleet_bootstrap,
            get_fleet_node_logs,
            force_kill_all_jobs,
        ])
        // ── Setup: tray icon + embedded daemon ──────────────────────────────
        .setup(|app| {
            // ── Initial tray menu ──────────────────────────────────────────
            let status_item =
                MenuItem::with_id(app, "status", "● Syncing", false, None::<&str>)?;
            let sep1 = PredefinedMenuItem::separator(app)?;
            let toggle_item =
                MenuItem::with_id(app, "toggle", "Pause Sync", true, None::<&str>)?;
            let search_item =
                MenuItem::with_id(app, "search", "Quick Search…", true, Some("CmdOrCtrl+K"))?;
            let open_item =
                MenuItem::with_id(app, "open", "Open Dashboard", true, None::<&str>)?;
            let sep2 = PredefinedMenuItem::separator(app)?;
            let quit_item =
                MenuItem::with_id(app, "quit", "Quit cortex-studio", true, None::<&str>)?;

            let menu = Menu::with_items(
                app,
                &[
                    &status_item,
                    &sep1,
                    &toggle_item,
                    &search_item,
                    &open_item,
                    &sep2,
                    &quit_item,
                ],
            )?;
            // ── Build tray icon ────────────────────────────────────────────
            // Use the bundled app icon so the tray matches tauri.conf and does
            // not fall back to the old placeholder purple square.
            let tray_icon = match app.default_window_icon() {
                Some(icon) => icon.clone(),
                None => {
                    static FALLBACK: &[u8] = &[200u8; 32 * 32 * 4];
                    tauri::image::Image::new(FALLBACK, 32, 32)
                }
            };

            TrayIconBuilder::with_id("main")
                .icon(tray_icon)
                .icon_as_template(false)
                .menu(&menu)
                .tooltip("cortex-studio — Syncing")
                // Left-click: toggle window visibility (macOS / Windows).
                // Menu appears on right-click (the default).
                .show_menu_on_left_click(false)
                // ── Menu event handler ─────────────────────────────────────
                .on_menu_event(move |app, event| match event.id.as_ref() {
                    "quit" => {
                        // Drop the DaemonHandle first — signals all watcher tasks to stop.
                        let state = app.state::<AppState>();
                        if let Ok(mut g) = state.daemon_handle.lock() {
                            drop(g.take());
                        }
                        eprintln!("[tray] Quit — exiting.");
                        app.exit(0);
                    }
                    "open" => show_main_window(app),
                    "toggle" => {
                        let state = app.state::<AppState>();
                        let was_running = state.sync_running.fetch_xor(true, Ordering::SeqCst);
                        let now_running = !was_running;
                        eprintln!(
                            "[tray] Sync {}.",
                            if now_running { "resumed" } else { "paused" }
                        );

                        // Update tooltip + rebuild menu to reflect new state.
                        if let Some(tray) = app.tray_by_id("main") {
                            let tooltip = if now_running {
                                "cortex-studio — Syncing"
                            } else {
                                "cortex-studio — Paused"
                            };
                            let _ = tray.set_tooltip(Some(tooltip));
                        }
                        let _ = rebuild_tray_menu(app, now_running);

                        // Future watcher integration can hook into this tray action.
                    }
                    "search" => {
                        // Bring the window up and pre-focus the search bar.
                        show_main_window(app);
                        // A later search command-palette hook can emit an event here.
                        // let _ = app.emit("search:focus", ());
                    }
                    _ => {}
                })
                // ── Tray icon event handler ────────────────────────────────
                // Left-click on the tray icon toggles window visibility.
                .on_tray_icon_event(move |tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        let app = tray.app_handle();
                        if let Some(win) = app.get_webview_window("main") {
                            match win.is_visible() {
                                Ok(true) => {
                                    let _ = win.hide();
                                }
                                _ => {
                                    let _ = win.show();
                                    let _ = win.set_focus();
                                }
                            }
                        }
                    }
                })
                .build(app)?;

            // ── Optional embedded sync daemon (disabled by default) ───────────
            // Set CORTEX_STUDIO_EMBED_SYNC=1 to enable embedded mode.
            if should_embed_sync_daemon() {
                let state = app.state::<AppState>();
                state.sync_running.store(true, Ordering::SeqCst);

                let handle2 = app.handle().clone();
                let sync_flag = state.sync_running.clone();
                tauri::async_runtime::spawn(async move {
                    match cortex_sync::start_daemon(
                        sync_flag,
                        Arc::new(cortex_sync::ModuleFlags::default()),
                    )
                    .await
                    {
                        Ok(dh) => {
                            let state = handle2.state::<AppState>();
                            let mut g = state.daemon_handle.lock().unwrap();
                            *g = Some(dh);
                            eprintln!("[cortex-sync] Daemon embedded and running.");
                        }
                        Err(e) => eprintln!("[cortex-sync] Daemon failed to start: {e}"),
                    }
                });
            } else {
                eprintln!("[cortex-studio] Embedded sync daemon disabled (set CORTEX_STUDIO_EMBED_SYNC=1 to enable).");
            }

            Ok(())
        })
        // ── Window events ────────────────────────────────────────────────────
        // Ghost Mode: intercept the close button so the window hides to the
        // tray instead of quitting the process.
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                // Prevent the default OS close (which would also drop the process
                // on platforms where the last window controls lifetime).
                api.prevent_close();
                let _ = window.hide();
                eprintln!("[window] Close intercepted — hidden to tray (Ghost Mode).");
            }
        })
        // ── Run ──────────────────────────────────────────────────────────────
        .run(tauri::generate_context!())
        .expect("cortex-studio: fatal error during startup");
}
