# Cortex-Works Tool Catalog

> **Total exposed tools: 39** (as of Phase 79 — verified via live `tools/list` JSON-RPC probe against the built `cortex-mcp` binary)
>
> Router tools (marked **[Router]**) consolidate multiple sub-operations behind a single schema. Pass the `action`, `command`, `mode`, or `operation` enum field to select the sub-action. Phase 74 reduced from 49 → 38 by collapsing 5 clusters into mega-routers with per-action param docs.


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
| `cortex_code_investigator` | **[Router]** Code search and symbol analysis. Actions: `analyze_symbol` (deep symbol dive — requires `symbol_name`; optional `read_source`, `file_path`), `search_exact` (ripgrep regex — requires `query`; optional `project_path`, `file_extension`, `include_pattern`, `max_results`), `search_semantic` (vector concept search — requires `query`; optional `project_path`, `limit`, `extract_code`, `min_similarity`). |
| `cortex_prompt_compressor` | Compress verbose or non-English prompts to dense Robot Language via the local LLM. Output: `[FILE]/[ACT]/[LOGIC]/[CONTEXT]`. |

---

## 2. AST & Code Editing

| Tool | Description |
|------|-------------|
| `cortex_code_explorer` | Map an unfamiliar repo, inspect workspace topology, deep-slice relevant files, or emit a signatures-only skeleton. Start with `workspace_topology`; use `deep_slice` for bodies. Supports `target_dirs` arrays for multi-root analysis. |
| `cortex_act_edit_ast` | Edit Rust, TypeScript, or Python by symbol name instead of line number. Replaces or deletes whole symbols (functions, structs, classes, methods). |
| `cortex_act_auto_fix` | Edit an AST symbol and automatically attempt to fix any linter/compiler errors up to 3 times before returning. |
| `cortex_structured_editor` | **[Router]** Structured file edits. Actions: `data_graph` (JSON/YAML edits — requires `file` + `edits`), `markup` (Markdown/HTML/XML edits — requires `file` + `edits`), `sql` (SQL DDL edits — requires `file` + `edits`), `scaffold` (bulk-generate data models — requires `file_path` + `language` + `models`). |
| `cortex_lsp_manager` | **[Router]** LSP queries and parser installation. Actions: `hover` (type/doc/signature — requires `file_path` + `line` + `col`), `goto_def` (jump-to-definition — requires `file_path` + `line` + `col`), `install_parser` (install Tree-sitter Wasm grammar — requires `language`: `go`/`php`/`cpp`/`c_sharp`/`java`/`ruby`/`dart`). |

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
| `cortex_os_interact` | **[Router]** Local UI automation and window management. Actions: `click` (requires `x`+`y`), `press` (requires `key_code`), `type` (requires `text`), `screenshot` (optional `monitor_index`), `capture_sequence` (optional `duration_secs`/`interval_ms`), `list_windows` (enumerate all open windows — no extra params), `window_screenshot` (capture specific window — requires `window_id` from `list_windows`). |
| `cortex_os_mouse_macro` | Execute an ordered sequence of OS-level mouse and keyboard actions in one call. |
| `cortex_os_notify` | Trigger a native desktop notification. Urgency: `low` / `normal` / `critical`. |

---

## 7. Multi-Repo Mesh

| Tool | Description |
|------|-------------|
| `cortex_mesh_coordinator` | **[Router]** Cross-project mesh operations. Actions: `manage_map` (discover/track/refresh multi-repo project map — requires `map_action`; optional `base_dir`/`max_depth`/`path`), `read_interface` (read public API signatures from a file in another project — requires `target_project_path` + `file_path`), `remote_call` (execute any Cortex tool against a remote project — requires `target_project_path` + `tool_name`; optional `arguments`). |

---

## 8. Fleet Operations

| Tool | Description |
|------|-------------|
| `cortex_fleet_wakeup` | Zero-knowledge remote bootstrap. Uses Fleet Vault profile data (IP/user/auth/secret) stored in SQLite to start `cortex-remote` over SSH without exposing credentials in LLM prompts. |
| `cortex_fleet_network_map` | Real-time topology and telemetry of the entire Cortex Fleet. Run before fleet broadcasts or wormhole transfers. |
| `cortex_fleet_list_nodes` | List all connected remote nodes (hostname, OS, CPU arch). Use before `cortex_fleet_executor`. |
| `cortex_fleet_executor` | **[Router]** Core fleet execution. Modes: `single`, `batch`, `broadcast`, `pipeline`. |
| `cortex_fleet_ota_update` | Broadcast OTA update to all remote nodes. Requires `download_url_template` with `{os}` and `{arch}` placeholders. |
| `cortex_fleet_link_manager` | **[Router]** Mirror-link and wormhole operations. Actions: `link` (broadcast mutations to remote node), `unlink`, `wormhole` (stream file between two nodes). |
| `cortex_fleet_schedule_task` | Schedule a recurring cron task on a remote fleet node. Standard 5-field Unix cron syntax. Returns `job_id`. |
| `cortex_fleet_list_schedules` | List all active scheduled cron jobs (id, expression, target node, tool, args). |
| `cortex_fleet_cancel_schedule` | Cancel a scheduled cron job by `job_id`. Use `cortex_fleet_list_schedules` to find the id. |

Zero-Knowledge policy: for node bootstrap/deploy, use `cortex_fleet_wakeup` instead of issuing raw `ssh`/`sshpass` commands with plaintext credentials in prompts.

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
| `cortex_code_investigator` | `action` | `analyze_symbol`, `search_exact`, `search_semantic` |
| `cortex_checkpoint_manager` | `action` | `save`, `search`, `chronos_snapshot`, `chronos_rollback` |
| `cortex_structured_editor` | `action` | `data_graph`, `markup`, `sql`, `scaffold` |
| `cortex_lsp_manager` | `action` | `hover`, `goto_def`, `install_parser` |
| `cortex_git_manager` | `command` | `status`, `checkout`, `commit`, `push` |
| `cortex_workspace_manager` | `action` | `create`, `list`, `remove`, `archive` |
| `cortex_data_manager` | `operation` | `schema`, `query`, `transform` |
| `cortex_os_interact` | `action` | `click`, `press`, `type`, `screenshot`, `capture_sequence`, `list_windows`, `window_screenshot` |
| `cortex_mesh_coordinator` | `action` | `manage_map`, `read_interface`, `remote_call` |
| `cortex_fleet_executor` | `mode` | `single`, `batch`, `broadcast`, `pipeline` |
| `cortex_fleet_link_manager` | `action` | `link`, `unlink`, `wormhole` |
| `cortex_job_manager` | `action` | `start`, `poll`, `kill`, `list`, `logs` |
