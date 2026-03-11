# cortex-works — Project Documentation

This document describes the current source-backed architecture and operational model of the `cortex-works` monorepo.

## Overview

`cortex-works` ships one MCP gateway, a shared persistence layer, a memory daemon, desktop operators, IDE extensions, and a registry-driven tool surface for code work and research.

The current coordinated release line is `0.2.0-alpha`.

## Architecture

```text
┌─────────────────────────────────────────────────────────┐
│                    cortex-mcp  (Gateway)               │
│            MCP transport + source-backed registry      │
└───────┬──────────────────┬─────────────────┬───────────┘
        │                  │                 │
   ┌────▼────┐        ┌────▼────┐      ┌────▼────┐
   │cortex-  │        │cortex-  │      │cortex-  │
   │  ast    │        │  act    │      │  mesh   │
   └────┬────┘        └────┬────┘      └─────────┘
        │                  │
   ┌────▼──────────────────▼────┐
   │         cortex-db          │
   │      SQLite + LanceDB      │
   └──────────────┬─────────────┘
                  │
          ┌───────▼────────┐
          │  cortex-sync   │
          │ memory daemon  │
          └───────┬────────┘
                  │
        ┌─────────▼─────────┐
        │ cortex-proxy      │
        │ local LLM proxy   │
        └───────────────────┘
```

Desktop and extension layer:
- `apps/cortex-daemon`: tray controller for sync and proxy services.
- `apps/cortex-studio`: Tauri + React desktop UI.
- `apps/cortex-chat-ext`: minimal-English compression extension.
- `apps/cortex-sync-ext`: IDE bridge extension.

## Registry and tools

The runtime registry lives in `crates/cortex-mcp/src/tools/mod.rs` and merges:
- 6 AST tools from `cortex-ast`
- 21 ACT tools from `crates/cortex-mcp/src/tools/act.rs`
- 3 Mesh tools from `crates/cortex-mcp/src/tools/mesh.rs`
- 7 Scout tools from `crates/cortex-scout/src/scout.rs`

That gives 37 live tools on the current branch. Older docs that mention 36 are stale.

See [TOOL_CATALOG.md](TOOL_CATALOG.md) for the grouped catalog.

## Current runtime behavior

- `cortex-mcp` remains the single public MCP entrypoint.
- The old runtime mutation gate is no longer enforced. `cortex_memory_retriever` and `cortex_get_rules` are still useful preflight tools, but edits are not blocked behind them.
- `cortex-proxy` is used both directly and through the tray app flow.
- Studio now targets the real backend flows rather than cloud or phase-two placeholders.

## Build and run

Core commands from the workspace root:

```bash
cargo check --workspace
cargo build --release -p cortex-mcp
cargo build --release -p cortex-proxy
```

Desktop workflows:

```bash
./scripts/build_cortexdaemon_macos.sh
./scripts/build_cortexstudio_macos.sh
./scripts/install_macos_app.sh daemon
./scripts/install_macos_app.sh studio
./scripts/setup_macos_apps.sh
```

Cargo aliases still available in `.cargo/config.toml`:
- `cargo tauri-daemon`
- `cargo tauri-sync` as backward-compatible alias

## Important paths and endpoints

- Sync daemon HTTP surface commonly binds at `http://127.0.0.1:47474`
- Proxy local endpoints default to the `8080-8089` window unless overridden
- Local binaries installed by the daemon flow land in `~/.cortex/bin`
- Local proxy/model configuration reads from `.cortex_llm_config.json` and `~/.cortex/llm_config.json`

## Developer conventions

- Keep version bumps aligned across gateway, tray app, Studio, and extensions.
- Treat `crates/cortex-mcp/src/tools/mod.rs` as the public tool surface source of truth.
- Prefer the root scripts over ad hoc per-app install wrappers.
- Keep commits scoped by concern: UI, scripts, versioning, docs, runtime behavior.

## Related docs

- [README.md](README.md)
- [DEVELOPING.md](DEVELOPING.md)
- [TOOL_CATALOG.md](TOOL_CATALOG.md)
- [apps/cortex-studio/VERSION_MATRIX.md](apps/cortex-studio/VERSION_MATRIX.md)
