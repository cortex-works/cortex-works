# cortex-works — Project Documentation

This document describes the current source-backed architecture and operational model of the `cortex-works` monorepo.

## Overview

`cortex-works` ships one MCP gateway, a remote node agent, a shared persistence layer, a memory daemon, desktop operators, IDE extensions, and a registry-driven tool surface for code work and research.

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
           │                  │                 │
           │             ┌────▼────┐            │
           │             │cortex-  │            │
           │             │ remote  │            │
           │             └────┬────┘            │
           │                  │                 │
   ┌────▼──────────────────▼─────────────────▼────┐
   │         cortex-db          │
   │        Unified LanceDB     │
   └──────────────┬─────────────┘
                  │
          ┌───────▼────────┐
          │  cortex-sync   │
          │ memory + REST  │
          │ inference hub  │
          └───────┬────────┘
                  │
        ┌─────────▼─────────┐
        │ Desktop + IDE UI  │
        │ daemon / studio / │
        │ chat-ext          │
        └───────────────────┘
```

Desktop and extension layer:
- `apps/cortex-daemon`: tray controller for sync lifecycle and heartbeat telemetry.
- `apps/cortex-studio`: Tauri + React desktop UI, with startup autolaunch control and a global React error boundary fallback for crash-safe recovery.
- `apps/cortex-chat-ext`: minimal-English compression extension with pending-queue UI. It talks directly to `cortex-sync` for normalization, chat history, memory sync, split Pending/Synced history sections, and clipboard-driven auto-sync of likely answers.

## Registry and tools

The runtime registry lives in `crates/cortex-mcp/src/tools/mod.rs` and merges:
- 6 AST tools from `cortex-ast`
- 21 ACT tools from `crates/cortex-mcp/src/tools/act.rs`
- 3 Mesh tools from `crates/cortex-mcp/src/tools/mesh.rs`
- 7 Scout tools from `crates/cortex-scout/src/scout.rs`

That gives 37 live tools on the current branch. Older docs that mention 36 are stale.

See [TOOL_CATALOG.md](TOOL_CATALOG.md) for the grouped catalog.

Remote execution is handled separately by `crates/cortex-remote`. It is not part of the gateway `tools/list` count above. The remote node currently exposes shell execution, background jobs, screenshots, storyboard-based visual sequence capture, whole-file and chunked file transfer, mesh project discovery, the embedded scout surface, and remote LanceDB index building.

## Current runtime behavior

- `cortex-mcp` remains the single public MCP entrypoint.
- `cortex-remote` can run in passive SSE mode or reverse-tunnel mode, letting fleet-managed nodes execute tools from inside private networks or container-only environments.
- The old runtime mutation gate is no longer enforced. `cortex_memory_search` and `cortex_get_rules` are still useful preflight tools, but edits are not blocked behind them.
- LLM provider settings are stored via `cortex-sync` and consumed by the chat extension plus MCP prompt-compression/response tools.
- Installing `apps/cortex-chat-ext` removes the legacy `Hero.cortex-antigravity-bridge` extension from that IDE so chat capture stays single-source.
- Short non-English prompts are no longer returned unchanged by the chat normalization fast path; unknown short prompts now fall through to the configured translation model.
- Studio now targets the real backend flows rather than cloud or phase-two placeholders.

## Build and run

Core commands from the workspace root:

```bash
cargo check --workspace
cargo build --release -p cortex-mcp
cargo build --release -p cortex_daemon
```

## Cross-platform release strategy

The repository now separates release packaging into two tracks:

- CLI track: `scripts/release.sh` cross-compiles and packages `cortex-mcp` from a macOS host.
- Desktop track: `apps/cortex-daemon` and `apps/cortex-studio` are built natively on the target OS because Tauri packaging depends on local platform toolchains and system libraries.
- Linux x86_64 track: `scripts/build_linux_x64.sh` is run on a native x86_64 Linux machine to build and package the Linux x64 CLI archive locally.

The release script packages these CLI targets:

- `aarch64-apple-darwin`
- `aarch64-unknown-linux-gnu`
- `x86_64-pc-windows-gnullvm`
- `aarch64-pc-windows-gnullvm`

Artifacts are emitted under `dist/` as `.tar.gz` for macOS/Linux and `.zip` for Windows.

Linux x86_64 is intentionally built outside this macOS-hosted release flow. Users on x86_64 Linux machines run `scripts/build_linux_x64.sh`, which produces `dist-linux-x64/cortex-works-<version>-linux-x64.tar.gz` locally.

## Cross-Platform Build Guide

### CLI binaries

End users can either download the packaged release archives or build locally:

```bash
cargo build --release -p cortex-mcp
cargo build --release -p cortex_daemon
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

Build workflows:

```bash
./scripts/build_daemon.sh
./scripts/build_studio.sh
./scripts/build_release.sh
```

Direct per-app builds:

```bash
cd apps/cortex-daemon
cargo tauri build

cd ../cortex-studio
npm install
npm run tauri build
```

Install workflows:

```bash
./scripts/build_daemon.sh
./scripts/build_studio.sh
./scripts/install_app.sh daemon
./scripts/install_app.sh studio
./scripts/setup_macos_apps.sh
```

### Web apps

`apps/cortex-chat-app` is a browser-first manual chat app designed for responsive cross-platform usage.

Run locally:

```bash
cd apps/cortex-chat-app
npm install
npm run dev
```

Build static assets:

```bash
./scripts/build_chat_app.sh
```

Release packaging writes generated outputs into `release_artifacts/`. Treat that directory as disposable build output rather than tracked source.

Cargo aliases still available in `.cargo/config.toml`:
- `cargo tauri-daemon`
- `cargo tauri-sync` as backward-compatible alias

