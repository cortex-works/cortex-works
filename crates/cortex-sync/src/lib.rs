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
//!         └─ event-loop task  (adapter_rx → JournalWriter + Embedder)
//! ```

pub mod adapters;
pub mod api;
pub mod bootstrapper;
pub mod config;
pub mod embedder;
pub mod full_sync;
pub mod indexer;
pub mod rules_compiler;
pub mod schema;
pub mod settings_sync;
pub mod writer;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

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
use embedder::Embedder;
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
        eprintln!("[cortex_sync] DaemonHandle dropped — watchers stopping.");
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
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Port-kill helper
// ─────────────────────────────────────────────────────────────────────────────

/// Kill whatever process is listening on `port` (best-effort, Unix only).
/// Uses `lsof -ti tcp:<port>` to find PIDs, then sends SIGTERM followed by
/// SIGKILL if the process hasn't exited within 200 ms.
///
/// **Not called by `start_daemon` any more** — `cortex-mcp` uses the
/// Highlander pattern (leader election) instead of murdering the incumbent.
/// Kept here for operator / debugging use.
#[cfg(unix)]
#[allow(dead_code)]
fn kill_port(port: u16) {
    use std::process::Command;
    let output = match Command::new("lsof")
        .args(["-ti", &format!("tcp:{port}")])
        .output()
    {
        Ok(o) => o,
        Err(e) => {
            eprintln!("[cortex_sync] kill_port: lsof failed: {e}");
            return;
        }
    };
    let pids: Vec<u32> = String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .filter_map(|s| s.parse().ok())
        .collect();
    if pids.is_empty() {
        return;
    }
    eprintln!("[cortex_sync] kill_port: sending SIGTERM to PID(s): {pids:?}");
    for &pid in &pids {
        unsafe {
            libc::kill(pid as libc::pid_t, libc::SIGTERM);
        }
    }
    std::thread::sleep(std::time::Duration::from_millis(200));
    // Force-kill anything still alive.
    for &pid in &pids {
        unsafe {
            libc::kill(pid as libc::pid_t, libc::SIGKILL);
        }
    }
}

