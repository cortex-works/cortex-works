//! # Trae IDE Adapter (SQLite File Watcher)
//!
//! Extracts user prompts from Trae's workspace `state.vscdb` by polling the
//! `icube-ai-agent-storage-input-history` key in the `ItemTable`.
//!
//! ## Storage layout (macOS)
//!
//! ```text
//! ~/Library/Application Support/Trae/User/workspaceStorage/
//!   └── <workspace-hash>/
//!       ├── workspace.json              ← {"folder":"file:///real/path"}
//!       └── state.vscdb                 ← SQLite (ItemTable)
//!           └── icube-ai-agent-storage-input-history ← JSON array of user prompts
//! ```
//!
//! ## Data format
//!
//! The `icube-ai-agent-storage-input-history` value is a JSON array:
//! ```json
//! [
//!   {"inputText": "user prompt text", "parsedQuery": [...], "multiMedia": []},
//!   ...
//! ]
//! ```
//!
//! ## Limitations
//!
//! Trae only stores **user prompts** in SQLite — assistant responses are
//! managed server-side or in encrypted caches and are not accessible from
//! the filesystem.  This adapter therefore emits events with `intent` only;
//! `decision` is empty.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde_json::Value;
use tokio::sync::mpsc;
use tokio::time::{Duration, interval};

use super::AdapterEvent;
use super::db_util;
use crate::schema::SourceIde;

// ─────────────────────────────────────────────────────────────────────────────
// Persistent state (config::cortexast_dir()/state/trae_state.json)
// ─────────────────────────────────────────────────────────────────────────────

fn trae_state_path() -> PathBuf {
    crate::config::prefer_primary_or_legacy_path(
        crate::config::cortexast_dir()
            .join("state")
            .join("trae_state.json"),
        crate::config::legacy_cortexast_dir()
            .join("state")
            .join("trae_state.json"),
    )
}

