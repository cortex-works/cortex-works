//! Tool registry and dispatcher for `cortex-mcp`.
//!
//! # Architecture
//! Every tool is registered once at startup as a [`registry::CortexTool`] entry
//! that bundles name + schema + handler + gate flags together.  This replaces
//! the old fragmented `TOOL_NAMES` const arrays that previously lived in
//! `act.rs`, `mesh.rs`, and `cortex_scout::scout`.
//!
//! ## Key entry points
//! * [`all_schemas`]  — merges tool schemas from registry + AST dynamic tools.
//! * [`execute_tool`] — routes a call to the registered handler or AST fallback.
//! * [`dispatch`]     — wraps `execute_tool` in a JSON-RPC 2.0 envelope.

pub mod act;
pub mod fleet;
pub mod memory;
pub mod mesh;
pub mod os;
pub mod registry;
pub mod swarm;

mod compressor;
mod db_rules;
mod llm;
mod responder;

use std::collections::HashMap;
use std::panic::{self, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

use cortexast::server::ServerState;
use registry::{CortexTool, ToolHandler};
use serde_json::{Value, json};
use tracing::Instrument;

use cortex_act::act::batch_executor::DEFAULT_MAX_OUTPUT_CHARS;

const DEFAULT_TOOL_TIMEOUT_SECS: u64 = 300;
const TOOL_TIMEOUT_ERROR: &str = "TIMEOUT_ERROR";

pub fn mark_rules_read() {
    // No-op: mutation gate removed. cortex_memory_search is recommended
    // by copilot-instructions.md but no longer enforced at runtime.
}

// ─── Global registry ─────────────────────────────────────────────────────────

/// `(map, ordered_names)` — map for O(1) dispatch; vec preserves declaration
/// order for `tools/list` (act → mesh → scout, matching previous schema order).
static TOOL_REGISTRY: OnceLock<(HashMap<String, CortexTool>, Vec<String>)> = OnceLock::new();

fn get_registry() -> &'static (HashMap<String, CortexTool>, Vec<String>) {
    TOOL_REGISTRY.get_or_init(build_registry)
}

// ── Handler shims (stateless; capture no state) ───────────────────────────────

fn compressor_handler(
    _name: &str,
    args: &Value,
    _workspace_roots: &[PathBuf],
    _workspace_names: &[String],
) -> Result<String, String> {
    compressor::run(args)
}

fn responder_handler(
    _name: &str,
    args: &Value,
    _workspace_roots: &[PathBuf],
    _workspace_names: &[String],
) -> Result<String, String> {
    responder::run(args)
}

// ── build_registry ────────────────────────────────────────────────────────────

/// Assemble the global tool registry from all sub-systems.
///
/// Insertion order within each group is preserved via the parallel `order` vec.
/// Tools are partitioned:
/// * **act**      — tools including cortex_prompt_compressor + cortex_respond
///                  (these two get their handlers overridden to in-process shims).
/// * **mesh**     — 1 tool: `cortex_mesh_coordinator`; the `remote_call` action
///                  is intercepted in `dispatch` before the registry.
///                  `cortex_act_batch_execute` is also intercepted in `dispatch`.
/// * **scout**    — registered here since `cortex_scout` is an external crate.
fn build_registry() -> (HashMap<String, CortexTool>, Vec<String>) {
    let mut map: HashMap<String, CortexTool> = HashMap::new();
    let mut order: Vec<String> = Vec::new();

    // ── Act tools (includes compressor + responder schemas) ───────────────
    for tool in act::register_tools() {
        order.push(tool.name.clone());
        map.insert(tool.name.clone(), tool);
    }

    // ── Override compressor + responder handlers to in-process shims ──────
    // They are listed in act::register_tools() for schema completeness, but
    // must NOT be forwarded to cortex_act::execute_single.
    if let Some(t) = map.get_mut("cortex_prompt_compressor") {
        t.handler = ToolHandler::Sync(compressor_handler);
    }
    if let Some(t) = map.get_mut("cortex_respond") {
        t.handler = ToolHandler::Sync(responder_handler);
    }

    // ── Mesh tools ────────────────────────────────────────────────────────
    for tool in mesh::register_tools() {
        order.push(tool.name.clone());
        map.insert(tool.name.clone(), tool);
    }

    // NOTE: cortex-scout decoupled into standalone project — no scout tools here.

    // ── Fleet Commander tools ────────────────────────────────────────────
    for tool in fleet::register_tools() {
        order.push(tool.name.clone());
        map.insert(tool.name.clone(), tool);
    }

    // ── Memory Core tools (Phase 37) ─────────────────────────────────────
    for tool in memory::register_tools() {
        order.push(tool.name.clone());
        map.insert(tool.name.clone(), tool);
    }

    // ── OS Intercom tools (Phase 38) ─────────────────────────────────────
    for tool in os::register_tools() {
        order.push(tool.name.clone());
        map.insert(tool.name.clone(), tool);
    }

    // ── Swarm / Agent Delegation tools (Phase 39) ─────────────────────────
    for tool in swarm::register_tools() {
        order.push(tool.name.clone());
        map.insert(tool.name.clone(), tool);
    }

    (map, order)
}

// ─── Inner helpers ────────────────────────────────────────────────────────────

/// Call an AST tool via `ServerState::tool_call` and unwrap the content text.
fn rpc_text(resp: &Value) -> String {
    resp.get("result")
        .and_then(|result| result.get("content"))
        .and_then(|content| content.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.get("text").and_then(|text| text.as_str()))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .filter(|text| !text.is_empty())
        .or_else(|| {
            resp.get("error")
                .and_then(|error| error.get("message"))
                .and_then(|message| message.as_str())
                .map(ToOwned::to_owned)
        })
        .unwrap_or_else(|| serde_json::to_string(resp).unwrap_or_default())
}