#[cfg(not(unix))]
fn kill_port(_port: u16) {} // no-op on Windows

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

    eprintln!("[cortex_sync] ═══════════════════════════════════════════");
    eprintln!("[cortex_sync]  cortex-sync — Cortex Command Center");
    eprintln!("[cortex_sync]  Schema    : v{}", schema::SCHEMA_VERSION);
    eprintln!("[cortex_sync]  Session   : {session_id}");
    eprintln!("[cortex_sync]  Journal   : {}", output_path.display());
    eprintln!(
        "[cortex_sync]  Dashboard : http://127.0.0.1:{}",
        api::DASHBOARD_PORT
    );
    eprintln!("[cortex_sync] ═══════════════════════════════════════════");

    // ── Journal writer ───────────────────────────────────────────────────────
    let writer_config = WriterConfig::new(&output_path);
    let writer = JournalWriter::open(&writer_config)
        .context("Failed to open journal writer")?
        .shared();

    // ── Embedding model (optional — graceful degradation) ────────────────────
    let model_id = Embedder::resolve_model_id();
    eprintln!("[cortex_sync] Loading embedding model '{model_id}' …");
    let embedder = match Embedder::load(&model_id) {
        Ok(emb) => {
            eprintln!("[cortex_sync] Model loaded — 512-dim vectors enabled.");
            Some(emb.shared())
        }
        Err(e) => {
            eprintln!("[cortex_sync] WARN: no model ({e}); running without vectors.");
            None
        }
    };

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

    // Proactive startup bootstrap for all codebases currently opened by IDEs.
    // This avoids waiting for chat/session events before rules files appear.
    for proj in adapters::vscode_copilot::list_workspace_project_paths() {
        bootstrapper::run_for_project_with_ide(std::path::Path::new(&proj), Some("vscode"));
    }
    for proj in adapters::windsurf::list_workspace_project_paths() {
        bootstrapper::run_for_project_with_ide(std::path::Path::new(&proj), Some("windsurf"));
    }

    // ── Database initialisation (before watchers) ──────────────────────────
    // Initialise DB early so bootstrap + watcher startup order is deterministic.
    let indexer_db = match cortex_db::LanceDb::open_default_sync() {
        Ok(db) => Some(db),
        Err(e) => {
            eprintln!("[cortex_sync] Code indexer unavailable (DB open failed): {e}");
            None
        }
    };

    // ── Exclusive port ownership ─────────────────────────────────────────────
    // Single attempt only — no killing.  If the port is already taken it means
    // another `cortex-mcp` / Tauri instance is the Highlander leader and owns
    // the daemon.  Callers that want the Highlander pattern should probe the
    // port *before* calling `start_daemon` and skip the call when it's active.
    let dashboard_listener = {
        let addr = format!("127.0.0.1:{}", api::DASHBOARD_PORT);
        tokio::net::TcpListener::bind(&addr)
            .await
            .with_context(|| format!(
                "Port {} already in use — another cortex-sync instance is the \"Leader\". \
                 This instance should run as a thin client (Highlander pattern).",
                api::DASHBOARD_PORT
            ))?
    };

    // ── Cursor watcher ───────────────────────────────────────────────────────
    match CursorWatcher::new(&cwd, adapter_tx.clone()) {
        Ok(w) => {
            let rx = shutdown_rx.clone();
            tokio::spawn(async move { w.run(rx).await });
            eprintln!("[cortex_sync] CursorWatcher started for {}", cwd.display());
        }
        Err(e) => eprintln!("[cortex_sync] CursorWatcher unavailable: {e}"),
    }

    // ── Cursor globalStorage watcher (composerData in state.vscdb) ───────────
    match CursorGlobalWatcher::new(adapter_tx.clone()) {
        Ok(w) => {
            let rx = shutdown_rx.clone();
            tokio::spawn(async move { w.run(rx).await });
            eprintln!("[cortex_sync] CursorGlobalWatcher started");
        }
        Err(e) => eprintln!("[cortex_sync] CursorGlobalWatcher unavailable: {e}"),
    }

    // ── Claude Code watcher ──────────────────────────────────────────────────
    match ClaudeWatcher::new(&cwd, adapter_tx.clone()) {
        Ok(w) => {
            let rx = shutdown_rx.clone();
            tokio::task::spawn_blocking(move || w.run_blocking(rx));
            eprintln!("[cortex_sync] ClaudeWatcher started for {}", cwd.display());
        }
        Err(e) => eprintln!("[cortex_sync] ClaudeWatcher unavailable: {e}"),
    }

    // ── VS Code Copilot watcher ──────────────────────────────────────────────
    match VSCodeCopilotWatcher::new(adapter_tx.clone()) {
        Ok(w) => {
            let rx = shutdown_rx.clone();
            tokio::task::spawn_blocking(move || w.run_blocking(rx));
            eprintln!("[cortex_sync] VSCodeCopilotWatcher started");
        }
        Err(e) => eprintln!("[cortex_sync] VSCodeCopilotWatcher unavailable: {e}"),
    }

    // ── Windsurf watcher ─────────────────────────────────────────────────────
    match WindsurfWatcher::new(adapter_tx.clone()) {
        Ok(w) => {
            let rx = shutdown_rx.clone();
            tokio::task::spawn_blocking(move || w.run_blocking(rx));
            eprintln!("[cortex_sync] WindsurfWatcher started");
        }
        Err(e) => eprintln!("[cortex_sync] WindsurfWatcher unavailable: {e}"),
    }

    // ── Trae watcher ─────────────────────────────────────────────────────────
    match TraeWatcher::new(adapter_tx.clone()) {
        Ok(w) => {
            let rx = shutdown_rx.clone();
            tokio::spawn(async move { w.run(rx).await });
            eprintln!("[cortex_sync] TraeWatcher started");
        }
        Err(e) => eprintln!("[cortex_sync] TraeWatcher unavailable: {e}"),
    }

    // ── Codex CLI watcher ────────────────────────────────────────────────────
    match CodexWatcher::new(adapter_tx.clone()) {
        Ok(w) => {
            let rx = shutdown_rx.clone();
            tokio::task::spawn_blocking(move || w.run_blocking(rx));
            eprintln!("[cortex_sync] CodexWatcher started");
        }
        Err(e) => eprintln!("[cortex_sync] CodexWatcher unavailable: {e}"),
    }

    // ── Droid CLI watcher ────────────────────────────────────────────────────
    match DroidWatcher::new(adapter_tx.clone()) {
        Ok(w) => {
            let rx = shutdown_rx.clone();
            tokio::task::spawn_blocking(move || w.run_blocking(rx));
            eprintln!("[cortex_sync] DroidWatcher started");
        }
        Err(e) => eprintln!("[cortex_sync] DroidWatcher unavailable: {e}"),
    }

    // ── Gemini CLI watcher ───────────────────────────────────────────────────
    match GeminiWatcher::new(adapter_tx.clone()) {
        Ok(w) => {
            let rx = shutdown_rx.clone();
            tokio::task::spawn_blocking(move || w.run_blocking(rx));
            eprintln!("[cortex_sync] GeminiWatcher started");
        }
        Err(e) => eprintln!("[cortex_sync] GeminiWatcher unavailable: {e}"),
    }

    // ── Antigravity watcher ──────────────────────────────────────────────────
    match AntigravityWatcher::new(adapter_tx.clone()) {
        Ok(w) => {
            let rx = shutdown_rx.clone();
            tokio::task::spawn_blocking(move || w.run_blocking(rx));
            eprintln!("[cortex_sync] AntigravityWatcher started");
        }
        Err(e) => eprintln!("[cortex_sync] AntigravityWatcher unavailable: {e}"),
    }

    // ── Axum dashboard ───────────────────────────────────────────────────────
    let (dashboard_state, _pause_flag) =
        api::AppState::new(output_path.clone(), writer.clone(), embedder.clone());

    // Wire SSE broadcast: every write_entry() call will push into this channel
    // so connected EventSource clients receive entries in real-time.
    if let Ok(mut w) = writer.lock() {
        w.set_broadcast(dashboard_state.broadcast_tx.clone());
    }

    let dashboard_shutdown = shutdown_rx.clone();
    tokio::spawn(async move {
        if let Err(e) = api::serve_on(dashboard_listener, dashboard_state, dashboard_shutdown).await {
            eprintln!("[cortex_sync] Dashboard error: {e}");
        }
    });

    // ── Background code indexer ──────────────────────────────────────────────
    // Opens its own LanceDB connection so it never contends with the journal
    // writer.  Soft-fail: if the DB can't be opened the daemon still works,
    // just without code-symbol indexing.
    let indexer_handle: Option<indexer::IndexerHandle> =
        match indexer_db {
            Some(idx_db) => {
                eprintln!("[cortex_sync] Code indexer started.");
                let handle = indexer::spawn_indexer(idx_db, shutdown_rx.clone());
                // Trigger an immediate full scan of the discovered workspace
                // root so the LanceDB `code_nodes` table is populated on first
                // boot without waiting for individual file-touch events.
                if found_workspace_marker {
                    let scan_path = cwd.to_string_lossy().to_string();
                    let _ = handle.tx.try_send(indexer::IndexEvent::ScanProject(scan_path.clone()));
                    eprintln!("[cortex_sync] Queued initial full scan of {scan_path}");
                } else {
                    eprintln!(
                        "[cortex_sync] Skipping initial full scan (no workspace marker found from cwd={})",
                        cwd.display()
                    );
                }
                Some(handle)
            }
            None => None,
        };

    // ── OS file-delete watcher (Tombstone Protocol) ──────────────────────────
    // Lists all tracked projects and installs a notify watcher on each.
    // When a file is removed from disk the ghost code_nodes rows are purged
    // immediately via IndexEvent::FileDeleted — no re-index needed.
    if let Some(ref idx_handle) = indexer_handle {
        match cortex_db::LanceDb::open_default_sync() {
            Ok(watcher_db) => {
                let projects = cortex_db::project_store::list_paths(&watcher_db)
                    .unwrap_or_default();
                // Bootstrap rules for every already-tracked project so that
                // projects never scanned in this session still get the
                // directives injected.
                for proj in &projects {
                    bootstrapper::run_for_project(std::path::Path::new(proj));
                }
                if !projects.is_empty() {
                    let idx_tx         = idx_handle.tx.clone();
                    let mut watch_rx   = shutdown_rx.clone();
                    tokio::task::spawn_blocking(move || {
                        use notify::{Config, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
                        let (ntx, nrx) = std::sync::mpsc::channel::<notify::Result<notify::Event>>();
                        let mut watcher = match RecommendedWatcher::new(ntx, Config::default()) {
                            Ok(w) => w,
                            Err(e) => {
                                eprintln!("[cortex_sync] file-delete watcher init failed: {e}");
                                return;
                            }
                        };
                        for proj in &projects {
                            let _ = watcher.watch(
                                std::path::Path::new(proj),
                                RecursiveMode::Recursive,
                            );
                        }
                        eprintln!(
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
                                            | EventKind::Modify(
                                                notify::event::ModifyKind::Name(_)
                                            )
                                    );
                                    if is_tombstone {
                                        for path in &event.paths {
                                            // Skip build artefact dirs — never
                                            // tombstone anything inside target/,
                                            // node_modules/, .git/, dist/, etc.
                                            if indexer::is_hard_excluded_path(path) {
                                                continue;
                                            }
                                            let file_str = path.to_string_lossy().to_string();
                                            // Map file → owning project by prefix.
                                            if let Some(proj) = projects.iter().find(|p| {
                                                file_str.starts_with(p.as_str())
                                            }) {
                                                let _ = idx_tx.try_send(
                                                    indexer::IndexEvent::FileDeleted {
                                                        project_path: proj.clone(),
                                                        file_path:    file_str,
                                                    },
                                                );
                                            }
                                        }
                                    }
                                }
                                Ok(Err(e)) => {
                                    tracing::debug!("[cortex_sync] watch event error: {e}");
                                }
                                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                                Err(_) => break, // channel closed
                            }
                        }
                        tracing::info!("[cortex_sync] File-delete watcher stopped.");
                    });
                }
            }
            Err(e) => eprintln!(
                "[cortex_sync] File-delete watcher: DB open failed: {e}"
            ),
        }
    }

    // ── Adapter-event → journal receiver ────────────────────────────────────
    let writer_evt = writer;
    let embedder_evt = embedder;
    let sync_flag = sync_running;
    let mod_flags = module_flags;
    tokio::spawn(async move {
        let mut rx = adapter_rx;
        while let Some(evt) = rx.recv().await {
            let ide_key = match &evt.source {
                schema::SourceIde::Cursor => Some("cursor"),
                schema::SourceIde::VSCode => Some("vscode"),
                schema::SourceIde::Windsurf => Some("windsurf"),
                schema::SourceIde::ClaudeCode => Some("claudecode"),
                schema::SourceIde::Codex => Some("codex"),
                schema::SourceIde::Droid => Some("droid"),
                schema::SourceIde::Gemini => Some("gemini"),
                schema::SourceIde::Trae => Some("trae"),
                schema::SourceIde::Antigravity => Some("antigravity"),
                _ => None,
            };
            bootstrapper::run_for_project_with_ide(
                std::path::Path::new(&evt.project_path),
                ide_key,
            );

            // Honor the global pause / resume toggle from the tray.
            if !sync_flag.load(Ordering::Relaxed) {
                continue;
            }

            // Honor per-adapter module toggles from the tray.
            if !mod_flags.is_enabled(&evt.source) {
                continue;
            }

            // Whitelist filter: when tracked_codebases.json is non-empty, only
            // events whose project_path is in the list are persisted.  An empty
            // list means "accept everything" (default / opt-out mode).
            let tracked = api::read_tracked_codebases();
            if !tracked.is_empty() && !tracked.contains(&evt.project_path) {
                continue;
            }

            let entry_session_id = evt
                .session_id
                .parse::<Uuid>()
                .unwrap_or_else(|_| Uuid::new_v4());

            let mut entry = schema::MemoryEntry::new_with_timestamp(
                Utc::now(),
                entry_session_id,
                evt.source,
                evt.project_path,
                evt.intent.clone(),
                evt.decision,
                vec![],
                evt.files_touched,
                evt.tags,
                vec![],
            );

            if let Some(ref emb) = embedder_evt {
                // model2vec has a fixed context window.  Protect it by capping
                // the embed input to 500 chars — the *stored* entry.intent is
                // always the full lossless text written above.
                let embed_input = schema::truncate_str(&evt.intent, 500);
                entry.vector = Some(emb.embed(&embed_input));
            }

            match writer_evt.lock() {
                Ok(mut w) => {
                    if let Err(e) = w.write_entry(&entry) {
                        eprintln!("[cortex_sync] write_entry failed: {e}");
                    } else if let Some(ref idx) = indexer_handle {
                        // Post a FileModified event for every touched file so
                        // the background indexer keeps `code_nodes` up to date.
                        for file in &entry.files_touched {
                            let _ = idx.tx.try_send(indexer::IndexEvent::FileModified {
                                project_path: entry.project_path.clone(),
                                file_path:    file.clone(),
                            });
                        }
                    }
                }
                Err(_) => eprintln!("[cortex_sync] writer mutex poisoned"),
            }
        }
    });

    eprintln!(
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

    eprintln!("\n[cortex_sync] Shutting down…");
    drop(handle); // sends shutdown signal to all watcher tasks

    // Grace period — give spawned tasks ~500 ms to reach their shutdown
    // branches and flush persisted state before the runtime is torn down.
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;

    eprintln!("[cortex_sync] Done.");
    Ok(())
}