/// Per-workspace state: how many prompts we've already processed.
fn load_trae_state() -> HashMap<String, usize> {
    let p = trae_state_path();
    if let Some(parent) = p.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::fs::read_to_string(&p)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_trae_state(state: &HashMap<String, usize>) {
    let p = trae_state_path();
    if let Some(parent) = p.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(state) {
        let _ = std::fs::write(&p, json);
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Path utilities
// ─────────────────────────────────────────────────────────────────────────────

/// Returns the Trae `workspaceStorage` root for the current OS.
///
/// | OS | Path |
/// |----|------|
/// | macOS | `~/Library/Application Support/Trae/User/workspaceStorage` |
/// | Linux | `~/.config/Trae/User/workspaceStorage` |
/// | Windows | `%APPDATA%\Trae\User\workspaceStorage` |
fn trae_workspace_storage_root() -> Result<PathBuf> {
    crate::platform::workspace_storage_root(crate::platform::IdeApp::Trae)
}

// ─────────────────────────────────────────────────────────────────────────────
// TraeWatcher — polls workspaceStorage state.vscdb files
// ─────────────────────────────────────────────────────────────────────────────

/// Monitors Trae IDE's `workspaceStorage/*/state.vscdb` for new user prompts
/// by reading the `icube-ai-agent-storage-input-history` key from `ItemTable`.
///
/// Polls every 5 seconds.  Tracks the number of prompts already processed
/// per workspace to avoid re-emitting old prompts.
pub struct TraeWatcher {
    /// Root directory: `~/Library/Application Support/Trae/User/workspaceStorage`
    storage_root: PathBuf,
    /// Channel to the main journal-writer task.
    tx: mpsc::Sender<AdapterEvent>,
    /// Per-workspace hash → prompt count already processed.
    processed: HashMap<String, usize>,
}

impl TraeWatcher {
    /// Create a new watcher.
    ///
    /// # Errors
    /// Returns an error if the Trae workspace storage directory doesn't exist.
    pub fn new(tx: mpsc::Sender<AdapterEvent>) -> Result<Self> {
        let storage_root = trae_workspace_storage_root()?;
        if !storage_root.exists() {
            anyhow::bail!(
                "Trae workspaceStorage not found at {}",
                storage_root.display()
            );
        }

        let processed = load_trae_state();
        tracing::info!(
            "[trae] Watching {} — polling every 5 s. Loaded {} persisted workspace(s).",
            storage_root.display(),
            processed.len()
        );

        Ok(Self {
            storage_root,
            tx,
            processed,
        })
    }

    /// Run the polling loop.  Exits when `shutdown_rx` fires.
    pub async fn run(mut self, mut shutdown_rx: tokio::sync::watch::Receiver<bool>) {
        let mut ticker = interval(Duration::from_secs(5));

        loop {
            tokio::select! {
                biased;
                _ = shutdown_rx.changed() => {
                    tracing::info!("[trae] Shutdown signal — saving state.");
                    save_trae_state(&self.processed);
                    break;
                }
                _ = ticker.tick() => {
                    self.poll().await;
                }
            }
        }
    }

    /// One polling tick: scan all workspace directories for new prompts.
    async fn poll(&mut self) {
        let storage_root = self.storage_root.clone();

        // List workspace directories in a blocking thread.
        let workspaces =
            match tokio::task::spawn_blocking(move || db_util::list_workspace_dirs(&storage_root))
                .await
            {
                Ok(ws) => ws,
                Err(e) => {
                    tracing::warn!("[trae] spawn_blocking panic: {e}");
                    return;
                }
            };

        for (ws_dir, project_path) in workspaces {
            // Bootstrap .trae/rules/project_rules.md for each discovered
            // workspace.  OnceLock guard keeps this zero-cost after first run.
            if !project_path.is_empty() && project_path != "Unknown Project" {
                crate::bootstrapper::run_for_project_with_ide(
                    std::path::Path::new(&project_path),
                    Some("trae"),
                );
            }

            let db_path = ws_dir.join("state.vscdb");
            if !db_path.exists() {
                continue;
            }

            let ws_key = ws_dir
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();

            let db_for_read = db_path.clone();
            let prompts =
                match tokio::task::spawn_blocking(move || Self::read_input_history(&db_for_read))
                    .await
                {
                    Ok(Ok(p)) => p,
                    Ok(Err(_)) => continue,
                    Err(_) => continue,
                };

            let already_processed = self.processed.get(&ws_key).copied().unwrap_or(0);

            if prompts.len() <= already_processed {
                continue; // No new prompts.
            }

            // Collect only new prompts since last check.
            let new_prompts: Vec<&str> = prompts[already_processed..]
                .iter()
                .map(|s| s.as_str())
                .collect();

            if new_prompts.is_empty() {
                continue;
            }

            let intent = new_prompts.join("\n\n");

            let event = AdapterEvent {
                source: SourceIde::Trae,
                session_id: format!("trae-{}-{}", ws_key, prompts.len()),
                project_path: project_path.clone(),
                intent,
                decision: String::new(), // Trae doesn't store assistant responses in SQLite
                files_touched: vec![],
                tags: vec!["trae".to_string(), "user_prompts".to_string()],
            };

            if let Err(e) = self.tx.send(event).await {
                tracing::warn!("[trae] channel closed: {e}");
            } else {
                tracing::info!(
                    "[trae] Emitted {} new prompt(s) for workspace {} (project: {})",
                    new_prompts.len(),
                    ws_key,
                    project_path
                );
            }

            self.processed.insert(ws_key, prompts.len());
            save_trae_state(&self.processed);
        }
    }

    /// Read the `icube-ai-agent-storage-input-history` key from a workspace
    /// `state.vscdb` and parse it into a list of user prompt strings.
    fn read_input_history(db_path: &Path) -> Result<Vec<String>> {
        let conn = db_util::open_wal_readonly(db_path)?;
        let raw = match db_util::read_item_table_key(&conn, "icube-ai-agent-storage-input-history")
        {
            Some(v) => v,
            None => return Ok(vec![]),
        };

        let arr: Vec<Value> = serde_json::from_str(&raw)
            .context("parsing icube-ai-agent-storage-input-history JSON")?;

        let prompts: Vec<String> = arr
            .iter()
            .filter_map(|entry| {
                entry
                    .get("inputText")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            })
            .collect();

        Ok(prompts)
    }
}
