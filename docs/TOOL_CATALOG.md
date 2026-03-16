# Cortex Works Tool Catalog

This catalog is derived from the current source registry, not from historical README text.

Scope note:
- This document covers the `cortex-mcp` gateway tool registry only.
- Fleet-managed remote nodes expose an additional `cortex-remote` tool surface for screenshots, storyboard capture, chunked file transfer, scout-backed intranet access, project discovery, and remote index building.

Source of truth:
- `crates/cortex-mcp/src/tools/mod.rs`
- `crates/cortex-mcp/src/tools/act.rs`
- `crates/cortex-mcp/src/tools/mesh.rs`
- `crates/cortex-ast/src/server.rs`
- `crates/cortex-scout/src/scout.rs`

## Counts

- AST: 6 tools
- ACT: 21 tools
- Mesh: 3 tools
- Scout: 7 tools
- Total: 37 live tools

## AST tools

| Tool | Purpose |
|---|---|
| `cortex_code_explorer` | Map a codebase, slice a file or subtree, or return a project skeleton. |
| `cortex_symbol_analyzer` | Read symbol source, usages, implementations, blast radius, and propagation checklists. |
| `cortex_chronos` | Save AST checkpoints and compare semantic changes across refactors. |
| `cortex_remember` | Persist a compact task outcome into long-term memory. |
| `cortex_manage_ast_languages` | Enable or manage supported AST grammars. |
| `cortex_get_rules` | Load active rules from the rules backend with file-context filtering. |

## ACT tools

| Tool | Purpose |
|---|---|
| `cortex_act_edit_ast` | Replace or delete Rust, TypeScript, or Python symbols by name. |
| `cortex_job_manager` | Start, poll, list, inspect, or kill background shell jobs. |
| `cortex_act_edit_data_graph` | Apply targeted JSON, YAML, or TOML edits without rewriting the whole file. |
| `cortex_act_edit_markup` | Edit Markdown, HTML, or XML by semantic target such as heading, tag, or id. |
| `cortex_act_sql_surgery` | Replace or delete named SQL DDL statements. |
| `cortex_act_shell_exec` | Run shell commands synchronously or invoke diagnostics mode. |
| `cortex_act_batch_execute` | Execute multiple Cortex tools in one round-trip. |
| `cortex_memory_retriever` | Retrieve prior decisions from Cortex memory by semantic and keyword search. |
| `cortex_semantic_code_search` | Find relevant code by meaning rather than exact text. |
| `cortex_search_exact` | Run regex search over project files with ripgrep-style behavior. |
| `cortex_learn_rule` | Store a reusable rule or constraint in the rules backend. |
| `cortex_mcp_hot_reload` | Restart the MCP worker to pick up a rebuilt binary. |
| `cortex_fs_manage` | Write, patch, mkdir, delete, rename, move, or copy files and directories. |
| `cortex_lsp_hover` | Ask the active language server for hover information at a position. |
| `cortex_lsp_goto_def` | Ask the active language server for go-to-definition at a position. |
| `cortex_test_runner` | Run tests and return normalized assertion failures. |
| `cortex_review_diff` | Return a token-efficient git diff summary. |
| `cortex_save_checkpoint` | Store a reusable logic blueprint in the checkpoint store. |
| `cortex_search_checkpoint` | Query stored logic blueprints by description. |
| `cortex_prompt_compressor` | Compress verbose prompts into dense local “robot language”. |
| `cortex_respond` | Turn a dense internal result payload into a short user-facing response. |

## Mesh tools

| Tool | Purpose |
|---|---|
| `cortex_mesh_manage_map` | Discover, track, or refresh the multi-project map. |
| `cortex_mesh_cross_read_interface` | Read public Rust or Go interfaces from another project without opening it locally. |
| `cortex_mesh_remote_tool_call` | Execute another Cortex tool against a different project path. |

## Scout tools

| Tool | Purpose |
|---|---|
| `cortex_scout_fetch` | Fetch a single web page and normalize the content. |
| `cortex_scout_web_search` | Search the web and return ranked candidate results. |
| `cortex_scout_visual` | Inspect a page visually to detect login walls or page state. |
| `cortex_scout_human_auth` | Escalate to a human-assisted authentication flow when automation is blocked. |
| `cortex_scout_proxy` | Manage proxy acquisition, status, switching, and health checks. |
| `cortex_scout_crawl` | Crawl a site and collect linked pages and extracted content. |
| `cortex_scout_deep_research` | Run a multi-hop search, fetch, and synthesis research flow. |

## Notes

- The older compat shims like `cortex_write_file`, `cortex_patch_file`, and `cortex_mcp_refresh_tools` are removed from the live registry.
- Some historical docs mention a runtime mutation gate; the current implementation no longer enforces it.
- For exact request schemas, inspect the source files listed at the top of this document or call `tools/list` from a running MCP client.