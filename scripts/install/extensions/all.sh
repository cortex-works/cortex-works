#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"

echo "[1/2] Install cortex-chat extension"
"$ROOT_DIR/scripts/install_chat_ext.sh" "$@"

echo "[2/2] Install cortex-sync extension"
"$ROOT_DIR/scripts/install_sync_ext.sh" "$@"

echo "Done: both VS Code extensions processed"