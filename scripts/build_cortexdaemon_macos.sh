#!/usr/bin/env bash
# Build CortexDaemon.app (Tauri macOS bundle).
#
# Usage:
#   ./scripts/build_cortexdaemon_macos.sh           # build only
#   ./scripts/build_cortexdaemon_macos.sh --install  # build + install to /Applications + launch
#
# Notes:
#   - Do NOT use `cargo build --release -p cortex_daemon` — that produces only a raw
#     binary, NOT a .app bundle. You need Tauri CLI for bundling.
#   - Build time ~8-15 min cold, ~1-2 min warm (sccache).
#   - Speed tip: add Terminal.app to System Settings → Privacy & Security → Developer Tools
#     to skip XProtect binary scanning (~1-4 min saved per build on macOS).
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
INSTALL=false
for arg in "$@"; do [[ "$arg" == "--install" ]] && INSTALL=true; done

echo "==> Building CortexDaemon macOS bundle..."
pushd "$ROOT_DIR/apps/cortex-daemon" >/dev/null
cargo tauri build
popd >/dev/null

APP_PATH="$ROOT_DIR/target/release/bundle/macos/CortexDaemon.app"
if [[ ! -d "$APP_PATH" ]]; then
  echo "ERROR: Build finished but bundle not found at: $APP_PATH"
  exit 1
fi
echo "==> Bundle ready: $APP_PATH"

if [[ "$INSTALL" == true ]]; then
  "$ROOT_DIR/scripts/install_cortexdaemon_macos.sh"
fi