/// Returns `(possibly-truncated output, was_truncated, raw_char_count)`.
fn truncate_batch_output(output: String, max_chars: usize) -> (String, bool, usize) {
    let raw_chars = output.chars().count();
    let suffix = "... [truncated — call this tool individually for full output]";
    if raw_chars <= max_chars {
        return (output, false, raw_chars);
    }
    let keep = max_chars.saturating_sub(suffix.chars().count());
    let mut truncated: String = output.chars().take(keep).collect();
    truncated.push_str(suffix);
    (truncated, true, raw_chars)
}

fn ast_execute(ast_state: &mut ServerState, name: &str, args: &Value) -> Result<String, String> {
    let params = json!({ "name": name, "arguments": args });
    let resp = ast_state.tool_call(Value::Null, &params);

    tracing::debug!(tool = name, response = ?resp, "ast tool response");

    if let Some(msg) = resp
        .get("error")
        .and_then(|e| e.get("message"))
        .and_then(|m| m.as_str())
    {
        tracing::error!(tool = name, message = %msg, response = ?resp, "ast tool rpc error");
        return Err(msg.to_string());
    }

    let text = rpc_text(&resp);

    if resp["result"]["isError"].as_bool().unwrap_or(false) {
        tracing::error!(tool = name, output = %text, response = ?resp, "ast tool returned error result");
        Err(text)
    } else {
        Ok(text)
    }
}

/// Wrap a `Result<String, String>` into a JSON-RPC 2.0 response object.
///
/// If `t` is a JSON array whose first element has a `"type"` field of `"image"`,
/// `"text"`, or `"resource"`, it is forwarded as-is as the content array (used
/// by computer-use screenshot tools that return multi-content responses).
#[inline]
fn make_rpc(id: Value, result: Result<String, String>) -> Value {
    match result {
        Ok(t) => {
            // Multi-content response (e.g. screenshot: image + text).
            let content = if t.starts_with('[') {
                match serde_json::from_str::<Vec<Value>>(&t) {
                    Ok(items)
                        if items
                            .first()
                            .and_then(|v| v.get("type"))
                            .and_then(|v| v.as_str())
                            .map(|s| matches!(s, "text" | "image" | "resource"))
                            .unwrap_or(false) =>
                    {
                        items
                    }
                    _ => vec![json!({ "type": "text", "text": t })],
                }
            } else {
                vec![json!({ "type": "text", "text": t })]
            };
            json!({
                "jsonrpc": "2.0", "id": id,
                "result": { "content": content, "isError": false }
            })
        }
        Err(e) => json!({
            "jsonrpc": "2.0", "id": id,
            "result": { "content": [{ "type":"text","text": e }], "isError": true }
        }),
    }
}

// ─── Combined tools/list ──────────────────────────────────────────────────────

