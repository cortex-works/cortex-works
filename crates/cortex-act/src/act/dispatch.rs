//! # Central Tool Dispatch — CortexACT
//!
//! Single entry-point `execute_single(tool_name, args)` that dispatches to
//! every registered tool.  Returns `Ok(success_text)` / `Err(error_message)`.
//!
//! Used by:
//!   * `main.rs` – wraps result in a JSON-RPC envelope
//!   * `batch_executor.rs` – calls in a loop, collects per-op results

use serde_json::{Value, json};
use std::panic::{AssertUnwindSafe, catch_unwind};

/// Dispatch a single tool call.
///
/// # Returns
/// * `Ok(text)` – tool succeeded; `text` is the human/agent-readable output.
/// * `Err(msg)` – tool failed; `msg` is a human-readable error string.
pub fn execute_single(name: &str, args: &Value) -> Result<String, String> {
    // ── Convenience helpers ───────────────────────────────────────────────
    macro_rules! req_str {
        ($field:expr) => {
            args.get($field)
                .and_then(|v| v.as_str())
                .ok_or_else(|| format!("'{}' required", $field))?
        };
    }
    macro_rules! req_arr {
        ($field:expr) => {
            args.get($field)
                .and_then(|v| v.as_array())
                .ok_or_else(|| format!("'{}' array required", $field))?
                .clone()
        };
    }

    match name {
        // ── AST Semantic Patcher ──────────────────────────────────────────
        "cortex_act_edit_ast" => {
            let file_str = req_str!("file");
            let edits_val = req_arr!("edits");
            let llm_url = args
                .get("llm_url")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let file_path = std::path::Path::new(file_str);

            let mut edits = Vec::new();
            for item in &edits_val {
                let target = item
                    .get("target")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let action = item
                    .get("action")
                    .and_then(|v| v.as_str())
                    .unwrap_or("replace")
                    .to_string();
                let code = item
                    .get("code")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                if target.is_empty() {
                    return Err("Each edit must have a 'target'".to_string());
                }
                edits.push(crate::act::editor::AstEdit {
                    target,
                    action,
                    code,
                });
            }

            crate::act::editor::apply_ast_edits(file_path, edits, llm_url.as_deref())
                .map(|result| {
                    let preview: String = result.chars().take(500).collect();
                    serde_json::to_string(&json!({
                        "status":  "ok",
                        "message": format!("Applied {} edit(s) to {}", edits_val.len(), file_str),
                        "preview": preview,
                    }))
                    .unwrap_or_default()
                })
                .map_err(|e| format!("cortex_act_edit_ast failed: {}", e))
        }

        // ── Unified File Patcher (Config / Docs / Env) ────────────────────
        "cortex_patch_file" => {
            let file_str = req_str!("file");
            let patch_type = req_str!("type");
            let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("set");
            let target = req_str!("target");

            // Coerce any JSON value type (number, bool, string) → String
            let value_as_string: Option<String> = args.get("value").map(|v| {
                if let Some(s) = v.as_str() {
                    s.to_string()
                } else if let Some(n) = v.as_i64() {
                    n.to_string()
                } else if let Some(n) = v.as_f64() {
                    n.to_string()
                } else if let Some(b) = v.as_bool() {
                    b.to_string()
                } else {
                    v.to_string()
                }
            });

            match patch_type {
                "env" => {
                    let value = value_as_string.as_deref();
                    crate::act::env_patcher::patch_env(file_str, action, target, value)
                        .map_err(|e| format!("cortex_patch_file(env) failed: {}", e))
                }
                "config" => {
                    let value = args.get("value").cloned();
                    crate::act::config_patcher::patch_config(
                        file_str,
                        action,
                        target,
                        value.as_ref(),
                    )
                    .map_err(|e| format!("cortex_patch_file(config) failed: {}", e))
                }
                "docs" => {
                    let content = if action == "delete" {
                        ""
                    } else {
                        value_as_string
                            .as_deref()
                            .ok_or_else(|| "'value' required for docs 'set' action".to_string())?
                    };
                    let level = args
                        .get("heading_level")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(2) as usize;
                    crate::act::docs_patcher::patch_docs(file_str, target, content, level)
                        .map_err(|e| format!("cortex_patch_file(docs) failed: {}", e))
                }
                other => Err(format!(
                    "Unknown patch type: '{}'. Use: config | docs | env",
                    other
                )),
            }
        }

        // ── Async Background Job ───────────────────────────────────────────
        "cortex_act_run_async" => {
            let command = req_str!("command").to_string();
            let cwd = args
                .get("cwd")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let timeout_secs = args
                .get("timeout_secs")
                .and_then(|v| v.as_u64())
                .unwrap_or(300);

            crate::act::job_manager::spawn_job(command, cwd, timeout_secs)
                .map(|r| serde_json::to_string(&r).unwrap_or_default())
                .map_err(|e| format!("cortex_act_run_async failed: {}", e))
        }

        "cortex_check_job" => {
            let job_id = req_str!("job_id");
            crate::act::job_manager::check_job(job_id)
                .map(|r| serde_json::to_string(&r).unwrap_or_default())
                .map_err(|e| format!("cortex_check_job failed: {}", e))
        }

        "cortex_kill_job" => {
            let job_id = req_str!("job_id");
            crate::act::job_manager::kill_job(job_id)
                .map_err(|e| format!("cortex_kill_job failed: {}", e))
        }

        // ── Data Graph Editor (JSON / YAML / TOML) ─────────────────────────
        "cortex_act_edit_data_graph" => {
            let file_str = req_str!("file");
            let edits_val = req_arr!("edits");
            let file_path = std::path::Path::new(file_str);

            let mut edits = Vec::new();
            for item in &edits_val {
                let target = item
                    .get("target")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let action = item
                    .get("action")
                    .and_then(|v| v.as_str())
                    .unwrap_or("set")
                    .to_string();
                let value = item
                    .get("value")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                if target.is_empty() {
                    return Err("Each edit must have a 'target'".to_string());
                }
                edits.push(crate::act::data_editor::DataEdit {
                    target,
                    action,
                    value,
                });
            }

            crate::act::data_editor::apply_data_edits(file_path, edits)
                .map(|_| format!("Successfully patched {}", file_str))
                .map_err(|e| format!("cortex_act_edit_data_graph failed: {}", e))
        }

        // ── Markup Editor (Markdown / HTML / XML) ─────────────────────────
        "cortex_act_edit_markup" => {
            let file_str = req_str!("file");
            let edits_val = req_arr!("edits");
            let file_path = std::path::Path::new(file_str);

            let mut edits = Vec::new();
            for item in &edits_val {
                let target = item
                    .get("target")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let action = item
                    .get("action")
                    .and_then(|v| v.as_str())
                    .unwrap_or("replace")
                    .to_string();
                let code = item
                    .get("code")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                if target.is_empty() {
                    return Err("Each edit must have a 'target'".to_string());
                }
                edits.push(crate::act::markup_editor::MarkupEdit {
                    target,
                    action,
                    code,
                });
            }

            crate::act::markup_editor::apply_markup_edits(file_path, edits)
                .map(|_| format!("Successfully patched {}", file_str))
                .map_err(|e| format!("cortex_act_edit_markup failed: {}", e))
        }

        // ── SQL DDL Surgery ────────────────────────────────────────────────
        "cortex_act_sql_surgery" => {
            let file_str = req_str!("file");
            let edits_val = req_arr!("edits");
            let file_path = std::path::Path::new(file_str);

            let mut edits = Vec::new();
            for item in &edits_val {
                let target = item
                    .get("target")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let action = item
                    .get("action")
                    .and_then(|v| v.as_str())
                    .unwrap_or("replace")
                    .to_string();
                let code = item
                    .get("code")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                if target.is_empty() {
                    return Err("Each edit must have a 'target'".to_string());
                }
                edits.push(crate::act::sql_editor::SqlEdit {
                    target,
                    action,
                    code,
                });
            }

            crate::act::sql_editor::apply_sql_surgery(file_path, edits)
                .map(|_| format!("Successfully patched {}", file_str))
                .map_err(|e| format!("cortex_act_sql_surgery failed: {}", e))
        }

        // ── DuckDB Query ──────────────────────────────────────────────────
        "cortex_act_duckdb_query" => {
            let file_str = req_str!("file");
            let query = req_str!("query");
            let mut_query = args.get("mutation_query").and_then(|v| v.as_str());
            let file_path = std::path::Path::new(file_str);

            // Wrap in catch_unwind so a DuckDB internal abort cannot kill the MCP server.
            let result = catch_unwind(AssertUnwindSafe(|| {
                crate::act::data_query::run_duckdb_query(file_path, query, mut_query)
            }));

            match result {
                Ok(Ok(res)) => Ok(res),
                Ok(Err(e)) => Err(format!("cortex_act_duckdb_query failed: {}", e)),
                Err(_panic) => Err(
                    "cortex_act_duckdb_query: DuckDB panicked — check query syntax and file path"
                        .to_string(),
                ),
            }
        }

        // ── Synchronous Shell Exec ────────────────────────────────────────
        "cortex_act_shell_exec" => {
            let command = req_str!("command");
            let cwd = args.get("cwd").and_then(|v| v.as_str());
            let timeout_secs = args
                .get("timeout_secs")
                .and_then(|v| v.as_u64())
                .unwrap_or(10);

            crate::act::shell_exec::run_sync(command, cwd, timeout_secs)
                .map(|r| serde_json::to_string(&r).unwrap_or_default())
                .map_err(|e| format!("cortex_act_shell_exec failed: {}", e))
        }

        // ── Unknown ───────────────────────────────────────────────────────
        "cortex_memory_retriever" => crate::act::memory_retriever::run(args)
            .map_err(|e| format!("cortex_memory_retriever failed: {e}")),

        "cortex_semantic_code_search" => crate::act::semantic_search::run(args)
            .map_err(|e| format!("cortex_semantic_code_search failed: {e}")),

        "cortex_search_exact" => crate::act::search_exact::run(args)
            .map_err(|e| format!("cortex_search_exact failed: {e}")),

        "cortex_learn_rule" => crate::act::learn_rule::run(args)
            .map_err(|e| format!("cortex_learn_rule failed: {e}")),

        "cortex_generate_skeleton" => crate::act::skeleton::run(args)
            .map_err(|e| format!("cortex_generate_skeleton failed: {e}")),

        "cortex_write_file" => crate::act::write_file::run(args)
            .map_err(|e| format!("cortex_write_file failed: {e}")),

        other => Err(format!(
            "Unknown tool: '{}'. Available: cortex_act_edit_ast, cortex_patch_file, \
             cortex_act_run_async, cortex_check_job, cortex_kill_job, \
             cortex_act_edit_data_graph, cortex_act_edit_markup, cortex_act_sql_surgery, \
             cortex_act_duckdb_query, cortex_act_shell_exec, cortex_act_batch_execute, \
             cortex_memory_retriever, cortex_semantic_code_search, cortex_search_exact, \
             cortex_learn_rule, cortex_generate_skeleton, cortex_write_file",
            other
        )),
    }
}
