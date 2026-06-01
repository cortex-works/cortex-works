//! # cortex-sync — JSONL Memory Schema
//!
//! This module defines the canonical `MemoryEntry` struct and its supporting types.
//! Every line written to `~/.cortexast/global_memory.jsonl` must be a valid
//! JSON-serialization of `MemoryEntry`.
//!
//! ## Forward compatibility
//! - `vector` is `Option<Vec<f32>>` — `None` in Phase 1, populated in Phase 2.
//! - New optional fields may be added without breaking Phase 1 readers because
//!   `serde` will default-deserialize missing fields when `#[serde(default)]` is used.

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;
use uuid::Uuid;

/// Current schema version — bump when breaking changes are introduced.
pub const SCHEMA_VERSION: &str = "1.0";

// ─────────────────────────────────────────────────────────────────────────────
// SourceIde
// ─────────────────────────────────────────────────────────────────────────────

/// Which IDE / editor produced the raw event being recorded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SourceIde {
    Cursor,
    Trae,
    Windsurf,
    VSCode,
    ClaudeCode,
    Codex,
    Droid,
    Gemini,
    Antigravity,
    ClaudeDesktop,
    ChatGptWeb,
    GeminiWeb,
    Manual,
    #[default]
    Unknown,
}

// ─────────────────────────────────────────────────────────────────────────────
// HeavyArtifact — pointer-based storage for long-form outputs
// ─────────────────────────────────────────────────────────────────────────────

/// Classifies the kind of long-form artifact pointed to by a `HeavyArtifact`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactType {
    Research,
    QaLog,
    Architecture,
    /// Catch-all for any future type the LLM emits; forward-compatible.
    #[serde(other)]
    Other,
}

/// A pointer to a long-form workspace artifact (research notes, QA logs,
/// architecture docs). The full content lives on disk; only a short description
/// and the file path are stored inside `MemoryEntry` to keep the JSONL compact.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HeavyArtifact {
    /// Classifies the artifact for downstream filtering.
    pub artifact_type: ArtifactType,
    /// Workspace-relative (or absolute) path to the file written by the agent.
    pub file_path: String,
    /// ≤50 char human-readable summary of what the file contains.
    pub description: String,
}

// ─────────────────────────────────────────────────────────────────────────────
// MemoryEntry — the canonical JSONL record
// ─────────────────────────────────────────────────────────────────────────────

/// A single memory record appended to `global_memory.jsonl`.
///
/// Invariants:
/// - `intent` and `decision` are stored **losslessly** — full untruncated text.
///   Truncation is applied only to the *embedding input* inside the event loop,
///   never to the stored strings.
/// - `tool_calls` entries are deduplicated (maintained by the parser layer).
/// - `files_touched` entries are absolute, canonicalized paths.
/// - `vector` is `None` until Phase 2 (model2vec-rs integration).
/// - `machine_name`, `os_user`, `agent_model`, `is_manual` use `#[serde(default)]`
///   so old JSONL files without these fields deserialize cleanly.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemoryEntry {
    /// Schema version — allows future readers to detect format changes.
    pub schema_version: String,

    /// Unique identifier for this specific memory entry (UUID v4).
    pub id: Uuid,

    /// Groups all entries recorded in the same daemon run / user session.
    pub session_id: Uuid,

    /// UTC timestamp of when this entry was created (RFC 3339 format).
    pub timestamp: DateTime<Utc>,

    /// IDE that produced the raw event.
    pub source_ide: SourceIde,

    /// Absolute path of the workspace being observed.
    pub project_path: String,

    /// Full untruncated summary of what the user intended.
    /// May be long for agentic sessions (10–30 min conversations).
    pub intent: String,

    /// Full untruncated summary of what the agent decided/did.
    /// May be long for agentic sessions (10–30 min conversations).
    pub decision: String,

    /// Names of MCP / IDE tools that were invoked.
    pub tool_calls: Vec<String>,

    /// Absolute paths of files that were read, created, or modified.
    pub files_touched: Vec<String>,

    /// Semantic tags for filtering (e.g. "refactor", "bugfix", "schema").
    pub tags: Vec<String>,

    /// 256-dim embedding vector — `None` in Phase 1, `Some(Vec<f32>)` in Phase 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vector: Option<Vec<f32>>,

    /// Pointers to long-form artifacts (research notes, QA logs, architecture
    /// docs) written to workspace files before this entry was committed.
    /// Omitted from JSON when empty for full backward compatibility.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub heavy_artifacts: Vec<HeavyArtifact>,

    // ── v1.1 analytics fields — all `#[serde(default)]` for backward compat —
    /// Hostname of the machine that captured this entry.
    #[serde(default)]
    pub machine_name: String,

    /// OS-level username that ran the IDE (e.g. "hero").
    #[serde(default)]
    pub os_user: String,

    /// AI model name used by the agent (e.g. "claude-sonnet-4.6").
    /// `None` when not detectable or not applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_model: Option<String>,

    /// `true` when this entry was added manually via the dashboard UI,
    /// `false` (default) for all automatically captured events.
    #[serde(default)]
    pub is_manual: bool,
}

