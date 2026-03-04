//! Tool registry and dispatcher for `cortex-mcp`.
//!
//! - [`all_schemas`] — merges tool schemas from all library crates.
//! - [`dispatch`]    — routes a `tools/call` to the right crate.
//! - [`execute_tool`] — inner dispatch returning `Result<String, String>`, used
//!                      by `cortex_act_batch_execute` and `cortex_mesh_remote_tool_call`.

pub mod act;
mod compressor;
mod db_rules;
pub mod mesh;
mod responder;

use cortexast::server::ServerState;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};

static HAS_READ_RULES: AtomicBool = AtomicBool::new(false);

const RULES_GATE_ERROR: &str = "CRITICAL FAILURE: You attempted to modify the system without reading the rules first. You MUST read active DB rules first via ONE of: 'cortex_memory_retriever' OR 'cortex_get_rules' OR resource read 'cortex://rules/active'.";

pub fn mark_rules_read() {
    HAS_READ_RULES.store(true, Ordering::SeqCst);
}

fn is_rules_reader_tool(name: &str) -> bool {
    name == "cortex_memory_retriever"
}

fn is_modification_tool(name: &str) -> bool {
    matches!(
        name,
        "cortex_act_edit_ast"
            | "cortex_act_edit_data_graph"
            | "cortex_act_edit_markup"
            | "cortex_act_sql_surgery"
            | "cortex_fs_manage"
            | "cortex_act_shell_exec"
            | "cortex_patch_file"
            | "cortex_write_file"
            | "cortex_job_manager"
            | "cortex_act_run_async"
    )
}

fn ensure_rules_gate(name: &str) -> Result<(), String> {
    if is_modification_tool(name) && !HAS_READ_RULES.load(Ordering::SeqCst) {
        return Err(RULES_GATE_ERROR.to_string());
    }
    Ok(())
}

fn mark_rules_if_success(name: &str, result: &Result<String, String>) {
    if result.is_ok() && is_rules_reader_tool(name) {
        mark_rules_read();
    }
}

// ─── Combined tools/list ──────────────────────────────────────────────────────

