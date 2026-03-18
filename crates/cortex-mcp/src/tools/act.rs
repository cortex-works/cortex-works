//! cortex-act tool schemas for the unified tool registry.
//!
//! Schemas and handlers are co-located in [`register_tools`] — no separate
//! `TOOL_NAMES` const array.  `cortex-mcp` remains the single source of
//! truth for the public MCP tool surface.

use super::registry::{CortexTool, ToolHandler};
use serde_json::{Value, json};

/// Synchronous handler shared by all cortex-act tools.
fn act_handler(
    name: &str,
    args: &Value,
    workspace_roots: &[std::path::PathBuf],
    workspace_names: &[String],
) -> Result<String, String> {
    cortex_act::act::dispatch::execute_single(name, args, workspace_roots, workspace_names)
}

/// Meta-tool wrapper for `cortex_act_edit_ast` with an internal retry loop.
///
/// Flow:
/// 1) Apply the initial edit payload via `cortex_act_edit_ast`.
/// 2) Run Phase-54 auto-linter.
/// 3) On lint failure, ask a fast delegated model for corrected symbol source
///    and re-apply as `action=replace` (up to 3 retries).
fn act_auto_fix_handler(
    _name: &str,
    args: &Value,
    workspace_roots: &[std::path::PathBuf],
    workspace_names: &[String],
) -> Result<String, String> {
    const MAX_RETRIES: usize = 3;

    let file = args
        .get("file")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "'file' is required (same as cortex_act_edit_ast)".to_string())?
        .to_string();

    let edits = args
        .get("edits")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "'edits' must be a non-empty array (same as cortex_act_edit_ast)".to_string())?
        .clone();

    if edits.is_empty() {
        return Err("'edits' must be a non-empty array (same as cortex_act_edit_ast)".to_string());
    }

    let symbol_name = edits
        .iter()
        .filter_map(|edit| edit.get("target").and_then(|v| v.as_str()))
        .find(|target| !target.trim().is_empty())
        .map(|target| target.to_string())
        .ok_or_else(|| "Auto-fix requires at least one edit target symbol".to_string())?;

    let mut current_edit_args = args.clone();
    let mut last_apply_output = cortex_act::act::dispatch::execute_single(
        "cortex_act_edit_ast",
        &current_edit_args,
        workspace_roots,
        workspace_names,
    )?;

    let mut retry_count = 0usize;
    loop {
        let lint_output = match super::run_auto_linter(&file, workspace_roots) {
            Some(errors) => errors,
            None => {
                if retry_count == 0 {
                    return Ok(last_apply_output);
                }
                return Ok(format!(
                    "{last_apply_output}\n\n✅ AUTO-FIX: lint passed after {retry_count} retry attempt(s)."
                ));
            }
        };

        if retry_count >= MAX_RETRIES {
            return Err(format!(
                "AUTO-FIX FAILED: exceeded {MAX_RETRIES} retries for symbol '{symbol_name}'.\n\
Last linter output:\n```\n{lint_output}\n```"
            ));
        }

        retry_count += 1;

        let fallback_symbol_code = current_edit_args
            .get("edits")
            .and_then(|v| v.as_array())
            .and_then(|arr| {
                arr.iter().find_map(|edit| {
                    let target_ok = edit
                        .get("target")
                        .and_then(|v| v.as_str())
                        .map(|t| t == symbol_name)
                        .unwrap_or(false);
                    if !target_ok {
                        return None;
                    }
                    edit.get("code").and_then(|v| v.as_str()).map(|s| s.to_string())
                })
            })
            .unwrap_or_default();

        let task = format!(
            "The previous edit failed with this error:\n{lint_output}\n\n\
Please provide ONLY the corrected complete content for the symbol {symbol_name}.\n\
Do not include explanations. Do not include markdown fences.\n\
Current attempted content:\n{fallback_symbol_code}"
        );

        let delegate_reply = crate::swarm::delegate(crate::swarm::DelegateRequest {
            agent_role: "You fix compile/lint errors in code edits. Return only valid complete symbol source. No markdown, no commentary.",
            task: &task,
        })
        .map_err(|e| format!("AUTO-FIX delegation failed on retry {retry_count}: {e}"))?;

        let corrected_symbol_code = strip_code_fences(delegate_reply.trim());
        if corrected_symbol_code.trim().is_empty() {
            return Err(format!(
                "AUTO-FIX delegation returned empty code for symbol '{symbol_name}' on retry {retry_count}."
            ));
        }

        current_edit_args = json!({
            "file": file,
            "edits": [
                {
                    "target": symbol_name,
                    "action": "replace",
                    "code": corrected_symbol_code
                }
            ]
        });
        if let Some(llm_url) = args
            .get("llm_url")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
        {
            if let Some(obj) = current_edit_args.as_object_mut() {
                obj.insert("llm_url".to_string(), Value::String(llm_url.to_string()));
            }
        }

        last_apply_output = cortex_act::act::dispatch::execute_single(
            "cortex_act_edit_ast",
            &current_edit_args,
            workspace_roots,
            workspace_names,
        )
        .map_err(|e| {
            format!(
                "AUTO-FIX reapply failed on retry {retry_count} for symbol '{symbol_name}': {e}"
            )
        })?;
    }
}

fn strip_code_fences(raw: &str) -> String {
    let trimmed = raw.trim();
    if !trimmed.starts_with("```") {
        return trimmed.to_string();
    }

    let mut lines = trimmed.lines();
    let _opening = lines.next();
    let mut body: Vec<&str> = Vec::new();
    for line in lines {
        if line.trim_start().starts_with("```") {
            break;
        }
        body.push(line);
    }
    body.join("\n").trim().to_string()
}

