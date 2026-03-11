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
- Shared SQLite/LanceDB pool with automatic schema migrations
- Global agentic memory daemon with semantic + keyword hybrid search
- Embedded local LLM proxy (prompt compression + Robot Language translation)

---

## Architecture

```
┌─────────────────────────────────────────────────────────┐
│                    cortex-mcp  (Gateway)                │
│    Single binary · MCP tools/list · STDIO + HTTP proxy  │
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
   │  (SQLite · LanceDB pool)   │
   └────────────────────────────┘
        ▲
   ┌────┴────┐     ┌─────────────┐
   │cortex-  │     │cortex-proxy │
   │  sync   │     │(LLM proxy)  │
   │(Memory) │     └─────────────┘
   └─────────┘
```

| Crate | Role | Key Capability |
|---|---|---|
| `cortex-mcp` | Gateway | Unified STDIO MCP server + embedded proxy |
| `cortex-ast` | Eyes | AST parsing, symbol analysis, semantic search, memory |
| `cortex-act` | Hands | File editing, shell execution, search |
| `cortex-mesh` | Router | Cross-project exploration and remote tool dispatch |
| `cortex-db` | Store | Shared SQLite/LanceDB connection pool + schema migrations |
| `cortex-sync` | Memory | Global agentic memory daemon + IDE adapters |
| `cortex-proxy` | Proxy | Standalone LLM request compressor/translator |
| `cortex-scout` | Scout | Web fetch, search, deep research |

---

## Quick Start

### 1. Build the MCP gateway

```bash
git clone https://github.com/DevsHero/cortex-works
cd cortex-works

# Build the unified MCP binary (requires Rust nightly 1.85+)
cargo build --release -p cortex-mcp

# Binary at:
./target/release/cortex-mcp
```

### 1.1 Build & Install macOS Apps

> **Important:** `cargo build --release -p cortex_daemon` only produces a raw CLI binary —
> **not** a `.app` bundle. Always use `./scripts/build_cortexdaemon_macos.sh` or `cargo tauri-daemon`.

```bash
# Build CortexDaemon .app bundle (system tray app — manages cortex-sync + proxy)
./scripts/build_cortexdaemon_macos.sh

# Or using the cargo alias (equivalent, run from workspace root):
cargo tauri-daemon            # uses --manifest-path apps/cortex-daemon/Cargo.toml
cargo tauri-sync              # backward-compat alias, same thing

# Build + install to /Applications in one shot:
./scripts/build_cortexdaemon_macos.sh --install

# Install only (builds first if bundle missing; also installs cortex-proxy):
./scripts/install_cortexdaemon_macos.sh

# Build CortexStudio desktop app:
./scripts/build_cortexstudio_macos.sh

# Install CortexStudio.app to /Applications:
./scripts/install_cortexstudio_macos.sh

# Build + install both apps:
./scripts/setup_macos_apps.sh
```

`build_cortexstudio_macos.sh` now bootstraps frontend dependencies automatically with `bun install --frozen-lockfile` or `npm ci` when `tsc` is not present yet.

Bundle output:
- `target/release/bundle/macos/CortexDaemon.app`
- `target/release/bundle/dmg/CortexDaemon_<version>_aarch64.dmg`

> **Build time:** ~8-15 min cold, ~1-2 min warm (sccache + lld linker).  
> **Speed tip:** Add Terminal.app to **System Settings → Privacy & Security → Developer Tools**
> to disable XProtect scanning — saves ~1-4 min per build on macOS.

#### Start Proxy button

The **Start Proxy** button in CortexDaemon launches `cortex-proxy` — a standalone HTTP server
that compresses and translates LLM requests. It looks for the binary in:

1. `~/.cortex/bin/cortex-proxy` (canonical — installed automatically by install script)
2. Sibling of the `.app` executable
3. PATH

