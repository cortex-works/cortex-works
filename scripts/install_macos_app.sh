#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TARGET="${1:-}"

if [[ -z "$TARGET" ]]; then
  echo "Usage: $0 <sync|studio>"
  exit 1
fi

case "$TARGET" in
  sync)
    APP_NAME="CortexSync.app"
    BUILD_CMD="cargo tauri-sync"
    ;;
  studio)
    APP_NAME="cortex-studio.app"
    BUILD_CMD="cargo studio"
    ;;
  *)
    echo "Unknown target: $TARGET (expected: sync | studio)"
    exit 1
    ;;
esac

CANDIDATES=(
  "$ROOT_DIR/target/release/bundle/macos/$APP_NAME"
  "$ROOT_DIR/crates/cortex-sync/src-tauri/target/release/bundle/macos/$APP_NAME"
  "$ROOT_DIR/apps/cortex-studio/src-tauri/target/release/bundle/macos/$APP_NAME"
)

APP_PATH=""
for candidate in "${CANDIDATES[@]}"; do
  if [[ -d "$candidate" ]]; then
    APP_PATH="$candidate"
    break
  fi
done

if [[ -z "$APP_PATH" ]]; then
  echo "$APP_NAME not found. Build first with: $BUILD_CMD"
  exit 1
fi

DEST_DIR="/Applications"
DEST_APP="$DEST_DIR/$APP_NAME"

if [[ -d "$DEST_APP" ]]; then
  rm -rf "$DEST_APP"
fi

cp -R "$APP_PATH" "$DEST_DIR/"
xattr -dr com.apple.quarantine "$DEST_APP" >/dev/null 2>&1 || true
open "$DEST_APP"

echo "Installed: $DEST_APP"
