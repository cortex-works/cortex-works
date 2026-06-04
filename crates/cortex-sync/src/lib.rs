//! cortex-sync daemon — library interface.
//!
//! Exposes [`start_daemon`] for embedding inside the Tauri desktop application
//! and [`run_daemon`] for the standalone headless binary.
//!
//! Architecture (Single Binary Merge):
//! ```text
//! Tauri setup hook
//!   └─ tauri::async_runtime::spawn(async { start_daemon(sync_flag).await })
//!         ├─ CursorWatcher    (tokio::spawn)
//!         ├─ ClaudeWatcher    (tokio::task::spawn_blocking)
//!         ├─ VSCodeCopilotWatcher (tokio::task::spawn_blocking)
//!         ├─ WindsurfWatcher  (tokio::task::spawn_blocking)
//!         ├─ CodexWatcher     (tokio::task::spawn_blocking)
//!         ├─ DroidWatcher     (tokio::task::spawn_blocking)
//!         ├─ GeminiWatcher    (tokio::task::spawn_blocking)
//!         ├─ AntigravityWatcher (tokio::task::spawn_blocking)
//!         ├─ Axum dashboard   (tokio::spawn → 127.0.0.1:47474)
//!         └─ event-loop task  (adapter_rx → JournalWriter)
//! ```

pub mod adapters;
pub mod api;
pub mod bootstrapper;
pub mod config;
pub mod db_util;
pub mod events;
pub mod fleet_binary_provider;
pub mod full_sync;
pub mod garbage_collector;
pub mod indexer;
pub mod keyring_store;
pub mod platform;
pub mod project_api;
pub mod project_schema;
pub mod rag;
pub mod rules_compiler;
pub mod schema;
pub mod settings_sync;
pub mod storage_client;
pub mod writer;

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use chrono::Utc;
use uuid::Uuid;

use adapters::AdapterEvent;
use adapters::antigravity::AntigravityWatcher;
use adapters::claude_code::ClaudeWatcher;
use adapters::codex_cli::CodexWatcher;
use adapters::cursor_cli::{CursorGlobalWatcher, CursorWatcher};
use adapters::droid_cli::DroidWatcher;
use adapters::gemini_cli::GeminiWatcher;
use adapters::trae::TraeWatcher;
use adapters::vscode_copilot::VSCodeCopilotWatcher;
use adapters::windsurf::WindsurfWatcher;
use writer::{JournalWriter, WriterConfig, default_output_path};

// ─────────────────────────────────────────────────────────────────────────────
// Path helpers (re-exported so the binary's main.rs is trivial)
// ─────────────────────────────────────────────────────────────────────────────

/// Resolve the output journal path from `CORTEXSYNC_OUTPUT_PATH` env var,
/// falling back to `~/.cortexast/global_memory.jsonl`.
pub fn resolve_output_path() -> PathBuf {
    std::env::var("CORTEXSYNC_OUTPUT_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|_| default_output_path())
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| haystack.contains(needle))
}

