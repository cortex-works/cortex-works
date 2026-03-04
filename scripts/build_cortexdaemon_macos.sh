#!/usr/bin/env bash
# Build CortexDaemon.app (Tauri macOS bundle) from the workspace root.
#
# Usage:
#   ./scripts/build_cortexdaemon_macos.sh           # build only
#   ./scripts/build_cortexdaemon_macos.sh --install  # build + install to /Applications + launch
#
# Notes:
#   - Use `cargo tauri-daemon` alias (same thing) for a one-liner.
#   - Do NOT use `cargo build --release -p cortex_daemon` — that only produces a raw
#     binary, NOT the .app bundle. You need Tauri CLI for bundling.
#   - Build time ~8-15 min on first run (cold cache). Subsequent incremental builds
#     are ~1 min with sccache warm. Ensure lld@20 is installed:
#       brew install lld@20
#   - Speed tip: add Terminal.app to System Settings → Privacy & Security →
#     Developer Tools to skip XProtect binary scanning (saves ~1-4 min per build).
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
INSTALL=false
for arg in "$@"; do [[ "$arg" == "--install" ]] && INSTALL=true; done

echo "==> Building CortexDaemon macOS bundle..."
cd "$ROOT_DIR"
cargo tauri-daemon

APP_PATH="$ROOT_DIR/target/release/bundle/macos/CortexDaemon.app"
if [[ ! -d "$APP_PATH" ]]; then
  echo "ERROR: Build finished but bundle not found at: $APP_PATH"
  exit 1
fi
echo "==> Bundle ready: $APP_PATH"

if [[ "$INSTALL" == true ]]; then
  "$ROOT_DIR/scripts/install_cortexdaemon_macos.sh"
fi
