# Cortex-Works Tool Catalog

> **Total exposed tools: 49** (as of Phase 73.1 — verified via live `tools/list` JSON-RPC probe against the built `cortex-mcp` binary)
>
> Router tools (marked **[Router]**) consolidate multiple sub-operations behind a single schema. Pass the `action`, `command`, `mode`, or `operation` enum field to select the sub-action.


---

## 1. Memory & Knowledge

| Tool | Description |
|------|-------------|
| `cortex_context_preflight` | **Always call at the start of a new task.** Retrieves long-term memory, architectural constraints, and recent context for the current workspace based on the user's task description. |
| `cortex_memory_manager` | **[Router]** All long-term memory operations. Actions: `store`, `retrieve`, `search`, `semantic_search`, `delete`, `list`. Passing `project_path`/`tags`/`start_date`/`end_date`/`top_k` with `semantic_search` routes to the decision-memory retriever; otherwise runs vector semantic search. |
| `cortex_remember` | Save completed task outcome to permanent global memory (intent + decision ≤ 200 chars each). Call at the end of every task. |
| `cortex_learn_rule` | Save a project constraint or best-practice to the agent_rules DB. Injected at every session start via `cortex://rules/active`. |
| `cortex_get_rules` | Load and merge project rules from 3 YAML tiers (global → team → project). Unlocks the mutation gate. |
| `cortex_checkpoint_manager` | **[Router]** Checkpoint and Chronos flows. Actions: `save` (persist vector blueprint), `search` (semantic lookup), `chronos_snapshot` (capture symbol to timeline), `chronos_rollback` (restore symbols from a tag). |
| `cortex_semantic_code_search` | Concept-based code search over the local semantic index. Use when you know the intent but not exact filenames or symbol names. |
| `cortex_search_exact` | Regex search over source files (ripgrep-style, ignore-aware). Returns file paths and 1-based line numbers. |
| `cortex_prompt_compressor` | Compress verbose or non-English prompts to dense Robot Language via the local LLM. Output: `[FILE]/[ACT]/[LOGIC]/[CONTEXT]`. |

---

## 2. AST & Code Editing

| Tool | Description |
|------|-------------|
| `cortex_code_explorer` | Map an unfamiliar repo, inspect workspace topology, deep-slice relevant files, or emit a signatures-only skeleton. Start with `workspace_topology`; use `deep_slice` for bodies. Supports `target_dirs` arrays for multi-root analysis. |
| `cortex_symbol_analyzer` | Exact symbol analysis: read source, find usages, implementations, blast radius, and propagation checklist. |
| `cortex_act_edit_ast` | Edit Rust, TypeScript, or Python by symbol name instead of line number. Replaces or deletes whole symbols (functions, structs, classes, methods). |
| `cortex_act_auto_fix` | Edit an AST symbol and automatically attempt to fix any linter/compiler errors up to 3 times before returning. |
| `cortex_act_edit_data_graph` | Structural JSON and YAML edits via JSONPath-like targets. For TOML rewrites use `cortex_fs_manage(write)`. |
| `cortex_act_edit_markup` | Structural Markdown, HTML, and XML edits by section or node target. |
| `cortex_act_sql_surgery` | Edit SQL DDL statements (CREATE TABLE, CREATE INDEX) by statement type and object name. |
| `cortex_act_bulk_scaffold` | Bulk-generate data models (structs, classes, interfaces) from a JSON definition into a target source file. Languages: `rust`, `typescript`, `dart`, `python`. |
| `cortex_lsp_hover` | LSP hover: get inferred type, doc-comment, or signature at a file position. |
| `cortex_lsp_goto_def` | LSP go-to-definition: returns `file:line:col` of the symbol at the given position. |
| `cortex_manage_ast_languages` | Install Wasm Tree-sitter grammar parsers for extra languages. Core (always active): `rust`, `ts`, `python`. Available: `go`, `php`, `cpp`, `c_sharp`, `java`, `ruby`, `dart`. |

---

## 3. File System & Shell

| Tool | Description |
|------|-------------|
| `cortex_fs_manage` | Write, patch, create, delete, rename, move, or copy files/directories. Use for physical filesystem changes, not structural code edits. |
| `cortex_act_shell_exec` | Run a bounded shell command synchronously. Use `run_diagnostics=true` for `cargo`/`tsc`/`go` compiler checks. Not for long-running processes. |
| `cortex_job_manager` | Start/poll/kill/list/logs background shell jobs. Actions: `start`, `poll`, `kill`, `list`, `logs`. |
| `cortex_act_batch_execute` | Execute multiple Cortex tool calls in one round-trip. Runs sequentially with optional fail-fast. |
| `cortex_mcp_hot_reload` | Restart the MCP worker to load a newly built binary. Client should re-initialize and refresh `tools/list` after restart. |
| `cortex_test_runner` | Run tests and return only assertion failures as clean JSON. Strips ANSI noise. |
| `cortex_review_diff` | Run `git diff`, return token-efficient JSON (~70% fewer tokens than raw diff). Use before committing. |

