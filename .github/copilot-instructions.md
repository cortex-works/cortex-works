

# Cortex-Works — Agent Rules

## Workspace Structure

```
crates/
  cortex-ast/     # Tree-sitter AST analysis
  cortex-act/     # File mutations + shell execution
  cortex-sync/    # Chat history + vector DB (LanceDB)
  cortex-db/      # Shared DB connection pool
  cortex-mcp/     # MCP gateway binary (IDE entry point)
  cortex-proxy/   # Local GGUF LLM HTTP proxy (llama-cpp-2)
  cortex-mesh/    # Cross-project IPC router
  cortex-scout/   # Web fetch / search / deep-research
apps/
  cortex-studio/  # React + Tauri v2 dashboard
  cortex-daemon/  # System tray: manages cortex-sync + cortex-proxy
```

## Tool Map

| Task | Tool |
|------|------|
| Read / explore code | `cortex_code_explorer`, `cortex_symbol_analyzer` |
| Edit Rust/JS (by symbol) | `cortex_act_edit_ast` — never by line number |
| File write / patch / delete | `cortex_fs_manage` (actions: `write`, `patch`, `mkdir`, `delete`, `rename`, `move`, `copy`) |
| Edit JSON / YAML / TOML | `cortex_act_edit_data_graph` |
| Edit Markdown / HTML / XML | `cortex_act_edit_markup` |
| SQL schema changes | `cortex_act_sql_surgery` |
| Short commands / builds | `cortex_act_shell_exec` — always `run_diagnostics=true` for Rust builds |
| Long-running jobs | `cortex_job_manager` (actions: `start`, `poll`, `kill`) |
| Batch independent ops | `cortex_act_batch_execute` |
| Recall past decisions | `cortex_memory_retriever` |
| Reload MCP worker | `cortex_mcp_hot_reload` |
| Save before risky edits | `cortex_save_checkpoint` |

### Removed shims — never use

| ~~Old~~ | Use instead |
|---------|-------------|
| ~~cortex_write_file~~ | `cortex_fs_manage(action=write)` |
| ~~cortex_patch_file~~ | `cortex_fs_manage(action=patch)` |
| ~~cortex_act_run_async~~ | `cortex_job_manager(action=start)` |
| ~~cortex_check_job~~ | `cortex_job_manager(action=poll)` |
| ~~cortex_kill_job~~ | `cortex_job_manager(action=kill)` |
| ~~cortex_mcp_refresh_tools~~ | `cortex_mcp_hot_reload` |

## Workflow

```
1. cortex_memory_retriever        — recall context
2. cortex_code_explorer           — start with workspace_topology, then map specific roots
3. cortex_save_checkpoint         — before any destructive/risky edit
4. edit via correct tool above
5. cortex_act_shell_exec          — verify: cargo build / diagnostics
```

## Rules

- **Edit by symbol, not line.** Use `cortex_act_edit_ast` with symbol names.
- **Batch reads.** Combine independent reads in one `cortex_act_batch_execute`.
- **Always verify.** After any Rust change: `cargo build -p <crate>` with `run_diagnostics=true`.
- **Prefer workspace-prefixed paths.** In multi-root sessions, use `[FolderName]/path/to/file` instead of long absolute paths when the workspace root is already known.
- **Scope exploration explicitly.** Prefer `target_dirs=[...]` for `map_overview` / `skeleton` and `only_dirs=[...]` for `deep_slice` instead of scanning the whole repo.
- **Use workspace_topology first.** Start multi-root exploration with `cortex_code_explorer(action=workspace_topology)` before broader scans.
- **No explanations of tools.** Just execute — skip preamble like "I will now use...".
- **Fail fast.** If blocked, state the exact constraint immediately.

## Workspace Usage

- `initialize.workspaceFolders` is the source of truth for multi-root sessions.
- AST and ACT tools accept workspace-prefixed paths such as `[cortexworks]/crates/cortex-mcp/src/main.rs`.
- For ACT tools, prefer workspace-prefixed values for `file`, `paths`, `cwd`, and `project_path`.
- `cortex_code_explorer(action=workspace_topology)` is the preferred low-token entry point for a combined workspace.
- `target_dirs=[...]` and `only_dirs=[...]` are preferred over legacy singular forms when scoping multiple roots.

## Running the Stack

```bash
# Full stack (proxy embedded):
cargo run --release -p cortex-mcp

# Proxy only (standalone daemon):
cargo run --release -p cortex-proxy

# Rebuild + deploy cortex-proxy after source changes:
cargo build --release -p cortex-proxy
cp target/release/cortex-proxy ~/.cortex/bin/cortex-proxy
codesign -s - --force ~/.cortex/bin/cortex-proxy
kill $(pgrep -f cortex-proxy) && ~/.cortex/bin/cortex-proxy &

# Tray daemon (dev):
cargo tauri dev --manifest-path apps/cortex-daemon/Cargo.toml
```

## LLM Proxy

- Binary: `~/.cortex/bin/cortex-proxy`  |  Port: `8080–8089` (env `CORTEX_PROXY_PORT`)
- Endpoint: `POST /v1/local/chat/completions`
- Model dir: `~/.cortex/models/`  |  GPU-first (Metal/CUDA) → CPU fallback
- `LlamaBatch` sized to `tokens.len().max(512)` — do not hardcode 1024.


Please commit every jobs your finish to the repo with a clear message, even if it's a small change. This helps maintain a clear history of modifications and allows for easier collaboration and debugging in the future.