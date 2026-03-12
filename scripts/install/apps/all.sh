#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"

echo "[1/2] Install CortexDaemon"
"$ROOT_DIR/scripts/install/apps/daemon.sh"

echo "[2/2] Install cortex-studio"
"$ROOT_DIR/scripts/install/apps/studio.sh"

echo "Done: desktop apps install flow completed"