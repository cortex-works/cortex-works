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

# Install cortex-proxy to ~/.cortex/bin/ so CortexDaemon "Start Proxy" button works.
# cortex-proxy is a lightweight standalone HTTP proxy (separate from cortex-mcp).
PROXY_BIN="$ROOT_DIR/target/release/cortex-proxy"
if [[ ! -f "$PROXY_BIN" ]]; then
  echo "==> Building cortex-proxy..."
  cd "$ROOT_DIR" && cargo build --release -p cortex-proxy
fi
if [[ -f "$PROXY_BIN" ]]; then
  mkdir -p "$HOME/.cortex/bin"
  cp "$PROXY_BIN" "$HOME/.cortex/bin/cortex-proxy"
  echo "==> Installed cortex-proxy → ~/.cortex/bin/cortex-proxy"
  # Ad-hoc codesign to prevent macOS AMFI/Gatekeeper from blocking the binary
  # on first run (symptoms: process stuck in UE state with 32 bytes RSS).
  codesign -s - --force "$HOME/.cortex/bin/cortex-proxy" 2>/dev/null && \
    echo "==> Codesigned cortex-proxy (ad-hoc)" || true
fi

# Also keep cortex-mcp as fallback in ~/.cortex/bin/
MCP_BIN="$ROOT_DIR/target/release/cortex-mcp"
if [[ -f "$MCP_BIN" ]]; then
  mkdir -p "$HOME/.cortex/bin"
  cp "$MCP_BIN" "$HOME/.cortex/bin/cortex-mcp"
  echo "==> Installed cortex-mcp   → ~/.cortex/bin/cortex-mcp (proxy fallback)"
  codesign -s - --force "$HOME/.cortex/bin/cortex-mcp" 2>/dev/null && \
    echo "==> Codesigned cortex-mcp (ad-hoc)" || true
fi

"$ROOT_DIR/scripts/install_macos_app.sh" daemon
