//! # Central Tool Dispatch — CortexACT
//!
//! Single entry-point `execute_single(tool_name, args, workspace_roots, workspace_names)` that dispatches to
//! every registered tool.  Returns `Ok(success_text)` / `Err(error_message)`.
//!
//! Used by:
//!   * `main.rs` – wraps result in a JSON-RPC envelope
//!   * `batch_executor.rs` – calls in a loop, collects per-op results

use serde_json::{Value, json};
use std::path::PathBuf;

/// Dispatch a single tool call.
///
/// # Returns
/// * `Ok(text)` – tool succeeded; `text` is the human/agent-readable output.
/// * `Err(msg)` – tool failed; `msg` is a human-readable error string.
pub fn execute_single(
    name: &str,
    args: &Value,
    workspace_roots: &[PathBuf],
    workspace_names: &[String],
) -> Result<String, String> {
    crate::act::pathing::set_workspace_aliases(workspace_roots, workspace_names);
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
            let file_path = crate::act::pathing::resolve_path(workspace_roots, file_str);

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

            crate::act::editor::apply_ast_edits(&file_path, edits, llm_url.as_deref())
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

        // ── Legacy compat shim: cortex_patch_file → cortex_fs_manage action=patch ──
        // Prefer cortex_fs_manage(action=patch) for new code.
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
                "env" | "ini" | "kv" => {
                    let value = value_as_string.as_deref();
                    crate::act::env_patcher::patch_env(file_str, action, target, value)
                        .map_err(|e| format!("cortex_patch_file({patch_type}) failed: {}", e))
                }
                other => Err(format!(
                    "Unknown patch type: '{}'. Use: env | ini | kv",
                    other
                )),
            }
        }

        // ── Unified Job Manager (combines run_async / check / kill) ──────
        // Accepts: { action: "start"|"poll"|"kill", command?, cwd?, timeout_secs?, job_id? }
        "cortex_job_manager" => {
            let action = req_str!("action");
            match action {
                "start" => {
                    let command = req_str!("command").to_string();
                    let cwd = args
                        .get("cwd")
                        .and_then(|v| v.as_str())
                        .map(|s| crate::act::pathing::resolve_path_string(workspace_roots, s));
                    let timeout_secs = args
                        .get("timeout_secs")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(300);
                    crate::act::job_manager::spawn_job(command, cwd, timeout_secs)
                        .map(|r| serde_json::to_string(&r).unwrap_or_default())
                        .map_err(|e| format!("cortex_job_manager(start) failed: {}", e))
                }
                "poll" => {
                    let job_id = req_str!("job_id");
                    crate::act::job_manager::check_job(job_id)
                        .map(|r| serde_json::to_string(&r).unwrap_or_default())
                        .map_err(|e| format!("cortex_job_manager(poll) failed: {}", e))
                }
                "kill" => {
                    let job_id = req_str!("job_id");
                    crate::act::job_manager::kill_job(job_id)
                        .map_err(|e| format!("cortex_job_manager(kill) failed: {}", e))
                }
                "list" => {
                    let jobs = crate::act::job_manager::list_jobs();
                    serde_json::to_string(&jobs).map_err(|e| {
                        format!("cortex_job_manager(list) serialization failed: {}", e)
                    })
                }
                "logs" => {
                    let job_id = req_str!("job_id");
                    let tail_n = args.get("tail_n").and_then(|v| v.as_u64()).unwrap_or(50) as usize;
                    crate::act::job_manager::read_job_log(job_id, tail_n)
                        .map_err(|e| format!("cortex_job_manager(logs) failed: {}", e))
                }
                other => Err(format!(
                    "cortex_job_manager: unknown action '{}'. Use: start | poll | kill | list | logs",
                    other
                )),
            }
        }

        // ── Compat shims: cortex_act_run_async / cortex_check_job / cortex_kill_job → cortex_job_manager ──
        "cortex_act_run_async" => {
            let command = req_str!("command").to_string();
            let cwd = args
                .get("cwd")
                .and_then(|v| v.as_str())
                .map(|s| crate::act::pathing::resolve_path_string(workspace_roots, s));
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
            let file_path = crate::act::pathing::resolve_path(workspace_roots, file_str);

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

            crate::act::data_editor::apply_data_edits(&file_path, edits)
                .map(|_| format!("Successfully patched {}", file_str))
                .map_err(|e| format!("cortex_act_edit_data_graph failed: {}", e))
        }

        // ── Markup Editor (Markdown / HTML / XML) ─────────────────────────
        "cortex_act_edit_markup" => {
            let file_str = req_str!("file");
            let edits_val = req_arr!("edits");
            let file_path = crate::act::pathing::resolve_path(workspace_roots, file_str);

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
                // Accept 'content' as a backward-compat alias for 'code'.
                let code = item
                    .get("code")
                    .or_else(|| item.get("content"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                if target.is_empty() {
                    return Err("Each edit must have a 'target'".to_string());
                }
                // Guard: replace/insert actions MUST supply non-empty code.
                // Without this check a missing 'code' field silently deletes the target.
                if matches!(
                    action.as_str(),
                    "replace" | "insert_before" | "insert_after"
                ) && code.is_empty()
                {
                    return Err(format!(
                        "Action '{}' on target '{}' requires non-empty 'code' (replacement content). \
                         Use the 'code' field (not 'content') for replacement text.",
                        action, target
                    ));
                }
                edits.push(crate::act::markup_editor::MarkupEdit {
                    target,
                    action,
                    code,
                });
            }

            crate::act::markup_editor::apply_markup_edits(&file_path, edits)
                .map(|_| format!("Successfully patched {}", file_str))
                .map_err(|e| format!("cortex_act_edit_markup failed: {}", e))
        }

        // ── SQL DDL Surgery ────────────────────────────────────────────────
        "cortex_act_sql_surgery" => {
            let file_str = req_str!("file");
            let edits_val = req_arr!("edits");
            let file_path = crate::act::pathing::resolve_path(workspace_roots, file_str);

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

            crate::act::sql_editor::apply_sql_surgery(&file_path, edits)
                .map(|_| format!("Successfully patched {}", file_str))
                .map_err(|e| format!("cortex_act_sql_surgery failed: {}", e))
        }

        // ── Synchronous Shell Exec (+ optional manifest-aware diagnostics) ───
        "cortex_act_shell_exec" => {
            let run_diag = args
                .get("run_diagnostics")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let cwd_opt = args.get("cwd").and_then(|v| v.as_str());
            let problem_matcher = args.get("problem_matcher").and_then(|v| v.as_str());
            let resolved_cwd =
                cwd_opt.map(|cwd| crate::act::pathing::resolve_path_string(workspace_roots, cwd));
            let default_cwd = crate::act::pathing::primary_root(workspace_roots)
                .to_string_lossy()
                .into_owned();

            let (command, effective_cwd, timeout_secs): (String, Option<String>, u64) = if run_diag
            {
                let root = resolved_cwd.as_deref().unwrap_or(default_cwd.as_str());
                let base = std::path::Path::new(root);
                let cmd = if base.join("Cargo.toml").exists() {
                    "cargo check 2>&1".to_string()
                } else if base.join("package.json").exists() {
                    "npx tsc --noEmit 2>&1".to_string()
                } else if base.join("go.mod").exists() {
                    "go build ./... 2>&1".to_string()
                } else if base.join("pom.xml").exists() {
                    if base.join("mvnw").exists() {
                        "./mvnw compile -q 2>&1".to_string()
                    } else {
                        "mvn compile -q 2>&1".to_string()
                    }
                } else if base.join("build.gradle").exists()
                    || base.join("build.gradle.kts").exists()
                {
                    if base.join("gradlew").exists() {
                        "./gradlew assemble -q 2>&1".to_string()
                    } else {
                        "gradle assemble -q 2>&1".to_string()
                    }
                } else {
                    return Err(format!(
                        "No supported manifest found in '{}'. \
                         run_diagnostics supports: Cargo.toml, package.json, go.mod, pom.xml, build.gradle.",
                        root
                    ));
                };
                let timeout = args
                    .get("timeout_secs")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(60);
                (cmd, Some(root.to_string()), timeout)
            } else {
                let cmd = args
                    .get("command")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "'command' required (or set run_diagnostics: true)".to_string())?
                    .to_string();
                let timeout = args
                    .get("timeout_secs")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(30);
                (cmd, resolved_cwd, timeout)
            };

            crate::act::shell_exec::run_sync_with_problem_matcher(
                &command,
                effective_cwd.as_deref(),
                timeout_secs,
                problem_matcher,
            )
            .map_err(|e| format!("cortex_act_shell_exec failed: {}", e))
        }

        // ── Unknown ───────────────────────────────────────────────────────
        "cortex_memory_retriever" => {
            let mut remapped = args.clone();
            if let Some(project_path) = args.get("project_path").and_then(|v| v.as_str()) {
                remapped["project_path"] = Value::String(crate::act::pathing::resolve_path_string(
                    workspace_roots,
                    project_path,
                ));
            }
            crate::act::memory_retriever::run(&remapped)
                .map_err(|e| format!("cortex_memory_retriever failed: {e}"))
        }

        "cortex_semantic_code_search" => {
            let mut remapped = args.clone();
            if let Some(project_path) = args.get("project_path").and_then(|v| v.as_str()) {
                remapped["project_path"] = Value::String(crate::act::pathing::resolve_path_string(
                    workspace_roots,
                    project_path,
                ));
            }
            crate::act::semantic_search::run(&remapped, workspace_roots)
                .map_err(|e| format!("cortex_semantic_code_search failed: {e}"))
        }

        "cortex_search_exact" => {
            let mut remapped = args.clone();
            if let Some(project_path) = args.get("project_path").and_then(|v| v.as_str()) {
                remapped["project_path"] = Value::String(crate::act::pathing::resolve_path_string(
                    workspace_roots,
                    project_path,
                ));
            }
            crate::act::search_exact::run(&remapped, workspace_roots)
                .map_err(|e| format!("cortex_search_exact failed: {e}"))
        }

        "cortex_learn_rule" => {
            crate::act::learn_rule::run(args).map_err(|e| format!("cortex_learn_rule failed: {e}"))
        }

        "cortex_mcp_hot_reload" => crate::act::hot_reload::run(args)
            .map_err(|e| format!("cortex_mcp_hot_reload failed: {e}")),
        // Compat shim: old name still routed to same handler
        "cortex_mcp_refresh_tools" => crate::act::hot_reload::run(args)
            .map_err(|e| format!("cortex_mcp_refresh_tools (deprecated) failed: {e}")),

        // ── TDD Test Runner ───────────────────────────────────────
        "cortex_test_runner" => {
            let mut remapped = args.clone();
            if let Some(cwd) = args.get("cwd").and_then(|v| v.as_str()) {
                remapped["cwd"] = Value::String(crate::act::pathing::resolve_path_string(
                    workspace_roots,
                    cwd,
                ));
            }
            crate::act::test_runner::run(&remapped)
                .map_err(|e| format!("cortex_test_runner failed: {e}"))
        }

        // ── Safe FS operations ─────────────────────────────────
        "cortex_fs_manage" => crate::act::fs_manage::run(args, workspace_roots)
            .map_err(|e| format!("cortex_fs_manage failed: {e}")),

        // Compat shims — old standalone tools; now handled by cortex_fs_manage.
        // cortex_patch_file shim lives higher up in this match.
        "cortex_write_file" => {
            // Compat shim: remap file_path → path, inject action=write
            let mut remapped = args.clone();
            if let Some(fp) = args.get("file_path").and_then(|v| v.as_str()) {
                remapped["path"] = serde_json::Value::String(fp.to_string());
            }
            remapped["action"] = serde_json::Value::String("write".to_string());
            crate::act::fs_manage::run(&remapped, workspace_roots)
                .map_err(|e| format!("cortex_write_file (shim) failed: {e}"))
        }

        // ── LSP type-inference bridge ─────────────────────────────────────
        "cortex_lsp_hover" => {
            let mut remapped = args.clone();
            let file = req_str!("file");
            remapped["file"] = Value::String(crate::act::pathing::resolve_path_string(
                workspace_roots,
                file,
            ));
            crate::act::lsp_client::run_hover(&remapped)
                .map_err(|e| format!("cortex_lsp_hover failed: {e}"))
        }

        "cortex_lsp_goto_def" => {
            let mut remapped = args.clone();
            let file = req_str!("file");
            remapped["file"] = Value::String(crate::act::pathing::resolve_path_string(
                workspace_roots,
                file,
            ));
            crate::act::lsp_client::run_goto_def(&remapped)
                .map_err(|e| format!("cortex_lsp_goto_def failed: {e}"))
        }

        // ── Self-review diff (structured, token-efficient) ────────────────
        "cortex_review_diff" => {
            let mut remapped = args.clone();
            if let Some(cwd) = args.get("cwd").and_then(|v| v.as_str()) {
                remapped["cwd"] = Value::String(crate::act::pathing::resolve_path_string(
                    workspace_roots,
                    cwd,
                ));
            }
            crate::act::review_diff::run(&remapped)
                .map_err(|e| format!("cortex_review_diff failed: {e}"))
        }

        // ── Second Brain — vector checkpoint system ───────────────────────
        "cortex_save_checkpoint" => crate::act::checkpoint::run_save(args)
            .map_err(|e| format!("cortex_save_checkpoint failed: {e}")),

        "cortex_search_checkpoint" => crate::act::checkpoint::run_search(args)
            .map_err(|e| format!("cortex_search_checkpoint failed: {e}")),

        // ── Computer Use — vision ─────────────────────────────────────────
        "cortex_act_take_screenshot" => crate::act::computer::take_screenshot(args),

        "cortex_act_capture_sequence" => crate::act::computer::capture_sequence(args),

        // ── Computer Use — input injection ────────────────────────────────
        "cortex_act_click_mouse" => crate::act::computer::click_mouse(args),

        "cortex_act_type_keyboard" => crate::act::computer::type_keyboard(args),

        "cortex_act_press_key" => crate::act::computer::press_key(args),

        // ── Phase 27: Structured Data Engine ─────────────────────────────────
        "cortex_os_data_schema" => crate::act::data::schema(args),

        "cortex_os_data_query" => crate::act::data::query(args),

        // ── Phase 30: Data Janitor V2 — Transform & Export ────────────────
        "cortex_os_data_transform" => crate::act::data::transform(args),

        // ── Phase 31: Legacy Whisperer — Bulk Scaffold ───────────────────────
        "cortex_act_bulk_scaffold" => crate::act::scaffold::bulk_scaffold(args),

        // ── Phase 22: OS Avatar — window list, targeted screenshot, macro ─
        "cortex_os_list_windows" => crate::act::computer::list_windows(args),

        "cortex_os_take_screenshot" => crate::act::computer::os_take_screenshot(args),

        "cortex_os_mouse_macro" => crate::act::computer::mouse_macro(args),

        other => Err(format!(
            "Unknown tool: '{}'. Available: cortex_act_edit_ast, cortex_fs_manage, \
             cortex_job_manager, \
             cortex_act_edit_data_graph, cortex_act_edit_markup, cortex_act_sql_surgery, \
             cortex_act_shell_exec, cortex_act_batch_execute, \
             cortex_memory_retriever, cortex_semantic_code_search, cortex_search_exact, \
             cortex_learn_rule, cortex_mcp_hot_reload, \
             cortex_lsp_hover, cortex_lsp_goto_def, \
             cortex_save_checkpoint, cortex_search_checkpoint, \
             cortex_act_take_screenshot, cortex_act_capture_sequence, \
             cortex_act_click_mouse, cortex_act_type_keyboard, cortex_act_press_key, \
             cortex_os_list_windows, cortex_os_take_screenshot, cortex_os_mouse_macro, \
             cortex_os_data_schema, cortex_os_data_query, cortex_os_data_transform, \
             cortex_act_bulk_scaffold",
            other
        )),
    }
}
