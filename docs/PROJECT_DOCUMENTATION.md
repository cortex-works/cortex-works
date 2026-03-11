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

## Cross-platform release strategy

The repository now separates release packaging into two tracks:

- CLI track: `scripts/release.sh` cross-compiles and packages `cortex-mcp` and `cortex-proxy` from a macOS host.
- Desktop track: `apps/cortex-daemon` and `apps/cortex-studio` are built natively on the target OS because Tauri packaging depends on local platform toolchains and system libraries.
- CI fallback track: `.github/workflows/cli-native-build.yml` runs native builds on GitHub-hosted macOS, Ubuntu, and Windows runners for targets that the local macOS host cannot cross-link reliably today.

The release script packages these CLI targets:

- `aarch64-apple-darwin`
- `x86_64-apple-darwin`
- `x86_64-unknown-linux-gnu`
- `x86_64-pc-windows-gnullvm`

Artifacts are emitted under `dist/` as `.tar.gz` for macOS/Linux and `.zip` for Windows.

If the current host hits the known `lance` / `lancedb` AVX512 link failure on a specific cross-target, or the GNU cross-link step cannot resolve `libgomp`, `scripts/release.sh` now warns and skips only that target so the rest of the release can still be produced. The skipped target should then be built natively on matching hardware or in CI.

The native CI workflow currently fills these gaps with host-matching runners instead of trying to force every target through the macOS release host.

## Cross-Platform Build Guide

### CLI binaries

End users can either download the packaged release archives or build locally:

```bash
cargo build --release -p cortex-mcp
cargo build --release -p cortex-proxy
```

### Desktop apps

Desktop packaging remains native-per-OS.

Windows prerequisites:
- Microsoft C++ Build Tools / Visual Studio Build Tools
- Microsoft Edge WebView2 Runtime
- Node.js and npm for Studio

Ubuntu / Linux prerequisites:

```bash
sudo apt update
sudo apt install -y \
        libwebkit2gtk-4.0-dev \
        build-essential \
        curl \
        wget \
        file \
        libssl-dev \
        libgtk-3-dev \
        libayatana-appindicator3-dev \
        librsvg2-dev
```

Desktop workflows:

```bash
./scripts/build_daemon.sh
./scripts/build_studio.sh
```

Direct per-app builds:

```bash
cd apps/cortex-daemon
cargo tauri build

cd ../cortex-studio
npm install
npm run tauri build
```

Desktop workflows:

```bash
./scripts/build_daemon.sh
./scripts/build_studio.sh
./scripts/install_app.sh daemon
./scripts/install_app.sh studio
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
- Keep ignore rules centralized in the root `.gitignore` unless a nested tool truly requires local-only patterns that cannot be expressed from the workspace root.
- Keep commits scoped by concern: UI, scripts, versioning, docs, runtime behavior.

## Related docs

- [README.md](README.md)
- [DEVELOPING.md](DEVELOPING.md)
- [TOOL_CATALOG.md](TOOL_CATALOG.md)
- [apps/cortex-studio/VERSION_MATRIX.md](apps/cortex-studio/VERSION_MATRIX.md)
