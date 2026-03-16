# cortex-works (minimal)

**Lean MCP tool engine for code intelligence and surgical editing.**

This is the **minimal branch** of `cortex-works`, optimized for AI-powered IDEs (like VS Code with Copilot or Cursor). It provides a high-performance Rust backend for complex multi-root workspace analysis and precision code modification.

## 🚀 Key Features

- **Progressive Workspace Disclosure:** Efficiently discover roots (`workspace_topology`), map symbol trees (`map_overview`), and deep-slice code bodies (`deep_slice`) safely within token budgets.
- **Surgical Code Edits:** Edit Rust, TypeScript, and Python by symbol name (`cortex_act_edit_ast`) instead of regex hacks. Structural edits for JSON, YAML, Markdown, and SQL.
- **AST-Aware Safety:** Save and compare code snapshots (`cortex_chronos`) to verify refactors using AST diffs, ignoring formatting noise.
- **Multi-Root Native:** Full support for `[FolderName]/path` cross-root resolution and workspace-wide discovery in complex monorepos.
- **Concept Discovery:** Local semantic code search over SQLite + LanceDB and exact regex search with ripgrep speed.

## 🛠 Active Tools

| Function | Tools |
| :--- | :--- |
| **Intelligence** | `cortex_code_explorer`, `cortex_symbol_analyzer`, `cortex_chronos`, `cortex_manage_ast_languages` |
| **Actions** | `cortex_act_edit_ast`, `cortex_act_edit_data_graph`, `cortex_act_edit_markup`, `cortex_act_sql_surgery` |
| **System** | `cortex_act_shell_exec`, `cortex_act_batch_execute`, `cortex_semantic_code_search`, `cortex_search_exact`, `cortex_fs_manage`, `cortex_mcp_hot_reload` |

## 📦 Build & Run

```bash
# Clone and build
git clone https://github.com/DevsHero/cortex-works
cd cortex-works
git checkout minimal
cargo build --release -p cortex-mcp

# Run the single MCP binary
./target/release/cortex-mcp
```

## 📖 Documentation

- [**Usage Guide**](docs/USAGE.md) — Recommended AI workflows and multi-root examples.
- [**Architecture**](docs/ARCH.md) — Internal crate structure and design goals.
- [**Development**](docs/DEVELOPING.md) — Testing, profiles, and release validation.

---

### GitHub "About" Info
> ⚡ Lean MCP engine for AI code intelligence & surgical editing. 🦀 Rust-powered multi-root workspace analysis, AST-aware refactors, and semantic code search. (Minimal branch)
