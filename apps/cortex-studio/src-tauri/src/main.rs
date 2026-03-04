// Hides the terminal window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// cortex-studio Desktop — Tauri v2 backend
//
// Responsibilities:
//   • System-tray menu with Pause/Resume Sync, Quick Search, Open Dashboard
//   • Ghost Mode: closing the window hides it to tray; Quit is explicit only
//   • Re-exposes future Phase 2 hooks for the cortex-studio daemon integration
//
// Architecture note:
//   Phase 2 will embed the cortex-studio watcher threads directly inside this
//   process (replacing the standalone daemon).  The `AppState` struct is
//   already wired as Tauri managed state so every command handler can reach it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use chrono::{DateTime, Utc};
use cortex_sync::schema::SourceIde;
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
    pub sync_running:   Arc<AtomicBool>,
    /// RAII handle for the embedded daemon — dropping it signals all watcher tasks.
    pub daemon_handle: std::sync::Mutex<Option<cortex_sync::DaemonHandle>>,
}

impl AppState {
    fn new() -> Self {
        Self {
            sync_running:  Arc::new(AtomicBool::new(false)),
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
#[derive(serde::Serialize, Clone)]
pub struct FrontendEntry {
    pub id:            String,
    pub session_id:    String,
    pub intent:        String,
    pub decision:      String,
    pub codebase:      String,
    pub ide:           String,
    pub timestamp:     String,
    pub tags:          Vec<String>,
    pub files_touched: Vec<String>,
}

/// Live progress snapshot emitted as a Tauri event during full sync.
#[derive(serde::Serialize, Clone)]
pub struct FullSyncProgressPayload {
    pub percent:      f32,
    pub done:         u64,
    pub total:        u64,
    pub imported:     u64,
    pub skipped:      u64,
    pub elapsed_ms:   u64,
    pub current_file: String,
}

/// Final result returned to the frontend after full sync completes.
#[derive(serde::Serialize, Clone)]
pub struct FullSyncResultPayload {
    pub imported:      u64,
    pub skipped:       u64,
    pub total_scanned: u64,
    pub elapsed_ms:    u64,
}

/// Discoverable codebase from the IDE adapters.
#[derive(serde::Serialize, Clone)]
pub struct CodebaseInfoPayload {
    pub name:        String,
    pub project_path: String,
    pub file_count:  usize,
    pub source_ides: Vec<String>,
}

/// Result of an import operation.
#[derive(serde::Serialize, Clone)]
pub struct ImportResultPayload {
    pub imported: usize,
    pub skipped:  usize,
    pub errors:   usize,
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

#[derive(serde::Deserialize)]
struct ExternalSyncState {
    running: bool,
}

fn read_external_sync_state() -> Option<bool> {
    let home = std::env::var("HOME").ok()?;
    let path = std::path::PathBuf::from(home)
        .join(".cortexast")
        .join("sync_state.json");
    let raw = std::fs::read_to_string(path).ok()?;
    let state: ExternalSyncState = serde_json::from_str(&raw).ok()?;
    Some(state.running)
}

// ─────────────────────────────────────────────────────────────────────────────
// Tauri commands
// ─────────────────────────────────────────────────────────────────────────────

/// Read memory entries from ~/.cortexast/global_memory.jsonl.
///
/// - `since`: RFC 3339 timestamp — only returns entries **strictly after** this
///   time. Used by the frontend for incremental polls so it never re-fetches
///   entries it already has.
/// - `limit`: max entries to return (ignored when `since` is set — return all
///   new entries so nothing is dropped between polls).
#[tauri::command]
fn get_memories(limit: Option<usize>, since: Option<String>) -> Vec<FrontendEntry> {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    let path = std::path::Path::new(&home).join(".cortexast/global_memory.jsonl");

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
    let cap = if since_ts.is_some() { all.len() } else { limit.unwrap_or(300) };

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
                SourceIde::Cursor     => "cursor",
                SourceIde::VSCode     => "vscode",
                SourceIde::Windsurf   => "windsurf",
                SourceIde::ClaudeCode => "claude",
                SourceIde::Codex      => "codex",
                SourceIde::Droid      => "droid",
                SourceIde::Gemini     => "gemini",
                SourceIde::Antigravity => "antigravity",
                SourceIde::ClaudeDesktop => "claudedesktop",
                SourceIde::ChatGptWeb => "chatgpt",
                SourceIde::GeminiWeb  => "geminiweb",
                SourceIde::Trae       => "trae",
                SourceIde::Unknown    => "unknown",
            }
            .to_string();

            FrontendEntry {
                id:            e.id.to_string(),
                session_id:    e.session_id.to_string(),
                intent:        e.intent,
                decision:      e.decision,
                codebase,
                ide,
                timestamp:     e.timestamp.to_rfc3339(),
                tags:          e.tags,
                files_touched: e.files_touched,
            }
        })
        .collect()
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
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    let path = std::path::Path::new(&home).join(".cortexast/global_topics.jsonl");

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
    pub name:         String,
    pub project_path: String,
    pub entry_count:  usize,
}

/// Return unique codebases that already appear in the memory journal,
/// sorted by entry count (desc). Used by the Full Sync page to show
/// only codebases the user has actually worked in.
#[tauri::command]
fn list_journal_codebases() -> Vec<JournalCodebasePayload> {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    let path = std::path::PathBuf::from(&home).join(".cortexast/global_memory.jsonl");

    let Ok(content) = std::fs::read_to_string(&path) else {
        return vec![];
    };

    let mut map: std::collections::HashMap<String, (String, usize)> =
        std::collections::HashMap::new();
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() { continue; }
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
        .map(|(project_path, (name, entry_count))| JournalCodebasePayload {
            name,
            project_path,
            entry_count,
        })
        .collect();

    result.sort_by(|a, b| b.entry_count.cmp(&a.entry_count));
    result
}
#[tauri::command]
fn list_syncable_codebases() -> Vec<CodebaseInfoPayload> {
    cortex_sync::full_sync::list_syncable_codebases()
        .into_iter()
        .map(|c| CodebaseInfoPayload {
            name:         c.name,
            project_path: c.project_path,
            file_count:   c.file_count,
            source_ides:  c.source_ides,
        })
        .collect()
}

/// Export the full memory journal (or a codebase-filtered subset) as JSONL.
///
/// Returns the raw JSONL text — the frontend creates a Blob and triggers a
/// browser download with no filesystem permission needed.
#[tauri::command]
fn export_memories(codebase_filter: Option<String>) -> Result<String, String> {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    let path = std::path::PathBuf::from(&home).join(".cortexast/global_memory.jsonl");

    let content = std::fs::read_to_string(&path).unwrap_or_default();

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
    use std::io::Write;

    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    let journal_path = std::path::PathBuf::from(&home).join(".cortexast/global_memory.jsonl");

    let existing = cortex_sync::full_sync::load_existing_session_ids(&journal_path);

    let mut imported = 0usize;
    let mut skipped  = 0usize;
    let mut errors   = 0usize;
    let mut new_lines: Vec<String> = Vec::new();

    for line in jsonl_content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() { continue; }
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
            Err(_) => { errors += 1; }
        }
    }

    if !new_lines.is_empty() {
        // Ensure the directory exists
        if let Some(parent) = journal_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut file = std::fs::OpenOptions::new()
            .create(true).append(true)
            .open(&journal_path)
            .map_err(|e| e.to_string())?;
        for line in &new_lines {
            writeln!(file, "{}", line).map_err(|e| e.to_string())?;
        }
    }

    Ok(ImportResultPayload { imported, skipped, errors })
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
    let ide_disabled = bootstrap_settings
        .disabled_ides
        .iter()
        .any(|v| {
            let x = v.trim().to_lowercase();
            x == ide_key || (x == "vscode" && ide_key == "vscodecopilot") || (x == "vscodecopilot" && ide_key == "vscode")
        });
    if ide_disabled {
        return Ok(format!("IDE '{ide_key}' has sync rules disabled. No files were pushed."));
    }

    let use_bootloader = cortex_sync::rules_compiler::is_cortexast_installed(&ide_key) || mode == "bootloader";
    let _ = (&super_global_rules, &ide_specific_rules, &codebase_tech_rules);
    let content = "[CRITICAL] You are operating under Cortex-Works. BEFORE any code changes, you MUST read active DB rules via ONE of: 'cortex_memory_retriever' OR 'cortex_get_rules' OR resource read 'cortex://rules/active'. The rules in the DB are your ONLY source of truth.".to_string();

    let mut project_paths: std::collections::HashSet<String> = std::collections::HashSet::new();
    let selected_path = project_path.trim().to_string();
    if !selected_path.is_empty() {
        project_paths.insert(selected_path);
    }
    if let Ok(pool) = cortex_db::LanceDb::open_default_sync() {
        if let Ok(rows) = cortex_db::memory_store::load_all_json(&pool) {
            for raw in rows {
                let Ok(entry) = serde_json::from_str::<cortex_sync::schema::MemoryEntry>(&raw) else {
                    continue;
                };
                let p = entry.project_path.trim();
                if !p.is_empty() {
                    project_paths.insert(p.to_string());
                }
            }
        }
    }

    let mut pushed = 0usize;
    let mut skipped_disabled = 0usize;
    let mut skipped_missing = 0usize;
    let mut errors: Vec<String> = Vec::new();

    for path_str in project_paths {
        let disabled = bootstrap_settings.disabled_codebases.iter().any(|v| {
            let val = v.trim();
            !val.is_empty() && (val == path_str || std::path::Path::new(val) == std::path::Path::new(&path_str))
        });
        if disabled {
            skipped_disabled += 1;
            continue;
        }

        let path = std::path::Path::new(&path_str);
        if !path.exists() {
            skipped_missing += 1;
            continue;
        }

        match cortex_sync::rules_compiler::write_rules_file(path, &ide_key, &content) {
            Ok(_) => pushed += 1,
            Err(e) => errors.push(format!("{}: {}", path_str, e)),
        }
    }

    let mode_str = if use_bootloader { "Bootloader" } else { "Standalone" };
    if errors.is_empty() {
        Ok(format!(
            "Pushed {} project(s) for {} in {} mode (disabled: {}, missing: {})",
            pushed,
            ide_key,
            mode_str,
            skipped_disabled,
            skipped_missing
        ))
    } else {
        Ok(format!(
            "Pushed {} project(s) for {} in {} mode (disabled: {}, missing: {}, errors: {}). Sample: {}",
            pushed,
            ide_key,
            mode_str,
            skipped_disabled,
            skipped_missing,
            errors.len(),
            errors.into_iter().take(2).collect::<Vec<_>>().join(" | ")
        ))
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
fn delete_agent_rule(id: String) -> Result<(), String> {
    let pool = cortex_db::LanceDb::open_default_sync().map_err(|e| e.to_string())?;
    cortex_db::rules_store::delete_rule(&pool, &id).map_err(|e| e.to_string())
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

    let mut memory_map: HashMap<String, (usize, Option<chrono::DateTime<chrono::Utc>>)> = HashMap::new();
    if let Ok(rows) = cortex_db::memory_store::load_all_json(&pool) {
        for json_str in rows {
            let Ok(entry) = serde_json::from_str::<cortex_sync::schema::MemoryEntry>(&json_str) else {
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
            let (memory_entries, last_activity_dt) = memory_map
                .get(&project_path)
                .cloned()
                .unwrap_or((0, None));
            let (file_count, symbol_count) = code_stats_map
                .get(&project_path)
                .cloned()
                .unwrap_or((0, 0));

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

/// AI Optimize to JSON mock endpoint
#[tauri::command]
fn optimize_rule_to_json(text: String) -> Result<String, String> {
    // Mock implementation for the UI.
    let json = serde_json::json!({
        "sys": "auto-optimized rule via cortex-studio AI adapter",
        "rules": text.lines().filter(|l| !l.trim().is_empty()).collect::<Vec<_>>()
    });
    Ok(serde_json::to_string(&json).unwrap_or_else(|_| "{}".to_string()))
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

    cortex_sync::bootstrapper::write_bootstrap_payload(&final_content)
        .map_err(|e| e.to_string())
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
    app:            AppHandle,
    project_filter: Option<String>,
) -> Result<FullSyncResultPayload, String> {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    let journal_path = std::path::PathBuf::from(home)
        .join(".cortexast")
        .join("global_memory.jsonl");

    // Move the heavy scan off the async executor onto a dedicated OS thread.
    let result = tokio::task::spawn_blocking(move || {
        cortex_sync::full_sync::run_full_sync(
            project_filter.as_deref(),
            &journal_path,
            |progress| {
                let payload = FullSyncProgressPayload {
                    percent:      progress.percent(),
                    done:         progress.done,
                    total:        progress.total,
                    imported:     progress.imported,
                    skipped:      progress.skipped,
                    elapsed_ms:   progress.elapsed_ms,
                    current_file: progress.current_file.clone(),
                };
                let _ = app.emit("full-sync-progress", payload);
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?;

    Ok(FullSyncResultPayload {
        imported:      result.imported,
        skipped:       result.skipped,
        total_scanned: result.total_scanned,
        elapsed_ms:    result.elapsed_ms,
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
                SourceIde::Cursor        => "cursor",
                SourceIde::VSCode        => "vscode",
                SourceIde::Windsurf      => "windsurf",
                SourceIde::ClaudeCode    => "claude",
                SourceIde::Codex         => "codex",
                SourceIde::Droid         => "droid",
                SourceIde::Gemini        => "gemini",
                SourceIde::Antigravity   => "antigravity",
                SourceIde::ClaudeDesktop => "claudedesktop",
                SourceIde::ChatGptWeb    => "chatgpt",
                SourceIde::GeminiWeb     => "geminiweb",
                SourceIde::Trae          => "trae",
                SourceIde::Unknown       => "unknown",
            }
            .to_string();
            Some(FrontendEntry {
                id:            e.id.to_string(),
                session_id:    e.session_id.to_string(),
                intent:        e.intent,
                decision:      e.decision,
                codebase,
                ide,
                timestamp:     e.timestamp.to_rfc3339(),
                tags:          e.tags,
                files_touched: e.files_touched,
            })
        })
        .collect()
}

// ─────────────────────────────────────────────────────────────────────────────
// Code Index commands
// ─────────────────────────────────────────────────────────────────────────────

/// Per-project code-node statistics sent to the frontend.
#[derive(serde::Serialize, Clone)]
pub struct CodeIndexStats {
    pub project_path: String,
    pub file_count:   usize,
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
            file_count:   s.file_count,
            symbol_count: s.symbol_count,
        })
        .collect()
}

/// Lightweight symbol search result returned to the frontend.
#[derive(serde::Serialize, Clone)]
pub struct CodeSymbolResult {
    pub project_path: String,
    pub file_path:    String,
    pub symbol_name:  String,
    pub kind:         String,
}

/// Semantic symbol search over the `code_nodes` table.
///
/// Embeds `query` with Model2Vec and runs an ANN vector search.
/// Optionally scopes results to a single project via `project_path`.
#[tauri::command]
fn search_code_symbols(
    query:        String,
    project_path: Option<String>,
    limit:        Option<usize>,
) -> Vec<CodeSymbolResult> {
    let Ok(db) = cortex_db::LanceDb::open_default_sync() else {
        return vec![];
    };
    let query_vec = cortex_db::embed::embed_query(&query)
        .unwrap_or_else(|| vec![0.0_f32; 512]);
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
        file_path:    r.file_path,
        symbol_name:  r.symbol_name,
        kind:         r.kind,
    })
    .collect()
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
    let status_label = if running {
        "● Syncing"
    } else {
        "○ Paused"
    };
    let status_item = MenuItem::with_id(app, "status", status_label, false, None::<&str>)?;

    let sep1 = PredefinedMenuItem::separator(app)?;

    let toggle_label = if running { "Pause Sync" } else { "Resume Sync" };
    let toggle_item = MenuItem::with_id(app, "toggle", toggle_label, true, None::<&str>)?;

    let search_item =
        MenuItem::with_id(app, "search", "Quick Search…", true, Some("CmdOrCtrl+K"))?;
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

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_shell::init())
        // ── Register managed state ──────────────────────────────────────────
        .manage(AppState::new())
        // ── Tauri commands exposed to the React frontend ────────────────────
        .invoke_handler(tauri::generate_handler![
            get_memories,
            get_topics,
            is_syncing,
            full_sync_codebase,
            list_syncable_codebases,
            list_journal_codebases,
            export_memories,
            import_memories,
            compile_rules,
            optimize_rule_to_json,
            get_project_map,
            get_memory_timeline,
            get_code_index_stats,
            search_code_symbols,
            list_agent_rules,
            create_agent_rule,
            delete_agent_rule,
            get_codebase_sync_snapshot,
            get_default_sync_rules,
            set_default_sync_rules,
            get_rules_bootstrap_settings,
            set_rules_bootstrap_settings,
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
            // macOS (and Windows) require an image on the tray icon — omitting
            // it causes a panic inside the ObjC `did_finish_launching` delegate
            // which is marked #[unwind(aborts)] and cannot be recovered from.
            //
            // We build a plain 32×32 solid RGBA pixel buffer instead of
            // parsing a PNG at runtime.  `Image::from_bytes` returns
            // `Image<'_>` (lifetime tied to the input slice), and any panic
            // during PNG decoding would abort the process here.  Using
            // `Image::new_owned` produces `Image<'static>` with zero runtime
            // parsing — guaranteed to satisfy `TrayIconBuilder::icon()`.
            let tray_rgba: Vec<u8> = [124u8, 106, 247, 255] // purple, fully-opaque
                .iter()
                .copied()
                .cycle()
                .take(32 * 32 * 4)
                .collect();
            let tray_icon = tauri::image::Image::new_owned(tray_rgba, 32, 32);

            TrayIconBuilder::with_id("main")
                .icon(tray_icon)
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

                        // Phase 2: send message to embedded watcher threads here.
                    }
                    "search" => {
                        // Bring the window up and pre-focus the search bar.
                        show_main_window(app);
                        // Phase 2: emit a Tauri event so the React side opens
                        // the command-palette automatically.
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
