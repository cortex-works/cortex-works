#!/usr/bin/env bash
# =============================================================================
# setup_solo.sh — Solo Developer Quick Start + Daemon Downloader
#
# Reads the required `cortex-sync` version from cortex-versions.json, downloads
# the pre-compiled macOS binary from GitHub Releases to avoid building Rust,
# starts the background daemon, and launches the Studio GUI in one go.
# =============================================================================
set -euo pipefail

pass()  { printf "\033[32m✅  %s\033[0m\n" "$*"; }
info()  { printf "\033[34m──  %s\033[0m\n" "$*"; }
warn()  { printf "\033[33m⚠️   %s\033[0m\n" "$*"; }
die()   { printf "\033[31m❌  %s\033[0m\n" "$*" >&2; exit 1; }

REPO_ROOT="$(cd "$(dirname "$0")" && pwd)"
cd "$REPO_ROOT"

if ! command -v jq &>/dev/null; then
  die "jq is required. Please run: brew install jq"
fi

# 1. Read strict versions
SYNC_VER=$(jq -r '.dependencies["cortex-sync"]' cortex-versions.json)
info "Studio strictly requires cortex-sync version: $SYNC_VER"

BIN_DIR="$HOME/.cortexast/bin"
mkdir -p "$BIN_DIR"

SYNC_BIN="$BIN_DIR/cortex_sync_$SYNC_VER"

# 2. Download correct daemon release if missing
if [[ ! -x "$SYNC_BIN" ]]; then
  warn "Pre-built cortex-sync $SYNC_VER not found locally."
  info "Downloading from GitHub Releases (macOS Apple Silicon)..."
  
  URL="https://github.com/cortex-works/cortex-sync/releases/download/$SYNC_VER/cortex-sync-${SYNC_VER#v}-macos-arm64.tar.gz"
  
  TMP_DIR=$(mktemp -d)
  if curl -sL "$URL" -o "$TMP_DIR/download.tar.gz"; then
    tar -xzf "$TMP_DIR/download.tar.gz" -C "$TMP_DIR"
    mv "$TMP_DIR/cortex_sync" "$SYNC_BIN"
    chmod +x "$SYNC_BIN"
    pass "Downloaded cortex-sync!"
  else
    die "Failed to download $URL. Check if the release exists."
  fi
  rm -rf "$TMP_DIR"
fi

pass "Daemon verified: $SYNC_BIN"

# 3. Boot Daemon in Background
info "Starting cortex-sync daemon in background..."
pkill -f "cortex_sync" || true # Kill stale instances
"$SYNC_BIN" > /tmp/cortex_sync_solo.log 2>&1 &
SYNC_PID=$!
pass "Daemon running (PID: $SYNC_PID). Logs at /tmp/cortex_sync_solo.log"

# 4. Boot Studio
info "Starting Cortex Studio Tauri App..."
npm install
npm run tauri dev

# 5. Cleanup when GUI closes
info "Studio closed. Cleaning up daemon..."
kill $SYNC_PID || true
pass "Solo sequence complete."
