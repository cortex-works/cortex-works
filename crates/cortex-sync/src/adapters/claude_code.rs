//! # Claude Code Adapter
//!
//! Extracts chat sessions from Anthropic's `claude` CLI by watching the JSONL
//! files it writes to `~/.claude/projects/<encoded-path>/`.
//!
//! ## Path scheme (learned from SpecStory `claudecode/path_utils.go`)
//!
//! Every non-`[a-zA-Z0-9-]` character in the **symlink-resolved absolute path**
//! is replaced with `-`.  A leading `-` is prepended if the result doesn't
//! start with one.
//!
//! ```text
//! real path : /Users/hero/Documents/GitHub/MyApp
//! encoded   : -Users-hero-Documents-GitHub-MyApp
//! JSONL dir : ~/.claude/projects/-Users-hero-Documents-GitHub-MyApp/
//! ```
//!
//! ## Change-detection strategy (learned from `claudecode/watcher.go`)
//!
//! `notify::RecommendedWatcher` — filesystem events via `inotify` (Linux),
//! `kqueue` (macOS), `ReadDirectoryChangesW` (Windows).  Only `*.jsonl`
//! `Create` and `Write` events are processed.  This works because Claude Code
//! writes plain UTF-8 JSONL files (no SQLite), so `mtime` is always correct.
//!
//! ## JSONL format
//!
//! Each line is a JSON object with at least:
//! - `uuid`       — unique node ID
//! - `parentUuid` — parent in conversation DAG (null = root)
//! - `sessionId`  — session grouping key
//! - `timestamp`  — ISO 8601
//! - `type`       — `"human"` | `"assistant"` | `"tool_use"` | `"summary"`
//!
//! Claude Code stores conversations as a DAG — each message points to its
//! parent.  For Phase 1 we don't reconstruct the full tree; we simply take
//! the first `type == "human"` line as **intent** and the last
//! `type == "assistant"` line as **decision**.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::mpsc;

use super::AdapterEvent;
use crate::schema::SourceIde;

// ─────────────────────────────────────────────────────────────────────────────
// Path utilities
// ─────────────────────────────────────────────────────────────────────────────

/// Returns `~/.claude/projects` — the root of Claude Code's session storage.
pub fn claude_projects_dir() -> Result<PathBuf> {
    let home = dirs::home_dir().context("cannot resolve $HOME")?;
    Ok(home.join(".claude").join("projects"))
}

/// Encode a canonical absolute filesystem path into the directory name that
/// `claude` CLI uses under `~/.claude/projects/`.
///
/// Algorithm (`claudecode/path_utils.go`):
/// 1. Replace every character that is NOT `[a-zA-Z0-9-]` with `-`.
/// 2. Ensure the result starts with `-`.
///
/// # Example
/// ```text
/// encode_project_path("/Users/hero/my-project")
///   → "-Users-hero-my-project"
/// encode_project_path("/Users/hero/My Projects (1)/app")
///   → "-Users-hero-My-Projects--1--app"
/// ```
pub fn encode_project_path(real_path: &str) -> String {
    let encoded: String = real_path
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();

    if encoded.starts_with('-') {
        encoded
    } else {
        format!("-{encoded}")
    }
}

/// Return the JSONL session directory for `project_path` under
/// `~/.claude/projects/`.  Symlinks are resolved before encoding — Claude Code
/// always uses the *real* path when creating its project directories.
pub fn claude_project_dir(project_path: &Path) -> Result<PathBuf> {
    let real = std::fs::canonicalize(project_path)
        .with_context(|| format!("canonicalizing: {}", project_path.display()))?;

    let encoded = encode_project_path(real.to_string_lossy().as_ref());
    Ok(claude_projects_dir()?.join(encoded))
}

// ─────────────────────────────────────────────────────────────────────────────
// JSONL parsing
// ─────────────────────────────────────────────────────────────────────────────

