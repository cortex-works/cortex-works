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
pub mod mesh;
pub mod registry;

mod compressor;
mod db_rules;
mod responder;

use std::collections::HashMap;
use std::sync::OnceLock;

use cortexast::server::ServerState;
use registry::{CortexTool, ToolHandler};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};

// ─── Mutation gate ────────────────────────────────────────────────────────────

static HAS_READ_RULES: AtomicBool = AtomicBool::new(false);

const RULES_GATE_ERROR: &str = "CRITICAL FAILURE: You attempted to modify the \
system without reading the rules first. You MUST read active DB rules first via \
ONE of: 'cortex_memory_retriever' OR 'cortex_get_rules' OR resource read \
'cortex://rules/active'.";

pub fn mark_rules_read() {
    HAS_READ_RULES.store(true, Ordering::SeqCst);
}

// ─── Global registry ─────────────────────────────────────────────────────────

/// `(map, ordered_names)` — map for O(1) dispatch; vec preserves declaration
/// order for `tools/list` (act → mesh → scout, matching previous schema order).
static TOOL_REGISTRY: OnceLock<(HashMap<String, CortexTool>, Vec<String>)> = OnceLock::new();

fn get_registry() -> &'static (HashMap<String, CortexTool>, Vec<String>) {
    TOOL_REGISTRY.get_or_init(build_registry)
}

// ── Handler shims (stateless; capture no state) ───────────────────────────────

fn scout_handler(name: &str, args: &Value) -> Result<String, String> {
    cortex_scout::scout::dispatch(name, args).map_err(|e| e.to_string())
}

fn compressor_handler(_name: &str, args: &Value) -> Result<String, String> {
    compressor::run(args)
}

fn responder_handler(_name: &str, args: &Value) -> Result<String, String> {
    responder::run(args)
}

// ── build_registry ────────────────────────────────────────────────────────────

/// Assemble the global tool registry from all sub-systems.
///
/// Insertion order within each group is preserved via the parallel `order` vec.
/// Tools are partitioned:
/// * **act**      — tools including cortex_prompt_compressor + cortex_respond
///                  (these two get their handlers overridden to in-process shims).
/// * **mesh**     — 3 tools; `cortex_mesh_remote_tool_call` and
///                  `cortex_act_batch_execute` are intercepted in `dispatch`
///                  before reaching `execute_tool`, so their registry entries
///                  are schema-only.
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

    // ── Scout tools (external crate — cannot add register_tools() there) ──
    for schema in cortex_scout::scout::tools() {
        let name = schema["name"].as_str().unwrap_or("").to_string();
        if name.is_empty() {
            continue;
        }
        order.push(name.clone());
        map.insert(
            name.clone(),
            CortexTool {
                name,
                schema,
                handler: ToolHandler::Sync(scout_handler),
                is_rules_reader: false,
                is_mutation: false,
            },
        );
    }

    // NOTE: Obsolete compat shims (cortex_write_file, cortex_patch_file,
    // cortex_act_run_async, cortex_check_job, cortex_kill_job,
    // cortex_mcp_refresh_tools) have been removed.  Use the grouped tools
    // with explicit action parameters instead:
    //   • cortex_fs_manage(action=write|patch|mkdir|delete|rename|move|copy)
    //   • cortex_job_manager(action=start|poll|kill)
    //   • cortex_mcp_hot_reload  (was cortex_mcp_refresh_tools)

    (map, order)
}

// ─── Inner helpers ────────────────────────────────────────────────────────────

/// Call an AST tool via `ServerState::tool_call` and unwrap the content text.
fn ast_execute(ast_state: &mut ServerState, name: &str, args: &Value) -> Result<String, String> {
    let params = json!({ "name": name, "arguments": args });
    let resp = ast_state.tool_call(Value::Null, &params);

    if let Some(msg) = resp
        .get("error")
        .and_then(|e| e.get("message"))
        .and_then(|m| m.as_str())
    {
        return Err(msg.to_string());
    }

    let text = resp["result"]["content"]
        .as_array()
        .and_then(|arr| arr.first())
        .and_then(|c| c["text"].as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| {
            serde_json::to_string(&resp["result"]).unwrap_or_default()
        });

    if resp["result"]["isError"].as_bool().unwrap_or(false) {
        Err(text)
    } else {
        Ok(text)
    }
}

