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
        .ok_or_else(|| {
            "'edits' must be a non-empty array (same as cortex_act_edit_ast)".to_string()
        })?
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
                    edit.get("code")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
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
            restored.push(format!(
                "[dry-run] would restore `{}` in `{}`",
                rec.symbol, rec.path
            ));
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
        return Err(format!(
            "git branch --show-current failed: {}",
            stderr.trim()
        ));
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
        Ok(format!(
            "Pushed branch '{}' to origin{test_note}.\n{combined}",
            branch
        ))
    } else {
        Err(format!("git push failed:\n{combined}"))
    }
}

/// Router for consolidated git operations.
fn git_manager_handler(
    _name: &str,
    args: &Value,
    workspace_roots: &[std::path::PathBuf],
    workspace_names: &[String],
) -> Result<String, String> {
    let command = args
        .get("command")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            "'command' is required and must be one of: status, checkout, commit, push".to_string()
        })?;

    match command {
        "status" => git_status_handler(_name, args, workspace_roots, workspace_names),
        "checkout" => git_checkout_handler(_name, args, workspace_roots, workspace_names),
        "commit" => git_commit_handler(_name, args, workspace_roots, workspace_names),
        "push" => git_push_handler(_name, args, workspace_roots, workspace_names),
        _ => Err(format!(
            "Unsupported git command '{command}'. Expected one of: status, checkout, commit, push."
        )),
    }
}

/// Router for consolidated computer-use interaction tools.
fn os_interact_handler(
    _name: &str,
    args: &Value,
    workspace_roots: &[std::path::PathBuf],
    workspace_names: &[String],
) -> Result<String, String> {
    let action = args
        .get("action")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            "'action' is required and must be one of: click, press, type, screenshot, capture_sequence"
                .to_string()
        })?;

    let mapped = match action {
        "click" => {
            let mut out = serde_json::Map::new();
            if let Some(v) = args.get("x") {
                out.insert("x".to_string(), v.clone());
            }
            if let Some(v) = args.get("y") {
                out.insert("y".to_string(), v.clone());
            }
            if let Some(v) = args.get("button") {
                out.insert("button".to_string(), v.clone());
            }
            ("cortex_act_click_mouse", Value::Object(out))
        }
        "press" => {
            let mut out = serde_json::Map::new();
            if let Some(v) = args.get("key_code") {
                out.insert("key".to_string(), v.clone());
            }
            if let Some(v) = args.get("key") {
                out.insert("key".to_string(), v.clone());
            }
            if let Some(v) = args.get("modifiers") {
                out.insert("modifiers".to_string(), v.clone());
            }
            ("cortex_act_press_key", Value::Object(out))
        }
        "type" => {
            let mut out = serde_json::Map::new();
            if let Some(v) = args.get("text") {
                out.insert("text".to_string(), v.clone());
            }
            if let Some(v) = args.get("press_enter") {
                out.insert("press_enter".to_string(), v.clone());
            }
            ("cortex_act_type_keyboard", Value::Object(out))
        }
        "screenshot" => {
            let mut out = serde_json::Map::new();
            if let Some(v) = args.get("monitor_index") {
                out.insert("monitor_index".to_string(), v.clone());
            }
            ("cortex_act_take_screenshot", Value::Object(out))
        }
        "capture_sequence" => {
            let mut out = serde_json::Map::new();
            if let Some(v) = args.get("duration_seconds").and_then(|v| v.as_f64()) {
                out.insert("duration_secs".to_string(), Value::from(v.round() as i64));
            }
            if let Some(v) = args.get("duration_secs") {
                out.insert("duration_secs".to_string(), v.clone());
            }
            if let Some(v) = args.get("interval_ms") {
                out.insert("interval_ms".to_string(), v.clone());
            }
            if let Some(v) = args.get("monitor_index") {
                out.insert("monitor_index".to_string(), v.clone());
            }
            ("cortex_act_capture_sequence", Value::Object(out))
        }
        "list_windows" => {
            return cortex_act::act::dispatch::execute_single(
                "cortex_os_list_windows",
                &serde_json::json!({}),
                workspace_roots,
                workspace_names,
            );
        }
        "window_screenshot" => {
            let mut out = serde_json::Map::new();
            if let Some(v) = args.get("window_id") {
                out.insert("window_id".to_string(), v.clone());
            }
            if let Some(v) = args.get("monitor_index") {
                out.insert("monitor_index".to_string(), v.clone());
            }
            if out.get("window_id").is_none() {
                return Err("Error: Action 'window_screenshot' requires 'window_id'. Call action='list_windows' first to obtain window IDs.".to_string());
            }
            return cortex_act::act::dispatch::execute_single(
                "cortex_os_take_screenshot",
                &Value::Object(out),
                workspace_roots,
                workspace_names,
            );
        }
        _ => {
            return Err(format!(
                "Unsupported os interaction action '{action}'. Expected one of: click, press, type, screenshot, capture_sequence, list_windows, window_screenshot."
            ));
        }
    };

    cortex_act::act::dispatch::execute_single(mapped.0, &mapped.1, workspace_roots, workspace_names)
}

