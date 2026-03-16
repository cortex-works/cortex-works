# 🧠 Cortex-Works: The Ultimate OS-Level AI Agent Workspace

[![Release](https://img.shields.io/badge/Release-0.2.0--alpha-blue.svg)](#) [![Rust](https://img.shields.io/badge/Powered%20by-Rust-orange.svg)](#) [![MCP](https://img.shields.io/badge/Protocol-MCP-green.svg)](#)

**Cortex-Works** is not just another coding copilot. It is a full-stack, OS-level workspace designed to give AI Agents (like VS Code Copilot, Cline, or Roo Code) **god-tier capabilities** while keeping latency low and token costs minimal.

Powered by a single unified **MCP Gateway (`cortex-mcp`)** written in Rust, it exposes 37 hyper-specialized tools for AST-aware code editing, multi-repo routing, local memory, and web research. Local inference settings are managed centrally through `cortex-sync` and reused by extensions and MCP tools. For fleet execution, **`cortex-remote`** extends that surface onto other hosts with screenshots, storyboard capture, chunked file transfer, scout-backed intranet access, and remote semantic index building.

---

## 🔥 The Killer Features (Why Cortex?)

- **AST-Aware Surgical Edits:** Agents never guess line numbers again. `cortex-act` modifies Rust, TS, and Python code purely by symbol names (`struct:User`, `function:login`) using Tree-sitter.
- **Cross-Project Telepathy:** Working on a microservices repo? `cortex-mesh` allows the Agent to read interfaces and execute tools in *other* projects locally without you opening them.
- **Long-Term Memory & Blueprints:** Built-in LanceDB vector engine (`cortex-sync`) remembers architectural decisions and custom team rules, injecting them into the Agent's context automatically at session start.
- **Omni-Scout Research:** Your Agent isn't blind. `cortex-scout` empowers it to search the web, crawl documentation, take visual screenshots of login walls, and bypass CAPTCHAs.

---

## 🏗️ Architecture & Modules

Cortex-Works is composed of ultra-fast Rust backend crates and native desktop/IDE integrations.

### ⚙️ The Core Crates (The Brain)
| Component | What it does |
|---|---|
| 🚪 **`cortex-mcp`** | The unified MCP gateway. Exposes all 37 tools to the Agent through a single `stdio` process. |
| 🛰️ **`cortex-remote`** | Remote node agent for fleet-managed hosts. Executes tools inside private networks and supports storyboard capture, chunked transfers, scout browsing, and remote indexing. |
| 🧬 **`cortex-ast`** | Codebase explorer and symbol analyzer. Creates snapshots (`cortex_chronos`) for safe refactoring. |
| 🛠️ **`cortex-act`** | The execution engine. Mutates files, runs shell commands, surgical AST edits, and background jobs. |
| 🕸️ **`cortex-mesh`** | Cross-project discovery and remote tool execution routing. |
| 🔭 **`cortex-scout`** | Web fetch, search, JS rendering, Auth wall bypassing, and deep research pipeline. |
| 💾 **`cortex-sync`** | Background memory daemon managing the LanceDB vector store and IDE event ingestion. |

### 🖥️ The User Surface (The Body)
| App / Extension | What it does |
|---|---|
| 🎛️ **`cortex-daemon`** | macOS tray application for managing sync lifecycle and emitting heartbeat / health telemetry. |
| 📊 **`cortex-studio`** | Desktop dashboard (Tauri v2 + React) to manage Agent memory, project maps, and global team rules. |
| 💬 **`cortex-chat-ext`** | Sidebar extension that translates prompts to minimal English and hands them to the IDE chat panel. |
| 🔄 **`cortex-sync-ext`** | IDE bridge extension that feeds editor activity into Cortex memory. |

---

## 🛠️ The 37-Tool Arsenal

The Gateway exposes a massive, unified catalog of capabilities grouped by domain (See [TOOL_CATALOG.md](TOOL_CATALOG.md) for full schemas):

- **Read (6):** Map codebases, analyze symbols, load active constraints.
- **Write/Act (21):** Edit ASTs, JSONPath surgery, Markdown patching, SQL execution, shell batches.
- **Mesh (3):** Manage multi-repo maps and read remote API interfaces.
- **Scout (7):** Fetch pages, search the web, visual inspection, deep research.

*(Pro Tip: Running into "Cognitive Overload" with your Agent? You can configure `cortex-mcp` to expose only a pruned ultra-lean subset of these tools.)*

 
## Main components

| Component | Role |
|---|---|
| `crates/cortex-mcp` | Unified MCP gateway and runtime tool registry |
| `crates/cortex-ast` | AST exploration, symbol analysis, checkpoints, rules |
| `crates/cortex-act` | Editing, shell execution, tests, file operations, memory utilities |
| `crates/cortex-mesh` | Cross-project discovery and remote tool routing |
| `crates/cortex-scout` | Web fetch, search, crawl, auth, proxy rotation, and deep research |
| `crates/cortex-sync` | Memory daemon, ingestion, timeline, and sync APIs |
| `apps/cortex-daemon` | macOS tray app for sync lifecycle and heartbeat telemetry |
| `apps/cortex-studio` | Desktop dashboard for memory, project map, rules, AST, and operations |
| `apps/cortex-chat-ext` | Minimal-English chat handoff extension |
| `apps/cortex-sync-ext` | IDE activity ingestion extension |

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

## Workspace-Aware Usage

`cortex-mcp` now supports multi-root IDE sessions directly from `initialize.workspaceFolders`.
When the client opens more than one folder, Cortex tools can address files by workspace-prefixed path such as `[cortexworks]/crates/cortex-mcp/src/main.rs` instead of relying on a single repo root.

Preferred patterns:

- Use `cortex_code_explorer(action=workspace_topology)` first to discover active roots with minimal output.
- Use `target_dirs=[...]` for `map_overview` and `skeleton` when you want to inspect more than one root.
- Use `only_dirs=[...]` for `deep_slice` to keep semantic ranking and XML output scoped.
- For ACT tools, pass workspace-prefixed values for `file`, `paths`, `cwd`, and `project_path` whenever the target root is already open.

The repository includes [cortexworks.code-workspace](/Users/hero/Documents/GitHub/cortex-works/cortexworks.code-workspace), which opens the main repo alongside the minimal reference workspace for cross-root validation.

## Cross-Platform Build Guide

### CLI binaries: `cortex-mcp`

For the Rust CLI layer, prefer the pre-built release archives generated by `scripts/release.sh` from the macOS release host. Those archives package `cortex-mcp` for:

- macOS arm64
- Linux arm64
- Windows arm64
- Windows x86_64

Linux x86_64 is intentionally handled outside the macOS release host. Users on native x86_64 Linux machines should run:

```bash
bash scripts/build_linux_x64.sh
```

That script builds and packages `cortex-mcp` into `dist-linux-x64/` on the Linux host itself.

If you want to build locally instead, use the workspace packages directly:

```bash
cargo build --release -p cortex-mcp
```

The release automation intentionally does **not** try to package the Tauri desktop apps cross-platform. Those are built natively on the destination OS.

### Desktop apps: `cortex-daemon` and `cortex-studio`

#### Windows prerequisites

- Microsoft C++ Build Tools / Visual Studio Build Tools
- Microsoft Edge WebView2 Runtime
- Node.js and npm for Studio frontend dependencies
- Rust toolchain with the `x86_64-pc-windows-msvc` target for native local builds

Build commands:

```bash
./scripts/build_daemon.sh
./scripts/build_studio.sh
```

Or build directly inside each app:

```bash
cd apps/cortex-daemon
cargo tauri build

cd ../cortex-studio
npm install
npm run tauri build
```

#### Ubuntu / Linux prerequisites

Install the standard Tauri and GTK/WebKit build dependencies first:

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

Build commands:

```bash
./scripts/build_daemon.sh
./scripts/build_studio.sh
```

Or build directly:

```bash
cd apps/cortex-daemon
cargo tauri build

cd ../cortex-studio
npm install
npm run tauri build
```

#### macOS notes

macOS can use the same root scripts:

```bash
./scripts/build_daemon.sh
./scripts/build_studio.sh
./scripts/install_app.sh daemon
./scripts/install_app.sh studio
```

### 🚀 New Unified Script Framework

To simplify builds and installations across the entire workspace, we've introduced a structured
collection of helper scripts under the `scripts/` directory. They are categorized by purpose and
platform and can be used individually or via convenience wrappers.

#### Categories

1. **build/** – Build binaries and apps.
2. **install/** – Install built artifacts (apps, tools) onto the host OS.
3. **release/** – Packaging and prerelease helpers for publishing crates, apps, and marketplace
   artifacts.
4. **check/** – Audit and sanity‑check scripts that verify coverage and OS support.

Each of the top‑level directories contains cross‑platform variants for macOS, Windows, and Linux
where applicable (`_mac`, `_windows`, `_linux`). A common utility library
(`scripts/common.sh`) exposes shared functions used by all helpers.

#### Key Convenience Scripts

- `./scripts/build_all.sh` – compile every crate and desktop app in one go.
  Useful for CI or a full smoke test on a fresh checkout.
- `./scripts/install_all_apps.sh` – deploy both Tauri apps (`daemon` and `studio`) for the
  current OS. Relies on per‑OS installers where available.
- `./scripts/check_script_matrix.sh` – prints a table of which scripts exist for each module and
  OS; executed via `./scripts/audit.sh` in CI.

> 📝 All scripts are POSIX‑compliant and should work with `bash` on macOS, Linux, and Windows
> (Git Bash/WSL) without modification. They are executable out of the box (`chmod +x
> scripts/*`).

For full details see the comments at the top of each helper file and the `scripts/README.md`
(in the repo root) which mirrors this section.

---

The Studio script will bootstrap frontend dependencies automatically when needed.

## Desktop scripts

Cross-platform build scripts now use generic names:

```bash
./scripts/build_daemon.sh
./scripts/build_studio.sh
./scripts/install_app.sh daemon
./scripts/install_app.sh studio
./scripts/setup_macos_apps.sh
```

Notes:
- `./scripts/build_daemon.sh` and `./scripts/build_studio.sh` detect `macOS`, `Windows`, and `Linux`, then run `cargo tauri build` and print the generated bundle or installer artifacts for that platform.
- `./scripts/install_app.sh` performs the install flow on macOS and skips installation on Windows/Linux after building the platform artifacts.
- `./scripts/build_studio.sh` bootstraps frontend dependencies automatically when needed.
- `bash scripts/release.sh` cross-compiles and packages the CLI gateway binary (`cortex-mcp`). It does not attempt to cross-compile or package the Tauri desktop apps.
- `bash scripts/release.sh` on macOS emits the supported asset set only: `macos-arm64`, `linux-arm64`, `windows-arm64`, and `windows-x64`.
- `bash scripts/build_linux_x64.sh` is the dedicated native build path for Linux x86_64 users.

## VS Code extension scripts

The active IDE extension lives at [apps/cortex-chat-ext/install-local.sh](/Users/hero/Documents/GitHub/cortex-works/apps/cortex-chat-ext/install-local.sh).

```bash
cd apps/cortex-chat-ext
./install-local.sh
./install-local.sh --build-only
./install-local.sh --list
```

Notes:
- `./install-local.sh` packages the `.vsix`, installs it into every detected IDE, and automatically removes the legacy `Hero.cortex-antigravity-bridge` extension from that IDE to prevent duplicate history capture.
- `node ./scripts/verify-webview.js` is run before packaging so a broken inline webview script cannot ship silently.
- The chat extension does not run its own backend. It talks to `cortex-sync` on `http://127.0.0.1:47474`, which is normally started for you by CortexDaemon.
- Prompt history is stored in `~/.cortex/chat_history.json`, shown as separate Pending and Synced sections in the History tab, and when the user syncs an answer the history row is persisted into the main memory DB through `POST /api/chat/history/:id/sync`.
- The extension polls clipboard changes and auto-syncs the newest pending row when it sees a likely assistant answer, while ignoring prompt text and normalized prompt echoes.
- `cargo tauri-daemon` remains the cargo alias for the tray app. `cargo tauri-sync` is preserved only as backward compatibility.

## Current runtime behavior

- The MCP tool catalog is built from source in `crates/cortex-mcp/src/tools/mod.rs` plus the AST server’s dynamic schemas.
- The live catalog currently contains 37 tools: 6 AST, 21 ACT, 3 Mesh, and 7 Scout.
- The old runtime mutation gate has been removed. `cortex_memory_retriever` and `cortex_get_rules` are still recommended preflight calls, but they are no longer required to unlock edits.

## Major user-facing features

- Studio provides timeline, analytics, project map, rules, codebase sync, tool stats, and IDE sync views against the real backend.
- CortexDaemon manages the local sync lifecycle from the macOS tray and writes heartbeat telemetry for other components.
- The chat extension translates any-language prompts into minimal-English payloads before handoff, including short non-English prompts that now correctly fall through to model translation instead of being returned unchanged.
- The chat extension keeps a pending queue, separates Pending and Synced history in-panel, and syncs completed chat history into Cortex memory through the daemon-backed `cortex-sync` API.
- The gateway exposes a single MCP surface instead of splitting capabilities across multiple binaries.

## Documentation

- Workspace hygiene: the root [/.gitignore](/Users/hero/Documents/GitHub/cortex-works/.gitignore) is the single source of truth for ignore rules across the monorepo.
- [PROJECT_DOCUMENTATION.md](docs/PROJECT_DOCUMENTATION.md)
- [DEVELOPING.md](docs/DEVELOPING.md)
- [TOOL_CATALOG.md](docs/TOOL_CATALOG.md)
- [apps/cortex-studio/VERSION_MATRIX.md](apps/cortex-studio/VERSION_MATRIX.md)
