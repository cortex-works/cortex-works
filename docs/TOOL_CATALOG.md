# Cortex Works Tool Catalog

This document is a fresh markdown inventory of the 75 tools attached in the current session.

Source set for this catalog:
- Current session tool surface shown in the chat attachment.
- The local `mcp.json` configuration in the editor.

## Counts

- ACT: 14 tools
- AST and project intelligence: 15 tools
- Fleet and remote execution: 13 tools
- Files, git, jobs, and memory: 14 tools
- Mesh, workspace, and data: 14 tools
- Prompt, response, and subagents: 5 tools
- Total: 75 tools

## ACT tools

| Tool | Description |
|---|---|
| `cortex_act_auto_fix` | Edit Rust, TypeScript, or Python by AST and automatically try to fix compiler or linter errors up to 3 times. |
| `cortex_act_batch_execute` | Run multiple Cortex tool calls in one sequential batch. |
| `cortex_act_bulk_scaffold` | Generate syntax-correct data models from JSON definitions and append them to a source file. |
| `cortex_act_capture_sequence` | Record a short screenshot sequence and stitch it into a storyboard JPEG. |
| `cortex_act_click_mouse` | Move the mouse and click at logical screen coordinates. |
| `cortex_act_edit_ast` | Edit Rust, TypeScript, or Python symbols by name using AST-aware replacement. |
| `cortex_act_edit_data_graph` | Apply structural edits to JSON, YAML, or TOML via JSONPath-like targets. |
| `cortex_act_edit_markup` | Edit Markdown, HTML, or XML by semantic target such as heading, tag, or id. |
| `cortex_act_press_key` | Send special keys and optional modifiers to the local host. |
| `cortex_act_shell_exec` | Run a bounded shell command or diagnostics check. |
| `cortex_act_sql_surgery` | Replace or delete named SQL DDL statements safely. |
| `cortex_act_take_screenshot` | Capture the local display or a specific window as a 720p JPEG. |
| `cortex_act_type_keyboard` | Type Unicode text on the local host, optionally pressing Enter. |
| `cortex_mcp_hot_reload` | Restart the MCP worker to pick up a rebuilt binary. |

## AST and project intelligence

| Tool | Description |
|---|---|
| `cortex_chronos` | Save AST checkpoints and compare semantic changes across refactors. |
| `cortex_chronos_rollback` | Roll back or restore a previously saved Chronos checkpoint. |
| `cortex_code_explorer` | Map a codebase, inspect topology, deep-slice files, or emit a skeleton. |
| `cortex_context_preflight` | Load relevant long-term memory and task context before starting work. |
| `cortex_get_rules` | Load active rules from the layered rules backend with file context. |
| `cortex_lsp_goto_def` | Ask the active language server for go-to-definition at a position. |
| `cortex_lsp_hover` | Ask the active language server for hover information at a position. |
| `cortex_manage_ast_languages` | Install or manage supported Tree-sitter grammar parsers. |
| `cortex_review_diff` | Return a compact, token-efficient summary of git diff changes. |
| `cortex_save_checkpoint` | Store a reusable logic blueprint in the checkpoint memory store. |
| `cortex_search_checkpoint` | Search saved logic blueprints by natural-language description. |
| `cortex_search_exact` | Run ripgrep-style regex search over source files. |
| `cortex_semantic_code_search` | Find code by meaning instead of exact text. |
| `cortex_symbol_analyzer` | Inspect symbol source, usages, implementations, and blast radius. |
| `cortex_test_runner` | Run tests and return normalized assertion failures. |

## Fleet and remote execution