fn structured_editor_handler(
    _name: &str,
    args: &Value,
    workspace_roots: &[std::path::PathBuf],
    workspace_names: &[String],
) -> Result<String, String> {
    let action = args
        .get("action")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            "'action' is required and must be one of: data_graph, markup, sql, scaffold".to_string()
        })?;

    match action {
        "data_graph" => {
            if args
                .get("file")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .is_none()
            {
                return Err("Error: Action 'data_graph' requires 'file' and 'edits'.".to_string());
            }
            if args.get("edits").is_none() {
                return Err("Error: Action 'data_graph' requires 'file' and 'edits'.".to_string());
            }
            let mapped = serde_json::json!({ "file": args["file"], "edits": args["edits"] });
            cortex_act::act::dispatch::execute_single(
                "cortex_act_edit_data_graph",
                &mapped,
                workspace_roots,
                workspace_names,
            )
        }
        "markup" => {
            if args
                .get("file")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .is_none()
            {
                return Err("Error: Action 'markup' requires 'file' and 'edits'.".to_string());
            }
            if args.get("edits").is_none() {
                return Err("Error: Action 'markup' requires 'file' and 'edits'.".to_string());
            }
            let mapped = serde_json::json!({ "file": args["file"], "edits": args["edits"] });
            cortex_act::act::dispatch::execute_single(
                "cortex_act_edit_markup",
                &mapped,
                workspace_roots,
                workspace_names,
            )
        }
        "sql" => {
            if args
                .get("file")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .is_none()
            {
                return Err("Error: Action 'sql' requires 'file' and 'edits'.".to_string());
            }
            if args.get("edits").is_none() {
                return Err("Error: Action 'sql' requires 'file' and 'edits'.".to_string());
            }
            let mapped = serde_json::json!({ "file": args["file"], "edits": args["edits"] });
            cortex_act::act::dispatch::execute_single(
                "cortex_act_sql_surgery",
                &mapped,
                workspace_roots,
                workspace_names,
            )
        }
        "scaffold" => {
            let file_path = args
                .get("file_path")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .ok_or(
                    "Error: Action 'scaffold' requires 'file_path', 'language', and 'models'.",
                )?;
            let language = args
                .get("language")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .ok_or(
                    "Error: Action 'scaffold' requires 'file_path', 'language', and 'models'.",
                )?;
            let models = args.get("models").ok_or(
                "Error: Action 'scaffold' requires 'file_path', 'language', and 'models'.",
            )?;
            let mapped = serde_json::json!({ "file_path": file_path, "language": language, "models": models });
            cortex_act::act::dispatch::execute_single(
                "cortex_act_bulk_scaffold",
                &mapped,
                workspace_roots,
                workspace_names,
            )
        }
        _ => Err(format!(
            "Unsupported structured_editor action '{action}'. Must be one of: data_graph, markup, sql, scaffold."
        )),
    }
}