```bash
# Installed automatically by:
./scripts/install_cortexdaemon_macos.sh

# Or manually:
cargo build --release -p cortex-proxy
mkdir -p ~/.cortex/bin && cp target/release/cortex-proxy ~/.cortex/bin/
```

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
- `proxy_reverse_decompression_enabled`: enable/disable Robot→natural-language translation
- `proxy_max_cloud_buffer_chars`: bypass local decompression when cloud output is too long

---

## MCP Tools (Live Catalog)

Use `tools/list` from your MCP client for the authoritative runtime catalog.

---

## Strict Rule Gate (Current Runtime)

- **DB-only rule authority:** active rules are read from Cortex DB — not from flat files.
- **Mutation gate:** editing tools are blocked until rules are read once per session.
- **Gate unlock (any one):**
  1. `cortex_memory_retriever`
  2. `cortex_get_rules`
  3. resource read `cortex://rules/active`

---

### 👁 AST — Code Intelligence

#### `cortex_code_explorer`
Codebase explorer. Bird's-eye symbol map (`map_overview`) or token-budgeted XML with function bodies ranked by semantic query (`deep_slice`). Use instead of `ls`/`grep`/`cat` for repository orientation.

| Mode | When to use |
|---|---|
| `map_overview` | First look at any repo — fast, near-zero tokens |
| `deep_slice` | Get function bodies for editing — vector-ranked by query |
| `skeleton` | Project-wide signatures only (no bodies) |

#### `cortex_symbol_analyzer`
AST symbol analysis. Find exact source of any function/class, all call sites, trait implementations, or full blast-radius map before rename/delete.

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

#### `cortex_semantic_code_search`
Vector search for functions/structs/classes by concept (e.g. `"auth middleware"`). Meaning-based lookup. Set `extract_code=true` for one-shot RAG that returns matched bodies directly.

#### `cortex_search_exact`
Regex search over source files (ripgrep-style, ignore-aware). Returns file paths and 1-based line numbers.

| Parameter | Purpose |
|---|---|
| `regex_pattern` | Rust regex syntax |
| `include_pattern` | Glob to restrict searched paths (e.g. `src/auth/**`) |
| `max_results` | Cap returned lines (default 50, max 500) |

#### `cortex_get_rules`
Fetch AI coding rules from Cortex DB, merged and filtered by file path context (frontend/backend/db). Calling this unlocks the mutation gate for the session.

#### `cortex_manage_ast_languages`
Manage Wasm grammar parsers for non-core languages. Core (always active): rust, typescript, python. Available: go, php, cpp, c_sharp, java, ruby, dart.

#### `cortex_memory_retriever`
Search past agent decisions in global memory (semantic + keyword hybrid). Call **before** any research — the answer may already be cached.

#### `cortex_remember`
Save task outcome to permanent global memory. `intent` + `decision` (≤200 chars each) power future semantic retrieval. Call at the **end** of every task.

#### `cortex_learn_rule`
Save a project constraint or best-practice to the agent rules DB. Injected at every session start.

#### `cortex_save_checkpoint` / `cortex_search_checkpoint`
Save and retrieve logic blueprints (architecture, flow, config) by concept key to the checkpoints vector table.

---

### ✋ ACT — Code Actions

#### `cortex_act_edit_ast`
Replace or delete a named symbol (function/class/struct) in any source file. Targets by **name**, not line number — immune to line drift.

```
Workflow: cortex_symbol_analyzer read_source → cortex_act_edit_ast replace
```

#### `cortex_fs_manage`
Unified physical file-system tool. Replaces the old `cortex_write_file` / `cortex_patch_file` shims.

| Action | Purpose |
|---|---|
| `write` | Create or overwrite a file |
| `patch` | Key-value patch for `.env` / `.ini` / kv files |
| `mkdir` | Create directories recursively |
| `delete` | Remove a file or directory |
| `rename` / `move` / `copy` | File/directory operations |

> Use `cortex_act_edit_data_graph` for structured JSON/YAML edits; `cortex_fs_manage(action=write)` for full TOML rewrites.

#### `cortex_act_edit_data_graph`
Structural config edits on **JSON and YAML** via Tree-sitter + JSONPath. Comment-preserving, surgically precise.