---

## 4. Git Operations

| Tool | Description |
|------|-------------|
| `cortex_git_manager` | **[Router]** Git operations. Commands: `status` (working tree summary), `checkout` (create/switch branch), `commit` (stage and commit), `push` (safe push with test gate). |

---

## 5. Workspace & Data

| Tool | Description |
|------|-------------|
| `cortex_workspace_manager` | **[Router]** Isolated workspace lifecycle. Actions: `create`, `list`, `remove`, `archive` (creates `.tar.gz`). |
| `cortex_data_manager` | **[Router]** Local structured data operations. Operations: `schema` (inspect CSV/Parquet/Excel columns), `query` (run SQL + return preview), `transform` (write SQL output to disk — no row cap). |

---

## 6. OS & UI Automation

| Tool | Description |
|------|-------------|
| `cortex_os_interact` | **[Router]** Local UI automation. Actions: `click`, `press`, `type`, `screenshot`, `capture_sequence`. |
| `cortex_os_list_windows` | List all open desktop windows with title, app name, position, size, minimised state, and `window_id`. |
| `cortex_os_take_screenshot` | Capture a monitor or specific window at 720p JPEG. Call `cortex_os_list_windows` first to get `window_ids`. |
| `cortex_os_mouse_macro` | Execute an ordered sequence of OS-level mouse and keyboard actions in one call. |
| `cortex_os_notify` | Trigger a native desktop notification. Urgency: `low` / `normal` / `critical`. |

---

## 7. Multi-Repo Mesh

| Tool | Description |
|------|-------------|
| `cortex_mesh_manage_map` | Discover, register, or refresh the multi-repo project map. Actions: `discover`, `track`, `refresh`. |
| `cortex_mesh_cross_read_interface` | Read public API signatures from a file in another project without opening it in the IDE. |
| `cortex_mesh_remote_tool_call` | Execute any Cortex tool against a different project by injecting its `repoPath`. |

---

## 8. Fleet Operations

| Tool | Description |
|------|-------------|
| `cortex_fleet_network_map` | Real-time topology and telemetry of the entire Cortex Fleet. Run before fleet broadcasts or wormhole transfers. |
| `cortex_fleet_list_nodes` | List all connected remote nodes (hostname, OS, CPU arch). Use before `cortex_fleet_executor`. |
| `cortex_fleet_executor` | **[Router]** Core fleet execution. Modes: `single`, `batch`, `broadcast`, `pipeline`. |
| `cortex_fleet_ota_update` | Broadcast OTA update to all remote nodes. Requires `download_url_template` with `{os}` and `{arch}` placeholders. |
| `cortex_fleet_link_manager` | **[Router]** Mirror-link and wormhole operations. Actions: `link` (broadcast mutations to remote node), `unlink`, `wormhole` (stream file between two nodes). |
| `cortex_fleet_schedule_task` | Schedule a recurring cron task on a remote fleet node. Standard 5-field Unix cron syntax. Returns `job_id`. |
| `cortex_fleet_list_schedules` | List all active scheduled cron jobs (id, expression, target node, tool, args). |
| `cortex_fleet_cancel_schedule` | Cancel a scheduled cron job by `job_id`. Use `cortex_fleet_list_schedules` to find the id. |

---

## 9. Subagent Orchestration

| Tool | Description |
|------|-------------|
| `cortex_swarm_delegate` | Delegate a sub-task to a secondary LLM sub-agent synchronously. |
| `cortex_swarm_map_reduce` | Fan-out multiple independent tasks to concurrent sub-agents. Aggregates into a single Markdown report. Maximum 5 tasks per call. |
| `cortex_respond` | Deliver final answer to the user via local LLM translation. Accepts telegraphic `robot_payload` (e.g. `'login.rs null bug fixed'`). |

---

## Router Tool Quick Reference

| Router Tool | Enum Field | Sub-Actions |
|-------------|-----------|-------------|
| `cortex_memory_manager` | `action` | `store`, `retrieve`, `search`, `semantic_search`, `delete`, `list` |
| `cortex_checkpoint_manager` | `action` | `save`, `search`, `chronos_snapshot`, `chronos_rollback` |
| `cortex_git_manager` | `command` | `status`, `checkout`, `commit`, `push` |
| `cortex_workspace_manager` | `action` | `create`, `list`, `remove`, `archive` |
| `cortex_data_manager` | `operation` | `schema`, `query`, `transform` |
| `cortex_os_interact` | `action` | `click`, `press`, `type`, `screenshot`, `capture_sequence` |
| `cortex_fleet_executor` | `mode` | `single`, `batch`, `broadcast`, `pipeline` |
| `cortex_fleet_link_manager` | `action` | `link`, `unlink`, `wormhole` |
| `cortex_job_manager` | `action` | `start`, `poll`, `kill`, `list`, `logs` |