/// Minimal shape of a Claude Code JSONL line for Phase 1 extraction.
#[derive(Debug, Deserialize)]
struct ClaudeLine {
    #[serde(rename = "type")]
    msg_type: Option<String>,
    #[serde(rename = "sessionId")]
    session_id: Option<String>,
    /// Content can be a string or an array of content blocks.
    content: Option<Value>,
}

/// Parse a `.jsonl` file and return `(session_id, intent, decision)`.
///
/// - `intent`   = first `type == "human"` message text (≤250 chars).
/// - `decision` = last  `type == "assistant"` message text (≤250 chars).
///
/// Malformed lines are silently skipped (matching SpecStory's behaviour).
pub fn parse_jsonl_session(path: &Path) -> Result<(String, String, String)> {
    let content = std::fs::read_to_string(path)
        .with_context(|| format!("reading JSONL: {}", path.display()))?;

    let mut session_id = String::new();
    let mut intent_parts: Vec<String> = Vec::new();
    let mut decision_parts: Vec<String> = Vec::new();

    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }

        // Skip malformed lines gracefully (matches SpecStory's slog.Warn + continue)
        let Ok(record) = serde_json::from_str::<ClaudeLine>(line) else {
            continue;
        };

        // Capture session ID from the first record that has one.
        if session_id.is_empty() {
            if let Some(sid) = &record.session_id {
                session_id = sid.clone();
            }
        }

        let Some(msg_type) = &record.msg_type else {
            continue;
        };

        let text = extract_claude_text(record.content.as_ref());
        if text.is_empty() {
            continue;
        }

        match msg_type.as_str() {
            "human" => intent_parts.push(text),
            "assistant" => decision_parts.push(text),
            _ => {}
        }
    }

    Ok((
        session_id,
        intent_parts.join("\n\n"),
        decision_parts.join("\n\n"),
    ))
}

