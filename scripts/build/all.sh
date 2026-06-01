#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

echo "[1/5] Build Rust workspace"
(cd "$ROOT_DIR" && cargo build --release)

echo "[2/5] Build CortexDaemon"
bash "$ROOT_DIR/scripts/build/apps/daemon.sh"

echo "[3/5] Build Cortex Studio"
bash "$ROOT_DIR/scripts/build/apps/studio.sh"

echo "[4/5] Build Cortex Chat App (web)"
bash "$ROOT_DIR/scripts/build/apps/chat-app.sh"

echo "[5/5] Package Cortex Chat extension"
bash "$ROOT_DIR/scripts/build/extensions/chat.sh"

echo "Done: workspace build flow completed"