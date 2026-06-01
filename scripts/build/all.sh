#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

echo "[1/4] Build Rust workspace"
(cd "$ROOT_DIR" && cargo build --release)

echo "[2/4] Build CortexDaemon"
bash "$ROOT_DIR/scripts/build/apps/daemon.sh"

echo "[3/4] Build Cortex Studio"
bash "$ROOT_DIR/scripts/build/apps/studio.sh"

echo "[4/4] Package Cortex Chat extension"
bash "$ROOT_DIR/scripts/build/extensions/chat.sh"

echo "Done: workspace build flow completed"