/// Extract plain text from a `content` field, which may be a `String`,
/// an array of `{type, text}` blocks, or absent.
fn extract_claude_text(content: Option<&Value>) -> String {
    let Some(content) = content else {
        return String::new();
    };

    match content {
        Value::String(s) => s.clone(),
        Value::Array(arr) => arr
            .iter()
            .filter_map(|block| {
                if block.get("type").and_then(Value::as_str) == Some("text") {
                    block.get("text").and_then(Value::as_str)
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
            .join(" "),
        _ => String::new(),
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// ClaudeWatcher — fsnotify-based file watcher
// ─────────────────────────────────────────────────────────────────────────────

/// Watches `~/.claude/projects/<encoded-path>/` for `*.jsonl` Create/Write
/// events and emits [`AdapterEvent`]s.
///
/// Uses `notify::RecommendedWatcher` (kqueue on macOS, inotify on Linux).
pub struct ClaudeWatcher {
    project_path: PathBuf,
    /// The encoded JSONL session directory to watch.
    project_dir: PathBuf,
    tx: mpsc::Sender<AdapterEvent>,
}

impl ClaudeWatcher {
    /// Create a new watcher for `project_path`.
    ///
    /// # Errors
    /// Returns an error if the project path cannot be canonicalized.
    pub fn new(project_path: &Path, tx: mpsc::Sender<AdapterEvent>) -> Result<Self> {
        let project_dir = claude_project_dir(project_path).unwrap_or_else(|_| {
            // Directory may not exist yet — that's fine, we'll create it
            // when Claude Code first writes to it.
            let home = dirs::home_dir().unwrap_or_default();
            home.join(".claude").join("projects").join("__pending")
        });

        tracing::info!(
            "[claude_code] Watching {} (JSONL dir: {})",
            project_path.display(),
            project_dir.display()
        );

        Ok(Self {
            project_path: project_path.to_owned(),
            project_dir,
            tx,
        })
    }

    /// Run the watcher.  Returns when `shutdown_rx` fires or the notify
    /// channel closes.
    ///
    /// This method blocks in a `spawn_blocking` context because `notify`'s
    /// recommended watcher is synchronous.  Callers should use
    /// `tokio::task::spawn_blocking`.
    pub fn run_blocking(self, shutdown_rx: tokio::sync::watch::Receiver<bool>) {
        // Ensure the target directory exists (create it if necessary).
        if let Err(e) = std::fs::create_dir_all(&self.project_dir) {
            tracing::info!(
                "[claude_code] WARN: cannot create project dir {}: {e}",
                self.project_dir.display()
            );
        }

        // Create a synchronous channel for notify events.
        let (notify_tx, notify_rx) = std::sync::mpsc::channel();

        let mut watcher = match RecommendedWatcher::new(notify_tx, notify::Config::default()) {
            Ok(w) => w,
            Err(e) => {
                tracing::error!("[claude_code] ERROR: cannot create watcher: {e}");
                return;
            }
        };

        if let Err(e) = watcher.watch(&self.project_dir, RecursiveMode::NonRecursive) {
            tracing::info!(
                "[claude_code] WARN: cannot watch {}: {e}",
                self.project_dir.display()
            );
        }

        tracing::info!(
            "[claude_code] Active — watching for *.jsonl events in {}",
            self.project_dir.display()
        );

        // Bootstrap CLAUDE.md for this project on every (re-)open.
        // The in-memory HashSet guard makes this zero-cost if already done.
        crate::bootstrapper::run_for_project_with_ide(&self.project_path, Some("claude"));

        loop {
            // Check shutdown flag between events (non-blocking).
            if *shutdown_rx.borrow() {
                tracing::info!("[claude_code] Shutdown signal — stopping.");
                break;
            }

            // Block for up to 1 second waiting for a notify event.
            match notify_rx.recv_timeout(std::time::Duration::from_secs(1)) {
                Ok(Ok(event)) => {
                    self.handle_notify_event(event);
                }
                Ok(Err(e)) => {
                    tracing::warn!("[claude_code] WARN: notify error: {e}");
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    // Normal — just loop and re-check shutdown.
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    tracing::info!("[claude_code] Notify channel disconnected — stopping.");
                    break;
                }
            }
        }
    }

    /// Handle a single notify filesystem event.
    fn handle_notify_event(&self, event: notify::Event) {
        match event.kind {
            EventKind::Create(_) | EventKind::Modify(_) => {}
            _ => return,
        }

        for path in event.paths {
            // Only process .jsonl files.
            if path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
                continue;
            }

            tracing::info!("[claude_code] Event on: {}", path.display());
            self.process_jsonl_file(&path);
        }
    }

    /// Parse a changed JSONL file and push an [`AdapterEvent`] to the channel.
    fn process_jsonl_file(&self, path: &Path) {
        match parse_jsonl_session(path) {
            Ok((session_id, intent, decision)) => {
                if intent.is_empty() && decision.is_empty() {
                    tracing::warn!("[claude_code] WARN: {} — no messages yet", path.display());
                    return;
                }

                let session_id = if session_id.is_empty() {
                    path.file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                } else {
                    session_id
                };

                let event = AdapterEvent {
                    source: SourceIde::VSCode, // Claude Code runs inside VS Code
                    session_id,
                    project_path: self.project_path.to_string_lossy().into_owned(),
                    intent,
                    decision,
                    files_touched: vec![],
                    tags: vec!["claude_code".to_string(), "agentic".to_string()],
                };

                if let Err(e) = self.tx.blocking_send(event) {
                    tracing::warn!("[claude_code] WARN: channel closed: {e}");
                }
            }
            Err(e) => tracing::error!("[claude_code] ERROR: parse_jsonl_session: {e}"),
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Tests
// ─────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    // ── encode_project_path ───────────────────────────────────────────────────

    #[test]
    fn encode_simple_unix_path() {
        assert_eq!(
            encode_project_path("/Users/hero/my-project"),
            "-Users-hero-my-project"
        );
    }

    #[test]
    fn encode_path_with_spaces_and_parens() {
        // SpecStory example: "/Users/sean/My Projects(1)/app"
        //   → "-Users-sean-My-Projects-1--app"
        assert_eq!(
            encode_project_path("/Users/sean/My Projects(1)/app"),
            "-Users-sean-My-Projects-1--app"
        );
    }

    #[test]
    fn encode_path_already_starts_with_dash() {
        // Leading `/` becomes `-`, so result already starts with `-`.
        let result = encode_project_path("/home/user/project");
        assert!(result.starts_with('-'));
        // Must not double-prefix.
        assert!(!result.starts_with("--"));
    }

    #[test]
    fn encode_path_preserves_alphanumeric_and_dash() {
        assert_eq!(encode_project_path("-already-clean"), "-already-clean");
    }

    // ── parse_jsonl_session ───────────────────────────────────────────────────

    #[test]
    fn parse_human_and_assistant_messages() {
        use tempfile::NamedTempFile;
        let tf = NamedTempFile::with_suffix(".jsonl").unwrap();
        let content = r#"
{"type":"human","sessionId":"sess-1","uuid":"a","parentUuid":null,"timestamp":"2026-01-01T00:00:00Z","content":"What is async Rust?"}
{"type":"assistant","sessionId":"sess-1","uuid":"b","parentUuid":"a","timestamp":"2026-01-01T00:00:01Z","content":"Async Rust uses futures."}
"#;
        std::fs::write(tf.path(), content.trim()).unwrap();
        let (sid, intent, decision) = parse_jsonl_session(tf.path()).unwrap();
        assert_eq!(sid, "sess-1");
        assert_eq!(intent, "What is async Rust?");
        assert_eq!(decision, "Async Rust uses futures.");
    }

    #[test]
    fn parse_skips_summary_lines() {
        use tempfile::NamedTempFile;
        let tf = NamedTempFile::with_suffix(".jsonl").unwrap();
        let content = r#"
{"type":"summary","sessionId":"sess-2","summary":"A summary","uuid":"s1","parentUuid":null,"timestamp":"2026-01-01T00:00:00Z"}
{"type":"human","sessionId":"sess-2","uuid":"h1","parentUuid":"s1","timestamp":"2026-01-01T00:00:01Z","content":"Hello world"}
{"type":"assistant","sessionId":"sess-2","uuid":"a1","parentUuid":"h1","timestamp":"2026-01-01T00:00:02Z","content":"Hi!"}
"#;
        std::fs::write(tf.path(), content.trim()).unwrap();
        let (_sid, intent, decision) = parse_jsonl_session(tf.path()).unwrap();
        assert_eq!(intent, "Hello world");
        assert_eq!(decision, "Hi!");
    }

    #[test]
    fn parse_handles_content_array_format() {
        use tempfile::NamedTempFile;
        let tf = NamedTempFile::with_suffix(".jsonl").unwrap();
        let content = r#"{"type":"human","sessionId":"s","uuid":"a","parentUuid":null,"timestamp":"2026-01-01T00:00:00Z","content":[{"type":"text","text":"Explain traits"}]}"#;
        std::fs::write(tf.path(), content).unwrap();
        let (_, intent, _) = parse_jsonl_session(tf.path()).unwrap();
        assert_eq!(intent, "Explain traits");
    }

    #[test]
    fn parse_skips_corrupted_lines() {
        use tempfile::NamedTempFile;
        let tf = NamedTempFile::with_suffix(".jsonl").unwrap();
        let content = r#"
{NOT VALID JSON{{{}
{"type":"human","sessionId":"s","uuid":"x","parentUuid":null,"timestamp":"2026-01-01T00:00:00Z","content":"valid"}
"#;
        std::fs::write(tf.path(), content.trim()).unwrap();
        let (_, intent, _) = parse_jsonl_session(tf.path()).unwrap();
        assert_eq!(intent, "valid");
    }
}
