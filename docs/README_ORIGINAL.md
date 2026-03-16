# cortex-works (minimal)

Lean MCP tool engine for code intelligence and surgical editing.

This branch keeps only the runtime needed for the 14 active tools:

- `cortex-mcp` as the single IDE-facing binary
- `cortex-ast` for read-only code intelligence
- `cortex-act` for file/code actions
- `cortex-db` for local semantic search storage

## Architecture

```text
cortex-works/
├── Cargo.toml
└── crates/
    ├── cortex-mcp/   # MCP gateway
    ├── cortex-ast/   # map, symbol analysis, chronos, grammar loading
    ├── cortex-act/   # edit, shell, search, filesystem actions
    └── cortex-db/    # SQLite + LanceDB helpers
```

Removed from this branch:

- UI apps
- `cortex-sync`
- `cortex-mesh`
- `cortex-proxy`
- `cortex-scout`
- legacy hidden tools and mutation-gate workflow

## Build

```bash
git clone https://github.com/DevsHero/cortex-works
cd cortex-works
git checkout minimal

cargo build --release -p cortex-mcp
./target/release/cortex-mcp
```

## Validation

Run the full production smoke flow from the repo root:

```bash
./scripts/test_cortexworks_all.sh
```

This does two things:

- builds `target/release/cortex-mcp`
- runs the MCP smoke harness against the release binary

To run only the release smoke suite:

```bash
./scripts/test_cortexworks_release.sh
```

To validate the VS Code user MCP config and confirm the configured `cortex-works`
server answers `initialize` and `tools/list` correctly:

```bash
./scripts/test_cortexworks_all.sh --config-only
```

Or target a specific config file:

```bash
./scripts/verify_cortexworks_mcp_setup.py --config "$HOME/Library/Application Support/Code/User/mcp.json"
```

## MCP Config

```json
{
  "mcpServers": {
    "cortex-works": {
      "command": "/absolute/path/to/cortex-works/target/release/cortex-mcp",
      "args": [],
      "env": {}
    }
  }
}
```

For VS Code user settings, the expected config path is:

```text
$HOME/Library/Application Support/Code/User/mcp.json
```

The `cortex-works` entry should point to the built release binary:

```json
{
  "servers": {
    "cortex-works": {
      "type": "stdio",
      "command": "/absolute/path/to/cortex-works/target/release/cortex-mcp",
      "args": []
    }
  }
}
```

## Active Tools

### Code Intelligence

- `cortex_code_explorer`: inspect `workspace_topology`, map one or more roots with `target_dirs`, deep-slice relevant files, or emit a signatures-only skeleton.
- `cortex_symbol_analyzer`: read exact symbol source, find usages, implementations, blast radius, or propagation checklist.
- `cortex_chronos`: save and compare AST-aware checkpoints before and after refactors.
- `cortex_manage_ast_languages`: install extra Tree-sitter Wasm grammars and hot-reload them.

### Actions

- `cortex_act_edit_ast`: replace or delete Rust/TS/Python symbols by name.
- `cortex_act_edit_data_graph`: structural JSON/YAML edits.
- `cortex_act_edit_markup`: structural Markdown/HTML/XML edits.
- `cortex_act_sql_surgery`: targeted DDL edits in SQL files.
- `cortex_act_shell_exec`: bounded shell execution and compiler diagnostics.
- `cortex_act_batch_execute`: batch multiple tool calls.
- `cortex_semantic_code_search`: concept-based code lookup over a local semantic index.
- `cortex_search_exact`: exact or regex source search.
- `cortex_fs_manage`: write, patch, mkdir, delete, rename, move, copy.
- `cortex_mcp_hot_reload`: restart the MCP worker after rebuilding.

## Recommended Agent Workflow

```text
1. cortex_code_explorer(action=workspace_topology)
2. cortex_code_explorer(action=map_overview, target_dirs=[...])
3. cortex_symbol_analyzer(action=read_source)
4. cortex_chronos(action=save_checkpoint) for risky refactors
5. use the narrowest edit tool possible
6. cortex_act_shell_exec(run_diagnostics=true)
```

## Workspace-Aware Usage

For multi-root IDE sessions, the AST tools now support explicit workspace-aware targeting:

- Start with `workspace_topology` to discover roots, manifest types, and language hints without spending tokens on file trees.
- Prefer `target_dirs=["[ProjectA]", "[ProjectB]"]` for `map_overview` and `skeleton` when a feature spans multiple roots.
- Prefer `only_dirs=["[ProjectA]"]` for `deep_slice` semantic queries when you can narrow the search space.
- Use prefixed paths such as `[cortex-db]/src/lib.rs` when reading source or slicing files across workspace roots.
- In an MCP client that already sent `initialize.workspaceFolders`, omit `repoPath` for workspace-wide discovery; add `repoPath` only when you want to force a single root.
- `target_dir` and `only_dir` still work for compatibility, but new callers should use the array forms.

Example exploration sequence:

```json
{
  "name": "cortex_code_explorer",
  "arguments": {
    "action": "workspace_topology"
  }
}
```

```json
{
  "name": "cortex_code_explorer",
  "arguments": {
    "action": "map_overview",
    "target_dirs": ["[cortex-ast]", "[cortex-db]"],
    "max_chars": 4000
  }
}
```

```json
{
  "name": "cortex_code_explorer",
  "arguments": {
    "action": "deep_slice",
    "target": "[cortex-db]/src/lib.rs",
    "query": "LanceDb connection handle",
    "only_dirs": ["[cortex-db]"]
  }
}
```

## Tree-Sitter Language Loading

Core languages are built in:

- Rust
- TypeScript
- Python

Additional grammars are fetched on demand from GitHub tree-sitter releases and cached under `~/.cortex-works/grammars/`.

Supported downloadable languages:

- Go
- PHP
- C
- C++
- C# (`c_sharp`)
- Java
- Ruby
- Dart

## Semantic Search Note

`cortex_semantic_code_search` depends on a local semantic index in the workspace data directory. If the index is missing or stale, exact/code-structure tools still work normally.