## Important paths and endpoints

- Sync daemon HTTP surface commonly binds at `http://127.0.0.1:47474`
- Local binaries installed by the daemon flow land in `~/.cortex/bin`
- Shared inference settings live at `~/.cortex/inference_settings.json`
- Chat history queue metadata lives at `~/.cortex/chat_history.json` and pending queue items live at `~/.cortex/pending_queue.json`
- Extensions and MCP normalization helpers write/read provider settings through `GET/POST /api/inference/settings`
- The chat extension finalizes memory capture through `POST /api/chat/history/{id}/sync`, which converts one history row into a normal `MemoryEntry` in the main DB.

## Developer conventions

- Keep version bumps aligned across gateway, tray app, Studio, and extensions.
- Treat `crates/cortex-mcp/src/tools/mod.rs` as the public tool surface source of truth.
- Prefer the root scripts over ad hoc per-app install wrappers.
- Keep ignore rules centralized in the root `.gitignore` unless a nested tool truly requires local-only patterns that cannot be expressed from the workspace root.
- Keep commits scoped by concern: UI, scripts, versioning, docs, runtime behavior.

## Fleet Deployment

`cortex-remote` is the fleet node agent. It connects back to `cortex-mcp` over a WebSocket and lets the hub orchestrate shell commands, file transfers, wormhole relays, AST mirrors, and embedded scout browsing on any registered host — without VPN access.

### Security: Zero-Trust PSK Authentication (Phase 33)

> **Important for production deployments.** The fleet WebSocket endpoint (`port 47476`) enables Remote Code Execution on every connected node. Protect it with a Pre-Shared Key.

Set `CORTEX_FLEET_SECRET` to the **same** strong random value on both the hub and every remote node:

```bash
# Hub (cortex-mcp)
export CORTEX_FLEET_SECRET="$(openssl rand -hex 32)"

# Every node (cortex-remote) — same value
export CORTEX_FLEET_SECRET="<same secret as hub>"
```

Behaviour:

| `CORTEX_FLEET_SECRET` on hub | Result |
|------------------------------|--------|
| **Set** | Zero-Trust mode — hub enforces `Authorization: Bearer <SECRET>`; any node omitting or mismatching the header receives **HTTP 401** and is disconnected immediately. |
| **Not set** | ⚠ Insecure mode — a loud `WARN` banner is emitted at startup and on every incoming connection. Allowed only for local development; **never** expose port 47476 to a network in this state. |

Legacy variable names (`CORTEX_FLEET_AUTH_TOKEN` on the hub, `CORTEX_REMOTE_AUTH_TOKEN` on nodes) are still accepted as a fallback so existing deployments keep working while migrating.

### One-liner installers

**Linux / macOS** (requires `curl` or `wget`; `sudo` needed for system-wide service):

```bash
# System-wide  (systemd on Linux, LaunchDaemon on macOS)
curl -fsSL https://raw.githubusercontent.com/cortex-works/cortex-works/main/scripts/install_remote.sh \
  | sudo bash -s -- --hub-host <HUB_IP> --hub-port 9100

# User-scoped  (systemd --user on Linux, LaunchAgent on macOS — no sudo)
curl -fsSL https://raw.githubusercontent.com/cortex-works/cortex-works/main/scripts/install_remote.sh \
  | bash -s -- --user --hub-host <HUB_IP>
```

**Windows** (PowerShell 5.1+, self-elevates to Admin):

```powershell
irm https://raw.githubusercontent.com/cortex-works/cortex-works/main/scripts/install_remote.ps1 `
  | iex  # uses defaults; add -HubHost and -HubPort as needed
```

Or download and run directly:

```powershell
.\install_remote.ps1 -HubHost 10.0.0.5 -HubPort 9100 -NodeName mybox
```

### Installer CLI reference

| Flag | Default | Description |
|------|---------|-------------|
| `--hub-host HOST` | `hub` | Hostname/IP of the `cortex-mcp` hub |
| `--hub-port PORT` | `9100` | WebSocket listen port on the hub |
| `--node-name NAME` | `hostname` | Node identifier shown in fleet topology |
| `--install-dir DIR` | `/usr/local/bin` | Where to place the binary |
| `--version TAG` | `latest` | GitHub release tag (e.g. `v0.3.0`) |
| `--user` | (off) | User-scoped service (no root required) |
| `--skip-service` | (off) | Binary install only; skip service creation |

Windows equivalent flags use `-HubHost`, `-HubPort`, `-NodeName`, `-InstallDir`, `-Version`, `-SkipService`.

### What the installer does

1. Detects OS+arch and downloads the matching release archive from GitHub.
2. Installs the binary to the chosen `install-dir`.
3. Creates and starts a persistent service:
   - **Linux** — `systemd` unit (`/etc/systemd/system/cortex-remote.service` or `~/.config/systemd/user/`)
   - **macOS** — `launchd` plist (`/Library/LaunchDaemons/` or `~/Library/LaunchAgents/`)
   - **Windows** — Windows Service `CortexRemote` with failure-recovery restart policy

### Verifying connectivity

Once installed, the node appears in `cortex_fleet_list_nodes` within a few seconds of the service starting. Use `cortex_fleet_network_map` to visualize the full topology including active mirror links.

```
cortex_fleet_list_nodes {}
cortex_fleet_network_map {}
```

## Related docs

- [README.md](README.md)
- [DEVELOPING.md](DEVELOPING.md)
- [TOOL_CATALOG.md](TOOL_CATALOG.md)
- [apps/cortex-studio/VERSION_MATRIX.md](apps/cortex-studio/VERSION_MATRIX.md)