| Tool | Description |
|---|---|
| `cortex_fleet_batch_execute` | Run ordered tool operations across multiple remote fleet nodes. |
| `cortex_fleet_broadcast` | Broadcast one tool call to every connected remote node at once. |
| `cortex_fleet_cancel_schedule` | Cancel a recurring cron task on a remote fleet node. |
| `cortex_fleet_execute` | Execute a remote Cortex tool on one specific fleet node. |
| `cortex_fleet_link_mirror` | Mirror local file mutations to a remote fleet node. |
| `cortex_fleet_list_nodes` | List connected remote fleet nodes and their OS/arch. |
| `cortex_fleet_list_schedules` | List active scheduled cron jobs in the fleet. |
| `cortex_fleet_network_map` | Show fleet topology, telemetry, and active mirror links. |
| `cortex_fleet_ota_update` | Push an over-the-air cortex-remote update to all nodes. |
| `cortex_fleet_run_pipeline` | Run a sequential multi-node pipeline across the fleet. |
| `cortex_fleet_schedule_task` | Schedule a recurring cron task on a specific remote node. |
| `cortex_fleet_unlink_mirror` | Remove a previously registered mirror link. |
| `cortex_fleet_wormhole` | Transfer a file directly from one remote node to another. |

## Files, git, jobs, and memory

| Tool | Description |
|---|---|
| `cortex_fs_manage` | Write, patch, delete, rename, move, copy, or mkdir files and directories. |
| `cortex_git_checkout_branch` | Check out an existing git branch or create a new one. |
| `cortex_git_commit_semantic` | Stage files and create a conventional semantic commit. |
| `cortex_git_push` | Push the current branch and run tests before pushing. |
| `cortex_git_status` | Show working tree status in short format. |
| `cortex_job_manager` | Start, poll, list, inspect, or kill background shell jobs. |
| `cortex_learn_rule` | Save a reusable rule or best practice in the rules backend. |
| `cortex_memory_delete` | Permanently delete a long-term memory entry by key. |
| `cortex_memory_list` | List stored long-term memory entries. |
| `cortex_memory_retrieve` | Retrieve one long-term memory entry by exact key. |
| `cortex_memory_retriever` | Search past decisions by semantic and keyword match. |
| `cortex_memory_search` | Search long-term memory by tag. |
| `cortex_memory_semantic_search` | Search long-term memory by vector similarity. |
| `cortex_memory_store` | Store a persistent memory entry for future sessions. |

## Mesh, workspace, and data

| Tool | Description |
|---|---|
| `cortex_mesh_cross_read_interface` | Read public Rust or Go interfaces from another project. |
| `cortex_mesh_manage_map` | Discover, register, or refresh the multi-project map. |
| `cortex_mesh_remote_tool_call` | Execute any Cortex tool against a different project path. |
| `cortex_os_archive_workspace` | Archive an isolated workspace as a tarball. |
| `cortex_os_create_workspace` | Create a new isolated workspace directory. |
| `cortex_os_data_query` | Query a local CSV, TSV, Parquet, or Excel file with SQL. |
| `cortex_os_data_schema` | Inspect a dataset's columns and data types without loading it fully. |
| `cortex_os_data_transform` | Transform a dataset with SQL and write the result to a new file. |
| `cortex_os_list_windows` | List open desktop windows with size and position. |
| `cortex_os_list_workspaces` | List isolated agent workspaces on the host. |
| `cortex_os_mouse_macro` | Run a scripted sequence of mouse and keyboard actions. |
| `cortex_os_notify` | Trigger a native desktop notification. |
| `cortex_os_remove_workspace` | Remove an isolated workspace and free its disk space. |
| `cortex_os_take_screenshot` | Capture a monitor or window at 720p with lower token cost. |

## Prompt, response, and subagents

| Tool | Description |
|---|---|
| `cortex_prompt_compressor` | Compress a verbose prompt into dense robot-language shorthand. |
| `cortex_remember` | Save the final task outcome to durable global memory. |
| `cortex_respond` | Convert a dense internal payload into a short user-facing response. |
| `cortex_swarm_delegate` | Delegate one task to a specialized subagent and return the result. |
| `cortex_swarm_map_reduce` | Fan out several independent tasks to multiple subagents and merge results. |

## Notes

- This file intentionally replaces the earlier mixed live-registry plus historical notes version.
- If the session tool surface changes, regenerate this catalog from the current attached tools list.
