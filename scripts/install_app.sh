#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TARGET="${1:-}"

if [[ -z "$TARGET" ]]; then
  echo "Usage: $0 <daemon|studio|chat-app>"
  exit 1
fi

case "$TARGET" in
  daemon|studio|chat-app)
    exec bash "$ROOT_DIR/scripts/install/apps/$TARGET.sh" "${@:2}"
    ;;
  *)
    echo "Unknown target: $TARGET (expected: daemon | studio | chat-app)"
    exit 1
    ;;
esac