> **TOML:** JSONPath surgery is not supported — use `cortex_fs_manage(action=write)` to rewrite TOML files.

#### `cortex_act_edit_markup`
Structural edits for Markdown, HTML, and XML. Targets by heading name, element index, or tag/id.

#### `cortex_act_sql_surgery`
Edit DDL (`CREATE TABLE` etc.) in massive SQL dump files without loading the full file. Targeted by statement type and name.

#### `cortex_act_shell_exec`
Run a shell command synchronously. Default **30-second timeout**; set `timeout_secs` for longer commands.

Set `run_diagnostics=true` to auto-detect manifest and run `cargo check`/`tsc`/`go build` — returns structured errors.

> Use `cortex_job_manager(action=start)` for anything that may take more than 30 seconds.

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
Execute an array of ANY Cortex tool calls in a single round-trip. Mix AST, Act, and Mesh operations freely.

```json
{
  "operations": [
    { "tool_name": "cortex_act_edit_ast",        "parameters": { "..." } },
    { "tool_name": "cortex_act_edit_data_graph",  "parameters": { "..." } },
    { "tool_name": "cortex_act_shell_exec",        "parameters": { "run_diagnostics": true } }
  ]
}
```

#### `cortex_test_runner`
Run tests and return only assertion failures as clean JSON. Strips ANSI noise.

#### `cortex_review_diff`
Run `git diff` and return token-efficient JSON (`+/-/@@` lines only, ~70% fewer tokens than raw diff). Use before committing.

#### `cortex_lsp_hover` / `cortex_lsp_goto_def`
LSP-powered type/doc hover and go-to-definition at a file position (0-based line/character). Requires rust-analyzer / pyright / tsserver / gopls in PATH.

#### `cortex_mcp_hot_reload`
Restart the MCP worker to load a newly built binary. Worker exits 42 → supervisor respawns → IDE refreshes tool cache.

#### `cortex_prompt_compressor`
Compress verbose or non-English prompts to dense Robot Language via the local LLM.

#### `cortex_respond`
Deliver final answer to user via local LLM translation (Robot Language → natural language). Direct chat output bypasses this and is a system failure.

---

### 🗺 MESH — Cross-Project Operations

#### `cortex_mesh_manage_map`
Discover, register, or refresh the multi-repo project map. Scans a base directory for `.git` + manifest projects.

#### `cortex_mesh_cross_read_interface`
Peek into another project's public API without opening it in the IDE. Extracts only `pub` signatures — strips internal logic to save tokens.

#### `cortex_mesh_remote_tool_call`
Dispatch any Cortex MCP tool call into another project's context (by project path or ID). Use for cross-project exploration, diagnostics, or memory retrieval.

---

### 🌐 SCOUT — Web Research

| Tool | Purpose |
|---|---|
| `cortex_scout_fetch` | Fetch a URL; returns clean text/JSON with semantic shaving |
| `cortex_scout_web_search` | Multi-engine search (Google/Bing/DDG/Brave) |
| `cortex_scout_deep_research` | Multi-hop search + scrape + summarize pipeline |
| `cortex_scout_crawl` | Crawl a site's link structure |
| `cortex_scout_visual` | Screenshot a URL and return visual analysis |
| `cortex_scout_proxy` | Manage proxies (grab/list/switch) for rate-limit bypass |

---

## Tool Routing Quick Reference

| Task | Tool |
|---|---|
| Explore new codebase | `cortex_code_explorer` (map_overview) |
| Read a function before editing | `cortex_symbol_analyzer` (read_source) |
| Find all usages of a symbol | `cortex_symbol_analyzer` (find_usages) |
| Semantic search by concept | `cortex_semantic_code_search` |
| Regex search in files | `cortex_search_exact` |
| Edit a function/class/struct | `cortex_act_edit_ast` |
| Edit JSON / YAML config | `cortex_act_edit_data_graph` |
| Write files / edit TOML | `cortex_fs_manage` |
| Edit `.env` key | `cortex_fs_manage` (action=patch) |
| Edit Markdown section | `cortex_act_edit_markup` |
| Run a quick shell command (≤30s) | `cortex_act_shell_exec` |
| Run compiler check | `cortex_act_shell_exec` (run_diagnostics=true) |
| Run a long build / server | `cortex_job_manager` (action=start) → poll/logs |
| Batch multiple edits | `cortex_act_batch_execute` |
| Search agent memory | `cortex_memory_retriever` |
| Save task to memory | `cortex_remember` |
| Explore a sibling project | `cortex_mesh_remote_tool_call` |

