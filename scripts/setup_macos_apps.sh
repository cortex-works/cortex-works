#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

echo "[1/4] Build CortexDaemon bundle"
"$ROOT_DIR/scripts/build_cortexdaemon_macos.sh"

echo "[2/4] Install CortexDaemon.app"
"$ROOT_DIR/scripts/install_cortexdaemon_macos.sh"

echo "[3/4] Build CortexStudio bundle"
"$ROOT_DIR/scripts/build_cortexstudio_macos.sh"

echo "[4/4] Install cortex-studio.app"
"$ROOT_DIR/scripts/install_cortexstudio_macos.sh"

echo "Done: CortexDaemon + CortexStudio installed to /Applications"
