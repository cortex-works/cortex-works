# cortex-works

**The unified AI-native code intelligence monorepo.**  
A single ARM64 binary — `cortex-mcp` — exposing a live MCP tool catalog covering code analysis, surgical editing, shell execution, and cross-project mesh operations. Connect it once to any MCP-compatible IDE and your AI agent gains a full engineering tool-suite over your entire codebase.

---

## Features

- Single ARM64 binary exposing a live MCP tool catalog over STDIO
- End-to-end agent toolchain that can reduce token usage from typical IDE-native tool flows by ~50–80% (workload-dependent)
- AST-level code intelligence (map, slice, symbol analysis, blast-radius)
- Surgical editing by symbol name — immune to line-number drift
- Cross-project Mesh routing for multi-repo agent workflows
- Shared SQLite/DuckDB pool with automatic schema migrations
- Global agentic memory daemon with semantic + keyword hybrid search
- **Hybrid Auto-Discovery & Persistent SQLite Project Map**

---

## Architecture

```
┌─────────────────────────────────────────────────────────┐
│                    cortex-mcp  (Gateway)                │
│           Single binary · MCP tools/list · STDIO        │
└───────┬──────────────────┬─────────────────┬────────────┘
        │                  │                 │
   ┌────▼────┐        ┌────▼────┐      ┌────▼────┐
   │cortex-  │        │cortex-  │      │cortex-  │
   │  ast    │        │  act    │      │  mesh   │
   │ (Eyes)  │        │ (Hands) │      │(Router) │
   └────┬────┘        └────┬────┘      └─────────┘
        │                  │
   ┌────▼──────────────────▼────┐
   │         cortex-db          │
   │   (SQLite · DuckDB pool)   │
   └────────────────────────────┘
        ▲
   ┌────┴────┐
   │cortex-  │
   │  sync   │
   │(Memory) │
   └─────────┘
```

| Crate | Role | Key Capability |
|---|---|---|
| `cortex-mcp` | Gateway | Unified STDIO MCP server — live tool catalog |
| `cortex-ast` | Eyes | AST parsing, symbol analysis, semantic search, memory |
| `cortex-act` | Hands | File editing, shell execution, DuckDB queries |
| `cortex-mesh` | Router | Cross-project exploration and remote tool dispatch |
| `cortex-db` | Store | Shared SQLite connection pool + schema migrations |
| `cortex-sync` | Memory | Global agentic memory daemon + IDE adapters |

---

## Quick Start

### 1. Build the MCP gateway

```bash
# Clone
git clone https://github.com/DevsHero/cortex-works
cd cortex-works

# Build the unified MCP binary (requires Rust 1.85+)
cargo build --release -p cortex-mcp

# Binary will be at:
./target/release/cortex-mcp
```

### 1.1 Build & Install macOS Apps (No `cd`)

> **Important:** `cargo build --release -p cortex_daemon` only produces a raw CLI binary,
> **not** a `.app` bundle. Always use `cargo tauri-daemon` to produce the installable bundle.

```bash
# Build CortexDaemon .app bundle (system tray, manages cortex-sync + cortex-proxy)
cargo tauri-daemon           # or the backward-compat alias: cargo tauri-sync

# Install CortexDaemon.app to /Applications and launch it
./scripts/install_cortexdaemon_macos.sh

# Build + install in one step
./scripts/build_cortexdaemon_macos.sh --install

# Build CortexStudio Tauri desktop app
cargo studio

# Install cortex-studio.app to /Applications and launch it
./scripts/install_cortexstudio_macos.sh

# One-command release setup (build + install both apps)
./scripts/setup_macos_apps.sh
```

`cargo tauri-daemon` outputs the macOS bundle at:

- `target/release/bundle/macos/CortexDaemon.app`

> **Build time:** ~8-15 min cold (first build), ~1-2 min warm (sccache).
> **Speed tip:** Add Terminal.app to **System Settings → Privacy & Security → Developer Tools**
> to disable XProtect scanning of new binaries — saves ~1-4 min per build on macOS.

Runtime separation note:

- `cortex-studio` does **not** auto-start embedded `cortex-sync` daemon by default.
- Enable embedded mode only when explicitly needed: `CORTEX_STUDIO_EMBED_SYNC=1 cargo studio`.

