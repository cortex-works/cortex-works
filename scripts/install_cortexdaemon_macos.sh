#!/usr/bin/env bash
# Install CortexDaemon.app to /Applications and launch it.
# Builds the bundle first if not already present.
#
# Usage:
#   ./scripts/install_cortexdaemon_macos.sh
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
APP_PATH="$ROOT_DIR/target/release/bundle/macos/CortexDaemon.app"

if [[ ! -d "$APP_PATH" ]]; then
  echo "==> Bundle not found — building first (this takes ~8-15 min cold, ~1 min warm)..."
  "$ROOT_DIR/scripts/build_cortexdaemon_macos.sh"
fi

# Install cortex-mcp to ~/.cortex/bin/ so CortexDaemon can find it for "Start Proxy".
MCP_BIN="$ROOT_DIR/target/release/cortex-mcp"
if [[ -f "$MCP_BIN" ]]; then
  mkdir -p "$HOME/.cortex/bin"
  cp "$MCP_BIN" "$HOME/.cortex/bin/cortex-mcp"
  echo "==> Installed cortex-mcp → ~/.cortex/bin/cortex-mcp"
else
  echo "WARNING: cortex-mcp binary not found at $MCP_BIN — Proxy button won't work."
  echo "         Build with: cargo build --release -p cortex-mcp"
fi

"$ROOT_DIR/scripts/install_macos_app.sh" daemon