/// Return the merged tool schema array for all 34 tools.
/// Order: cortex-ast (9) · cortex-act (15) · cortex-mesh (3) · cortex-scout (7)
pub fn all_schemas(ast_state: &ServerState) -> Vec<Value> {
    let ast_resp = ast_state.tool_list(Value::Null);
    let mut all = ast_resp["result"]["tools"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    all.extend(act::tools());
    all.extend(mesh::tools());
    all.extend(cortex_scout::scout::tools());
    all
}

// ─── Inner result dispatch ────────────────────────────────────────────────────

/// Execute any tool and return its text output as `Ok(text)` or `Err(message)`.
///
/// This is the kernel used by both:
/// * `cortex_act_batch_execute` — iterates operations calling this for each one.
/// * `cortex_mesh_remote_tool_call` — injects `repoPath` then calls this.
///
/// Rules:
/// * `cortex_act_batch_execute` and `cortex_mesh_remote_tool_call` are **not**
///   routable here (they are handled one level up to avoid infinite recursion).
/// * For cortex-ast tools, the full JSON-RPC response from `ServerState::tool_call`
///   is unwrapped to its inner text content.
pub fn execute_tool(
    ast_state: &mut ServerState,
    name: &str,
    args: &Value,
) -> Result<String, String> {
    // ── cortex_prompt_compressor ──────────────────────────────────────────
    if name == "cortex_prompt_compressor" {
        return compressor::run(args).map_err(|e| e);
    }

    // ── cortex_respond (headless output router) ───────────────────────────
    if name == "cortex_respond" {
        return responder::run(args).map_err(|e| e);
    }


    // ── cortex-act tools ──────────────────────────────────────────────────
    if act::TOOL_NAMES.contains(&name) {
        ensure_rules_gate(name)?;
        let result = cortex_act::act::dispatch::execute_single(name, args);
        mark_rules_if_success(name, &result);
        return result;
    }

    // ── cortex-mesh tools ─────────────────────────────────────────────────
    if mesh::TOOL_NAMES.contains(&name) {
        return cortex_mesh::dispatch(name, args);
    }

    // ── cortex-scout tools ───────────────────────────────────────────────
    if cortex_scout::scout::TOOL_NAMES.contains(&name) {
        return cortex_scout::scout::dispatch(name, args).map_err(|e| e.to_string());
    }

    // ── cortex-ast tools (default) ────────────────────────────────────────
    // Build a synthetic MCP params object and call tool_call with a null id.
    // Then unwrap the content text from the standard response envelope.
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
        .unwrap_or_else(|| serde_json::to_string(&resp["result"]).unwrap_or_default());

    if resp["result"]["isError"].as_bool().unwrap_or(false) {
        return Err(text);
    }

    Ok(text)
}

// ─── Top-level MCP dispatcher ─────────────────────────────────────────────────

/// Route a `tools/call` MCP request to the right crate and return a full
/// JSON-RPC 2.0 response object.
pub fn dispatch(ast_state: &mut ServerState, id: Value, params: &Value) -> Value {
    let name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");
    let args = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));

    // ── cortex_act_batch_execute (global scope) ───────────────────────────
    // Each operation in the batch is dispatched through execute_tool, which
    // means AST + Act + Mesh tools can all be mixed in a single batch request.
    if name == "cortex_act_batch_execute" {
        let id2 = id.clone();
        let ok = move |t: String| json!({ "jsonrpc":"2.0","id":id, "result":{"content":[{"type":"text","text":t}],"isError":false} });
        let err = move |e: String| json!({ "jsonrpc":"2.0","id":id2,"result":{"content":[{"type":"text","text":e}],"isError":true} });
        let ops = match args.get("operations").and_then(|v| v.as_array()) {
            Some(a) => a.clone(),
            None => return err("'operations' array required".into()),
        };
        // For loop (not iter().map) — `execute_tool` takes `&mut ast_state`
        // which can't be captured by a FnMut closure called multiple times.
        let mut results: Vec<Value> = Vec::with_capacity(ops.len());
        for op in &ops {
            let tname = op.get("tool_name").and_then(|v| v.as_str()).unwrap_or("");
            let targs = op.get("parameters").cloned().unwrap_or_else(|| json!({}));
            let r = execute_tool(ast_state, tname, &targs);
            results
                .push(json!({ "tool": tname, "ok": r.is_ok(), "output": r.unwrap_or_else(|e| e) }));
        }
        return ok(serde_json::to_string(&results).unwrap_or_default());
    }

    // ── cortex_mesh_remote_tool_call (in-process, no IPC) ─────────────────
    // Since we are a single Monorepo binary, there is no need to spawn a child
    // process.  We inject `repoPath` + `target_project` into the arguments so
    // AST tools operate on the remote project, then call execute_tool directly —
    // 100× faster than IPC and zero extra RAM.
    if name == "cortex_mesh_remote_tool_call" {
        let id2 = id.clone();
        let ok = move |t: String| json!({ "jsonrpc":"2.0","id":id, "result":{"content":[{"type":"text","text":t}],"isError":false} });
        let err = move |e: String| json!({ "jsonrpc":"2.0","id":id2,"result":{"content":[{"type":"text","text":e}],"isError":true} });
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
    // ── cortex_prompt_compressor (in-process, no cortex-act round-trip) ───────
    if name == "cortex_prompt_compressor" {
        let id2 = id.clone();
        let ok  = move |t: String| json!({ "jsonrpc":"2.0","id":id,  "result":{"content":[{"type":"text","text":t}],"isError":false} });
        let err = move |e: String| json!({ "jsonrpc":"2.0","id":id2, "result":{"content":[{"type":"text","text":e}],"isError":true} });
        return match compressor::run(&args) {
            Ok(t)  => ok(t),
            Err(e) => err(e),
        };
    }

    // ── cortex_respond (headless output router) ──────────────────────────
    if name == "cortex_respond" {
        let id2 = id.clone();
        let ok  = move |t: String| json!({ "jsonrpc":"2.0","id":id,  "result":{"content":[{"type":"text","text":t}],"isError":false} });
        let err = move |e: String| json!({ "jsonrpc":"2.0","id":id2, "result":{"content":[{"type":"text","text":e}],"isError":true} });
        return match responder::run(&args) {
            Ok(t)  => ok(t),
            Err(e) => err(e),
        };
    }

    // ── cortex-act tools ─────────────────────────────────────────────────
    if act::TOOL_NAMES.contains(&name) {
        let id2 = id.clone();
        let ok = move |t: String| json!({ "jsonrpc":"2.0","id":id, "result":{"content":[{"type":"text","text":t}],"isError":false} });
        let err = move |e: String| json!({ "jsonrpc":"2.0","id":id2,"result":{"content":[{"type":"text","text":e}],"isError":true} });
        if let Err(e) = ensure_rules_gate(name) {
            return err(e);
        }
        let result = cortex_act::act::dispatch::execute_single(name, &args);
        mark_rules_if_success(name, &result);
        return match result {
            Ok(t) => ok(t),
            Err(e) => err(e),
        };
    }

    // ── cortex-mesh tools ────────────────────────────────────────────────
    if mesh::TOOL_NAMES.contains(&name) {
        let id2 = id.clone();
        let ok = move |t: String| json!({ "jsonrpc":"2.0","id":id, "result":{"content":[{"type":"text","text":t}],"isError":false} });
        let err = move |e: String| json!({ "jsonrpc":"2.0","id":id2,"result":{"content":[{"type":"text","text":e}],"isError":true} });
        return match cortex_mesh::dispatch(name, &args) {
            Ok(t) => ok(t),
            Err(e) => err(e),
        };
    }

    // ── cortex-scout tools ──────────────────────────────────────────────
    if cortex_scout::scout::TOOL_NAMES.contains(&name) {
        let id2 = id.clone();
        let ok = move |t: String| json!({ "jsonrpc":"2.0","id":id, "result":{"content":[{"type":"text","text":t}],"isError":false} });
        let err = move |e: String| json!({ "jsonrpc":"2.0","id":id2,"result":{"content":[{"type":"text","text":e}],"isError":true} });
        return match cortex_scout::scout::dispatch(name, &args) {
            Ok(t) => ok(t),
            Err(e) => err(format!("[scout] {e}")),
        };
    }

    // ── Rules reader via cortex-ast ───────────────────────────────────────
    if name == "cortex_get_rules" {
        let resp = ast_state.tool_call(id, params);
        let is_error = resp
            .get("result")
            .and_then(|r| r.get("isError"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if !is_error {
            mark_rules_read();
        }
        return resp;
    }

    // ── cortex-ast tools (default) ──────────────────────────────────────
    // `id` is guaranteed not moved — none of the above if-blocks executed a
    // return that consumed `id` (each if-block has its own `id2 = id.clone()`).
    ast_state.tool_call(id, params)
}
