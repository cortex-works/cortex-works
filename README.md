# 🧠 Cortex-Works: The Ultimate OS-Level AI Agent Workspace

[![Release](https://img.shields.io/badge/Release-0.2.0--alpha-blue.svg)](#) [![Rust](https://img.shields.io/badge/Powered%20by-Rust-orange.svg)](#) [![MCP](https://img.shields.io/badge/Protocol-MCP-green.svg)](#)

**Cortex-Works** is not just another coding copilot. It is a full-stack, OS-level workspace designed to give AI Agents (like VS Code Copilot, Cline, or Roo Code) **god-tier capabilities** while keeping latency low and token costs minimal.

Powered by a single unified **MCP Gateway (`cortex-mcp`)** written in Rust, it exposes 37 hyper-specialized tools for AST-aware code editing, multi-repo routing, local memory, and web research, all backed by an intelligent local proxy that crushes token costs.

---

## 🔥 The Killer Features (Why Cortex?)

- **AST-Aware Surgical Edits:** Agents never guess line numbers again. `cortex-act` modifies Rust, TS, and Python code purely by symbol names (`struct:User`, `function:login`) using Tree-sitter.
- **First-Stage Token Compression (The Secret Weapon):** The `cortex-chat-ext` (VS Code Extension) intercepts your verbose natural language prompts and uses a local **Qwen 2B LLM (via `cortex-proxy`)** to compress them into dense, minimal English *before* sending them to the Cloud LLM. Saves massive token costs without losing intent.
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
| 🧬 **`cortex-ast`** | Codebase explorer and symbol analyzer. Creates snapshots (`cortex_chronos`) for safe refactoring. |
| 🛠️ **`cortex-act`** | The execution engine. Mutates files, runs shell commands, surgical AST edits, and background jobs. |
| 🕸️ **`cortex-mesh`** | Cross-project discovery and remote tool execution routing. |
| 🔭 **`cortex-scout`** | Web fetch, search, JS rendering, Auth wall bypassing, and deep research pipeline. |
| 💾 **`cortex-sync`** | Background memory daemon managing the LanceDB vector store and IDE event ingestion. |
| ⚡ **`cortex-proxy`** | A local LLM HTTP proxy (llama-cpp-2) dedicated to prompt compression and response translation. |

### 🖥️ The User Surface (The Body)
| App / Extension | What it does |
|---|---|
| 🎛️ **`cortex-daemon`** | macOS tray application for managing sync, proxy lifecycles, and local models. Provides new menu commands to build/install the `cortex-sync-ext` extension and choose which IDEs to target. |
| 📊 **`cortex-studio`** | Desktop dashboard (Tauri v2 + React) to manage Agent memory, project maps, and global team rules. |
| 💬 **`cortex-chat-ext`** | VS Code Sidebar extension. Intercepts inputs, compresses via local LLM, and injects into Copilot. |
| 🔌 **`cortex-sync-ext`** | VS Code extension that forwards editor and workspace events into Cortex's vector memory. |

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
| `crates/cortex-scout` | Web fetch, search, crawl, auth, proxy, and deep research |
| `crates/cortex-sync` | Memory daemon, ingestion, timeline, and sync APIs |
| `crates/cortex-proxy` | Local prompt compression and response transformation proxy |
| `apps/cortex-daemon` | macOS tray app for sync and proxy lifecycle |
| `apps/cortex-studio` | Desktop dashboard for memory, project map, rules, AST, and operations |
| `apps/cortex-chat-ext` | VS Code sidebar that compresses prompts into minimal English |
| `apps/cortex-sync-ext` | VS Code bridge that streams editor and workspace events into Cortex memory |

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

## Cross-Platform Build Guide

### CLI binaries: `cortex-mcp` and `cortex-proxy`

For the Rust CLI layer, prefer the pre-built release archives generated by `scripts/release.sh` from the macOS release host. Those archives package `cortex-mcp` and `cortex-proxy` for:

### CortexDaemon Tray Enhancements
The tray application now exposes convenient build/install controls for the
`cortex-sync-ext` IDE extension:

- **Build Sync Extension** ‒ runs `scripts/install_sync_ext.sh --build-only` in
a background thread.
- **Install Sync Extension…** ‒ prompts the user for a local `.vsix` file
  (remembered via `~/.cortex/daemon_config.json`) and installs it into the
  selected target IDEs; if no file is chosen, the previously‑saved marketplace
  identifier is used instead.
- **Targets** submenu under Sync Extension allows toggling which IDEs should
  receive the extension during installation. The five options are: VS Code,
  Antigravity, Cursor, Trae, and Windsurf.

The configuration persists across launches, so you only need to specify the
path or identifier once.  These additions make it easy to develop and deploy
the sync bridge directly from the desktop UI.

- macOS arm64
- Linux arm64
- Windows arm64
- Windows x86_64

Linux x86_64 is intentionally handled outside the macOS release host. Users on native x86_64 Linux machines should run:

```bash
bash scripts/build_linux_x64.sh
```

That script builds and packages `cortex-mcp` and `cortex-proxy` into `dist-linux-x64/` on the Linux host itself.

If you want to build locally instead, use the workspace packages directly:

```bash
cargo build --release -p cortex-mcp
cargo build --release -p cortex-proxy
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

1. **build/** – Build binaries, apps, and extensions.
2. **install/** – Install built artifacts (apps, extensions, tools) onto the host OS or IDEs.
3. **release/** – Packaging and prerelease helpers for publishing crates, apps, and marketplace
   artifacts.
4. **check/** – Audit and sanity‑check scripts that verify coverage and OS support.

Each of the top‑level directories contains cross‑platform variants for macOS, Windows, and Linux
where applicable (`_mac`, `_windows`, `_linux`). A common utility library
(`scripts/common.sh`) exposes shared functions used by all helpers.

#### Key Convenience Scripts

- `./scripts/build_all.sh` – compile every crate, desktop app, and extension in one go.
  Useful for CI or a full smoke test on a fresh checkout.
- `./scripts/install_all_apps.sh` – deploy both Tauri apps (`daemon` and `studio`) for the
  current OS. Relies on per‑OS installers where available.
- `./scripts/install_all_extensions.sh` – automatically detects installed IDEs (VS Code,
  VS Code Web, GitHub Codespaces, etc.) and installs both VSIX extensions using `vsce`.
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
- `bash scripts/release.sh` cross-compiles and packages only the CLI binaries (`cortex-mcp`, `cortex-proxy`). It does not attempt to cross-compile or package the Tauri desktop apps.
- `bash scripts/release.sh` on macOS emits the supported asset set only: `macos-arm64`, `linux-arm64`, `windows-arm64`, and `windows-x64`.
- `bash scripts/build_linux_x64.sh` is the dedicated native build path for Linux x86_64 users.

## VS Code extension scripts

Run extension packaging and local IDE installation from the repository root:

```bash
./scripts/build_chat_ext.sh
./scripts/install_chat_ext.sh
./scripts/install_chat_ext.sh --build-only
./scripts/install_chat_ext.sh --list

./scripts/build_sync_ext.sh
./scripts/install_sync_ext.sh
./scripts/install_sync_ext.sh --build-only
./scripts/install_sync_ext.sh --list
```

Release wrappers are also available at the root:

```bash
./scripts/release_chat_ext.sh --no-bump
./scripts/release_sync_ext.sh --dry-run
```

Notes:
- `./scripts/build_chat_ext.sh` and `./scripts/build_sync_ext.sh` create only the `.vsix` package and stop before IDE installation.
- `./scripts/install_chat_ext.sh` and `./scripts/install_sync_ext.sh` delegate to the extension-local packaging flow and install the generated `.vsix` into any detected VS Code-compatible IDE.
- `./scripts/release_chat_ext.sh` is a local release helper: it bumps the extension version, builds the `.vsix`, and installs it into detected IDEs. It does not publish to the VS Code Marketplace.
- `./scripts/release_sync_ext.sh` creates or refreshes a GitHub Release with the built `.vsix`. It is not a Marketplace publish step and still requires a clean working tree.
- `npm run build:root`, `npm run install:local`, `npm run install:build-only`, `npm run list:ides`, and `npm run release:local` inside each extension now route through these root scripts.
- `cortex-sync-ext` now uses standard VS Code editor and workspace events for ingestion. It no longer relies on hidden eval files or IPC monkey-patching.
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

- Workspace hygiene: the root [/.gitignore](/Users/hero/Documents/GitHub/cortex-works/.gitignore) is the single source of truth for ignore rules across the monorepo.
- [PROJECT_DOCUMENTATION.md](docs/PROJECT_DOCUMENTATION.md)
- [DEVELOPING.md](docs/DEVELOPING.md)
- [TOOL_CATALOG.md](docs/TOOL_CATALOG.md)
- [apps/cortex-studio/VERSION_MATRIX.md](apps/cortex-studio/VERSION_MATRIX.md)