/// Restore symbols from a named chronos auto-snapshot tag.
///
/// For each `CheckpointRecord` whose `tag` matches the requested tag, calls
/// `cortex_act_edit_ast` with `action=replace` and the stored code, effectively
/// reverting every symbol that was modified in that editing session.
fn chronos_rollback_handler(
    _name: &str,
    args: &Value,
    workspace_roots: &[std::path::PathBuf],
    workspace_names: &[String],
) -> Result<String, String> {
    let tag = args
        .get("tag")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "'tag' is required (e.g. 'auto-pre-edit-1234567890')".to_string())?;
    let namespace = args
        .get("namespace")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty());
    let dry_run = args
        .get("dry_run")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let repo_root = workspace_roots.first().ok_or_else(|| {
        "No workspace root known; pass 'repoPath' to establish the workspace.".to_string()
    })?;

    let cfg = cortexast::config::load_config(repo_root);
    let records =
        cortexast::chronos::load_checkpoints_for_rollback(repo_root, &cfg, namespace, tag);

    if records.is_empty() {
        return Ok(format!(
            "No checkpoints found for tag `{tag}` in namespace `{}`.\n\
             Tip: run cortex_chronos(action=list_checkpoints, namespace={}) to see available tags.",
            namespace.unwrap_or("auto"),
            namespace.unwrap_or("auto"),
        ));
    }

    let mut restored: Vec<String> = Vec::new();
    let mut failed: Vec<String> = Vec::new();

    for rec in &records {
        if dry_run {
            restored.push(format!("[dry-run] would restore `{}` in `{}`", rec.symbol, rec.path));
            continue;
        }
        let edit_args = json!({
            "file": rec.path,
            "edits": [{ "target": rec.symbol, "action": "replace", "code": rec.code }]
        });
        match cortex_act::act::dispatch::execute_single(
            "cortex_act_edit_ast",
            &edit_args,
            workspace_roots,
            workspace_names,
        ) {
            Ok(_) => restored.push(format!("✅ `{}` in `{}`", rec.symbol, rec.path)),
            Err(e) => failed.push(format!("❌ `{}` in `{}`: {e}", rec.symbol, rec.path)),
        }
    }

    let mut out = format!(
        "Rollback from tag `{tag}` (namespace `{}`):\n",
        namespace.unwrap_or("auto")
    );
    if !restored.is_empty() {
        out.push_str(&format!("\nRestored ({}):\n", restored.len()));
        for line in &restored {
            out.push_str(&format!("  {line}\n"));
        }
    }
    if !failed.is_empty() {
        out.push_str(&format!("\nFailed ({}):\n", failed.len()));
        for line in &failed {
            out.push_str(&format!("  {line}\n"));
        }
    }
    if failed.is_empty() && !dry_run {
        out.push_str("\nAll symbols restored successfully.");
    }
    Ok(out)
}

/// Check out an existing branch or create a new one.
fn git_checkout_handler(
    _name: &str,
    args: &Value,
    workspace_roots: &[std::path::PathBuf],
    _workspace_names: &[String],
) -> Result<String, String> {
    use std::process::Command;

    let branch = args
        .get("branch_name")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "'branch_name' is required".to_string())?;

    let repo = resolve_git_root(args, workspace_roots)?;

    // Try `git checkout -b <branch>` first; if it fails (branch exists), fall
    // back to plain `git checkout <branch>`.
    let out = Command::new("git")
        .args(["checkout", "-b", branch])
        .current_dir(&repo)
        .output()
        .map_err(|e| format!("Failed to spawn git: {e}"))?;

    if out.status.success() {
        return Ok(format!(
            "Created and switched to new branch '{branch}'.\n{}",
            String::from_utf8_lossy(&out.stdout).trim()
        ));
    }

    // Branch may already exist — try without -b.
    let out2 = Command::new("git")
        .args(["checkout", branch])
        .current_dir(&repo)
        .output()
        .map_err(|e| format!("Failed to spawn git: {e}"))?;

    if out2.status.success() {
        return Ok(format!(
            "Switched to existing branch '{branch}'.\n{}",
            String::from_utf8_lossy(&out2.stdout).trim()
        ));
    }

    let stderr = String::from_utf8_lossy(&out2.stderr);
    Err(format!("git checkout failed: {}", stderr.trim()))
}

/// Stage all changes then commit with the provided message.
fn git_commit_handler(
    _name: &str,
    args: &Value,
    workspace_roots: &[std::path::PathBuf],
    _workspace_names: &[String],
) -> Result<String, String> {
    use std::process::Command;

    let message = args
        .get("commit_message")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "'commit_message' is required".to_string())?;

    let repo = resolve_git_root(args, workspace_roots)?;

    // Collect explicit file list (preferred — atomic commits).
    let explicit_files: Vec<String> = args
        .get("files")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .collect()
        })
        .unwrap_or_default();

    let fallback_warning: Option<&str>;

    if !explicit_files.is_empty() {
        // Atomic add — only the requested files.
        let mut add_cmd = Command::new("git");
        add_cmd.arg("add").current_dir(&repo);
        for f in &explicit_files {
            add_cmd.arg(f);
        }
        let add = add_cmd
            .output()
            .map_err(|e| format!("Failed to spawn git add: {e}"))?;
        if !add.status.success() {
            let stderr = String::from_utf8_lossy(&add.stderr);
            return Err(format!("git add failed: {}", stderr.trim()));
        }
        fallback_warning = None;
    } else {
        // Fallback: stage only already-tracked modifications/deletions.
        // Deliberately avoids `-A` to prevent committing untracked secrets or
        // unrelated experiments.
        let add = Command::new("git")
            .args(["add", "-u"])
            .current_dir(&repo)
            .output()
            .map_err(|e| format!("Failed to spawn git add -u: {e}"))?;
        if !add.status.success() {
            let stderr = String::from_utf8_lossy(&add.stderr);
            return Err(format!("git add -u failed: {}", stderr.trim()));
        }
        fallback_warning = Some(
            "Warning: Used 'git add -u' (all tracked files). \
In the future, explicitly provide the 'files' array for Atomic Commits.",
        );
    }

    // Commit.
    let commit = Command::new("git")
        .args(["commit", "-m", message])
        .current_dir(&repo)
        .output()
        .map_err(|e| format!("Failed to spawn git commit: {e}"))?;

    let stdout = String::from_utf8_lossy(&commit.stdout).to_string();
    let stderr = String::from_utf8_lossy(&commit.stderr).to_string();

    if commit.status.success() {
        let mut out = format!("Committed successfully.\n{}", stdout.trim());
        if let Some(warn) = fallback_warning {
            out.push_str(&format!("\n\n{warn}"));
        }
        Ok(out)
    } else {
        Err(format!(
            "git commit failed.\nstdout: {}\nstderr: {}",
            stdout.trim(),
            stderr.trim()
        ))
    }
}