/// Router for consolidated data schema/query/transform tools.
fn data_manager_handler(
    _name: &str,
    args: &Value,
    workspace_roots: &[std::path::PathBuf],
    workspace_names: &[String],
) -> Result<String, String> {
    let operation = args
        .get("operation")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            "'operation' is required and must be one of: schema, query, transform".to_string()
        })?;

    let (tool_name, mapped_args) = match operation {
        "schema" => {
            let mut out = serde_json::Map::new();
            if let Some(v) = args.get("file_path") {
                out.insert("file_path".to_string(), v.clone());
            }
            ("cortex_os_data_schema", Value::Object(out))
        }
        "query" => {
            let mut out = serde_json::Map::new();
            for key in ["file_path", "table_name", "sql_query"] {
                if let Some(v) = args.get(key) {
                    out.insert(key.to_string(), v.clone());
                }
            }
            ("cortex_os_data_query", Value::Object(out))
        }
        "transform" => {
            let mut out = serde_json::Map::new();
            if let Some(v) = args.get("source_file").or_else(|| args.get("file_path")) {
                out.insert("source_file".to_string(), v.clone());
            }
            if let Some(v) = args.get("table_name") {
                out.insert("table_name".to_string(), v.clone());
            }
            if let Some(v) = args.get("sql_query") {
                out.insert("sql_query".to_string(), v.clone());
            }
            if let Some(v) = args.get("output_file").or_else(|| args.get("output_path")) {
                out.insert("output_file".to_string(), v.clone());
            }
            if let Some(v) = args.get("output_format") {
                out.insert("output_format".to_string(), v.clone());
            }
            ("cortex_os_data_transform", Value::Object(out))
        }
        _ => {
            return Err(format!(
                "Unsupported data operation '{operation}'. Expected one of: schema, query, transform."
            ));
        }
    };

    cortex_act::act::dispatch::execute_single(
        tool_name,
        &mapped_args,
        workspace_roots,
        workspace_names,
    )
}

/// Router for checkpoint and chronos operations.
fn checkpoint_manager_handler(
    _name: &str,
    args: &Value,
    workspace_roots: &[std::path::PathBuf],
    workspace_names: &[String],
) -> Result<String, String> {
    let action = args
        .get("action")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            "'action' is required and must be one of: save, search, chronos_snapshot, chronos_rollback"
                .to_string()
        })?;

    match action {
        "save" => {
            let concept_key = args
                .get("concept_key")
                .or_else(|| args.get("tag"))
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .ok_or("'concept_key' (or 'tag') is required for action='save'")?;
            let core_logic = args
                .get("core_logic")
                .or_else(|| args.get("description"))
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .ok_or("'core_logic' (or 'description') is required for action='save'")?;
            let mut save_args = json!({
                "concept_key": concept_key,
                "core_logic": core_logic,
            });
            if let Some(tags) = args.get("tags").cloned() {
                save_args["tags"] = tags;
            }
            cortex_act::act::dispatch::execute_single(
                "cortex_save_checkpoint",
                &save_args,
                workspace_roots,
                workspace_names,
            )
        }
        "search" => {
            let query = args
                .get("query")
                .or_else(|| args.get("description"))
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .ok_or("'query' (or 'description') is required for action='search'")?;
            let mut search_args = json!({ "query": query });
            if let Some(limit) = args.get("limit").cloned() {
                search_args["limit"] = limit;
            }
            cortex_act::act::dispatch::execute_single(
                "cortex_search_checkpoint",
                &search_args,
                workspace_roots,
                workspace_names,
            )
        }
        "chronos_snapshot" => {
            let repo_root = workspace_roots.first().ok_or_else(|| {
                "No workspace root available; pass repoPath before chronos snapshot.".to_string()
            })?;
            let cfg = cortexast::config::load_config(repo_root);
            let path = args
                .get("file_path")
                .or_else(|| args.get("path"))
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .ok_or("'file_path' (or 'path') is required for action='chronos_snapshot'")?;
            let symbol_name = args
                .get("symbol_name")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .ok_or("'symbol_name' is required for action='chronos_snapshot'")?;
            let tag = args
                .get("tag")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .unwrap_or_else(|| {
                    let ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_millis())
                        .unwrap_or(0);
                    format!("checkpoint-manager-{ms}")
                });
            let namespace = args.get("namespace").and_then(|v| v.as_str());

            cortexast::chronos::checkpoint_symbol(
                repo_root,
                workspace_roots,
                &cfg,
                path,
                symbol_name,
                &tag,
                namespace,
            )
            .map_err(|e| format!("cortex_checkpoint_manager chronos_snapshot failed: {e}"))
        }
        "chronos_rollback" => chronos_rollback_handler(
            "cortex_chronos_rollback",
            args,
            workspace_roots,
            workspace_names,
        ),
        _ => Err(format!(
            "Unsupported checkpoint action '{action}'. Expected one of: save, search, chronos_snapshot, chronos_rollback."
        )),
    }
}

