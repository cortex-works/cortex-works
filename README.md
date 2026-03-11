# cortex-works

`cortex-works` is the Cortex Works monorepo: one MCP gateway, one shared data layer, one desktop stack, and a source-backed tool registry for code intelligence, editing, memory, cross-project routing, and web research.

## Release line

The current coordinated release target is `0.2.0-alpha` across the gateway, desktop apps, and IDE extensions.

## Main components

| Component | Role |
|---|---|
| `crates/cortex-mcp` | Unified MCP gateway and runtime tool registry |
| `crates/cortex-ast` | AST exploration, symbol analysis, checkpoints, rules |
| `crates/cortex-act` | Editing, shell execution, tests, file operations, memory utilities |
| `crates/cortex-mesh` | Cross-project discovery and remote tool routing |
| `crates/cortex-scout` | Web fetch, search, crawl, auth, proxy, and deep research |
| `crates/cortex-sync` | Memory daemon, ingestion, timeline, and sync APIs |
| `crates/cortex-proxy` | Local prompt compression and response transformation proxy |
| `apps/cortex-daemon` | macOS tray app for sync and proxy lifecycle |
| `apps/cortex-studio` | Desktop dashboard for memory, project map, rules, AST, and operations |
| `apps/cortex-chat-ext` | VS Code sidebar that compresses prompts into minimal English |
| `apps/cortex-sync-ext` | VS Code bridge that streams IDE state into Cortex memory |

## Quick start

```bash
git clone https://github.com/DevsHero/cortex-works
cd cortex-works

cargo build --release -p cortex-mcp
./target/release/cortex-mcp
```

MCP client config:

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

## macOS desktop scripts

Only four user-facing scripts are kept at the root now:

```bash
./scripts/build_cortexdaemon_macos.sh
./scripts/build_cortexstudio_macos.sh
./scripts/install_macos_app.sh daemon
./scripts/install_macos_app.sh studio
./scripts/setup_macos_apps.sh
```

Notes:
- `./scripts/install_macos_app.sh daemon` builds the tray app if needed and also installs `cortex-proxy` plus `cortex-mcp` into `~/.cortex/bin` for the tray runtime.
- `./scripts/install_macos_app.sh studio` installs the Studio app and builds it first if the bundle is missing.
- `./scripts/build_cortexstudio_macos.sh` bootstraps frontend dependencies automatically when needed.
- `cargo tauri-daemon` remains the cargo alias for the tray app. `cargo tauri-sync` is preserved only as backward compatibility.

## Current runtime behavior

- The MCP tool catalog is built from source in `crates/cortex-mcp/src/tools/mod.rs` plus the AST server’s dynamic schemas.
- The live catalog currently contains 37 tools: 6 AST, 21 ACT, 3 Mesh, and 7 Scout.
- The old runtime mutation gate has been removed. `cortex_memory_retriever` and `cortex_get_rules` are still recommended preflight calls, but they are no longer required to unlock edits.

## Major user-facing features

- Studio provides timeline, analytics, project map, rules, codebase sync, tool stats, and IDE sync views against the real backend.
- CortexDaemon manages the local sync and proxy services from the macOS tray.
- The chat extension translates any-language prompts into minimal-English payloads before handoff.
- The sync extension bridges IDE activity into Cortex memory.
- The gateway exposes a single MCP surface instead of splitting capabilities across multiple binaries.

## Documentation

- [PROJECT_DOCUMENTATION.md](PROJECT_DOCUMENTATION.md)
- [DEVELOPING.md](DEVELOPING.md)
- [TOOL_CATALOG.md](TOOL_CATALOG.md)
- [apps/cortex-studio/VERSION_MATRIX.md](apps/cortex-studio/VERSION_MATRIX.md)
