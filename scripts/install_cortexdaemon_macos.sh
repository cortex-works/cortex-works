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

"$ROOT_DIR/scripts/install_macos_app.sh" daemon
