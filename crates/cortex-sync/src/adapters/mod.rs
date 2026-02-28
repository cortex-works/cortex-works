//! # IDE Adapters — Filesystem-Based Chat History Extraction
//!
//! ## Architecture (learned from SpecStory reverse-engineering)
//!
//! Each adapter follows the same two-step pipeline:
//! 1. **Locate** the IDE's hidden data directory using its specific path-
//!    encoding scheme.
//! 2. **Monitor** for changes and extract `(intent, decision)` pairs that
//!    are forwarded via an [`AdapterEvent`] to the main journal writer.
//!
//! ### Encoding schemes
//! | IDE | Path scheme |
//! |---|---|
//! | Claude Code | `~/.claude/projects/<non-alnum-replaced-with-dash>/` |
//! | Cursor CLI  | `~/.cursor/chats/<md5(canonical_cwd)>/` |
//!
//! ### Change detection
//! | IDE | Strategy | Rationale |
//! |---|---|---|
//! | Claude Code      | `notify` recursive watch on `*.jsonl` Create/Write | Pure flat files |
//! | Cursor CLI       | 2-second polling + `COUNT(*) FROM blobs` | WAL mtime unreliable |
//! | VS Code Copilot  | `notify` recursive watch on `workspaceStorage/` | Append-only JSONL delta log |

pub mod antigravity;
pub mod claude_code;
pub mod codex_cli;
pub mod cursor_cli;
mod db_util;
pub mod droid_cli;
pub mod gemini_cli;
pub mod trae;
pub mod vscode_copilot;
pub mod windsurf;

use crate::schema::SourceIde;

// ─────────────────────────────────────────────────────────────────────────────
// AdapterEvent — the canonical message emitted by every adapter
// ─────────────────────────────────────────────────────────────────────────────

/// A chat session detected by an IDE adapter.
///
/// Sent over a `tokio::sync::mpsc` channel to the main loop, which converts
/// it into a `MemoryEntry` and appends it to the JSONL journal.
#[derive(Debug, Clone)]
pub struct AdapterEvent {
    /// Which IDE produced this event.
    pub source: SourceIde,
    /// Opaque session identifier (UUID string or similar) from the IDE.
    pub session_id: String,
    /// Absolute path of the workspace/project that was active.
    pub project_path: String,
    /// First user message, truncated to ≤250 chars — becomes `intent`.
    pub intent: String,
    /// Last assistant message, truncated to ≤250 chars — becomes `decision`.
    pub decision: String,
    /// Source files written during the session (best-effort).
    pub files_touched: Vec<String>,
    /// Free-form classifier tags (e.g. `["cursor", "agentic"]`).
    pub tags: Vec<String>,
}