### 2. Connect to your IDE

#### Cursor / VS Code / Windsurf (MCP JSON config)

```json
{
  "mcpServers": {
    "cortex-works": {
      "command": "/path/to/cortex-works/target/release/cortex-mcp",
      "args": [],
      "env": {}
    }
  }
}
```

> **Cursor:** Settings → MCP → Add server  
> **VS Code:** `.vscode/mcp.json` in your project  
> **Windsurf:** Settings → Cascade → MCP Servers  

### 3. Optional Proxy Runtime Tuning

Add a `proxy` block in `.cortex_llm_config.json` (project-local) or `~/.cortex/llm_config.json`:

```json
{
  "active_profile": "primary",
  "profiles": {
    "primary": {
      "base_url": "https://api.openai.com/v1",
      "model": "gpt-4o-mini",
      "api_key_env": "OPENAI_API_KEY"
    },
    "local": {
      "base_url": "http://localhost:11434/v1",
      "model": "qwen3.5:2b",
      "api_key_env": ""
    }
  },
  "proxy": {
    "proxy_timeout_secs": 6,
    "proxy_max_local_tokens": 1024,
    "proxy_reverse_decompression_enabled": true,
    "proxy_max_cloud_buffer_chars": 4000
  }
}
```

- `proxy_timeout_secs`: timeout for local compression/decompression
- `proxy_max_local_tokens`: local LLM completion cap
- `proxy_reverse_decompression_enabled`: enable/disable Robot→Thai translation
- `proxy_max_cloud_buffer_chars`: bypass local decompression when cloud output is too long

---

## MCP Tools (Live Catalog)

Tool availability evolves by release. Use `tools/list` from your MCP client for the authoritative runtime catalog.

---

## Strict Rule Gate (Current Runtime)

- **DB-only rule authority:** active rules are read from Cortex DB.
- **Modification gate:** mutation tools are blocked until rules are read at least once in the session.
- **Gate unlock (OR):** any one successful action unlocks mutation tools:
  1. `cortex_memory_retriever`
  2. `cortex_get_rules`
  3. resource read `cortex://rules/active`
- **Pointer-only rule files:** generated IDE rule files contain strict DB pointer directives, not embedded long rule payloads.

### 🧠 AST — Code Intelligence (11 tools)

#### `cortex_code_explorer`
Codebase explorer. Bird's-eye symbol map (`map_overview`) or token-budgeted XML with function bodies ranked by semantic query (`deep_slice`). Use instead of `ls`/`grep`/`cat` for repository orientation.

| Mode | When to use |
|---|---|
| `map_overview` | First look at any new repo — fast, near-zero tokens |
| `deep_slice` | Get function bodies for editing — vector-ranked by query |

#### `cortex_symbol_analyzer`
AST symbol analysis. Find exact source of any function/class, all call sites, trait implementations, or a full blast-radius map before rename/delete. Use instead of `rg`/`grep` for symbol searches.

| Action | Purpose |
|---|---|
| `read_source` | Extract exact symbol body before editing |
| `find_usages` | All call/type/field sites across the repo |
| `find_implementations` | Structs implementing a trait |
| `blast_radius` | Callers + callees — run before rename/delete |
| `propagation_checklist` | Exhaustive update checklist for shared types |

#### `cortex_chronos`
AST snapshot tool for safe refactors. Save a checkpoint before editing, compare after. AST-level diff ignores formatting noise.

| Action | Purpose |
|---|---|
| `save_checkpoint` | Snapshot a symbol before editing |
| `compare_checkpoint` | AST diff between two saved tags |
| `list_checkpoints` | List all saved checkpoints |

#### `run_diagnostics`
Run compiler diagnostics (`cargo check` / `tsc` / `gcc`). Returns structured errors (file, line, code, message). Call after any code edit to catch errors before proceeding.

#### `cortex_get_rules`
Fetch AI coding rules from `.cortex_rules.yml` or `.cortexast.json`. Rules are merged and filtered by file path (frontend/backend/db context). Call at the start of every task in a new project.

#### `cortex_get_capabilities`
List all file extensions supported by CortexAST, grouped by engine (tree-sitter AST, data/CSV, markup/config, raw text). Use to confirm a file type is supported before calling other tools.