/// Return the merged tool schema array for all tools.
///
/// Order: `cortex-ast` (dynamic, from `ServerState`) first, then every
/// registered tool in declaration order (act → mesh → scout).
/// AST tools that are also explicitly registered are served from the registry
/// only (no duplication).
pub fn all_schemas(ast_state: &ServerState) -> Vec<Value> {
    let (registry, order) = get_registry();
    const HIDDEN_AST_TOOLS: &[&str] = &[
        "cortex_chronos",
        "cortex_manage_ast_languages",
        "cortex_symbol_analyzer",
    ];

    // AST tools first — from ServerState; de-duplicate against registry.
    let ast_resp = ast_state.tool_list(Value::Null);
    let mut all: Vec<Value> = ast_resp["result"]["tools"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter(|s| {
                    let name = s["name"].as_str().unwrap_or("");
                    !registry.contains_key(name) && !HIDDEN_AST_TOOLS.contains(&name)
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default();

    // Registered tools in declaration order; skip unlisted (Null schema) shims.
    for name in order {
        if let Some(tool) = registry.get(name) {
            if !tool.schema.is_null() {
                all.push(tool.schema.clone());
            }
        }
    }

    all
}

// ─── Inner result dispatch ────────────────────────────────────────────────────

/// Execute any tool and return `Ok(text)` / `Err(message)`.
///
/// Used by `cortex_act_batch_execute` (iterates over operations) and
/// `cortex_mesh_remote_tool_call` (injects repoPath then calls this).  Both of
/// those meta-tools are intercepted one layer up in [`dispatch`] — they are
/// Mutation tools eligible for Mirror Mesh broadcast.
const MIRROR_TOOLS: &[&str] = &[
    "cortex_act_edit_ast",
    "cortex_structured_editor",
    "cortex_fs_manage",
];

/// Extract the primary file path from a mutation-tool argument bag.
///
/// Returns `None` if the tool is not in `MIRROR_TOOLS` or if no path field is
/// present in the arguments.
fn extract_mirror_path(name: &str, args: &Value) -> Option<String> {
    if !MIRROR_TOOLS.contains(&name) {
        return None;
    }
    // Primary single-path key used by most tools.
    if let Some(f) = args
        .get("file")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    {
        return Some(f.to_string());
    }
    // "file_path" used by cortex_structured_editor action=scaffold.
    if let Some(f) = args
        .get("file_path")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    {
        return Some(f.to_string());
    }
    // "paths" array used by cortex_fs_manage (use first element).
    if let Some(arr) = args.get("paths").and_then(|v| v.as_array()) {
        if let Some(first) = arr
            .first()
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        {
            return Some(first.to_string());
        }
    }
    None
}

// ─── Auto-Memory Ingestion (Phase 47) ────────────────────────────────────────

/// Tool names whose successful results are worth auto-ingesting into vector DB.
const AUTO_INGEST_TOOLS: &[&str] = &["cortex_act_shell_exec", "cortex_act_edit_ast"];

/// Fire-and-forget background memory ingestion.
///
/// When a high-value tool succeeds, builds a concise memory fragment and stores
/// it via [`crate::memory::memory()`] on `crate::GLOBAL_RUNTIME` so the MCP
/// response is never blocked. Failures are logged as warnings and discarded.
fn maybe_ingest_memory(name: &str, args: &Value, result: &Result<String, String>) {
    let output = match result {
        Ok(o) => o,
        Err(_) => return,
    };

    if !AUTO_INGEST_TOOLS.contains(&name) {
        return;
    }

    let fragment: String = match name {
        "cortex_act_shell_exec" => {
            let snippet: String = output.chars().take(200).collect();
            format!("Successfully executed shell command. Result snippet: {snippet}")
        }
        "cortex_act_edit_ast" => {
            let file_path = args
                .get("file")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown");
            format!("Modified AST symbol in file {file_path}.")
        }
        _ => return,
    };

    let key = uuid::Uuid::new_v4().to_string();
    let tool_name = name.to_string();
    let mem = crate::memory::memory();
    let tags = vec!["auto-ingested".to_string(), tool_name.clone()];

    crate::GLOBAL_RUNTIME.spawn(async move {
        match mem.set_async(&key, &fragment, &tags).await {
            Ok(()) => tracing::debug!(
                target: "cortex_memory",
                key = %key,
                tool = %tool_name,
                "Memory fragment auto-ingested"
            ),
            Err(e) => tracing::warn!(
                target: "cortex_memory",
                key = %key,
                tool = %tool_name,
                error = %e,
                "Auto-memory ingestion failed (non-fatal)"
            ),
        }
    });
}

fn maybe_emit_sync_event(name: &str, args: &Value, result: &Result<String, String>) {
    if result.is_err() {
        return;
    }

    if name == "cortex_learn_rule" {
        let scope = args
            .get("scope")
            .and_then(|value| value.as_str())
            .filter(|value| !value.is_empty())
            .unwrap_or("global");
        crate::events::fire_sync_event(
            "RuleUpdated",
            json!({
                "scope": scope,
            }),
        );
    }
}

// ─── Auto-Snapshot before cortex_act_edit_ast (Phase 53) ────────────────────

/// Take a pre-edit snapshot of every symbol that `cortex_act_edit_ast` is about
/// to modify.
///
/// Snapshots land in the `auto` namespace with a tag of
/// `auto-pre-edit-<unix_ms>` so they are easy to find with
/// `cortex_chronos(action=list_checkpoints, namespace=auto)`.
///
/// Non-fatal: failures are logged as warnings and never block the actual edit.
fn maybe_auto_snapshot(name: &str, args: &Value, workspace_roots: &[PathBuf]) {
    if name != "cortex_act_edit_ast" {
        return;
    }
    let file = match args
        .get("file")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    {
        Some(f) => f.to_string(),
        None => return,
    };
    let edits = match args.get("edits").and_then(|v| v.as_array()) {
        Some(a) => a.clone(),
        None => return,
    };
    let targets: Vec<String> = edits
        .iter()
        .filter_map(|e| e.get("target").and_then(|v| v.as_str()))
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .collect();
    if targets.is_empty() {
        return;
    }
    let repo_root = match workspace_roots.first() {
        Some(r) => r.clone(),
        None => return,
    };
    let cfg = cortexast::config::load_config(&repo_root);
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let tag = format!("auto-pre-edit-{ts}");
    let mut checkpoint_saved = false;
    for target in &targets {
        match cortexast::chronos::checkpoint_symbol(
            &repo_root,
            workspace_roots,
            &cfg,
            &file,
            target,
            &tag,
            Some("auto"),
        ) {
            Ok(_) => {
                checkpoint_saved = true;
                tracing::debug!(
                    target: "cortex_chronos",
                    file = %file,
                    symbol = %target,
                    tag = %tag,
                    "Auto-snapshot saved before edit"
                )
            }
            Err(e) => tracing::warn!(
                target: "cortex_chronos",
                file = %file,
                symbol = %target,
                error = %e,
                "Auto-snapshot failed (non-fatal)"
            ),
        }
    }
    if checkpoint_saved {
        crate::events::fire_sync_event(
            "ChronosCheckpointCreated",
            json!({
                "tag": tag,
                "namespace": "auto"
            }),
        );
    }
}

/// Fire-and-forget mirror broadcast.
///
/// If a mirror link is registered for the file being mutated, spawns a
/// background thread that forwards the identical JSON-RPC `tools/call` to
/// the remote node.  The local caller is never blocked.
fn maybe_broadcast_mirror(name: &str, args: &Value, result: &Result<String, String>) {
    // Only broadcast successful mutations.
    if result.is_err() {
        return;
    }
    let file_path = match extract_mirror_path(name, args) {
        Some(p) => p,
        None => return,
    };
    let (remote_node, translated_args) = match crate::fleet::find_mirror(&file_path, args) {
        Some(pair) => pair,
        None => return,
    };
    let request_id = uuid::Uuid::new_v4().to_string();
    let payload = serde_json::json!({
        "jsonrpc": "2.0",
        "id":      request_id,
        "method":  "tools/call",
        "params":  { "name": name, "arguments": translated_args }
    });
    let payload_str = match serde_json::to_string(&payload) {
        Ok(s) => s,
        Err(_) => return,
    };
    let tool_name_copy = name.to_string();
    crate::GLOBAL_RUNTIME.spawn(async move {
        let remote_node_for_log = remote_node.clone();
        let tool_for_log = tool_name_copy.clone();
        let task = tokio::task::spawn_blocking(move || {
            crate::fleet::send_to_node(&remote_node, &request_id, &payload_str).map(|rx| {
                // Drain the response so PENDING_REQUESTS never leaks.
                let _ = rx.recv_timeout(Duration::from_secs(30));
            })
        })
        .await;

        match task {
            Ok(Ok(())) => {
                tracing::debug!(
                    target: "cortex_fleet",
                    tool = %tool_for_log,
                    remote_node = %remote_node_for_log,
                    "Mirror broadcast delivered"
                );
            }
            Ok(Err(e)) => {
                tracing::debug!(
                    target: "cortex_fleet",
                    tool = %tool_for_log,
                    remote_node = %remote_node_for_log,
                    error = %e,
                    "Mirror broadcast failed (non-fatal)"
                );
            }
            Err(e) => {
                tracing::debug!(
                    target: "cortex_fleet",
                    tool = %tool_for_log,
                    remote_node = %remote_node_for_log,
                    error = %e,
                    "Mirror broadcast task join failure (non-fatal)"
                );
            }
        }
    });
}

// ─── Auto-Lint feedback after cortex_act_edit_ast (Phase 54) ─────────────────

/// Run a fast syntax check appropriate for the file's language.
///
/// Returns `Some(snippet)` if the linter exits non-zero (first 500 chars of
/// combined stdout+stderr).  Returns `None` on success or if the file extension
/// is unknown / linter not found.
///
/// Command selection:
/// * `.rs`        → `cargo check --color never -q` (cwd = nearest workspace root)
/// * `.ts`/`.tsx` → `tsc --noEmit` (cwd = nearest dir containing tsconfig.json)
/// * `.py`        → `python3 -m py_compile <file>` (fast syntax-only check)
///
/// Runs on `crate::GLOBAL_RUNTIME` with a **10-second timeout** so a hanging
/// `cargo` lock or registry fetch can never freeze the stdio MCP loop.
pub(super) fn run_auto_linter(file_path: &str, workspace_roots: &[PathBuf]) -> Option<String> {
    use std::fs;
    use std::path::Path;
    use tokio::process::Command;
    use tokio::time::{Duration, timeout};

    let path = Path::new(file_path.trim());
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    // Resolve the file to an absolute path, handling workspace-prefix notation.
    let abs_file: PathBuf = if path.is_absolute() {
        path.to_path_buf()
    } else if let Some(rest) = file_path.trim().strip_prefix('[') {
        if let Some((_, tail)) = rest.split_once(']') {
            let tail = tail.trim_start_matches('/');
            workspace_roots
                .first()
                .map(|r| r.join(tail))
                .unwrap_or_else(|| path.to_path_buf())
        } else {
            path.to_path_buf()
        }
    } else {
        workspace_roots
            .first()
            .map(|r| r.join(path))
            .unwrap_or_else(|| path.to_path_buf())
    };

    let file_str = abs_file.to_string_lossy().to_string();
    let parent_dir = abs_file
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_default();

    struct LinterSpec {
        bin: String,
        args: Vec<String>,
        cwd: PathBuf,
    }

    fn json_lookup_lint_command(root: &Path, ext: &str) -> Option<String> {
        let path = root.join(".cortex").join("config.json");
        let raw = fs::read_to_string(path).ok()?;
        let value: serde_json::Value = serde_json::from_str(&raw).ok()?;
        let keys = [ext.to_string(), format!(".{ext}")];

        for k in &keys {
            let candidates = [
                value.get("lint_command").and_then(|v| v.get(k)),
                value.get("lint_commands").and_then(|v| v.get(k)),
                value
                    .get("lint")
                    .and_then(|v| v.get("commands"))
                    .and_then(|v| v.get(k)),
                value
                    .get("lint")
                    .and_then(|v| v.get("overrides"))
                    .and_then(|v| v.get(k)),
            ];
            for candidate in candidates {
                if let Some(command) = candidate.and_then(|v| v.as_str()) {
                    let command = command.trim();
                    if !command.is_empty() {
                        return Some(command.to_string());
                    }
                }
            }
        }
        None
    }

    fn toml_lookup_lint_command(root: &Path, ext: &str) -> Option<String> {
        let path = root.join("cortex.toml");
        let raw = fs::read_to_string(path).ok()?;
        let value: toml::Value = toml::from_str(&raw).ok()?;
        let keys = [ext.to_string(), format!(".{ext}")];

        for k in &keys {
            let candidates = [
                value.get("lint_command").and_then(|v| v.get(k)),
                value.get("lint_commands").and_then(|v| v.get(k)),
                value
                    .get("lint")
                    .and_then(|v| v.get("commands"))
                    .and_then(|v| v.get(k)),
                value
                    .get("lint")
                    .and_then(|v| v.get("overrides"))
                    .and_then(|v| v.get(k)),
            ];
            for candidate in candidates {
                if let Some(command) = candidate.and_then(|v| v.as_str()) {
                    let command = command.trim();
                    if !command.is_empty() {
                        return Some(command.to_string());
                    }
                }
            }
        }
        None
    }

    fn resolve_custom_lint_command(
        workspace_roots: &[PathBuf],
        ext: &str,
        abs_file: &Path,
    ) -> Option<(PathBuf, String)> {
        for root in workspace_roots {
            let cmd =
                json_lookup_lint_command(root, ext).or_else(|| toml_lookup_lint_command(root, ext));
            if let Some(command) = cmd {
                let expanded = command
                    .replace("{file}", &abs_file.to_string_lossy())
                    .replace("{ext}", ext)
                    .replace("{workspace}", &root.to_string_lossy());
                return Some((root.clone(), expanded));
            }
        }
        None
    }

    let spec = if let Some((root, command)) =
        resolve_custom_lint_command(workspace_roots, &ext, &abs_file)
    {
        #[cfg(target_os = "windows")]
        let spec = LinterSpec {
            bin: "cmd".to_string(),
            args: vec!["/C".to_string(), command],
            cwd: root,
        };
        #[cfg(not(target_os = "windows"))]
        let spec = LinterSpec {
            bin: "sh".to_string(),
            args: vec!["-c".to_string(), command],
            cwd: root,
        };
        spec
    } else {
        match ext.as_str() {
            "rs" => {
                let cargo_root = abs_file
                    .ancestors()
                    .skip(1)
                    .find(|p| p.join("Cargo.toml").exists())
                    .map(|p| p.to_path_buf())
                    .or_else(|| workspace_roots.first().cloned())
                    .unwrap_or_else(|| parent_dir.clone());
                LinterSpec {
                    bin: "cargo".to_string(),
                    args: vec![
                        "check".to_string(),
                        "--color".to_string(),
                        "never".to_string(),
                        "-q".to_string(),
                    ],
                    cwd: cargo_root,
                }
            }
            "ts" | "tsx" => {
                let ts_root = abs_file
                    .ancestors()
                    .skip(1)
                    .find(|p| p.join("tsconfig.json").exists())
                    .map(|p| p.to_path_buf())
                    .or_else(|| workspace_roots.first().cloned())
                    .unwrap_or_else(|| parent_dir.clone());
                LinterSpec {
                    bin: "tsc".to_string(),
                    args: vec!["--noEmit".to_string()],
                    cwd: ts_root,
                }
            }
            "py" => LinterSpec {
                bin: "python3".to_string(),
                args: vec!["-m".to_string(), "py_compile".to_string(), file_str],
                cwd: parent_dir,
            },
            _ => return None,
        }
    };

    const LINT_TIMEOUT: Duration = Duration::from_secs(10);
    const TIMEOUT_MSG: &str = "⚠️ AUTO-LINT WARNING: Linter timed out after 10 seconds. \
Please double-check your syntax manually.";

    let lint_span = tracing::info_span!(
        "auto_linter",
        file = %file_path,
        linter = %spec.bin,
        cwd = %spec.cwd.display(),
    );

    crate::GLOBAL_RUNTIME.block_on(
        async move {
            tracing::info!(target: "cortex_lint", args = ?spec.args, "auto-linter started");
            let run = async {
                Command::new(&spec.bin)
                    .args(&spec.args)
                    .current_dir(&spec.cwd)
                    .output()
                    .await
            };
            match timeout(LINT_TIMEOUT, run).await {
                Err(_elapsed) => {
                    tracing::error!(target: "cortex_lint", timeout_secs = LINT_TIMEOUT.as_secs(), "auto-linter timed out");
                    Some(TIMEOUT_MSG.to_string())
                }
                Ok(Err(io_error)) => {
                    tracing::error!(target: "cortex_lint", error = %io_error, "auto-linter failed to start");
                    None
                }
                Ok(Ok(o)) if o.status.success() => {
                    tracing::info!(target: "cortex_lint", status = %o.status, "auto-linter completed without errors");
                    None
                }
                Ok(Ok(o)) => {
                    tracing::error!(target: "cortex_lint", status = %o.status, "auto-linter reported errors");
                    let combined = format!(
                        "{}{}",
                        String::from_utf8_lossy(&o.stdout),
                        String::from_utf8_lossy(&o.stderr)
                    );
                    let snippet: String = combined.chars().take(500).collect();
                    if snippet.trim().is_empty() {
                        Some("(linter exited with errors but produced no output)".to_string())
                    } else {
                        Some(snippet)
                    }
                }
            }
        }
        .instrument(lint_span),
    )
}

/// Append auto-lint output to a successful `cortex_act_edit_ast` result.
///
/// Only fires when the edit succeeded (i.e., `result` is `Ok`).  If the
/// linter finds problems the `Ok` variant is **preserved** (it is not
/// turned into an `Err`) — we keep the edit committed and tell the agent
/// what to fix next.
fn maybe_append_lint(
    name: &str,
    args: &Value,
    result: Result<String, String>,
    workspace_roots: &[PathBuf],
) -> Result<String, String> {
    if name != "cortex_act_edit_ast" {
        return result;
    }
    let output = match result {
        Err(e) => return Err(e), // edit already failed — nothing to lint
        Ok(o) => o,
    };

    let file_path = match args
        .get("file")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    {
        Some(f) => f,
        None => return Ok(output),
    };

    match run_auto_linter(file_path, workspace_roots) {
        None => Ok(output),
        Some(errors) => {
            tracing::warn!(
                target: "cortex_lint",
                file = %file_path,
                "Auto-lint detected errors after AST edit"
            );
            Ok(format!(
                "{output}\n\n\
⚠️ AUTO-LINT WARNING: The edited code produced the following errors:\n\
```\n{errors}\n```\n\
Please fix these in your next step."
            ))
        }
    }
}

/// Route `cortex_lsp_manager` calls — LSP hover/goto_def are forwarded to cortex-act,
/// while install_parser needs ast_state and is forwarded to cortex-ast.
fn dispatch_lsp_manager(ast_state: &mut ServerState, args: &Value) -> Result<String, String> {
    let action = args
        .get("action")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            "'action' is required. Must be one of: hover, goto_def, install_parser".to_string()
        })?;

    let roots = ast_state.workspace_roots().to_vec();
    let names = ast_state.workspace_root_names().to_vec();
    let file = args
        .get("file")
        .or_else(|| args.get("file_path"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty());
    let character = args.get("character").or_else(|| args.get("col")).cloned();
    match action {
        "hover" => {
            let file = file.ok_or_else(|| {
                "Error: Action 'hover' requires 'file_path', 'line', and 'col'.".to_string()
            })?;
            let mut remapped = args.clone();
            remapped["file"] = Value::String(file.to_string());
            if let Some(character) = character.clone() {
                remapped["character"] = character;
            }
            if remapped.get("character").is_none() {
                return Err(
                    "Error: Action 'hover' requires 'file_path', 'line', and 'col'.".to_string(),
                );
            }
            cortex_act::act::dispatch::execute_single("cortex_lsp_hover", &remapped, &roots, &names)
        }
        "goto_def" => {
            let file = file.ok_or_else(|| {
                "Error: Action 'goto_def' requires 'file_path', 'line', and 'col'.".to_string()
            })?;
            let mut remapped = args.clone();
            remapped["file"] = Value::String(file.to_string());
            if let Some(character) = character {
                remapped["character"] = character;
            }
            if remapped.get("character").is_none() {
                return Err(
                    "Error: Action 'goto_def' requires 'file_path', 'line', and 'col'.".to_string(),
                );
            }
            cortex_act::act::dispatch::execute_single(
                "cortex_lsp_goto_def",
                &remapped,
                &roots,
                &names,
            )
        }
        "install_parser" => {
            let lang = args
                .get("language")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    "Error: Action 'install_parser' requires 'language' (go/php/cpp/c_sharp/java/ruby/dart).".to_string()
                })?;
            let mapped = serde_json::json!({ "language": lang });
            ast_execute(ast_state, "cortex_manage_ast_languages", &mapped)
        }
        _ => Err(format!(
            "Unsupported lsp_manager action '{action}'. Must be one of: hover, goto_def, install_parser."
        )),
    }
}