impl MemoryEntry {
    /// Construct a new `MemoryEntry`, auto-generating `id` and `timestamp`.
    ///
    /// # Arguments
    /// * `session_id`   — shared UUID for the current daemon session.
    /// * `source_ide`   — which IDE produced this event.
    /// * `project_path` — absolute workspace path.
    /// * `intent`       — full user intent string (stored losslessly).
    /// * `decision`     — full agent decision summary (stored losslessly).
    /// * `tool_calls`   — list of tool names invoked.
    /// * `files_touched`— list of absolute file paths touched.
    /// * `tags`         — optional semantic labels.
    #[allow(clippy::too_many_arguments)]
    #[allow(dead_code)]
    pub fn new(
        session_id: Uuid,
        source_ide: SourceIde,
        project_path: String,
        intent: String,
        decision: String,
        tool_calls: Vec<String>,
        files_touched: Vec<String>,
        tags: Vec<String>,
    ) -> Self {
        Self::new_with_timestamp(
            Utc::now(),
            session_id,
            source_ide,
            project_path,
            intent,
            decision,
            tool_calls,
            files_touched,
            tags,
            vec![], // no heavy_artifacts in the legacy zero-arg constructor
        )
    }

    pub fn new_with_timestamp(
        timestamp: DateTime<Utc>,
        session_id: Uuid,
        source_ide: SourceIde,
        project_path: String,
        intent: String,
        decision: String,
        tool_calls: Vec<String>,
        files_touched: Vec<String>,
        tags: Vec<String>,
        heavy_artifacts: Vec<HeavyArtifact>,
    ) -> Self {
        Self {
            schema_version: SCHEMA_VERSION.to_string(),
            id: Uuid::new_v4(),
            session_id,
            timestamp,
            source_ide,
            project_path,
            intent,
            decision,
            tool_calls,
            files_touched,
            tags,
            vector: None,
            heavy_artifacts,
            machine_name: cached_machine_name().to_string(),
            os_user: cached_os_user().to_string(),
            agent_model: None,
            is_manual: false,
        }
    }

