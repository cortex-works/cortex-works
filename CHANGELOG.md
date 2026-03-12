# Changelog

Policy:
- Keep changes under **Unreleased** during normal development.
- `bash scripts/release.sh` automatically promotes `## Unreleased` to `## vX.Y.Z (YYYY-MM-DD)` and commits the changelog before tagging.

## Unreleased

### Added

- Cross-platform release automation for the CLI binaries now lives in `scripts/release.sh`, including automatic changelog promotion, multi-target packaging, and GitHub release uploads.
- `scripts/build_linux_x64.sh` provides a dedicated native packaging path for users building the CLI binaries on x86_64 Linux hosts.

### Changed

- README and project documentation now separate the cross-platform story between the macOS-hosted release asset set (`macos-arm64`, `linux-arm64`, `windows-arm64`, `windows-x64`), native Linux x86_64 packaging, and native per-OS Tauri desktop builds (`cortex-daemon`, `cortex-studio`).

## v0.2.0-alpha (2026-03-11)

### Added

- Unified `cortex-mcp` gateway release line across the monorepo, exposing the live 37-tool catalog from AST, ACT, Mesh, and Scout.
- `cortex-studio` desktop layout updates, including a fixed top-right sync status pill and branded desktop bundle icon configuration.
- `cortex-daemon` tray configuration updates for desktop branding, including configurable tray icon path support.
- Cross-platform root app build helpers: `scripts/build_daemon.sh`, `scripts/build_studio.sh`, and `scripts/install_app.sh`.
- Source-backed documentation moved under `docs/`, including developer build guidance, project architecture, and the tool catalog.

### Changed

- Desktop build workflows are no longer named as macOS-only entrypoints; root scripts now detect macOS, Windows, and Linux and report the correct bundle artifacts per platform.
- Release and packaging guidance now treats `cortex-mcp` and `cortex-proxy` as distributable cross-platform CLI binaries, while Tauri apps are built natively on the user host OS.
- README and architecture docs now reflect the current unified MCP architecture, the 37-tool runtime catalog, and the real desktop/runtime behavior instead of older placeholder flows.