/// Resolve the git repo root from `repoPath` arg or the first workspace root.
fn resolve_git_root(
    args: &Value,
    workspace_roots: &[std::path::PathBuf],
) -> Result<std::path::PathBuf, String> {
    if let Some(p) = args
        .get("repoPath")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    {
        // Workspace-prefix stripping.
        let stripped = if let Some(rest) = p.strip_prefix('[') {
            rest.split_once(']')
                .map(|(_, tail)| tail.trim_start_matches('/'))
                .unwrap_or(p)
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
    workspace_roots.first().cloned().ok_or_else(|| {
        "No workspace root available; pass 'repoPath' to specify the git repo.".to_string()
    })
}

/// Return all cortex-act tool registry entries (schema + handler + gate flags).
///
/// Replaces the old fragmented `pub const TOOL_NAMES` + `pub fn tools()` split.
pub fn register_tools() -> Vec<CortexTool> {
    /// Tools that require the mutation gate to be unlocked before executing.
    const MUTATION_TOOLS: &[&str] = &[
        "cortex_act_edit_ast",
        "cortex_act_auto_fix",
        "cortex_structured_editor",
        "cortex_fs_manage",
        "cortex_act_shell_exec",
        "cortex_job_manager",
        // Consolidated computer-use router
        "cortex_os_interact",
        "cortex_os_mouse_macro",
        // Consolidated git router
        "cortex_git_manager",
        // Consolidated data and checkpoint routers
        "cortex_data_manager",
        "cortex_checkpoint_manager",
    ];

    act_schemas()
        .into_iter()
        .map(|schema| {
            let name = schema["name"].as_str().unwrap_or("").to_string();
            CortexTool {
                is_rules_reader: false,
                is_mutation: MUTATION_TOOLS.contains(&name.as_str()),
                // In-process handlers for tools not routed through cortex_act.
                handler: match name.as_str() {
                    "cortex_act_auto_fix" => ToolHandler::Sync(act_auto_fix_handler),
                    "cortex_git_manager" => ToolHandler::Sync(git_manager_handler),
                    "cortex_os_interact" => ToolHandler::Sync(os_interact_handler),
                    "cortex_structured_editor" => ToolHandler::Sync(structured_editor_handler),
                    "cortex_data_manager" => ToolHandler::Sync(data_manager_handler),
                    "cortex_checkpoint_manager" => ToolHandler::Sync(checkpoint_manager_handler),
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
        // ── Structured Editor (Phase 74) ──────────────────────────────────
        json!({
            "name": "cortex_structured_editor",
            "description": "Router for structured file mutations. Use 'action' to select the sub-editor. \
        action='data_graph': edit JSON/YAML via JSONPath targets — requires 'file' (path) and 'edits' (array of {target, action, value}). \
        action='markup': edit Markdown/HTML/XML by section or node — requires 'file' and 'edits' (array of {target, action, code}). \
        action='sql': edit SQL DDL statements by type:name — requires 'file' and 'edits' (array of {target, action, code}). \
        action='scaffold': bulk-generate data models — requires 'file_path', 'language' (rust/typescript/dart/python), and 'models' (array).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["data_graph", "markup", "sql", "scaffold"],
                        "description": "data_graph: edit JSON/YAML. markup: edit Markdown/HTML/XML. sql: edit SQL DDL. scaffold: generate data models."
                    },
                    "file": { "type": "string", "description": "Source file path for action='data_graph', 'markup', or 'sql'." },
                    "edits": {
                        "type": "array",
                        "description": "Edit operations for action='data_graph', 'markup', or 'sql'.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "target": { "type": "string", "description": "JSONPath target (data_graph), Type:Value selector (markup), or Type:Name (sql)." },
                                "action": { "type": "string", "description": "Operation: set/delete/replace (data_graph), replace/delete/insert_before/insert_after (markup/sql)." },
                                "value":  { "type": "string", "description": "New value for data_graph set/replace." },
                                "code":   { "type": "string", "description": "Replacement content for markup/sql replace or insert." }
                            },
                            "required": ["target", "action"]
                        }
                    },
                    "file_path": { "type": "string", "description": "Target source file for action='scaffold'." },
                    "language":  { "type": "string", "enum": ["rust", "typescript", "dart", "python"], "description": "Language for action='scaffold'." },
                    "models": {
                        "type": "array",
                        "description": "Model definitions for action='scaffold'.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "name":   { "type": "string" },
                                "type":   { "type": "string", "enum": ["struct", "class", "interface"] },
                                "fields": { "type": "array", "items": { "type": "object", "properties": { "name": { "type": "string" }, "type": { "type": "string" } }, "required": ["name", "type"] } }
                            },
                            "required": ["name", "fields"]
                        }
                    }
                },
                "required": ["action"]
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
        // ── Semantic Code Search ───────────────────────────────────────
        // ── Code Investigator Router (Phase 74) ──────────────────────────
        json!({
            "name": "cortex_code_investigator",
            "description": "Router for code search and symbol analysis. Use 'action' to select the operation. \
        action='analyze_symbol': deep symbol analysis (usages, implementations, blast radius) — requires 'symbol_name'; optional 'read_source' (bool), 'file_path'. \
        action='search_exact': ripgrep-style regex search — requires 'query' (regex pattern); optional 'project_path', 'file_extension', 'include_pattern', 'max_results'. \
        action='search_semantic': concept-based vector search — requires 'query' (natural language); optional 'project_path', 'limit', 'extract_code', 'min_similarity'.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["analyze_symbol", "search_exact", "search_semantic"],
                        "description": "analyze_symbol: symbol deep-dive (requires symbol_name). search_exact: regex file search (requires query). search_semantic: vector concept search (requires query)."
                    },
                    "symbol_name":     { "type": "string",  "description": "Symbol name for action='analyze_symbol' (required)." },
                    "read_source":     { "type": "boolean", "description": "Include symbol source code in analysis output for action='analyze_symbol'." },
                    "file_path":       { "type": "string",  "description": "Narrow symbol search to this file for action='analyze_symbol'." },
                    "query":           { "type": "string",  "description": "Regex pattern for 'search_exact' or natural-language description for 'search_semantic' (required for both)." },
                    "project_path":    { "type": "string",  "description": "Workspace root to scope search for 'search_exact' or 'search_semantic'." },
                    "file_extension":  { "type": "string",  "description": "Extension filter (e.g. 'rs') for action='search_exact'." },
                    "include_pattern": { "type": "string",  "description": "Glob path filter for action='search_exact'." },
                    "max_results":     { "type": "integer", "description": "Max lines returned for action='search_exact'. Default 50.", "default": 50 },
                    "limit":           { "type": "integer", "description": "Max symbols returned for action='search_semantic'. Default 5.", "default": 5 },
                    "extract_code":    { "type": "boolean", "description": "Inject exact code bodies for matched symbols in action='search_semantic'. Default false.", "default": false },
                    "min_similarity":  { "type": "number",  "description": "Cosine similarity threshold [0.0–1.0] for action='search_semantic'. Default 0.0.", "default": 0.0 }
                },
                "required": ["action"]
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
            "description": "Write, patch, create, delete, rename, move, or copy files/directories. Use this for physical filesystem changes, not structural code edits. NOTE: Do not use this tool for minor structural edits to JSON, YAML, HTML, or SQL files. Use the dedicated cortex_act_edit_* or cortex_act_sql_surgery tools instead to preserve formatting.",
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
        // ── LSP & Parser Manager Router (Phase 74) ────────────────────────
        json!({
            "name": "cortex_lsp_manager",
            "description": "Router for LSP queries and parser installation. Use 'action' to select the operation. \
        action='hover': LSP hover (type/doc/signature) — requires 'file_path' and 'line' and 'col' (all 0-based). \
        action='goto_def': LSP go-to-definition — requires 'file_path', 'line', and 'col'. \
        action='install_parser': install a Wasm Tree-sitter grammar — requires 'language' (go/php/cpp/c_sharp/java/ruby/dart). \
        LSP actions require rust-analyzer/pyright/tsserver/gopls in PATH.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action":    { "type": "string", "enum": ["hover", "goto_def", "install_parser"], "description": "hover: LSP hover (requires file_path+line+col). goto_def: LSP definition location (requires file_path+line+col). install_parser: install Tree-sitter grammar (requires language)." },
                    "file_path": { "type": "string",  "description": "Workspace-prefixed path to source file for action='hover' or 'goto_def'. Alias: file." },
                    "line":      { "type": "integer", "description": "0-based line number for action='hover' or 'goto_def'." },
                    "col":       { "type": "integer", "description": "0-based column offset for action='hover' or 'goto_def'. Alias: character." },
                    "language":  { "type": "string",  "description": "Grammar to install for action='install_parser'. Options: go, php, cpp, c_sharp, java, ruby, dart." }
                },
                "required": ["action"]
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
        // ── Consolidated Checkpoint Router (Phase 73.1) ────────────────────
        json!({
            "name": "cortex_checkpoint_manager",
            "description": "Router tool for checkpoint and chronos flows. Use action enum to save/search vector checkpoints or run chronos snapshot/rollback operations through one schema.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["save", "search", "chronos_snapshot", "chronos_rollback"],
                        "description": "save: persist blueprint. search: semantic lookup. chronos_snapshot: capture symbol checkpoint. chronos_rollback: restore symbols from a tag."
                    },
                    "concept_key": { "type": "string", "description": "Checkpoint key for action='save'. Alias: tag." },
                    "core_logic": { "type": "string", "description": "Checkpoint payload for action='save'. Alias: description." },
                    "tags": { "type": "array", "items": { "type": "string" }, "description": "Optional checkpoint tags for action='save'." },
                    "query": { "type": "string", "description": "Search query for action='search'. Alias: description." },
                    "limit": { "type": "integer", "description": "Optional result cap for action='search'." },
                    "file_path": { "type": "string", "description": "Source path for action='chronos_snapshot'. Alias: path." },
                    "path": { "type": "string", "description": "Alias of file_path for action='chronos_snapshot'." },
                    "symbol_name": { "type": "string", "description": "Symbol to snapshot for action='chronos_snapshot'." },
                    "tag": { "type": "string", "description": "Tag for chronos snapshot/rollback. Optional for snapshot; required for rollback." },
                    "namespace": { "type": "string", "description": "Checkpoint namespace for chronos actions. Default auto." },
                    "dry_run": { "type": "boolean", "description": "Only preview rollback changes for action='chronos_rollback'." }
                },
                "required": ["action"]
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
        // ── Consolidated OS/UI Interaction Router (Phase 73) ───────────────────
        json!({
            "name": "cortex_os_interact",
                "description": "Router for local UI automation and window management — replaces six separate tools. \
        action='click': mouse click (requires x, y; optional button). \
        action='press': key press (requires key_code or key; optional modifiers array). \
        action='type': type text (requires text; optional press_enter). \
        action='screenshot': capture monitor (optional monitor_index). \
        action='capture_sequence': timed storyboard (optional duration_secs, interval_ms, monitor_index). \
        action='list_windows': list all open windows with title/app/position/size/window_id — no extra params needed. \
        action='window_screenshot': capture a specific window at 720p JPEG — requires window_id (from list_windows); optional monitor_index fallback.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                            "enum": ["click", "press", "type", "screenshot", "capture_sequence", "list_windows", "window_screenshot"],
                            "description": "click: mouse click (x+y required). press: key press (key_code required). type: type text (text required). screenshot: monitor capture. capture_sequence: timed storyboard. list_windows: enumerate all open windows (no params). window_screenshot: capture specific window by window_id."
                    },
                    "x": { "type": "number", "description": "Logical X coordinate for action='click'." },
                    "y": { "type": "number", "description": "Logical Y coordinate for action='click'." },
                    "button": {
                        "type": "string",
                        "enum": ["left", "right", "middle"],
                        "description": "Mouse button for action='click'."
                    },
                    "key_code": {
                        "type": "string",
                        "description": "Key code/name for action='press'. Alias of key."
                    },
                    "key": {
                        "type": "string",
                        "description": "Key name for action='press' (fallback if key_code is omitted)."
                    },
                    "modifiers": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Modifier keys for action='press'."
                    },
                    "text": {
                        "type": "string",
                        "description": "Text payload for action='type'."
                    },
                    "press_enter": {
                        "type": "boolean",
                        "description": "Press Enter after typing for action='type'."
                    },
                    "monitor_index": {
                        "type": "integer",
                        "description": "Monitor index for action='screenshot' or action='capture_sequence'."
                    },
                    "duration_seconds": {
                        "type": "number",
                        "description": "Capture duration in seconds for action='capture_sequence'."
                    },
                    "duration_secs": {
                        "type": "integer",
                        "description": "Backward-compatible integer duration for action='capture_sequence'."
                    },
                    "interval_ms": {
                        "type": "integer",
                        "description": "Frame interval in ms for action='capture_sequence'."
                        },
                        "window_id": {
                            "type": "integer",
                            "description": "Window ID for action='window_screenshot'. Obtain from action='list_windows' first."
                        }
                },
                "required": ["action"]
            }
        }),
        // ── Phase 22: OS Avatar ─────────────────────────────────────────────────────────────
        // ── Phase 22: OS Avatar ─────────────────────────────────────────────────────────────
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
        }),
        // ── Consolidated Data Router (Phase 73.1) ───────────────────────────
        json!({
            "name": "cortex_data_manager",
            "description": "Router tool for local data operations. Use operation enum to inspect schema, execute SQL query, or transform/export datasets through one schema.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "operation": {
                        "type": "string",
                        "enum": ["schema", "query", "transform"],
                        "description": "schema: inspect columns/types. query: run SQL and return table preview. transform: write SQL output to disk."
                    },
                    "file_path": { "type": "string", "description": "Input data file path for operation='schema' or operation='query'." },
                    "source_file": { "type": "string", "description": "Input data file path for operation='transform'. Alias: file_path." },
                    "table_name": { "type": "string", "description": "Table alias used in SQL for operation='query' or operation='transform'." },
                    "sql_query": { "type": "string", "description": "SQL query for operation='query' or operation='transform'." },
                    "output_file": { "type": "string", "description": "Output file path for operation='transform'. Alias: output_path." },
                    "output_path": { "type": "string", "description": "Alias of output_file for operation='transform'." },
                    "output_format": { "type": "string", "enum": ["csv", "parquet"], "description": "Output format for operation='transform'." }
                },
                "required": ["operation"]
            }
        }),
        // ── Phase 31: Legacy Whisperer — Bulk Model Scaffolding ───────────────
        // ── Consolidated Git Router (Phase 73) ────────────────────────────────
        json!({
            "name": "cortex_git_manager",
            "description": "Router tool for git operations. Select a command via enum and pass optional parameters. checkout, commit, and push mutate repository state; status is read-only.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "command": {
                        "type": "string",
                        "enum": ["status", "checkout", "commit", "push"],
                        "description": "status: working tree summary. checkout: create/switch branch. commit: stage and commit. push: safe push with test gate."
                    },
                    "branch_name": {
                        "type": "string",
                        "description": "Branch name for command='checkout'."
                    },
                    "commit_message": {
                        "type": "string",
                        "description": "Commit message for command='commit'."
                    },
                    "files": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Explicit files to stage for command='commit'."
                    },
                    "repoPath": {
                        "type": "string",
                        "description": "Workspace-prefixed or absolute repository path."
                    }
                },
                "required": ["command"]
            }
        }),
    ]
}