/// Wrap a `Result<String, String>` into a JSON-RPC 2.0 response object.
#[inline]
fn make_rpc(id: Value, result: Result<String, String>) -> Value {
    match result {
        Ok(t) => json!({
            "jsonrpc": "2.0", "id": id,
            "result": { "content": [{ "type":"text","text": t }], "isError": false }
        }),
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

    // AST tools first — from ServerState; de-duplicate against registry.
    let ast_resp = ast_state.tool_list(Value::Null);
    let mut all: Vec<Value> = ast_resp["result"]["tools"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter(|s| {
                    !registry.contains_key(s["name"].as_str().unwrap_or(""))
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
    if name == "cortex_mesh_remote_tool_call" {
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
        return execute_tool(ast_state, tool_name, &enriched)
            .map_err(|e| format!("[remote:{target}] {e}"));
    }

    let (registry, _) = get_registry();

    if let Some(tool) = registry.get(name) {
        // ── Mutation gate ─────────────────────────────────────────────────
        if tool.is_mutation && !HAS_READ_RULES.load(Ordering::SeqCst) {
            return Err(RULES_GATE_ERROR.to_string());
        }

        // ── Dispatch ──────────────────────────────────────────────────────
        let result = match &tool.handler {
            ToolHandler::Sync(f) => f(name, args),
            ToolHandler::Ast => ast_execute(ast_state, name, args),
        };

        // ── Gate unlock ───────────────────────────────────────────────────
        if result.is_ok() && tool.is_rules_reader {
            mark_rules_read();
        }

        return result;
    }

    // ── AST tool fallthrough ──────────────────────────────────────────────
    // Any name not in the registry is forwarded to cortex-ast.
    let result = ast_execute(ast_state, name, args);

    // cortex_get_rules is AST-native and also unlocks the mutation gate.
    if result.is_ok() && name == "cortex_get_rules" {
        mark_rules_read();
    }

    result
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
    let name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");
    let args = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));

    // ── cortex_act_batch_execute ──────────────────────────────────────────
    if name == "cortex_act_batch_execute" {
        let id2 = id.clone();
        let ok = move |t: String| {
            json!({ "jsonrpc":"2.0","id":id,  "result":{"content":[{"type":"text","text":t}],"isError":false} })
        };
        let err = move |e: String| {
            json!({ "jsonrpc":"2.0","id":id2, "result":{"content":[{"type":"text","text":e}],"isError":true} })
        };
        let ops = match args.get("operations").and_then(|v| v.as_array()) {
            Some(a) => a.clone(),
            None => return err("'operations' array required".into()),
        };
        let mut results: Vec<Value> = Vec::with_capacity(ops.len());
        for op in &ops {
            let tname = op.get("tool_name").and_then(|v| v.as_str()).unwrap_or("");
            let targs = op.get("parameters").cloned().unwrap_or_else(|| json!({}));
            let r = execute_tool(ast_state, tname, &targs);
            results.push(
                json!({ "tool": tname, "ok": r.is_ok(), "output": r.unwrap_or_else(|e| e) }),
            );
        }
        return ok(serde_json::to_string(&results).unwrap_or_default());
    }

    // ── cortex_mesh_remote_tool_call ──────────────────────────────────────
    if name == "cortex_mesh_remote_tool_call" {
        let id2 = id.clone();
        let ok = move |t: String| {
            json!({ "jsonrpc":"2.0","id":id,  "result":{"content":[{"type":"text","text":t}],"isError":false} })
        };
        let err = move |e: String| {
            json!({ "jsonrpc":"2.0","id":id2, "result":{"content":[{"type":"text","text":e}],"isError":true} })
        };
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
        return match execute_tool(ast_state, &tool_name, &enriched) {
            Ok(t) => ok(t),
            Err(e) => err(format!("[remote:{target}] {e}")),
        };
    }

    // ── All other tools: registry → execute_tool → JSON-RPC envelope ─────
    make_rpc(id, execute_tool(ast_state, name, &args))
}