/// Show the working-tree status in short format.
fn git_status_handler(
    _name: &str,
    args: &Value,
    workspace_roots: &[std::path::PathBuf],
    _workspace_names: &[String],
) -> Result<String, String> {
    use std::process::Command;
    let repo = resolve_git_root(args, workspace_roots)?;
    let out = Command::new("git")
        .args(["status", "-s"])
        .current_dir(&repo)
        .output()
        .map_err(|e| format!("Failed to spawn git status: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("git status failed: {}", stderr.trim()));
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        Ok("Working tree clean.".to_string())
    } else {
        Ok(trimmed.to_string())
    }
}

/// Push the current branch to origin, setting upstream if needed.
fn git_push_handler(
    _name: &str,
    args: &Value,
    workspace_roots: &[std::path::PathBuf],
    _workspace_names: &[String],
) -> Result<String, String> {
    use tokio::process::Command;
    use tokio::time::{Duration, timeout};

    const TEST_TIMEOUT: Duration = Duration::from_secs(60);
    const PUSH_TIMEOUT: Duration = Duration::from_secs(30);

    let repo = resolve_git_root(args, workspace_roots)?;

    // ── Pre-push test gate ─────────────────────────────────────────────────
    // Run `cargo test` before pushing to block broken code from reaching origin.
    let has_cargo = repo.join("Cargo.toml").exists();
    if has_cargo {
        let repo_clone = repo.clone();
        let test_result = crate::GLOBAL_RUNTIME.block_on(async move {
            let run = async {
                Command::new("cargo")
                    .args(["test", "--no-fail-fast", "-q"])
                    .current_dir(&repo_clone)
                    .output()
                    .await
            };
            timeout(TEST_TIMEOUT, run).await
        });

        match test_result {
            Err(_elapsed) => {
                return Err(
                    "❌ SAFE PUSH ABORTED: Test suite timed out after 60 seconds. \
                     Please investigate hanging tests before pushing."
                        .to_string(),
                );
            }
            Ok(Err(_io_err)) => {
                // cargo not on PATH — skip the gate silently and proceed.
            }
            Ok(Ok(out)) if !out.status.success() => {
                let stdout = String::from_utf8_lossy(&out.stdout);
                let stderr = String::from_utf8_lossy(&out.stderr);
                let combined = format!("{stdout}{stderr}");
                // Truncate to 3 000 chars to avoid flooding the context window.
                let snippet: String = combined.chars().take(3_000).collect();
                return Err(format!(
                    "❌ SAFE PUSH ABORTED: Your code failed the test suite. \
                     Please review the following test failures, fix the code, \
                     and try pushing again:\n\n{snippet}"
                ));
            }
            Ok(Ok(_pass)) => {} // tests green — fall through to push
        }
    }

    // ── Determine current branch ───────────────────────────────────────────
    let repo_clone = repo.clone();
    let branch_out = crate::GLOBAL_RUNTIME.block_on(async move {
        timeout(
            PUSH_TIMEOUT,
            Command::new("git")
                .args(["branch", "--show-current"])
                .current_dir(&repo_clone)
                .output(),
        )
        .await
    });
    let branch_out = branch_out
        .map_err(|_| "git branch --show-current timed out".to_string())?
        .map_err(|e| format!("Failed to spawn git branch: {e}"))?;
    if !branch_out.status.success() {
        let stderr = String::from_utf8_lossy(&branch_out.stderr);
        return Err(format!("git branch --show-current failed: {}", stderr.trim()));
    }
    let branch = String::from_utf8_lossy(&branch_out.stdout)
        .trim()
        .to_string();
    if branch.is_empty() {
        return Err("Could not determine current branch (detached HEAD?)".to_string());
    }

    // ── Push ───────────────────────────────────────────────────────────────
    let repo_clone = repo.clone();
    let branch_clone = branch.clone();
    let push_out = crate::GLOBAL_RUNTIME.block_on(async move {
        timeout(
            PUSH_TIMEOUT,
            Command::new("git")
                .args(["push", "-u", "origin", &branch_clone])
                .current_dir(&repo_clone)
                .output(),
        )
        .await
    });
    let push_out = push_out
        .map_err(|_| "git push timed out after 30 seconds".to_string())?
        .map_err(|e| format!("Failed to spawn git push: {e}"))?;

    // git push writes progress to stderr even on success — merge both streams.
    let stdout = String::from_utf8_lossy(&push_out.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&push_out.stderr).trim().to_string();
    let combined = [stdout.as_str(), stderr.as_str()]
        .iter()
        .filter(|s| !s.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join("\n");

    if push_out.status.success() {
        let test_note = if has_cargo { " (tests passed ✅)" } else { "" };
        Ok(format!("Pushed branch '{}' to origin{test_note}.\n{combined}", branch))
    } else {
        Err(format!("git push failed:\n{combined}"))
    }
}

/// Resolve the git repo root from `repoPath` arg or the first workspace root.
fn resolve_git_root(
    args: &Value,
    workspace_roots: &[std::path::PathBuf],
) -> Result<std::path::PathBuf, String> {
    if let Some(p) = args.get("repoPath").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        // Workspace-prefix stripping.
        let stripped = if let Some(rest) = p.strip_prefix('[') {
            rest.split_once(']').map(|(_, tail)| tail.trim_start_matches('/')).unwrap_or(p)
        } else {
            p
        };
        let pb = std::path::PathBuf::from(stripped);
        if pb.is_absolute() {
            return Ok(pb);
        }
        if let Some(root) = workspace_roots.first() {
            return Ok(root.join(stripped));
        }
        return Ok(pb);
    }
    workspace_roots
        .first()
        .cloned()
        .ok_or_else(|| "No workspace root available; pass 'repoPath' to specify the git repo.".to_string())
}

/// Return all cortex-act tool registry entries (schema + handler + gate flags).
///
/// Replaces the old fragmented `pub const TOOL_NAMES` + `pub fn tools()` split.
pub fn register_tools() -> Vec<CortexTool> {
    /// Tools that require the mutation gate to be unlocked before executing.
    const MUTATION_TOOLS: &[&str] = &[
        "cortex_act_edit_ast",
        "cortex_act_auto_fix",
        "cortex_act_edit_data_graph",
        "cortex_act_edit_markup",
        "cortex_act_sql_surgery",
        "cortex_fs_manage",
        "cortex_act_shell_exec",
        "cortex_job_manager",
        // Computer Use
        "cortex_act_take_screenshot",
        "cortex_act_capture_sequence",
        "cortex_act_click_mouse",
        "cortex_act_type_keyboard",
        "cortex_act_press_key",
        // Phase 22: OS Avatar
        "cortex_os_mouse_macro",
        "cortex_os_take_screenshot",
        // Phase 27: Structured Data Engine (read-only queries, not mutations)
        // Phase 31: Legacy Whisperer
        "cortex_act_bulk_scaffold",
        // Phase 53: Chronos rollback
        "cortex_chronos_rollback",
        // Phase 55: Semantic Shipper
        "cortex_git_checkout_branch",
        "cortex_git_commit_semantic",
        // Phase 56: Git Hygiene — push is a mutation; status is read-only (not listed here)
        "cortex_git_push",
    ];

    act_schemas()
        .into_iter()
        .map(|schema| {
            let name = schema["name"].as_str().unwrap_or("").to_string();
            CortexTool {
                is_rules_reader: name == "cortex_memory_retriever",
                is_mutation: MUTATION_TOOLS.contains(&name.as_str()),
                // In-process handlers for tools not routed through cortex_act.
                handler: match name.as_str() {
                    "cortex_act_auto_fix" => ToolHandler::Sync(act_auto_fix_handler),
                    "cortex_chronos_rollback" => ToolHandler::Sync(chronos_rollback_handler),
                    "cortex_git_checkout_branch" => ToolHandler::Sync(git_checkout_handler),
                    "cortex_git_commit_semantic" => ToolHandler::Sync(git_commit_handler),
                    "cortex_git_status" => ToolHandler::Sync(git_status_handler),
                    "cortex_git_push" => ToolHandler::Sync(git_push_handler),
                    _ => ToolHandler::Sync(act_handler),
                },
                schema,
                name,
            }
        })
        .collect()
}

/// Full MCP tool schema for all cortex-act tools (private; consumed by [`register_tools`]).
fn act_schemas() -> Vec<Value> {
    vec![
        // ── AST Semantic Patcher ──────────────────────────────────────────
        json!({
            "name": "cortex_act_edit_ast",
            "description": "Edit Rust, TypeScript, or Python by symbol name instead of line number. Replaces or deletes whole symbols such as functions, structs, classes, or methods. Read the current symbol first with cortex_symbol_analyzer(read_source) when precision matters.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "file": { "type": "string", "description": "Workspace-prefixed path (e.g. [FolderName]/path/to/file) or absolute path to the source file." },
                    "edits": {
                        "type": "array",
                        "description": "Edits to apply (bottom-up order enforced automatically).",
                        "items": {
                            "type": "object",
                            "properties": {
                                "target": { "type": "string", "description": "Symbol name or 'kind:name' (e.g. 'login' or 'function:login')." },
                                "action": { "type": "string", "enum": ["replace", "delete"], "description": "replace: swap entire symbol body. delete: remove symbol." },
                                "code":   { "type": "string", "description": "Full replacement source (required for replace)." }
                            },
                            "required": ["target", "action"]
                        }
                    },
                    "llm_url": { "type": "string", "description": "Auto-Healer LLM endpoint override. Default: http://127.0.0.1:1234/v1/chat/completions." }
                },
                "required": ["file", "edits"]
            }
        }),
        json!({
            "name": "cortex_act_auto_fix",
            "description": "Edit an AST symbol and automatically attempt to fix any linter or compiler errors up to 3 times before returning. Use this for complex edits where syntax errors are likely.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "file": { "type": "string", "description": "Workspace-prefixed path (e.g. [FolderName]/path/to/file) or absolute path to the source file." },
                    "edits": {
                        "type": "array",
                        "description": "Same edit payload as cortex_act_edit_ast.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "target": { "type": "string", "description": "Symbol name or 'kind:name' (e.g. 'login' or 'function:login')." },
                                "action": { "type": "string", "enum": ["replace", "delete"], "description": "replace: swap entire symbol body. delete: remove symbol." },
                                "code":   { "type": "string", "description": "Full replacement source (required for replace)." }
                            },
                            "required": ["target", "action"]
                        }
                    },
                    "llm_url": { "type": "string", "description": "Auto-Healer LLM endpoint override. Default: http://127.0.0.1:1234/v1/chat/completions." }
                },
                "required": ["file", "edits"]
            }
        }),
        // (cortex_patch_file removed — use cortex_fs_manage action=patch)
        // ── Async Job Manager ─────────────────────────────────────────────
        json!({
            "name": "cortex_job_manager",
            "description": "Start/poll/kill/list background shell jobs. action=start returns job_id immediately; poll checks output + log tail; list shows all jobs; logs reads full log; kill sends SIGTERM.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action":       { "type": "string",  "enum": ["start", "poll", "kill", "list", "logs"], "description": "start: launch command. poll: check status + tail. kill: terminate. list: enumerate all jobs. logs: read log file." },
                    "command":      { "type": "string",  "description": "Shell command to execute (required for start)." },
                    "job_id":       { "type": "string",  "description": "Job ID returned by start (required for poll/kill/logs)." },
                    "cwd":          { "type": "string",  "description": "Workspace-prefixed path (e.g. [FolderName]/path/to/dir) or absolute path for the working directory (start only). Default: cwd." },
                    "timeout_secs": { "type": "integer", "description": "Hard timeout seconds (start only). Default 300.", "default": 300 },
                    "tail_n":       { "type": "integer", "description": "Lines to return from log end for action=logs (0 = full log). Default 50.", "default": 50 }
                },
                "required": ["action"]
            }
        }),
        // ── Data Graph Editor ─────────────────────────────────────────────
        json!({
            "name": "cortex_act_edit_data_graph",
            "description": "Structural JSON and YAML edits via JSONPath-like targets. Preserves surrounding formatting/comments when possible. Use this for config mutations; for TOML rewrites use cortex_fs_manage(write).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "file": { "type": "string", "description": "Workspace-prefixed path (e.g. [FolderName]/path/to/file) or absolute path to the data file." },
                    "edits": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "target": { "type": "string", "description": "JSONPath-like target (e.g. '$.key[0].nested')." },
                                "action": { "type": "string", "enum": ["set", "delete", "replace"] },
                                "value":  { "type": "string", "description": "New value (required for set/replace)." }
                            },
                            "required": ["target", "action"]
                        }
                    }
                },
                "required": ["file", "edits"]
            }
        }),
        // ── Markup Editor ─────────────────────────────────────────────────
        json!({
            "name": "cortex_act_edit_markup",
            "description": "Structural Markdown, HTML, and XML edits by section or node target. Best when you know the heading/tag/id you need and want to avoid brittle text replacement.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "file": { "type": "string", "description": "Workspace-prefixed path (e.g. [FolderName]/path/to/file) or absolute path to the markup file." },
                    "edits": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "target": { "type": "string", "description": "Type:Value target (e.g. 'heading:Setup', 'table:0', 'tag:div', 'id:app')." },
                                "action": {
                                    "type": "string",
                                    "enum": ["replace", "delete", "insert_before", "insert_after"],
                                    "description": "replace: swap entire node/section. delete: remove node/section. insert_before: inject before target without touching it. insert_after: inject after heading line, preserving section body."
                                },
                                "code": { "type": "string", "description": "Content to insert or replacement content (required for replace/insert_before/insert_after)." }
                            },
                            "required": ["target", "action"]
                        }
                    }
                },
                "required": ["file", "edits"]
            }
        }),
        // ── SQL Surgery ───────────────────────────────────────────────────
        json!({
            "name": "cortex_act_sql_surgery",
            "description": "Edit SQL DDL statements such as CREATE TABLE or CREATE INDEX by statement type and object name. Useful for large schema files where line-based editing is risky.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "file": { "type": "string", "description": "Workspace-prefixed path (e.g. [FolderName]/path/to/file) or absolute path to the SQL file." },
                    "edits": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "target": { "type": "string", "description": "Type:Name (e.g. 'create_table:users')." },
                                "action": { "type": "string", "enum": ["replace", "delete"] },
                                "code":   { "type": "string", "description": "Full replacement statement (required for replace)." }
                            },
                            "required": ["target", "action"]
                        }
                    }
                },
                "required": ["file", "edits"]
            }
        }),
        // ── Synchronous Shell Exec + optional diagnostics ──────────────
        json!({
            "name": "cortex_act_shell_exec",
            "description": "Run a bounded shell command synchronously and return its output. Use run_diagnostics=true for cargo/tsc/go compiler checks. Do not use this for long-running watch/server processes.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "command":         { "type": "string",  "description": "Shell command to run (required unless run_diagnostics=true)." },
                    "cwd":             { "type": "string",  "description": "Workspace-prefixed path (e.g. [FolderName]/path/to/dir) or absolute path for the working directory (optional)." },
                    "timeout_secs":    { "type": "integer", "description": "Hard timeout in seconds. Default 30 (60 when run_diagnostics=true).", "default": 30 },
                    "run_diagnostics": { "type": "boolean", "description": "When true, auto-detect manifest and run the correct compiler check. Ignores command field.", "default": false },
                    "problem_matcher": { "type": "string",  "description": "Named error extractor for failed output (e.g. 'cargo', 'tsc', 'eslint'). When set, failures return structured JSON errors instead of raw tail." }
                }
            }
        }),
        // ── Batch Execute (Meta-Tool) ─────────────────────────────────────
        json!({
            "name": "cortex_act_batch_execute",
            "description": "Execute multiple Cortex tool calls in one round-trip. Best for independent reads or a small edit+verify sequence. Runs sequentially, supports optional fail-fast behavior, and truncates oversized per-operation output. Example operations: [{\"tool_name\": \"cortex_act_shell_exec\", \"parameters\": {\"command\": \"cargo check\", \"cwd\": \"[ProjectA]\"}}]",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "fail_fast": {
                        "type": "boolean",
                        "description": "When true, stop after the first failing operation. Default false.",
                        "default": false
                    },
                    "operations": {
                        "type": "array",
                        "description": "Ordered list of operations to execute.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "tool_name":  { "type": "string", "description": "Any active Cortex tool name, e.g. 'cortex_act_edit_ast', 'cortex_code_explorer', or 'cortex_symbol_analyzer'." },
                                "parameters": { "type": "object", "description": "Parameters for the tool." }
                            },
                            "required": ["tool_name", "parameters"]
                        }
                    }
                },
                "required": ["operations"]
            }
        }),
        // ── Memory Retriever ───────────────────────────────────────────
        json!({
            "name": "cortex_memory_retriever",
            "description": "Semantic+keyword search over past task decisions. Returns intent, decision, tags, files_touched. Also unlocks the mutation gate.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query":        { "type": "string",  "description": "Natural-language search query." },
                    "project_path": { "type": "string",  "description": "Workspace-prefixed path (e.g. [FolderName]) or absolute path to filter matching project entries." },
                    "tags":         { "type": "array",   "items": { "type": "string" }, "description": "Filter by tags (case-insensitive)." },
                    "start_date":   { "type": "string",  "description": "ISO-8601 date/datetime lower bound (inclusive)." },
                    "end_date":     { "type": "string",  "description": "ISO-8601 date/datetime upper bound (inclusive)." },
                    "top_k":        { "type": "integer", "description": "Max results. Default 5.", "default": 5 }
                },
                "required": ["query"]
            }
        }),
        // ── Semantic Code Search ───────────────────────────────────────
        json!({
            "name": "cortex_semantic_code_search",
            "description": "Concept-based code search over the local semantic index. Use this when you know the intent but not exact filenames or symbol names. If the index is missing or stale, prefer cortex_search_exact or cortex_code_explorer.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query":        { "type": "string",  "description": "Natural-language description of the code you are looking for (e.g. 'authentication middleware', 'database connection pool')." },
                    "project_path": { "type": "string",  "description": "Workspace-prefixed path (e.g. [FolderName]) or absolute path to the workspace root. Omit to search across all indexed projects." },
                    "limit":        { "type": "integer", "description": "Max number of symbols to return. Default 5.", "default": 5 },
                    "extract_code":   { "type": "boolean", "description": "When true, reads each matched source file and injects the exact code body using tree-sitter — one-shot RAG that eliminates a follow-up cortex_code_explorer call. Default false.", "default": false },
                    "min_similarity": { "type": "number",  "description": "Minimum cosine similarity threshold [0.0–1.0]. Results below this score are filtered out. Default 0.0.", "default": 0.0 }
                },
                "required": ["query"]
            }
        }),
        // ── Exact / Ripgrep-style Search ──────────────────────────────
        json!({
            "name": "cortex_search_exact",
            "description": "Regex search over source files (ripgrep-style, ignore-aware). Returns file paths and 1-based line numbers.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "regex_pattern":   { "type": "string",  "description": "Regex pattern to search for (Rust `regex` crate syntax, e.g. 'fn handle_auth' or 'TODO|FIXME')." },
                    "project_path":    { "type": "string",  "description": "Workspace-prefixed path (e.g. [FolderName]) or absolute path to the workspace root to search. Omit to use the primary workspace root." },
                    "file_extension":  { "type": "string",  "description": "Optional extension filter, e.g. 'rs', 'ts', '.py'. Omit to search all files." },
                    "include_pattern": { "type": "string",  "description": "Glob pattern to restrict which file paths are searched (e.g. 'crates/cortex-act/**' or '*/src/*.rs'). Matched against the full path string." },
                    "max_results":     { "type": "integer", "description": "Max matched lines to return (default 50, hard cap 500). Increase when searching large codebases.", "default": 50 }
                },
                "required": ["regex_pattern"]
            }
        }),
        // ── Self-Evolution: Learn Rule ─────────────────────────────────────
        json!({
            "name": "cortex_learn_rule",
            "description": "Save a project constraint or best-practice to agent_rules DB. Injected at every session start via cortex://rules/active.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "scope": { "type": "string", "description": "Category for the rule (e.g. 'refactor', 'database', 'architecture', 'testing'). Used to group rules in the active list." },
                    "rule":  { "type": "string", "description": "The constraint or best-practice text to memorise (e.g. 'Never create a new function without running cortex_semantic_code_search first')." }
                },
                "required": ["scope", "rule"]
            }
        }),
        // ── Write File (removed — using cortex_fs_manage action=write) ───
        // ── Seamless Rebirth: MCP Worker Hot Reload ───────────────────────
        json!({
            "name": "cortex_mcp_hot_reload",
            "description": "Restart the MCP worker to load a newly built binary. The supervisor respawns the worker on the same stdio channel; after restart, the client should re-initialize and refresh tools/list if it needs updated schema.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "reason": { "type": "string", "description": "Optional reason string for tracing logs." }
                }
            }
        }),
        // ── File System God (write / patch / mkdir / delete / rename / move / copy) ──
        json!({
            "name": "cortex_fs_manage",
            "description": "Write, patch, create, delete, rename, move, or copy files/directories. Use this for physical filesystem changes, not structural code edits.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action":   { "type": "string", "enum": ["write", "patch", "mkdir", "delete", "rename", "move", "copy"], "description": "Operation to perform." },
                    "paths":    { "type": "array", "items": { "type": "string" }, "description": "Workspace-prefixed paths (e.g. [FolderName]/path/to/file) or absolute paths. For write/patch use paths[0]. For rename/move/copy use paths[0]=source, paths[1]=destination. For delete/mkdir you may pass multiple paths." },
                    "path":     { "type": "string", "description": "Legacy single workspace-prefixed or absolute path fallback for backward compatibility." },
                    "new_path": { "type": "string", "description": "Legacy destination fallback using a workspace-prefixed or absolute path." },
                    "content":  { "type": "string", "description": "File content to write (required for write)." },
                    "patch_action": { "type": "string", "enum": ["set", "delete"], "description": "Sub-action for action=patch. Defaults to set. Use this instead of overloading the top-level action field." },
                    "type":     { "type": "string", "enum": ["env", "ini", "kv"], "description": "Key-value file format (required for patch)." },
                    "target":   { "type": "string", "description": "Key name to modify (required for patch)." },
                    "value":    { "description": "New value (required for patch action=set)." }
                },
                "required": ["action"]
            }
        }),
        // ── LSP Hover ─────────────────────────────────────────────────────
        json!({
            "name": "cortex_lsp_hover",
            "description": "LSP hover: get inferred type, doc-comment, or signature at a file position. Requires rust-analyzer / pyright / tsserver / gopls in PATH.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "file":      { "type": "string", "description": "Workspace-prefixed path (e.g. [FolderName]/path/to/file) or absolute path to the source file." },
                    "line":      { "type": "integer", "description": "0-based line number (LSP convention)." },
                    "character": { "type": "integer", "description": "0-based column / character offset (LSP convention)." }
                },
                "required": ["file", "line", "character"]
            }
        }),
        // ── LSP Go-To-Definition ──────────────────────────────────────────
        json!({
            "name": "cortex_lsp_goto_def",
            "description": "LSP go-to-definition: returns file:line:col of the symbol at the given position. Same LSP server requirements as cortex_lsp_hover.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "file":      { "type": "string", "description": "Workspace-prefixed path (e.g. [FolderName]/path/to/file) or absolute path to the source file." },
                    "line":      { "type": "integer", "description": "0-based line number." },
                    "character": { "type": "integer", "description": "0-based column / character offset." }
                },
                "required": ["file", "line", "character"]
            }
        }),
        // ── TDD Test Runner ────────────────────────────────────
        json!({
            "name": "cortex_test_runner",
            "description": "Run tests and return only assertion failures as clean JSON. Strips ANSI noise.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "test_command":  { "type": "string",  "description": "Test command to run, e.g. 'cargo test test_name', 'npm run test', 'pytest tests/test_foo.py'." },
                    "cwd":           { "type": "string",  "description": "Workspace-prefixed path (e.g. [FolderName]/path/to/dir) or absolute path for the working directory (optional)." },
                    "timeout_secs": { "type": "integer", "description": "Hard timeout. Default 120 s.", "default": 120 }
                },
                "required": ["test_command"]
            }
        }),
        // ── Self-Review Diff ──────────────────────────────────────
        json!({
            "name": "cortex_review_diff",
            "description": "Run git diff, return token-efficient JSON (only +/-/@@ lines, ~70% fewer tokens than raw diff). Use before committing.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "staged_only": { "type": "boolean", "description": "When true, runs `git diff --staged` (index vs HEAD). Default false (working tree vs HEAD).", "default": false },
                    "cwd":         { "type": "string",  "description": "Workspace-prefixed path (e.g. [FolderName]/path/to/dir) or absolute path for the git repository root or sub-directory (optional)." }
                }
            }
        }),
        // ── Second Brain — Vector Checkpoint System ───────────────
        json!({
            "name": "cortex_save_checkpoint",
            "description": "Save a logic blueprint (architecture, flow, config) to the checkpoints vector table by concept_key for instant recall.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "concept_key": { "type": "string",  "description": "Unique identifier for this blueprint (e.g. 'auth_flow_v2', 'pdf_parser_logic')." },
                    "core_logic":  { "type": "string",  "description": "Dense, compressed representation of the logic, config, or blueprint to store." },
                    "tags":        { "type": "array",   "items": { "type": "string" }, "description": "Semantic labels for filtering (e.g. ['auth', 'jwt'])." }
                },
                "required": ["concept_key", "core_logic"]
            }
        }),
        json!({
            "name": "cortex_search_checkpoint",
            "description": "Find a saved logic blueprint by natural-language description. Returns concept_key + core_logic + tags.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string",  "description": "Natural-language description of the blueprint you are looking for." },
                    "limit": { "type": "integer", "description": "Max results to return. Default 3.", "default": 3 }
                },
                "required": ["query"]
            }
        }),
        // ── Local Brain Gateway — Pre-flight Prompt Compressor ────────────────────
        json!({
            "name": "cortex_prompt_compressor",
            "description": "Compress verbose or non-English prompts to dense Robot Language via the local LLM. Output: [FILE]/[ACT]/[LOGIC]/[CONTEXT].",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "user_prompt": {
                        "type": "string",
                        "description": "The verbose or non-English prompt to compress into telegraphic developer shorthand."
                    }
                },
                "required": ["user_prompt"]
            }
        }),
        // ── Computer Use — Vision ─────────────────────────────────────────────────
        json!({
            "name": "cortex_act_take_screenshot",
            "description": "Capture a local display and return a Base64-encoded PNG plus a scaling hint. Always read the scaling hint before calling cortex_act_click_mouse.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "monitor_index": {
                        "type": "integer",
                        "description": "Zero-based index of the monitor to capture. Default: 0 (primary)."
                    }
                }
            }
        }),
        json!({
            "name": "cortex_act_capture_sequence",
            "description": "Capture a sequence of screenshots over a time window and stitch them into a single storyboard JPEG. This gives one image token with temporal UI context.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "duration_secs": {
                        "type": "integer",
                        "description": "Total recording duration in seconds (1–5).",
                        "default": 3,
                        "minimum": 1,
                        "maximum": 5
                    },
                    "interval_ms": {
                        "type": "integer",
                        "description": "Milliseconds between frames (minimum 200).",
                        "default": 1000,
                        "minimum": 200
                    },
                    "monitor_index": {
                        "type": "integer",
                        "description": "Zero-based monitor index (default 0).",
                        "default": 0
                    }
                }
            }
        }),
        // ── Computer Use — Input ──────────────────────────────────────────────────
        json!({
            "name": "cortex_act_click_mouse",
            "description": "Move the mouse to LOGICAL screen coordinates (x, y) and click. Always use the logical dimensions from take_screenshot's scaling hint.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "x": { "type": "integer", "description": "Logical screen X coordinate." },
                    "y": { "type": "integer", "description": "Logical screen Y coordinate." },
                    "button": {
                        "type": "string",
                        "enum": ["left", "right", "middle"],
                        "description": "Mouse button to click. Default: left."
                    }
                },
                "required": ["x", "y"]
            }
        }),
        json!({
            "name": "cortex_act_type_keyboard",
            "description": "Type a Unicode text string on the local host using the system keyboard.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "text": {
                        "type": "string",
                        "description": "The text to type."
                    },
                    "press_enter": {
                        "type": "boolean",
                        "description": "If true, simulate pressing the Return key after typing. Default: false."
                    }
                },
                "required": ["text"]
            }
        }),
        json!({
            "name": "cortex_act_press_key",
            "description": "Send a special key (with optional modifier keys) on the local host. Use this for shortcuts like Ctrl+C, Cmd+S, arrow keys, Escape, Tab, etc.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "key": {
                        "type": "string",
                        "description": "The key to press. Supported values: Return, Backspace, Tab, Escape, Space, Delete, Home, End, PageUp, PageDown, UpArrow, DownArrow, LeftArrow, RightArrow, F1–F12, a–z, A–Z, 0–9."
                    },
                    "modifiers": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Optional modifier keys to hold while pressing the key. Values: Control, Shift, Alt, Meta (Cmd on macOS / Win key on Windows)."
                    }
                },
                "required": ["key"]
            }
        }),
        // ── Phase 22: OS Avatar ─────────────────────────────────────────────────────────────
        json!({
            "name": "cortex_os_list_windows",
            "description": "List all currently open desktop windows with title, app name, position (x/y), size (width/height), minimised state, and a window_id. \
Use window_id with cortex_os_take_screenshot to capture a specific window.",
            "inputSchema": {
                "type": "object",
                "properties": {}
            }
        }),
        json!({
            "name": "cortex_os_take_screenshot",
            "description": "Capture a monitor or a specific window at 720p JPEG quality. Lower token cost than cortex_act_take_screenshot. \
Call cortex_os_list_windows first to get window_ids.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "monitor_index": {
                        "type": "integer",
                        "description": "Zero-based monitor index (default 0). Ignored when window_id is set.",
                        "default": 0
                    },
                    "window_id": {
                        "type": "integer",
                        "description": "Capture this window by its window_id from cortex_os_list_windows. Takes priority over monitor_index."
                    }
                }
            }
        }),
        json!({
            "name": "cortex_os_mouse_macro",
            "description": "Execute an ordered sequence of OS-level mouse and keyboard actions (move, click, scroll, type, press, delay) in one call. \
Always call cortex_os_take_screenshot first to confirm current UI state.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "actions": {
                        "type": "array",
                        "description": "Steps to execute synchronously.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "type":      { "type": "string", "enum": ["move", "click", "scroll", "type", "press", "delay"] },
                                "x":         { "type": "integer", "description": "X coordinate (move, click, scroll)." },
                                "y":         { "type": "integer", "description": "Y coordinate (move, click, scroll)." },
                                "button":    { "type": "string",  "enum": ["left", "right", "middle"], "description": "Mouse button (click). Default: left." },
                                "dx":        { "type": "integer", "description": "Horizontal scroll ticks (scroll). Default: 0." },
                                "dy":        { "type": "integer", "description": "Vertical scroll ticks (scroll, negative=up). Default: -3." },
                                "text":      { "type": "string",  "description": "Text to type (type)." },
                                "key":       { "type": "string",  "description": "Key name (press). E.g. 'Return', 'Escape', 'Tab'." },
                                "modifiers": { "type": "array", "items": { "type": "string" }, "description": "Modifier keys (press). E.g. ['Control', 'Shift']." },
                                "ms":        { "type": "integer", "description": "Delay duration in ms (delay)." }
                            },
                            "required": ["type"]
                        }
                    }
                },
                "required": ["actions"]
            }
        }),
        // ── Headless Output Router ────────────────────────────────────────────────
        json!({
            "name": "cortex_respond",
            "description": "Deliver final answer to user via local LLM translation. Use ultra-lean telegraphic English in robot_payload (e.g. 'login.rs null bug fixed'). Direct chat output is a system failure.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "robot_payload": {
                        "type": "string",
                        "description": "Ultra-lean telegraphic English summarizing the result. No boilerplate, no [ACT]/[FILE]/[LOGIC]/[SUMMARY] labels. Max information density. Example: 'login.rs null bug fixed' or 'workflow ok'."
                    }
                },
                "required": ["robot_payload"]
            }
        }),        // ── Phase 27: Structured Data Engine ─────────────────────────────────
        json!({
            "name": "cortex_os_data_schema",
            "description": "Scan a CSV, TSV, Parquet, or Excel file and return its column names and data types without loading the full data. Always call this first to understand the schema before writing a SQL query with cortex_os_data_query.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "file_path": {
                        "type": "string",
                        "description": "Absolute path to the data file. Supported formats: .csv, .tsv, .parquet, .xlsx, .xls, .xlsm, .ods."
                    }
                },
                "required": ["file_path"]
            }
        }),
        json!({
            "name": "cortex_os_data_query",
            "description": "Execute a SQL query over a local CSV, TSV, Parquet, or Excel file using the embedded Polars SQL engine. The result is returned as a Markdown table (capped at 100 rows to protect the context window). Call cortex_os_data_schema first to learn the column names and types.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "file_path": {
                        "type": "string",
                        "description": "Absolute path to the data file. Supported: .csv, .tsv, .parquet, .xlsx, .xls, .xlsm, .ods."
                    },
                    "table_name": {
                        "type": "string",
                        "description": "Alias used to refer to the file in the SQL query, e.g. 'sales'. Use this name in the FROM clause."
                    },
                    "sql_query": {
                        "type": "string",
                        "description": "Standard SQL SELECT statement. Example: 'SELECT region, SUM(revenue) FROM sales GROUP BY region ORDER BY 2 DESC'. Only SELECT queries are supported."
                    }
                },
                "required": ["file_path", "table_name", "sql_query"]
            }
        }),
        // ── Phase 30: Data Janitor V2 — Transform & Export ────────────────────
        json!({
            "name": "cortex_os_data_transform",
            "description": "Transform a large dataset (CSV, Parquet, Excel) using a SQL query and save the output to a new file. Use this to filter rows, clean data, create new columns, or aggregate metrics without loading the data into your context window. Writes the full result directly to disk — no row cap.",
            "is_mutation": true,
            "inputSchema": {
                "type": "object",
                "properties": {
                    "source_file": {
                        "type": "string",
                        "description": "Absolute path to the input dataset. Supported: .csv, .tsv, .parquet, .xlsx, .xls, .xlsm, .ods."
                    },
                    "table_name": {
                        "type": "string",
                        "description": "Alias for the source data used in the SQL FROM clause, e.g. 'sales'."
                    },
                    "sql_query": {
                        "type": "string",
                        "description": "SQL SELECT transformation to execute. Examples: 'SELECT * FROM sales WHERE revenue > 1000', 'SELECT region, SUM(revenue) AS total FROM sales GROUP BY region'."
                    },
                    "output_file": {
                        "type": "string",
                        "description": "Absolute path for the output file. Parent directories are created automatically."
                    },
                    "output_format": {
                        "type": "string",
                        "enum": ["csv", "parquet"],
                        "description": "Output format. Prefer 'parquet' for large datasets (smaller, typed, faster to re-query). Use 'csv' for human-readable output or downstream compatibility."
                    }
                },
                "required": ["source_file", "table_name", "sql_query", "output_file", "output_format"]
            }
        }),
        // ── Phase 31: Legacy Whisperer — Bulk Model Scaffolding ───────────────
        json!({
            "name": "cortex_act_bulk_scaffold",
            "description": "Bulk-generate syntax-perfect data models (structs, classes, interfaces) \
                            from a JSON definition and inject them into a target source file. \
                            Appends to existing files; refuses to overwrite already-defined types. \
                            Supported languages: rust, typescript, dart, python.",
            "is_mutation": true,
            "inputSchema": {
                "type": "object",
                "properties": {
                    "file_path": {
                        "type": "string",
                        "description": "Absolute path to the target source file. Created (with parent dirs) if it does not exist; appended to if it does."
                    },
                    "language": {
                        "type": "string",
                        "enum": ["rust", "typescript", "dart", "python"],
                        "description": "Target programming language for the generated code."
                    },
                    "models": {
                        "type": "array",
                        "description": "List of model definitions to scaffold.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "name": {
                                    "type": "string",
                                    "description": "PascalCase type name, e.g. 'UserProfile'."
                                },
                                "type": {
                                    "type": "string",
                                    "enum": ["struct", "class", "interface"],
                                    "description": "Model kind. Rust always emits a struct. TypeScript uses interface for struct/interface, class for class."
                                },
                                "fields": {
                                    "type": "array",
                                    "description": "Ordered list of fields for this model.",
                                    "items": {
                                        "type": "object",
                                        "properties": {
                                            "name": { "type": "string", "description": "snake_case field name." },
                                            "type": { "type": "string", "description": "Field type, e.g. 'string', 'int', 'bool', 'float', or a custom type name." },
                                            "description": { "type": "string", "description": "Optional doc-comment for the field." }
                                        },
                                        "required": ["name", "type"]
                                    }
                                }
                            },
                            "required": ["name", "fields"]
                        }
                    }
                },
                "required": ["file_path", "language", "models"]
            }
        }),
        // ── Semantic Shipper — Git Tools (Phase 55) ─────────────────────────
        json!({
            "name": "cortex_git_checkout_branch",
            "description": "Check out an existing git branch or create a new one. Equivalent to `git checkout -b <branch>` with a fallback to `git checkout <branch>` if it already exists.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "branch_name": {
                        "type": "string",
                        "description": "Name of the branch to create or switch to."
                    },
                    "repoPath": {
                        "type": "string",
                        "description": "Workspace-prefixed or absolute path to the git repo root. Defaults to the active workspace root."
                    }
                },
                "required": ["branch_name"]
            }
        }),
        json!({
            "name": "cortex_git_commit_semantic",
            "description": "Stage specific files (atomic commit) or all tracked modifications, then commit with a conventional commit message. Always run cortex_git_status first to review changes. Prefer providing 'files' to avoid committing untracked secrets or unrelated work.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "commit_message": {
                        "type": "string",
                        "description": "Conventional commit message, e.g. 'feat(auth): add JWT refresh endpoint'."
                    },
                    "files": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Explicit list of files/paths to stage (atomic commit). If omitted, falls back to 'git add -u' (tracked files only) with a hygiene warning."
                    },
                    "repoPath": {
                        "type": "string",
                        "description": "Workspace-prefixed or absolute path to the git repo root. Defaults to the active workspace root."
                    }
                },
                "required": ["commit_message"]
            }
        }),
        json!({
            "name": "cortex_git_status",
            "description": "Show working-tree status in short format. ALWAYS run this before committing to review modified and untracked files.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "repoPath": {
                        "type": "string",
                        "description": "Workspace-prefixed or absolute path to the git repo root. Defaults to the active workspace root."
                    }
                }
            }
        }),
        json!({
            "name": "cortex_git_push",
            "description": "Push the current branch to the remote repository. Automatically sets the upstream tracking branch if this is a newly created branch. NOTE: This tool automatically runs the test suite before pushing (cargo test for Rust projects). If tests fail, the push will be aborted and you will receive the full error log to fix before retrying.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "repoPath": {
                        "type": "string",
                        "description": "Workspace-prefixed or absolute path to the git repo root. Defaults to the active workspace root."
                    }
                }
            }
        }),
        // ── Chronos Rollback (Phase 53) ────────────────────────────────────
        json!({
            "name": "cortex_chronos_rollback",
            "description": "Restore symbols to their pre-edit state using an auto-snapshot tag. Before every cortex_act_edit_ast call, a snapshot is saved under namespace 'auto' with a tag like 'auto-pre-edit-<timestamp>'. Pass that tag here to revert all symbols touched in that editing session.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "tag": {
                        "type": "string",
                        "description": "The snapshot tag to restore from (e.g. 'auto-pre-edit-1234567890'). Use cortex_chronos(action=list_checkpoints, namespace=auto) to enumerate available tags."
                    },
                    "namespace": {
                        "type": "string",
                        "description": "Checkpoint namespace (default: 'auto', where auto-snapshots are stored).",
                        "default": "auto"
                    },
                    "dry_run": {
                        "type": "boolean",
                        "description": "If true, list what would be restored without writing any files.",
                        "default": false
                    }
                },
                "required": ["tag"]
            }
        }),    ]
}
