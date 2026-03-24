#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
ARTIFACT_DIR="$ROOT_DIR/release_artifacts"
STUDIO_DIR="$ROOT_DIR/apps/cortex-studio"
CHAT_EXT_DIR="$ROOT_DIR/apps/cortex-chat-ext"
STUDIO_BUNDLE_DIR="$STUDIO_DIR/src-tauri/target/release/bundle"

HOST_OS="$(uname -s | tr '[:upper:]' '[:lower:]')"
HOST_ARCH="$(uname -m)"

case "$HOST_ARCH" in
  aarch64|arm64)
    HOST_ARCH="arm64"
    ;;
  x86_64|amd64)
    HOST_ARCH="amd64"
    ;;
esac

log() {
  printf '[build_release] %s\n' "$1"
}

require_cmd() {
  if ! command -v "$1" >/dev/null 2>&1; then
    printf 'Missing required command: %s\n' "$1" >&2
    exit 1
  fi
}

copy_if_exists() {
  local source="$1"
  local destination_dir="$2"
  if [[ -e "$source" ]]; then
    mkdir -p "$destination_dir"
    cp -R "$source" "$destination_dir/"
  fi
}

require_cmd cargo
require_cmd npm
require_cmd vsce

source "$REPO_ROOT/scripts/lib/common.sh"

log "Building release artifacts for ${HOST_OS}/${HOST_ARCH}."

rm -rf "$ARTIFACT_DIR"
mkdir -p "$ARTIFACT_DIR/bin" "$ARTIFACT_DIR/studio" "$ARTIFACT_DIR/vscode"

log "Building Rust workspace in release mode."
(
  cd "$ROOT_DIR"
  cargo build --release
)

copy_if_exists "$ROOT_DIR/target/release/cortex-mcp" "$ARTIFACT_DIR/bin"
copy_if_exists "$ROOT_DIR/target/release/cortex-remote" "$ARTIFACT_DIR/bin"
copy_if_exists "$ROOT_DIR/target/release/cortex_sync" "$ARTIFACT_DIR/bin"
copy_if_exists "$ROOT_DIR/target/release/cortex_daemon" "$ARTIFACT_DIR/bin"

log "Building Cortex Studio Tauri desktop app."
(
  cd "$STUDIO_DIR"
  if [[ ! -d node_modules ]]; then
    npm install --include=optional
  fi
  cortex_ensure_linux_tauri_deps
  cortex_ensure_rollup_native "$STUDIO_DIR"
  npm run tauri build
)

if [[ -d "$STUDIO_BUNDLE_DIR" ]]; then
  while IFS= read -r -d '' app_path; do
    copy_if_exists "$app_path" "$ARTIFACT_DIR/studio"
  done < <(find "$STUDIO_BUNDLE_DIR" -type d -name '*.app' -print0)

  while IFS= read -r -d '' appimage_path; do
    copy_if_exists "$appimage_path" "$ARTIFACT_DIR/studio"
  done < <(find "$STUDIO_BUNDLE_DIR" -type f -name '*.AppImage' -print0)
fi

log "Packaging VS Code extension."
(
  cd "$CHAT_EXT_DIR"
  npm run verify:webview
  vsce package --allow-missing-repository --allow-star-activation
)

while IFS= read -r -d '' vsix_path; do
  copy_if_exists "$vsix_path" "$ARTIFACT_DIR/vscode"
done < <(find "$CHAT_EXT_DIR" -maxdepth 1 -type f -name '*.vsix' -print0)

log "Release artifacts collected in $ARTIFACT_DIR"
find "$ARTIFACT_DIR" -maxdepth 3 \( -type f -o -type d \) | sed "s|$ROOT_DIR/||" | sort