#### `cortex_manage_ast_languages`
Manage Wasm grammar parsers for non-core languages. Core (always active): rust, typescript, python. Available to add: go, php, cpp, c, c_sharp, java, ruby, dart.

| Action | When |
|---|---|
| `status` | List active and downloadable languages |
| `add` | Download and hot-reload a parser |

#### `cortex_memory_retriever`
Search past agent decisions in global memory (semantic + keyword hybrid). Call **before** any research or exploration — the answer may already be cached.

#### `cortex_remember`
Save task outcome to permanent global memory. Call at the **end** of every task. `intent` + `decision` fields (≤200 chars each) power future semantic retrieval.

#### `cortex_list_network`
List all AI-tracked codebases in the Cortex network. Returns project IDs and paths for use with cross-project (`target_project`) parameters.

#### `cortex_data_explorer`
Explore tabular (CSV/TSV) or plain-text (log/env/md) files without loading them into the AST pipeline. Preview schemas, filter rows, or grep log files.

---

### ✋ ACT — Code Actions (11 tools)

#### `cortex_act_edit_ast`
Replace or delete a named symbol (function/class/struct) in any source file. Targets by **name**, not line number — immune to line drift.

```
Workflow: cortex_symbol_analyzer read_source → cortex_act_edit_ast replace
```

#### `cortex_act_edit_data_graph`
**Exclusive tool for structural config edits** on JSON, YAML, and TOML. Uses Tree-sitter + JSONPath — comment-preserving, surgically precise.

> Do NOT use `cortex_patch_file` for JSON/YAML/TOML — use this tool instead.

#### `cortex_patch_file`
Patch `.env` files (by key) and Markdown docs (by heading). Avoids full-file rewrites for these two specific formats.

| Type | Target format |
|---|---|
| `env` | Key name (e.g. `API_KEY`) |
| `docs` | Heading text (e.g. `Installation`) |

#### `cortex_act_edit_markup`
Structural edits for Markdown, HTML, and XML. Targets by heading name, element index, or tag/id. Uses Tree-sitter — structure-aware, not regex-based.

#### `cortex_act_sql_surgery`
Edit DDL (`CREATE TABLE` etc.) in massive SQL dump files without loading the full file. Targeted by statement type and name.

#### `cortex_act_duckdb_query`
Run SQL against CSV/JSONL/Parquet files on disk via DuckDB. Fast discovery and mutations at low token cost.

#### `cortex_act_shell_exec`
Run a shell command synchronously and return stdout/stderr. Default 30-second timeout; set `timeout_secs` for longer commands. Use `cortex_job_manager(action=start)` for anything that may take more than 30 seconds.

#### `cortex_job_manager`
Manage background shell jobs (builds, servers, long scripts).

| Action | Purpose |
|---|---|
| `start` | Launch command in background; returns `job_id` immediately |
| `poll` | Check status, exit code, last N log lines |
| `logs` | Read full or tail of job log (`tail_n=0` for all) |
| `list` | List all tracked jobs (newest first) |
| `kill` | Send SIGTERM to a running job |

#### `cortex_act_batch_execute`
Execute an array of ANY Cortex tool calls in a single round-trip. Mix AST, Act, and Mesh operations freely. More efficient than sequential calls.

```json
{
  "operations": [
    { "tool_name": "cortex_act_edit_ast",      "parameters": { ... } },
    { "tool_name": "cortex_act_edit_data_graph", "parameters": { ... } },
    { "tool_name": "run_diagnostics",           "parameters": { ... } }
  ]
}
```

---

### 🗺 MESH — Cross-Project Operations (4 tools)

#### `cortex_mesh_discover`
Find and index all related projects in the Cortex ecosystem. Recursively scans a base directory (up to depth 3) looking for folders with both `.git` and `Cargo.toml`.

#### `cortex_mesh_cross_read_interface`
Peek into another project's public API without opening it in the IDE. Extracts only `pub` signatures from a Rust source file — strips all internal logic to save tokens.

#### `cortex_mesh_remote_shell`
Run a shell command inside another project's directory and return its stdout/stderr/exit_code. Use for building, testing, or inspecting a sibling project without switching workspace.

#### `cortex_mesh_remote_tool_call`
Dispatch any Cortex MCP tool call into another project's context. Runs in-process against the target project's root. Use for cross-project code exploration, diagnostics, or memory retrieval.