/// Route `cortex_code_investigator` calls — exact/semantic search go to cortex-act,
/// analyze_symbol needs ast_state and is forwarded to cortex-ast.
fn dispatch_code_investigator(ast_state: &mut ServerState, args: &Value) -> Result<String, String> {
    let action = args
        .get("action")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            "'action' is required. Must be one of: analyze_symbol, search_exact, search_semantic"
                .to_string()
        })?;

    let roots = ast_state.workspace_roots().to_vec();
    let names = ast_state.workspace_root_names().to_vec();
    match action {
        "analyze_symbol" => {
            let symbol = args
                .get("symbol_name")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    "Error: Action 'analyze_symbol' requires 'symbol_name'.".to_string()
                })?;

            let target_dir = args
                .get("project_path")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    args.get("target_dir")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                })
                .unwrap_or(".");

            let repo_path = args
                .get("project_path")
                .or_else(|| args.get("repoPath"))
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(".");

            let usages = ast_execute(
                ast_state,
                "cortex_symbol_analyzer",
                &serde_json::json!({
                    "action": "find_usages",
                    "symbol_name": symbol,
                    "target_dir": target_dir,
                    "repoPath": repo_path,
                }),
            )?;

            let implementations = ast_execute(
                ast_state,
                "cortex_symbol_analyzer",
                &serde_json::json!({
                    "action": "find_implementations",
                    "symbol_name": symbol,
                    "target_dir": target_dir,
                    "repoPath": repo_path,
                }),
            )?;

            let blast_radius = ast_execute(
                ast_state,
                "cortex_symbol_analyzer",
                &serde_json::json!({
                    "action": "blast_radius",
                    "symbol_name": symbol,
                    "target_dir": target_dir,
                    "repoPath": repo_path,
                }),
            )?;

            let source = if args
                .get("read_source")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                if let Some(path) = args
                    .get("file_path")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                {
                    Some(ast_execute(
                        ast_state,
                        "cortex_symbol_analyzer",
                        &serde_json::json!({
                            "action": "read_source",
                            "path": path,
                            "symbol_name": symbol,
                            "repoPath": repo_path,
                        }),
                    )?)
                } else {
                    None
                }
            } else {
                None
            };

            Ok(serde_json::json!({
                "symbol_name": symbol,
                "target_dir": target_dir,
                "usages": usages,
                "implementations": implementations,
                "blast_radius": blast_radius,
                "source": source,
            })
            .to_string())
        }
        "search_exact" => {
            let q = args
                .get("query")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    "Error: Action 'search_exact' requires 'query' (regex pattern).".to_string()
                })?;
            // Remap: cortex_code_investigator exposes 'query' but cortex_search_exact expects 'regex_pattern'.
            let mut mapped = args.as_object().cloned().unwrap_or_default();
            mapped
                .entry("regex_pattern")
                .or_insert_with(|| serde_json::json!(q));
            cortex_act::act::dispatch::execute_single(
                "cortex_search_exact",
                &serde_json::Value::Object(mapped),
                &roots,
                &names,
            )
        }
        "search_semantic" => {
            if args
                .get("query")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .is_none()
            {
                return Err("Error: Action 'search_semantic' requires 'query'.".to_string());
            }
            cortex_act::act::dispatch::execute_single(
                "cortex_semantic_code_search",
                args,
                &roots,
                &names,
            )
        }
        _ => Err(format!(
            "Unsupported code_investigator action '{action}'. Must be one of: analyze_symbol, search_exact, search_semantic."
        )),
    }
}