fn merge_auto_tags(event: &AdapterEvent) -> Vec<String> {
    let mut tags = Vec::new();
    let mut seen = HashSet::new();

    let mut push_tag = |tag: &str| {
        let normalized = tag.trim().to_lowercase();
        if normalized.is_empty() {
            return;
        }
        if seen.insert(normalized.clone()) {
            tags.push(normalized);
        }
    };

    for tag in &event.tags {
        push_tag(tag);
    }

    let text = format!(
        "{} {}",
        event.intent.to_lowercase(),
        event.decision.to_lowercase()
    );
    let files_joined = event.files_touched.join(" ").to_lowercase();

    if contains_any(
        &text,
        &[
            "bug",
            "fix",
            "error",
            "panic",
            "crash",
            "hotfix",
            "regression",
        ],
    ) {
        push_tag("bugfix");
    }

    if contains_any(
        &text,
        &["refactor", "cleanup", "simplify", "restructure", "rewrite"],
    ) {
        push_tag("refactor");
    }

    if contains_any(
        &text,
        &[
            "test",
            "assert",
            "unit test",
            "integration test",
            "cargo test",
            "pytest",
        ],
    ) || contains_any(&files_joined, &["test", "spec"])
    {
        push_tag("test");
    }

    if contains_any(
        &text,
        &["api", "endpoint", "route", "handler", "grpc", "http"],
    ) {
        push_tag("api");
    }

    if contains_any(
        &text,
        &[
            "ui",
            "ux",
            "component",
            "layout",
            "css",
            "style",
            "frontend",
        ],
    ) || contains_any(&files_joined, &[".tsx", ".jsx", ".css", ".html"])
    {
        push_tag("ui");
    }

    if contains_any(
        &text,
        &["docs", "documentation", "readme", "changelog", "comment"],
    ) || contains_any(&files_joined, &["readme", "changelog", "/docs/"])
    {
        push_tag("docs");
    }

    if contains_any(
        &text,
        &["database", "sql", "schema", "migration", "index", "query"],
    ) || contains_any(&files_joined, &[".sql", "migration", "schema"])
    {
        push_tag("db");
    }

    if contains_any(
        &text,
        &[
            "performance",
            "optimize",
            "latency",
            "throughput",
            "benchmark",
        ],
    ) {
        push_tag("perf");
    }

    tags
}

// ─────────────────────────────────────────────────────────────────────────────
// DaemonHandle — RAII guard for the live daemon
// ─────────────────────────────────────────────────────────────────────────────

/// Owns the shutdown channel.  Dropping this signals all watcher tasks to stop.
/// In the Tauri app, store it in [`tauri::State`] so it lives for the full
/// app lifetime and is dropped when Tauri exits.
pub struct DaemonHandle {
    pub shutdown_tx: tokio::sync::watch::Sender<bool>,
}

