# Cortex-Works

Cortex-Works is a production-oriented Rust workspace for local and fleet AI tooling. The system is split into clear services so storage, gateway logic, sync APIs, and remote execution can evolve independently without duplicating heavy runtime state.

## Finalized Architecture

| Component | Responsibility |
| --- | --- |
| `cortex-db` | gRPC storage service and embedding owner. Hosts the vector store, shared DB access, and embedding/model lifecycle. |
| `cortex-mcp` | MCP gateway and swarm leader. Exposes the local tool surface to IDE agents and coordinates higher-level orchestration. |
| `cortex-sync` | Local REST API and SSE event bus. Handles IDE ingestion, memory journal APIs, and reactive UI events for Studio and extensions. |
| `cortex-remote` | Fleet node runtime. Executes tools on remote hosts and connects them back into the wider Cortex mesh. |

Supporting crates and apps:

| Component | Role |
| --- | --- |
| `cortex-ast` | Symbol-aware analysis, code exploration, Chronos checkpoints |
| `cortex-act` | File mutation, shell execution, structured edits |
| `cortex-mesh` | Cross-project discovery and routing |
| `cortex-scout` | Web search, fetch, crawl, and research pipeline |
| `apps/cortex-daemon` | Tray daemon and readiness orchestrator |
| `apps/cortex-studio` | Tauri desktop control plane |
| `apps/cortex-chat-app` | Web-first responsive manual chat app (mobile + desktop browser) |
| `apps/cortex-chat-ext` | VS Code chat sidebar and prompt handoff |

## Release Build

Use the unified release script from the repository root:

```bash
bash scripts/build_release.sh
```

The script performs the production packaging flow in order:

1. `cargo build --release` for the Rust workspace on the current host architecture.
2. `npm run tauri build` inside `apps/cortex-studio`.
3. `vsce package` inside `apps/cortex-chat-ext` after the webview verification step.
4. Collects release outputs into `release_artifacts/`.

`release_artifacts/` is generated output from the release script. It is intended for local inspection or manual distribution and should not be committed.

Expected collected artifacts include:

- release Rust binaries under `release_artifacts/bin/`
- `CortexStudio.app` on macOS or `*.AppImage` on Linux under `release_artifacts/studio/`
- the packaged VS Code extension `*.vsix` under `release_artifacts/vscode/`

## Development Notes

- `cortex-sync` exposes `/api/health` for fast readiness checks.
- `apps/cortex-daemon` waits for both the sync HTTP health endpoint and the gRPC storage port before declaring the stack online.
- `cortex-mcp` supports local linter overrides via `cortex.toml` or `.cortex/config.json` before falling back to built-in Rust, TypeScript, and Python checks.

## Quick Start

```bash
cargo build --release -p cortex-mcp
./target/release/cortex-mcp
```

For full workspace packaging, use `scripts/build_release.sh` instead of running the individual build steps manually.

Notes:
- `./scripts/build_daemon.sh` and `./scripts/build_studio.sh` detect `macOS`, `Windows`, and `Linux`, then run `cargo tauri build` and print the generated bundle or installer artifacts for that platform.
- `./scripts/build_chat_app.sh` builds the browser bundle for `apps/cortex-chat-app`.
- `./scripts/install_app.sh` performs the install flow on macOS and skips installation on Windows/Linux after building the platform artifacts.
- `./scripts/build_studio.sh` bootstraps frontend dependencies automatically when needed.
- `./scripts/build_chat_ext.sh`, `./scripts/install_chat_ext.sh`, and `./scripts/release_chat_ext.sh` are the supported root wrappers for the chat extension build, local install, and release flows.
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
- The live catalog currently contains the unified router-based tools across Code/AST (cortex_code_explorer, cortex_code_investigator, cortex_act_edit_ast, cortex_structured_editor, cortex_lsp_manager, cortex_test_runner, cortex_act_auto_fix), File/Action (cortex_fs_manage, cortex_act_shell_exec, cortex_act_batch_execute), Memory/Rules (cortex_get_rules, cortex_learn_rule, cortex_memory_manager, cortex_memory_search, cortex_context_preflight), DevOps (cortex_review_diff, cortex_checkpoint_manager, cortex_git_manager, cortex_job_manager), System (cortex_os_interact, cortex_os_mouse_macro, cortex_os_notify, cortex_respond, cortex_workspace_manager, cortex_data_manager, cortex_prompt_compressor, cortex_mcp_hot_reload), Mesh/Fleet (cortex_mesh_coordinator, cortex_fleet_network_map, cortex_fleet_list_nodes, cortex_fleet_executor, cortex_fleet_ota_update, cortex_fleet_link_manager, cortex_fleet_schedule_task, cortex_fleet_list_schedules, cortex_fleet_cancel_schedule), and Swarm (cortex_swarm_delegate, cortex_swarm_map_reduce).
- The old runtime mutation gate has been removed. `cortex_memory_search` and `cortex_get_rules` are still recommended preflight calls, but they are no longer required to unlock edits.

## Major user-facing features

- Studio provides timeline, analytics, project map, rules, codebase sync, tool stats, and IDE sync views against the real backend.
- Studio Settings now includes a Launch-on-Startup toggle for desktop UX and a global runtime Error Boundary fallback with restart recovery when a page crashes.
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

## Cortex Chat App (Web-First)

`apps/cortex-chat-app` is intentionally browser-first and responsive for mobile and desktop usage.

```bash
cd apps/cortex-chat-app
npm install
npm run dev
```

Build deployable static assets:

```bash
bash scripts/build_chat_app.sh
```

Production output is emitted to `apps/cortex-chat-app/dist`.