/// **not** routable here to prevent infinite recursion.
///
/// Resolution order:
/// 1. Registry hit → gate check → handler dispatch → gate unlock if rules-reader.
/// 2. AST fallthrough → `ast_execute` → gate unlock for `cortex_get_rules`.
pub fn execute_tool(
    ast_state: &mut ServerState,
    name: &str,
    args: &Value,
) -> Result<String, String> {
    // ── cortex_mesh_remote_tool_call (also reachable from inside batch) ───
    // ── cortex_lsp_manager / cortex_code_investigator — need ast_state ──
    if name == "cortex_lsp_manager" {
        return dispatch_lsp_manager(ast_state, args);
    }
    if name == "cortex_code_investigator" {
        return dispatch_code_investigator(ast_state, args);
    }
    // ── cortex_mesh_coordinator remote_call (also reachable from batch) ─
    if name == "cortex_mesh_coordinator" {
        if let Some("remote_call") = args.get("action").and_then(|v| v.as_str()) {
            let target = args["target_project_path"]
                .as_str()
                .filter(|t| !t.is_empty())
                .ok_or_else(|| "'target_project_path' is required".to_string())?;
            let tool_name = args["tool_name"]
                .as_str()
                .filter(|t| !t.is_empty())
                .ok_or_else(|| "'tool_name' is required".to_string())?;
            let mut enriched = args.get("arguments").cloned().unwrap_or_else(|| json!({}));
            if let Some(obj) = enriched.as_object_mut() {
                obj.entry("repoPath")
                    .or_insert_with(|| Value::String(target.to_string()));
                obj.entry("target_project")
                    .or_insert_with(|| Value::String(target.to_string()));
            }
            return execute_tool_with_timeout(ast_state, tool_name, &enriched)
                .map_err(|e| format!("[remote:{target}] {e}"));
        }
    }

    let (registry, _) = get_registry();

    if let Some(tool) = registry.get(name) {
        let _mutation_gate_metadata = tool.is_mutation;

        // ── Pre-edit auto-snapshot (Phase 53) ─────────────────────────────
        maybe_auto_snapshot(name, args, ast_state.workspace_roots());

        // ── Dispatch ──────────────────────────────────────────────────────
        let result = match &tool.handler {
            ToolHandler::Sync(f) => f(
                name,
                args,
                ast_state.workspace_roots(),
                ast_state.workspace_root_names(),
            ),
            ToolHandler::Ast => ast_execute(ast_state, name, args),
        };

        // ── Gate unlock ───────────────────────────────────────────────────
        if result.is_ok() && tool.is_rules_reader {
            mark_rules_read();
        }
        // ── Mirror Mesh broadcast ────────────────────────────────────────
        maybe_broadcast_mirror(name, args, &result);
        // ── Auto-memory ingestion (Phase 47) ─────────────────────────────
        maybe_ingest_memory(name, args, &result);
        // ── Reactive sync bridge (Phase 67) ──────────────────────────────
        maybe_emit_sync_event(name, args, &result);
        // ── Auto-lint feedback (Phase 54) ─────────────────────────────────
        let result = maybe_append_lint(name, args, result, ast_state.workspace_roots());
        return result;
    }

    // ── AST tool fallthrough ──────────────────────────────────────────────
    // Any name not in the registry is forwarded to cortex-ast.
    // ── Pre-edit auto-snapshot (Phase 53, AST fallthrough path) ──────────
    maybe_auto_snapshot(name, args, ast_state.workspace_roots());
    let result = ast_execute(ast_state, name, args);

    // cortex_get_rules is AST-native and also unlocks the mutation gate.
    if result.is_ok() && name == "cortex_get_rules" {
        mark_rules_read();
    }

    // ── Mirror Mesh broadcast (AST fallthrough path) ─────────────────────
    maybe_broadcast_mirror(name, args, &result);
    // ── Auto-memory ingestion (Phase 47, AST fallthrough path) ───────────
    maybe_ingest_memory(name, args, &result);
    // ── Reactive sync bridge (Phase 67, AST fallthrough path) ────────────
    maybe_emit_sync_event(name, args, &result);
    // ── Auto-lint feedback (Phase 54, AST fallthrough path) ──────────────
    let result = maybe_append_lint(name, args, result, ast_state.workspace_roots());

    result
}

