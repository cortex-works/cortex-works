//! Unified tool registry entry type for `cortex-mcp`.
//!
//! Every tool in the MCP surface is represented as a single [`CortexTool`]
//! struct that bundles its name, MCP input schema, execution handler, and
//! gate-control flags together.
//!
//! # Design
//! Tools are registered once at startup in [`super::build_registry`] into a
//! `HashMap<String, CortexTool>`.  This replaces the fragmented
//! `TOOL_NAMES: &[&str]` const arrays that previously lived in `act.rs`,
//! `mesh.rs`, and `cortex_scout::scout`.
//!
//! ## Handler variants
//! * [`ToolHandler::Sync`] — stateless, synchronous function pointer.  Used
//!   by cortex-act, cortex-mesh, cortex-scout, and in-process tools.
//! * [`ToolHandler::Ast`]  — requires mutable `ServerState`; routed to
//!   `cortexast::server::ServerState::tool_call` in the dispatch layer.
//!   AST tools are not stored in the registry when their schema is served
//!   dynamically by `ServerState::tool_list`, but explicitly registered AST
//!   tools (e.g. `cortex_get_rules`) use this variant.

use serde_json::Value;
use std::path::PathBuf;

// ─── Handler ─────────────────────────────────────────────────────────────────

/// Signature for a stateless, synchronous tool handler.
///
/// * `name`: exact tool name from `tools/call` — lets one function serve a
///   whole family of tools (e.g. all cortex-act tools share `act_handler`).
/// * `args`: the `"arguments"` object from the MCP request.
///
/// Returns `Ok(output_text)` or `Err(error_message)`.
pub type SyncFn = fn(
    name: &str,
    args: &Value,
    workspace_roots: &[PathBuf],
    workspace_names: &[String],
) -> Result<String, String>;

/// How a tool's `tools/call` request is dispatched at runtime.
#[allow(dead_code)]
pub enum ToolHandler {
    Sync(SyncFn),
    Ast,
}



// ─── Registry entry ──────────────────────────────────────────────────────────

/// A single unified tool registry entry.
///
/// Registered once at startup into the global `TOOL_REGISTRY`
/// (`HashMap<String, CortexTool>`).  Both schema export (`tools/list`) and
/// request dispatch (`tools/call`) operate purely against this map, with no
/// supplementary `TOOL_NAMES` arrays.
pub struct CortexTool {
    /// Exact string tool name as it appears in MCP `tools/call` requests.
    pub name: String,

    /// Full MCP tool descriptor JSON (the object with `"name"`, `"description"`,
    /// `"inputSchema"` fields) returned by `tools/list`.
    ///
    /// Set to `Value::Null` for unlisted compat shims that are still
    /// dispatched but intentionally omitted from the advertised schema.
    pub schema: Value,

    /// Describes how to execute this tool.
    pub handler: ToolHandler,

    /// When `true`, a *successful* execution unlocks the mutation gate for
    /// the current session — this is how `cortex_memory_retriever` and
    /// `cortex_get_rules` satisfy the boot-sequence requirement.
    pub is_rules_reader: bool,

    /// When `true`, the call is blocked by `ensure_rules_gate` until the
    /// mutation gate has been unlocked by a rules-reading tool.
    pub is_mutation: bool,
}
