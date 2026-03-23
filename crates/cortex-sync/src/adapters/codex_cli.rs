//! # Codex CLI Adapter
//!
//! Extracts chat sessions from Codex CLI.
//!
//! ## Path scheme
//!
//! ```text
//! ~/.codex/sessions/YYYY/MM/DD/
//!   └── <session-id>.jsonl
//! ```

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use super::AdapterEvent;
use crate::schema::SourceIde;

#[derive(Serialize, Deserialize, Clone, Default)]
struct SessionState {
    last_size: u64,
    last_offset: u64,
    session_id: String,
    current_intent: String,
    current_decision: String,
    committed_hash: String,
    #[serde(skip)]
    pending: Option<PendingEvent>,
}

#[derive(Clone)]
struct PendingEvent {
    hash: String,
    event: AdapterEvent,
    first_seen: Instant,
}

fn state_path() -> PathBuf {
    crate::config::prefer_primary_or_legacy_path(
        crate::config::cortexast_dir().join("state").join("codex_state.json"),
        crate::config::legacy_cortexast_dir().join("state").join("codex_state.json"),
    )
}

fn load_state() -> HashMap<String, SessionState> {
    let path = state_path();
    if let Ok(data) = fs::read_to_string(&path) {
        if let Ok(state) = serde_json::from_str(&data) {
            return state;
        }
    }
    HashMap::new()
}

fn save_state(state: &HashMap<String, SessionState>) {
    let path = state_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(data) = serde_json::to_string_pretty(state) {
        let _ = fs::write(path, data);
    }
}

pub struct CodexWatcher {
    storage_root: PathBuf,
    tx: mpsc::Sender<AdapterEvent>,
    session_states: HashMap<String, SessionState>,
}

impl CodexWatcher {
    pub fn new(tx: mpsc::Sender<AdapterEvent>) -> Result<Self> {
        let home = dirs::home_dir().context("cannot resolve $HOME")?;
        let storage_root = home.join(".codex").join("sessions");
        Ok(Self {
            storage_root,
            tx,
            session_states: load_state(),
        })
    }

    fn is_codex_jsonl(&self, path: &Path) -> bool {
        path.extension().and_then(|s| s.to_str()) == Some("jsonl")
    }

    pub fn run_blocking(mut self, shutdown_rx: tokio::sync::watch::Receiver<bool>) {
        if !self.storage_root.exists() {
            return;
        }
        tracing::info!("[codex_cli] Active — OS events only (kqueue/inotify). Zero CPU between writes.");

        let (notify_tx, notify_rx) = std::sync::mpsc::channel();
        let mut watcher = match RecommendedWatcher::new(
            notify_tx,
            notify::Config::default().with_poll_interval(Duration::from_secs(2)),
        ) {
            Ok(w) => w,
            Err(e) => {
                tracing::error!("[codex_cli] cannot create watcher: {e}");
                return;
            }
        };

        if let Err(e) = watcher.watch(&self.storage_root, RecursiveMode::Recursive) {
            tracing::info!(
                "[codex_cli] cannot watch {}: {e}",
                self.storage_root.display()
            );
            return;
        }

        loop {
            if *shutdown_rx.borrow() {
                tracing::info!("[codex_cli] Shutdown — saving state.");
                save_state(&self.session_states);
                break;
            }

            match notify_rx.recv_timeout(Duration::from_secs(1)) {
                Ok(Ok(event)) => match event.kind {
                    EventKind::Modify(_) | EventKind::Create(_) => {
                        for path in event.paths {
                            if self.is_codex_jsonl(&path) {
                                self.handle_file_event(&path);
                            }
                        }
                    }
                    _ => {}
                },
                Ok(Err(e)) => tracing::warn!("[codex_cli] notify error: {e}"),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    tracing::info!("[codex_cli] Notify channel disconnected.");
                    break;
                }
            }

            self.check_debounce_timeouts();
        }
    }

    fn handle_file_event(&mut self, jsonl_path: &Path) {
        let file_size = fs::metadata(jsonl_path).map(|m| m.len()).unwrap_or(0);
        if file_size == 0 {
            return;
        }

        let key = jsonl_path.to_string_lossy().to_string();
        let state = self.session_states.entry(key.clone()).or_default();

        if file_size == state.last_size {
            return;
        }

        // For Codex CLI, project path comes from session JSON `cwd` field.
        // (This is a JSONL file in ~/.codex/sessions — one per session.)
        let project_path = if let Ok(content) = fs::read_to_string(jsonl_path) {
            if let Some(first_line) = content.lines().next() {
                if let Ok(meta) = serde_json::from_str::<serde_json::Value>(first_line) {
                    meta.get("payload")
                        .and_then(|p| p.get("cwd"))
                        .and_then(|c| c.as_str())
                        .unwrap_or("Unknown Project")
                        .to_string()
                } else {
                    "Unknown Project".to_string()
                }
            } else {
                "Unknown Project".to_string()
            }
        } else {
            "Unknown Project".to_string()
        };

        // Bootstrap AGENTS.md as soon as we know which project this session
        // belongs to.  OnceLock guard prevents redundant writes.
        if project_path != "Unknown Project" {
            crate::bootstrapper::run_for_project_with_ide(
                std::path::Path::new(&project_path),
                Some("codex"),
            );
        }

        let session_id = jsonl_path
            .file_stem()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        let current_hash = format!("{}-{}", file_size, session_id);

        let state = self.session_states.get_mut(&key).unwrap();
        match &state.pending {
            Some(p) if p.hash == current_hash => {}
            _ => {
                state.pending = Some(PendingEvent {
                    hash: current_hash,
                    event: AdapterEvent {
                        source: SourceIde::Codex,
                        session_id,
                        project_path,
                        intent: "Codex Session".to_string(),
                        decision: "Codex Decision".to_string(),
                        files_touched: vec![],
                        tags: vec!["codex".to_string()],
                    },
                    first_seen: Instant::now(),
                });
            }
        }
        state.last_size = file_size;
    }

    fn check_debounce_timeouts(&mut self) {
        let now = Instant::now();
        let mut to_emit = Vec::new();

        for (key, state) in self.session_states.iter_mut() {
            if let Some(pending) = &state.pending {
                if now.duration_since(pending.first_seen) >= Duration::from_secs(3) {
                    to_emit.push((key.clone(), pending.event.clone(), pending.hash.clone()));
                    state.pending = None;
                }
            }
        }

        for (key, event, hash) in to_emit {
            if let Some(state) = self.session_states.get_mut(&key) {
                state.committed_hash = hash;
            }
            let _ = self.tx.blocking_send(event);
            save_state(&self.session_states);
        }
    }
}