fn resolve_tool_timeout_secs(name: &str, args: &Value) -> u64 {
    if let Some(timeout) = args
        .get("timeout_secs")
        .and_then(|value| value.as_u64())
        .filter(|timeout| *timeout > 0)
    {
        return timeout;
    }

    let (registry, _) = get_registry();
    if let Some(tool) = registry.get(name) {
        let metadata_timeout = tool
            .schema
            .get("x_timeout_secs")
            .and_then(|value| value.as_u64())
            .or_else(|| {
                tool.schema
                    .get("timeout_secs")
                    .and_then(|value| value.as_u64())
            })
            .or_else(|| {
                tool.schema
                    .get("metadata")
                    .and_then(|metadata| metadata.get("timeout_secs"))
                    .and_then(|value| value.as_u64())
            })
            .filter(|timeout| *timeout > 0);
        if let Some(timeout) = metadata_timeout {
            return timeout;
        }
    }

    DEFAULT_TOOL_TIMEOUT_SECS
}

fn execute_tool_with_timeout(
    ast_state: &mut ServerState,
    name: &str,
    args: &Value,
) -> Result<String, String> {
    let timeout_secs = resolve_tool_timeout_secs(name, args);
    let timeout_duration = Duration::from_secs(timeout_secs);

    let started = std::time::Instant::now();
    let result = execute_tool(ast_state, name, args);
    if started.elapsed() > timeout_duration {
        Err(format!(
            "{TOOL_TIMEOUT_ERROR}: tool '{name}' exceeded {timeout_secs}s"
        ))
    } else {
        result
    }
}