impl Drop for DaemonHandle {
    fn drop(&mut self) {
        let _ = self.shutdown_tx.send(true);
        tracing::info!("[cortex_sync] DaemonHandle dropped — watchers stopping.");
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// ModuleFlags — per-adapter enable/disable flags
// ─────────────────────────────────────────────────────────────────────────────

/// Per-adapter on/off flags.
///
/// Each field corresponds to one (or more) source adapters sharing the same
/// [`schema::SourceIde`] variant.  Set a field to `false` to silently drop all
/// incoming events from that adapter without stopping the watcher itself.
///
/// The struct is `Arc`-wrapped by callers so the same instance can be shared
/// between the Tauri tray event-handler (main thread) and the async event-loop
/// task (Tokio worker pool) without any locking — `AtomicBool` provides the
/// necessary interior mutability.
pub struct ModuleFlags {
    pub cursor: AtomicBool,         // SourceIde::Cursor
    pub claude_code: AtomicBool,    // SourceIde::ClaudeCode
    pub vscode: AtomicBool,         // SourceIde::VSCode  (Copilot)
    pub windsurf: AtomicBool,       // SourceIde::Windsurf
    pub codex: AtomicBool,          // SourceIde::Codex
    pub droid: AtomicBool,          // SourceIde::Droid
    pub gemini: AtomicBool,         // SourceIde::Gemini
    pub trae: AtomicBool,           // SourceIde::Trae
    pub antigravity: AtomicBool,    // SourceIde::Antigravity
    pub claude_desktop: AtomicBool, // SourceIde::ClaudeDesktop
    /// When `false`, adapter events are dropped before being written to the
    /// journal / vector DB (memory history is not recorded).
    pub sync_history: AtomicBool,
    /// When `false`, the bootstrapper skips writing IDE rule files for any
    /// project that is opened.
    pub sync_rules: AtomicBool,
}

impl ModuleFlags {
    /// Return `true` if the given source's flag is currently enabled.
    #[inline]
    pub fn is_enabled(&self, source: &schema::SourceIde) -> bool {
        use schema::SourceIde::*;
        match source {
            Cursor => self.cursor.load(Ordering::Relaxed),
            ClaudeCode => self.claude_code.load(Ordering::Relaxed),
            VSCode => self.vscode.load(Ordering::Relaxed),
            Windsurf => self.windsurf.load(Ordering::Relaxed),
            Codex => self.codex.load(Ordering::Relaxed),
            Droid => self.droid.load(Ordering::Relaxed),
            Gemini => self.gemini.load(Ordering::Relaxed),
            Trae => self.trae.load(Ordering::Relaxed),
            Antigravity => self.antigravity.load(Ordering::Relaxed),
            ClaudeDesktop => self.claude_desktop.load(Ordering::Relaxed),
            _ => true, // Unknown / web variants — always pass through
        }
    }
}

impl Default for ModuleFlags {
    fn default() -> Self {
        Self {
            cursor: AtomicBool::new(true),
            claude_code: AtomicBool::new(true),
            vscode: AtomicBool::new(true),
            windsurf: AtomicBool::new(true),
            codex: AtomicBool::new(true),
            droid: AtomicBool::new(true),
            gemini: AtomicBool::new(true),
            trae: AtomicBool::new(true),
            antigravity: AtomicBool::new(true),
            claude_desktop: AtomicBool::new(true),
            sync_history: AtomicBool::new(true),
            sync_rules: AtomicBool::new(true),
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Port-kill helper
// ─────────────────────────────────────────────────────────────────────────────

/// Kill whatever process is listening on `port` and wait up to 800 ms for the
/// OS to release the socket.  Called every time `start_daemon` runs so that
/// `cargo run` / process restart never fails with "port already in use".
///
/// Unix-only; no-op on Windows where `lsof` is unavailable.
#[cfg(unix)]
async fn kill_existing_on_port(port: u16) {
    use std::process::Command;

    let output = match Command::new("lsof")
        .args(["-ti", &format!("tcp:{port}")])
        .output()
    {
        Ok(o) => o,
        Err(_) => return, // lsof not available — skip silently
    };

    let pids: Vec<u32> = String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .filter_map(|s| s.parse().ok())
        .collect();

    if pids.is_empty() {
        return; // port is free
    }

    tracing::info!("[cortex_sync] Port {port} occupied by PID(s) {pids:?} — force-killing…");

    // SIGTERM first so the old instance can flush state.
    for &pid in &pids {
        unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
    }
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;

    // SIGKILL anything that survived.
    for &pid in &pids {
        unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
    }

    // Wait up to 500 ms for the OS to reclaim the port.
    let addr: std::net::SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
    for _ in 0..5 {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        if std::net::TcpListener::bind(addr).is_ok() {
            break; // port is free
        }
    }
    tracing::info!("[cortex_sync] Port {port} released.");
}

#[cfg(not(unix))]
async fn kill_existing_on_port(_port: u16) {} // no-op on Windows

// ─────────────────────────────────────────────────────────────────────────────
// start_daemon — non-blocking; used by the Tauri app
// ─────────────────────────────────────────────────────────────────────────────

/// Initialise and spawn all cortex-sync subsystems inside the **current Tokio
/// runtime** (Tauri's `async_runtime`) and return immediately.
///
/// `sync_running`: shared pause flag.  Set to `false` to discard watcher
/// events without writing them; set back to `true` to resume.
pub async fn start_daemon(
    sync_running: Arc<AtomicBool>,
    module_flags: Arc<ModuleFlags>,
) -> Result<DaemonHandle> {
    let output_path = resolve_output_path();
    let session_id = Uuid::new_v4();

    // Ensure cluster rules dir exists.
    let cluster_dir = config::cortexast_cluster_dir();
    std::fs::create_dir_all(&cluster_dir)
        .with_context(|| format!("Cannot create cluster dir: {}", cluster_dir.display()))?;

    tracing::info!("[cortex_sync] ═══════════════════════════════════════════");
    tracing::info!("[cortex_sync]  cortex-sync — Cortex Command Center");
    tracing::info!("[cortex_sync]  Schema    : v{}", schema::SCHEMA_VERSION);
    tracing::info!("[cortex_sync]  Session   : {session_id}");
    tracing::info!("[cortex_sync]  Journal   : {}", output_path.display());
    tracing::info!(
        "[cortex_sync]  Dashboard : http://127.0.0.1:{}",
        api::DASHBOARD_PORT
    );
    tracing::info!("[cortex_sync] ═══════════════════════════════════════════");

    // ── Journal writer ───────────────────────────────────────────────────────
    let writer_config = WriterConfig::new(&output_path);
    let writer = JournalWriter::open(&writer_config)
        .context("Failed to open journal writer")?
        .shared();

    // ── Adapter channel + shutdown watch ─────────────────────────────────────
    let (adapter_tx, adapter_rx) = tokio::sync::mpsc::channel::<AdapterEvent>(256);
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);

    // Find the true workspace root instead of just using the current directory.
    // This prevents the daemon from watching `desktop/src-tauri` when started via `bun run dev`.
    let mut cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let original_cwd = cwd.clone();
    let mut found_workspace_marker = false;
    loop {
        if cwd.join(".git").exists() || cwd.join(".cortexast.json").exists() {
            found_workspace_marker = true;
            break;
        }
        if !cwd.pop() {
            cwd = original_cwd;
            break;
        }
    }

    // ── Exclusive port ownership ─────────────────────────────────────────────
    // Always kill any stale process on our port before binding so that
    // `cargo run` / restart never fails with "port in use".
    kill_existing_on_port(api::DASHBOARD_PORT).await;

    let dashboard_listener = {
        let addr = format!("127.0.0.1:{}", api::DASHBOARD_PORT);
        tokio::net::TcpListener::bind(&addr)
            .await
            .with_context(|| {
                format!(
                    "Port {} still in use after kill attempt — manual cleanup required.",
                    api::DASHBOARD_PORT
                )
            })?
    };

    // ── Cursor watcher ───────────────────────────────────────────────────────
    match CursorWatcher::new(&cwd, adapter_tx.clone()) {
        Ok(w) => {
            let rx = shutdown_rx.clone();
            tokio::spawn(async move { w.run(rx).await });
            tracing::info!("[cortex_sync] CursorWatcher started for {}", cwd.display());
        }
        Err(e) => tracing::info!("[cortex_sync] CursorWatcher unavailable: {e}"),
    }

    // ── Cursor globalStorage watcher (composerData in state.vscdb) ───────────
    match CursorGlobalWatcher::new(adapter_tx.clone()) {
        Ok(w) => {
            let rx = shutdown_rx.clone();
            tokio::spawn(async move { w.run(rx).await });
            tracing::info!("[cortex_sync] CursorGlobalWatcher started");
        }
        Err(e) => tracing::info!("[cortex_sync] CursorGlobalWatcher unavailable: {e}"),
    }

    // ── Claude Code watcher ──────────────────────────────────────────────────
    match ClaudeWatcher::new(&cwd, adapter_tx.clone()) {
        Ok(w) => {
            let rx = shutdown_rx.clone();
            tokio::task::spawn_blocking(move || w.run_blocking(rx));
            tracing::info!("[cortex_sync] ClaudeWatcher started for {}", cwd.display());
        }
        Err(e) => tracing::info!("[cortex_sync] ClaudeWatcher unavailable: {e}"),
    }

    // ── VS Code Copilot watcher ──────────────────────────────────────────────
    match VSCodeCopilotWatcher::new(adapter_tx.clone()) {
        Ok(w) => {
            let rx = shutdown_rx.clone();
            tokio::task::spawn_blocking(move || w.run_blocking(rx));
            tracing::info!("[cortex_sync] VSCodeCopilotWatcher started");
        }
        Err(e) => tracing::info!("[cortex_sync] VSCodeCopilotWatcher unavailable: {e}"),
    }

    // ── Windsurf watcher ─────────────────────────────────────────────────────
    match WindsurfWatcher::new(adapter_tx.clone()) {
        Ok(w) => {
            let rx = shutdown_rx.clone();
            tokio::task::spawn_blocking(move || w.run_blocking(rx));
            tracing::info!("[cortex_sync] WindsurfWatcher started");
        }
        Err(e) => tracing::info!("[cortex_sync] WindsurfWatcher unavailable: {e}"),
    }

    // ── Trae watcher ─────────────────────────────────────────────────────────
    match TraeWatcher::new(adapter_tx.clone()) {
        Ok(w) => {
            let rx = shutdown_rx.clone();
            tokio::spawn(async move { w.run(rx).await });
            tracing::info!("[cortex_sync] TraeWatcher started");
        }
        Err(e) => tracing::info!("[cortex_sync] TraeWatcher unavailable: {e}"),
    }

    // ── Codex CLI watcher ────────────────────────────────────────────────────
    match CodexWatcher::new(adapter_tx.clone()) {
        Ok(w) => {
            let rx = shutdown_rx.clone();
            tokio::task::spawn_blocking(move || w.run_blocking(rx));
            tracing::info!("[cortex_sync] CodexWatcher started");
        }
        Err(e) => tracing::info!("[cortex_sync] CodexWatcher unavailable: {e}"),
    }

    // ── Droid CLI watcher ────────────────────────────────────────────────────
    match DroidWatcher::new(adapter_tx.clone()) {
        Ok(w) => {
            let rx = shutdown_rx.clone();
            tokio::task::spawn_blocking(move || w.run_blocking(rx));
            tracing::info!("[cortex_sync] DroidWatcher started");
        }
        Err(e) => tracing::info!("[cortex_sync] DroidWatcher unavailable: {e}"),
    }

    // ── Gemini CLI watcher ───────────────────────────────────────────────────
    match GeminiWatcher::new(adapter_tx.clone()) {
        Ok(w) => {
            let rx = shutdown_rx.clone();
            tokio::task::spawn_blocking(move || w.run_blocking(rx));
            tracing::info!("[cortex_sync] GeminiWatcher started");
        }
        Err(e) => tracing::info!("[cortex_sync] GeminiWatcher unavailable: {e}"),
    }

    // ── Antigravity watcher ──────────────────────────────────────────────────
    match AntigravityWatcher::new(adapter_tx.clone()) {
        Ok(w) => {
            let rx = shutdown_rx.clone();
            tokio::task::spawn_blocking(move || w.run_blocking(rx));
            tracing::info!("[cortex_sync] AntigravityWatcher started");
        }
        Err(e) => tracing::info!("[cortex_sync] AntigravityWatcher unavailable: {e}"),
    }

    // ── Axum dashboard ───────────────────────────────────────────────────────
    let (dashboard_state, _pause_flag) = api::AppState::new(output_path.clone(), writer.clone());

    // Wire SSE broadcast: every write_entry() call will push into this channel
    // so connected EventSource clients receive entries in real-time.
    if let Ok(mut w) = writer.lock() {
        w.set_broadcast(dashboard_state.broadcast_tx.clone());
    }

    let dashboard_shutdown = shutdown_rx.clone();
    tokio::spawn(async move {
        if let Err(e) = api::serve_on(dashboard_listener, dashboard_state, dashboard_shutdown).await
        {
            tracing::info!("[cortex_sync] Dashboard error: {e}");
        }
    });

    // ── Background code indexer ──────────────────────────────────────────────
    let indexer_handle: Option<indexer::IndexerHandle> = {
        tracing::info!("[cortex_sync] Code indexer started.");
        let handle = indexer::spawn_indexer(shutdown_rx.clone());
        if found_workspace_marker {
            let scan_path = cwd.to_string_lossy().to_string();
            let _ = handle
                .tx
                .try_send(indexer::IndexEvent::ScanProject(scan_path.clone()));
            tracing::info!("[cortex_sync] Queued initial full scan of {scan_path}");
        } else {
            tracing::info!(
                "[cortex_sync] Skipping initial full scan (no workspace marker found from cwd={})",
                cwd.display()
            );
        }
        Some(handle)
    };

    // ── OS file-delete watcher (Tombstone Protocol) ──────────────────────────
    // Lists all tracked projects and installs a notify watcher on each.
    // When a file is removed from disk the ghost code_nodes rows are purged
    // immediately via IndexEvent::FileDeleted — no re-index needed.
    if let Some(ref idx_handle) = indexer_handle {
        match indexer::list_indexed_project_paths() {
            Ok(projects) if !projects.is_empty() => {
                let idx_tx = idx_handle.tx.clone();
                let mut watch_rx = shutdown_rx.clone();
                tokio::task::spawn_blocking(move || {
                    use notify::{Config, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
                    let (ntx, nrx) = std::sync::mpsc::channel::<notify::Result<notify::Event>>();
                    let mut watcher = match RecommendedWatcher::new(ntx, Config::default()) {
                        Ok(w) => w,
                        Err(e) => {
                            tracing::info!("[cortex_sync] file-delete watcher init failed: {e}");
                            return;
                        }
                    };
                    for proj in &projects {
                        let _ = watcher.watch(std::path::Path::new(proj), RecursiveMode::Recursive);
                    }
                    tracing::info!(
                        "[cortex_sync] File-delete watcher active on {} project(s)",
                        projects.len()
                    );
                    loop {
                        if *watch_rx.borrow_and_update() {
                            break;
                        }
                        match nrx.recv_timeout(std::time::Duration::from_secs(1)) {
                            Ok(Ok(event)) => {
                                let is_tombstone = matches!(
                                    event.kind,
                                    EventKind::Remove(_)
                                        | EventKind::Modify(notify::event::ModifyKind::Name(_))
                                );
                                if is_tombstone {
                                    for path in &event.paths {
                                        if indexer::is_hard_excluded_path(path) {
                                            continue;
                                        }
                                        let file_str = path.to_string_lossy().to_string();
                                        if let Some(proj) = projects
                                            .iter()
                                            .find(|p| file_str.starts_with(p.as_str()))
                                        {
                                            let _ =
                                                idx_tx.try_send(indexer::IndexEvent::FileDeleted {
                                                    project_path: proj.clone(),
                                                    file_path: file_str,
                                                });
                                        }
                                    }
                                }
                            }
                            Ok(Err(e)) => {
                                tracing::debug!("[cortex_sync] watch event error: {e}");
                            }
                            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                            Err(_) => break,
                        }
                    }
                    tracing::info!("[cortex_sync] File-delete watcher stopped.");
                });
            }
            Ok(_) => {}
            Err(e) => tracing::info!("[cortex_sync] File-delete watcher: gRPC query failed: {e}"),
        }
    }

    // ── Adapter-event → journal receiver ────────────────────────────────────
    let writer_evt = writer;
    let sync_flag = sync_running;
    let mod_flags = module_flags;
    let studio_settings = config::load_studio_settings();
    let debounce_window = Duration::from_secs(studio_settings.debounce_seconds.clamp(1, 30));
    tokio::spawn(async move {
        let mut rx = adapter_rx;
        let mut recent_fingerprints: HashMap<u64, Instant> = HashMap::new();
        let mut last_prune_at = Instant::now();

        while let Some(evt) = rx.recv().await {
            // Honor the global pause / resume toggle from the tray.
            if !sync_flag.load(Ordering::Relaxed) {
                continue;
            }

            // Honor per-adapter module toggles from the tray.
            if !mod_flags.is_enabled(&evt.source) {
                continue;
            }

            // Honor the sync-history toggle from the tray.
            // When disabled, memory events are discarded and nothing is
            // written to the journal or vector DB.
            if !mod_flags.sync_history.load(Ordering::Relaxed) {
                continue;
            }

            // Whitelist filter: when tracked_codebases.json is non-empty, only
            // events whose project_path is in the list are persisted.  An empty
            // list means "accept everything" (default / opt-out mode).
            let tracked = api::read_tracked_codebases();
            if !tracked.is_empty() && !tracked.contains(&evt.project_path) {
                continue;
            }

            // Debounce duplicate adapter payloads. Some IDEs emit multiple
            // near-identical events for the same underlying file write.
            let now = Instant::now();
            if last_prune_at.elapsed() >= debounce_window.saturating_mul(4) {
                recent_fingerprints.retain(|_, ts| now.duration_since(*ts) <= debounce_window);
                last_prune_at = now;
            }

            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            format!("{:?}", evt.source).hash(&mut hasher);
            evt.session_id.hash(&mut hasher);
            evt.project_path.hash(&mut hasher);
            evt.intent.hash(&mut hasher);
            evt.decision.hash(&mut hasher);
            for file in &evt.files_touched {
                file.hash(&mut hasher);
            }
            let fingerprint = hasher.finish();

            if let Some(last_seen) = recent_fingerprints.get(&fingerprint) {
                if now.duration_since(*last_seen) < debounce_window {
                    tracing::debug!(
                        "[cortex_sync] dropped duplicate adapter event within {}s window",
                        debounce_window.as_secs()
                    );
                    continue;
                }
            }
            recent_fingerprints.insert(fingerprint, now);

            let entry_session_id = evt
                .session_id
                .parse::<Uuid>()
                .unwrap_or_else(|_| Uuid::new_v4());
            let merged_tags = merge_auto_tags(&evt);

            let entry = schema::MemoryEntry::new_with_timestamp(
                Utc::now(),
                entry_session_id,
                evt.source,
                evt.project_path,
                evt.intent.clone(),
                evt.decision,
                vec![],
                evt.files_touched,
                merged_tags,
                vec![],
            );

            match writer_evt.lock() {
                Ok(mut w) => {
                    if let Err(e) = w.write_entry(&entry) {
                        tracing::info!("[cortex_sync] write_entry failed: {e}");
                    } else if let Some(ref idx) = indexer_handle {
                        // Post a FileModified event for every touched file so
                        // the background indexer keeps `code_nodes` up to date.
                        for file in &entry.files_touched {
                            let _ = idx.tx.try_send(indexer::IndexEvent::FileModified {
                                project_path: entry.project_path.clone(),
                                file_path: file.clone(),
                            });
                        }
                    }
                }
                Err(_) => tracing::info!("[cortex_sync] writer mutex poisoned"),
            }
        }
    });

    // ── Temp-file garbage collector ────────────────────────────────────────
    // Sweeps ~/.cortex/tmp/ every 12 h, removing files older than 24 h.
    // Must run in *both* embedded (Tauri) and headless modes.
    let mut gc_shutdown_rx = shutdown_rx.clone();
    tokio::spawn(async move {
        let tmp_dir = garbage_collector::cortex_tmp_dir();
        loop {
            tokio::select! {
                // Wait one GC interval, then sweep.
                _ = tokio::time::sleep(garbage_collector::GC_INTERVAL) => {
                    garbage_collector::sweep_once(&tmp_dir);
                }
                // Stop cleanly when the daemon shuts down.
                changed = gc_shutdown_rx.changed() => {
                    if changed.is_err() || *gc_shutdown_rx.borrow() {
                        tracing::info!("[cortex_sync] GC stopped.");
                        break;
                    }
                }
            }
        }
    });

    tracing::info!(
        "[cortex_sync] Ready. POST to http://127.0.0.1:{}/api/remember",
        api::DASHBOARD_PORT
    );

    Ok(DaemonHandle { shutdown_tx })
}

// ─────────────────────────────────────────────────────────────────────────────
// run_daemon — blocking; used by the standalone binary only
// ─────────────────────────────────────────────────────────────────────────────

/// Starts the daemon and **blocks until Ctrl-C / SIGTERM is received**.
/// This is the entry point for the headless standalone binary (`cortex_sync`).
pub async fn run_daemon(sync_running: Arc<AtomicBool>) -> Result<()> {
    let handle = start_daemon(sync_running, Arc::new(ModuleFlags::default())).await?;

    // Wait for Ctrl-C *or* SIGTERM (sent by `kill <pid>` or system shutdown).
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut sigterm =
            signal(SignalKind::terminate()).context("Failed to install SIGTERM handler")?;
        tokio::select! {
            res = tokio::signal::ctrl_c() => {
                res.context("Failed to listen for Ctrl-C signal")?;
            }
            _ = sigterm.recv() => {}
        }
    }
    #[cfg(not(unix))]
    tokio::signal::ctrl_c()
        .await
        .context("Failed to listen for Ctrl-C signal")?;

    tracing::info!("\n[cortex_sync] Shutting down…");
    drop(handle); // sends shutdown signal to all watcher tasks

    // Grace period — give spawned tasks ~500 ms to reach their shutdown
    // branches and flush persisted state before the runtime is torn down.
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;

    tracing::info!("[cortex_sync] Done.");
    Ok(())
}
