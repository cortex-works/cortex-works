#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"

echo "[1/3] Install CortexDaemon"
"$ROOT_DIR/scripts/install/apps/daemon.sh"

echo "[2/3] Install cortex-studio"
"$ROOT_DIR/scripts/install/apps/studio.sh"

echo "[3/3] Install cortex-chat-app"
"$ROOT_DIR/scripts/install/apps/chat-app.sh"

echo "Done: desktop apps install flow completed"