---

## Agent Workflow Best Practices

### Start of every task
```
1. cortex_memory_retriever   — check if answer is already cached
2. cortex_get_rules          — fetch project coding rules (unlocks mutation gate)
3. cortex_code_explorer      — map_overview to orient
```

### Before editing any symbol
```
1. cortex_symbol_analyzer    — read_source to get exact current code
2. cortex_chronos            — save_checkpoint for rollback safety
3. cortex_act_edit_ast       — apply the change
4. cortex_act_shell_exec     — run_diagnostics=true to verify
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

# Build standalone proxy
cargo build --release -p cortex-proxy

# Run workspace tests
cargo test --workspace

# Check for errors across all crates
cargo check --workspace          # alias: cargo ckws

# Fast incremental build (release-fast profile with sccache + lld)
cargo mcp-fast                   # cortex-mcp only
cargo ws-fast                    # entire workspace
cargo bfast                      # all crates
```

### App Builds

```bash
# ── CortexDaemon (system tray) ────────────────────────────────────────────
# Build .app bundle (never use cargo build -p cortex_daemon for bundling)
./scripts/build_cortexdaemon_macos.sh

# cargo alias (runs from workspace root via --manifest-path):
cargo tauri-daemon               # production bundle
cargo tauri-daemon-dev           # dev/hot-reload mode

# Install to /Applications (builds if missing; also installs cortex-proxy):
./scripts/install_cortexdaemon_macos.sh

# Build + install in one shot:
./scripts/build_cortexdaemon_macos.sh --install

# ── CortexStudio (dashboard UI) ───────────────────────────────────────────
./scripts/build_cortexstudio_macos.sh
./scripts/install_cortexstudio_macos.sh
cargo studio                     # compile-only (no bundle)
cargo studio-dev                 # dev mode

# ── Both apps ───────────────────────────────────────────────────────
./scripts/setup_macos_apps.sh
```

### Workspace Structure

```
cortex-works/
├── Cargo.toml                  # Workspace root — shared deps, edition = "2024"
├── .cargo/config.toml          # lld@20 linker, sccache, cargo aliases
├── crates/
│   ├── cortex-mcp/             # 🚀 Unified MCP gateway (single binary + embedded proxy)
│   ├── cortex-ast/             # 👁  Code intelligence (AST, memory, vector)
│   ├── cortex-act/             # ✋ Code actions (editing, shell, search)
│   ├── cortex-mesh/            # 🗺  Cross-project mesh router
│   ├── cortex-db/              # 🗄  Shared SQLite/LanceDB pool
│   ├── cortex-sync/            # 🧠 Global memory daemon + desktop app
│   ├── cortex-proxy/           # 🔀 Standalone LLM proxy binary (Start Proxy button)
│   └── cortex-scout/           # 🌐 Web fetch / search / deep research
└── apps/
    ├── cortex-daemon/          # 🖥  macOS system tray app (Tauri v2)
    ├── cortex-studio/          # 📊 React + Tauri v2 dashboard
    └── cortex-sync-ext/        # 🔌 VS Code extension
```

---

## Requirements

- **Rust** nightly (1.85+) — `rustup update nightly`
- **macOS** ARM64 (primary) / Linux x86_64 (supported)
- **lld@20** (macOS) for fast linking — `brew install lld@20`
- **mold** (Linux) for faster linking — install `mold` from your distro package manager
- No external runtime dependencies — SQLite and LanceDB are statically linked

---

## License

MIT — see [LICENSE](LICENSE)