fn panic_payload_to_string(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        return (*message).to_string();
    }
    if let Some(message) = payload.downcast_ref::<String>() {
        return message.clone();
    }
    "tool panicked with non-string payload".to_string()
}

// ─── Top-level MCP dispatcher ─────────────────────────────────────────────────

/// Route a `tools/call` MCP request to the right handler and return a full
/// JSON-RPC 2.0 response object.
///
/// Two tools remain as special cases before the registry lookup because they
/// need `&mut ast_state` internally (sub-calls go through `execute_tool`):
/// * `cortex_act_batch_execute`     — iterates operations via `execute_tool`.
/// * `cortex_mesh_remote_tool_call` — injects repoPath then calls `execute_tool`.
///
/// All other requests — including every AST, act, mesh, scout, and in-process
/// tool — are handled by a single `execute_tool` → `make_rpc` pipeline.
pub fn dispatch(ast_state: &mut ServerState, id: Value, params: &Value) -> Value {
    let panic_id = id.clone();
    match panic::catch_unwind(AssertUnwindSafe(|| {
        let name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");
        let args = params
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));

        // ── cortex_act_batch_execute ──────────────────────────────────────────
        if name == "cortex_act_batch_execute" {
            use cortex_act::act::batch_executor::{BatchOp, BatchSummary, OpResult};

            let id2 = id.clone();
            let ok = move |t: String| json!({ "jsonrpc":"2.0","id":id,  "result":{"content":[{"type":"text","text":t}],"isError":false} });
            let err = move |e: String| json!({ "jsonrpc":"2.0","id":id2, "result":{"content":[{"type":"text","text":e}],"isError":true} });
            let ops = match args.get("operations").and_then(|v| v.as_array()) {
                Some(a) => a.clone(),
                None => return err("'operations' array required".into()),
            };
            let fail_fast = args
                .get("fail_fast")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let max_chars = args
                .get("max_chars_per_op")
                .and_then(|v| v.as_u64())
                .map(|n| n as usize)
                .unwrap_or(DEFAULT_MAX_OUTPUT_CHARS);
            let mut operations: Vec<BatchOp> = Vec::with_capacity(ops.len());
            for op in &ops {
                let tname = op.get("tool_name").and_then(|v| v.as_str()).unwrap_or("");
                if tname.is_empty() {
                    return err("Each operation must have a 'tool_name'".into());
                }
                operations.push(BatchOp {
                    tool_name: tname.to_string(),
                    parameters: op.get("parameters").cloned().unwrap_or_else(|| json!({})),
                });
            }
            let total = operations.len();
            let mut results = Vec::with_capacity(total);

            for (index, op) in operations.into_iter().enumerate() {
                if op.tool_name == "cortex_act_batch_execute" {
                    let msg = "Nested cortex_act_batch_execute is not allowed".to_string();
                    let chars = msg.chars().count();
                    results.push(OpResult {
                        index,
                        tool_name: op.tool_name,
                        success: false,
                        output: msg,
                        output_chars: chars,
                        truncated: false,
                    });
                    if fail_fast {
                        break;
                    }
                    continue;
                }

                let outcome = execute_tool_with_timeout(ast_state, &op.tool_name, &op.parameters);
                let success = outcome.is_ok();
                let (output, truncated, output_chars) =
                    truncate_batch_output(outcome.unwrap_or_else(|e| e), max_chars);

                results.push(OpResult {
                    index,
                    tool_name: op.tool_name,
                    success,
                    output,
                    output_chars,
                    truncated,
                });

                if fail_fast && !success {
                    break;
                }
            }

            let passed = results.iter().filter(|result| result.success).count();
            let failed = results.iter().filter(|result| !result.success).count();
            let skipped = total - results.len();
            let summary = BatchSummary {
                total,
                passed,
                failed,
                skipped,
                results,
            };
            return ok(serde_json::to_string(&summary).unwrap_or_default());
        }

        // ── cortex_mesh_remote_tool_call ──────────────────────────────────────
        // ── cortex_mesh_coordinator remote_call ──────────────────────────────
        if name == "cortex_mesh_coordinator"
            && args.get("action").and_then(|v| v.as_str()) == Some("remote_call")
        {
            let id2 = id.clone();
            let ok = move |t: String| json!({ "jsonrpc":"2.0","id":id,  "result":{"content":[{"type":"text","text":t}],"isError":false} });
            let err = move |e: String| json!({ "jsonrpc":"2.0","id":id2, "result":{"content":[{"type":"text","text":e}],"isError":true} });
            let target = match args["target_project_path"].as_str() {
                Some(t) if !t.is_empty() => t.to_string(),
                _ => return err("'target_project_path' is required".into()),
            };
            let tool_name = match args["tool_name"].as_str() {
                Some(t) if !t.is_empty() => t.to_string(),
                _ => return err("'tool_name' is required".into()),
            };
            let mut enriched = args.get("arguments").cloned().unwrap_or_else(|| json!({}));
            if let Some(obj) = enriched.as_object_mut() {
                obj.entry("repoPath")
                    .or_insert_with(|| Value::String(target.clone()));
                obj.entry("target_project")
                    .or_insert_with(|| Value::String(target.clone()));
            }
            return match execute_tool_with_timeout(ast_state, &tool_name, &enriched) {
                Ok(t) => ok(t),
                Err(e) => err(format!("[remote:{target}] {e}")),
            };
        }

        // ── All other tools: registry → execute_tool → JSON-RPC envelope ─────
        make_rpc(id, execute_tool_with_timeout(ast_state, name, &args))
    })) {
        Ok(response) => response,
        Err(payload) => {
            let panic_message = panic_payload_to_string(payload);
            json!({
                "jsonrpc": "2.0",
                "id": panic_id,
                "result": {
                    "content": [{
                        "type": "text",
                        "text": format!("TOOL_PANIC: {panic_message}")
                    }],
                    "isError": true
                }
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dispatch_smoke_all_registered_tools_no_panic() {
        let mut ast_state = ServerState::default();
        let mut ordered_names: Vec<String> = all_schemas(&ast_state)
            .into_iter()
            .filter_map(|schema| {
                schema
                    .get("name")
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
            })
            .collect();
        ordered_names.sort();
        ordered_names.dedup();
        assert!(
            ordered_names.len() >= 42,
            "expected at least 42 tools from all_schemas(), found {}",
            ordered_names.len()
        );
        let mut panic_tools: Vec<String> = Vec::new();

        for name in &ordered_names {
            let arguments = if name == "cortex_act_batch_execute" {
                // Keep this safe/non-destructive while still taking the batch code path.
                json!({ "operations": [] })
            } else {
                json!({})
            };

            let response = dispatch(
                &mut ast_state,
                json!(format!("smoke-{name}")),
                &json!({
                    "name": name,
                    "arguments": arguments,
                }),
            );

            assert!(
                response.get("result").is_some(),
                "dispatch did not return MCP result envelope for tool '{}'",
                name
            );

            let text = response
                .get("result")
                .and_then(|v| v.get("content"))
                .and_then(|v| v.as_array())
                .and_then(|arr| arr.first())
                .and_then(|v| v.get("text"))
                .and_then(|v| v.as_str())
                .unwrap_or_default();

            let is_error = response
                .get("result")
                .and_then(|v| v.get("isError"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);

            if is_error && text.starts_with("TOOL_PANIC:") {
                panic_tools.push(name.clone());
            }
        }

        assert!(
            panic_tools.is_empty(),
            "tools triggered panic boundary: {:?}",
            panic_tools
        );
    }

    #[test]
    fn review_diff_execute_tool_no_panic() {
        let mut ast_state = ServerState::default();
        let _ = execute_tool(&mut ast_state, "cortex_review_diff", &json!({}));
    }

    #[test]
    fn review_diff_dispatch_no_panic_boundary() {
        let mut ast_state = ServerState::default();
        let response = dispatch(
            &mut ast_state,
            json!("review-diff-smoke"),
            &json!({
                "name": "cortex_review_diff",
                "arguments": {},
            }),
        );

        let text = response
            .get("result")
            .and_then(|v| v.get("content"))
            .and_then(|v| v.as_array())
            .and_then(|arr| arr.first())
            .and_then(|v| v.get("text"))
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();

        let is_error = response
            .get("result")
            .and_then(|v| v.get("isError"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        assert!(
            !(is_error && text.starts_with("TOOL_PANIC:")),
            "review_diff hit panic boundary: {text}"
        );
    }
}