---

## Tool Routing Quick Reference

| Task | Tool |
|---|---|
| Explore new codebase | `cortex_code_explorer` (map_overview) |
| Read a function before editing | `cortex_symbol_analyzer` (read_source) |
| Find all usages of a symbol | `cortex_symbol_analyzer` (find_usages) |
| Edit a function/class/struct | `cortex_act_edit_ast` |
| Edit JSON / YAML / TOML config | `cortex_act_edit_data_graph` |
| Edit `.env` key | `cortex_patch_file` (env) |
| Edit Markdown section | `cortex_patch_file` (docs) or `cortex_act_edit_markup` |
| Run a quick shell command (≤30s) | `cortex_act_shell_exec` |
| Run a long build / server | `cortex_job_manager(action=start)` → `poll`/`logs` |
| SQL over CSV/Parquet | `cortex_act_duckdb_query` |
| Batch multiple edits | `cortex_act_batch_execute` |
| Check compiler errors | `run_diagnostics` |
| Search agent memory | `cortex_memory_retriever` |
| Save task to memory | `cortex_remember` |
| Explore a sibling project | `cortex_mesh_remote_tool_call` |

---

## Agent Workflow Best Practices

### Start of every task
```
1. cortex_memory_retriever   — check if answer is already cached
2. cortex_get_rules          — fetch project coding rules
3. cortex_code_explorer      — map_overview to orient
```

### Before editing any symbol
```
1. cortex_symbol_analyzer    — read_source to get exact current code
2. cortex_chronos            — save_checkpoint for rollback safety
3. cortex_act_edit_ast       — apply the change
4. run_diagnostics           — verify no compile errors
```

### End of every task
```
cortex_remember              — persist outcome for future sessions
```

---

## Development

```bash
# Build all crates
cargo build --workspace

# Build only the gateway (production binary)
cargo build --release -p cortex-mcp

# Run workspace tests
cargo test --workspace

# Check for errors across all crates
cargo check --workspace

# Fix edition-2024 warnings automatically
cargo fix --workspace
```

### App Builds (Root Aliases)

```bash
# CortexDaemon Tauri .app bundle (DO NOT use cargo build -p cortex_daemon for bundling)
cargo tauri-daemon           # or: cargo tauri-sync (backward-compat alias)

# Install CortexDaemon.app to /Applications and launch
./scripts/install_cortexdaemon_macos.sh

# Build + install CortexDaemon in one shot
./scripts/build_cortexdaemon_macos.sh --install

# CortexStudio Tauri desktop app
cargo studio

# Build CortexStudio macOS bundle
./scripts/build_cortexstudio_macos.sh

# Install CortexStudio app to /Applications
./scripts/install_cortexstudio_macos.sh

# Compile-only (no bundle) — for fast iteration
cargo tauri-daemon-dev       # CortexDaemon
cargo studio-dev             # CortexStudio

# Build + install both apps on macOS
./scripts/setup_macos_apps.sh
```

### Workspace Structure

```
cortex-works/
├── Cargo.toml                  # Workspace root — shared deps, edition = "2024"
├── crates/
│   ├── cortex-mcp/             # 🚀 Unified MCP gateway (single binary)
│   ├── cortex-ast/             # 👁  Code intelligence (AST, memory, vector)
│   ├── cortex-act/             # ✋ Code actions (editing, shell, DuckDB)
│   ├── cortex-mesh/            # 🗺  Cross-project mesh router
│   ├── cortex-db/              # 🗄  Shared SQLite/DuckDB pool
│   └── cortex-sync/            # 🧠 Global memory daemon + desktop app
└── apps/
    ├── cortex-studio/          # Tauri desktop UI
    └── cortex-sync-ext/        # VS Code extension
```

---

## Requirements

- **Rust** 1.85+ (`rustup update stable`)
- **macOS** ARM64 (primary) / Linux x86_64 (supported)
- No external runtime dependencies — SQLite and DuckDB are statically linked

---

## Full Project Documentation

For full project-level documentation (architecture, crate map, binaries, configs, ports, data paths, build/run matrix, and operational workflows), see:

- [PROJECT_DOCUMENTATION.md](PROJECT_DOCUMENTATION.md)

---

## License

MIT — see [LICENSE](LICENSE)