    /// Serialize this entry to a single-line JSON string suitable for JSONL.
    ///
    /// Guarantees: the result contains no embedded newlines.
    pub fn to_jsonl_line(&self) -> Result<String> {
        let line =
            serde_json::to_string(self).context("Failed to serialize MemoryEntry to JSON")?;

        // Safety invariant: JSONL lines must not contain raw newlines.
        debug_assert!(
            !line.contains('\n'),
            "Serialized JSONL line contains a newline — schema invariant violated"
        );

        Ok(line)
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// TopicEntry — for non-codebase, generic chat logs (e.g. Claude Desktop)
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TopicMessage {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TopicEntry {
    /// Schema version
    pub schema_version: String,
    /// Unique identifier for this topic (UUID v4)
    pub id: Uuid,
    /// Title, often auto-generated by the LLM client
    pub title: String,
    /// Client source (ClaudeDesktop, ChatGptWeb, etc.)
    pub source: SourceIde,
    /// The actual messages in the topic thread
    pub messages: Vec<TopicMessage>,
    /// UTC timestamp of when this entry was created or last updated
    pub timestamp: DateTime<Utc>,
}

impl TopicEntry {
    pub fn new(title: String, source: SourceIde, messages: Vec<TopicMessage>) -> Self {
        Self {
            schema_version: SCHEMA_VERSION.to_string(),
            id: Uuid::new_v4(),
            title,
            source,
            messages,
            timestamp: Utc::now(),
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// FleetProfile — secure node profile metadata for Zero-Knowledge deploy flow
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FleetProfile {
    pub id: i64,
    pub node_name: String,
    pub ip_address: String,
    pub os_type: String,
    pub username: String,
    pub auth_method: String,
    pub auth_secret: String,
    pub default_workspace_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env_vars: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_binary_path: Option<String>,
    pub is_online: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_sync_specs: Option<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FleetProfileCreate {
    pub node_name: String,
    pub ip_address: String,
    pub os_type: String,
    pub username: String,
    pub auth_method: String,
    pub auth_secret: String,
    pub default_workspace_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env_vars: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_binary_path: Option<String>,
    #[serde(default)]
    pub is_online: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_sync_specs: Option<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct FleetProfileUpdate {
    pub node_name: Option<String>,
    pub ip_address: Option<String>,
    pub os_type: Option<String>,
    pub username: Option<String>,
    pub auth_method: Option<String>,
    pub auth_secret: Option<String>,
    pub default_workspace_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env_vars: Option<serde_json::Value>,
    pub remote_binary_path: Option<String>,
    pub is_online: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_sync_specs: Option<serde_json::Value>,
}

// ─────────────────────────────────────────────────────────────────────────────
// Helpers
// ─────────────────────────────────────────────────────────────────────────────

// Process-lifetime caches so hostname/username syscalls run at most once.
static MACHINE_NAME: OnceLock<String> = OnceLock::new();
static OS_USER: OnceLock<String> = OnceLock::new();

/// Returns the OS hostname, cached for the process lifetime.
fn cached_machine_name() -> &'static str {
    MACHINE_NAME
        .get_or_init(|| whoami::fallible::hostname().unwrap_or_else(|_| "localhost".to_string()))
}

/// Returns the OS username, cached for the process lifetime.
fn cached_os_user() -> &'static str {
    OS_USER.get_or_init(|| whoami::username())
}

/// Truncates `s` to at most `max_chars` Unicode scalar values.
/// If truncated, appends a single '…' character (so the result is `max_chars + 1` chars long).
pub fn truncate_str(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{collected}…")
    } else {
        collected
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Tests
// ─────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    /// Verify that a `MemoryEntry` can be serialized to JSONL and deserialized
    /// back with all fields intact (round-trip test).
    ///
    /// Also prints the raw JSON line to stdout so we can visually inspect it.
    #[test]
    fn round_trip() {
        let session_id = Uuid::new_v4();

        let entry = MemoryEntry::new(
            session_id,
            SourceIde::Cursor,
            "/Users/hero/Documents/GitHub/cortex-sync".to_string(),
            "Refactor the schema module to add vector support".to_string(),
            "Created src/schema.rs with MemoryEntry struct and round-trip test".to_string(),
            vec![
                "create_file".to_string(),
                "replace_string_in_file".to_string(),
            ],
            vec!["/Users/hero/Documents/GitHub/cortex-sync/cortex_sync/src/schema.rs".to_string()],
            vec!["schema".to_string(), "phase-1".to_string()],
        );

        // Serialize to JSONL line
        let line = entry.to_jsonl_line().expect("serialization must succeed");

        // Print for visual inspection (visible with `cargo test -- --nocapture`)
        tracing::info!("\n─── JSONL line output ───");
        tracing::info!("{line}");
        tracing::info!("─────────────────────────\n");

        // Invariants
        assert!(!line.is_empty(), "JSONL line must not be empty");
        assert!(!line.contains('\n'), "JSONL line must not contain newlines");

        // Round-trip: deserialize back
        let parsed: MemoryEntry =
            serde_json::from_str(&line).expect("deserialization must succeed");

        assert_eq!(parsed.schema_version, SCHEMA_VERSION);
        assert_eq!(parsed.id, entry.id);
        assert_eq!(parsed.session_id, session_id);
        assert_eq!(parsed.source_ide, SourceIde::Cursor);
        assert_eq!(parsed.project_path, entry.project_path);
        assert_eq!(parsed.tool_calls, entry.tool_calls);
        assert_eq!(parsed.files_touched, entry.files_touched);
        assert_eq!(parsed.tags, entry.tags);
        assert!(parsed.vector.is_none(), "vector must be None in Phase 1");

        // Intent / decision are stored losslessly — verify round-trip fidelity
        assert_eq!(parsed.intent, entry.intent);
        assert_eq!(parsed.decision, entry.decision);
    }

    /// Verify that long intent strings are truncated to 250 chars + ellipsis.
    #[test]
    fn truncation_adds_ellipsis() {
        let long_text = "a".repeat(300);
        let result = truncate_str(&long_text, 250);
        // 250 'a' chars + '…'
        assert_eq!(result.chars().count(), 251);
        assert!(result.ends_with('…'));
    }

    /// Verify that short strings pass through unchanged.
    #[test]
    fn truncation_short_string_unchanged() {
        let short = "fix: update schema".to_string();
        assert_eq!(truncate_str(&short, 250), short);
    }
}
