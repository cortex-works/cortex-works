#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TARGET="${1:-}"

detect_platform() {
  case "${OSTYPE:-$(uname | tr '[:upper:]' '[:lower:]')}" in
    darwin*) echo "macos" ;;
    msys*|cygwin*|win32*) echo "windows" ;;
    linux*|linux-gnu*) echo "linux" ;;
    *)
      case "$(uname -s 2>/dev/null | tr '[:upper:]' '[:lower:]')" in
        darwin) echo "macos" ;;
        mingw*|msys*|cygwin*) echo "windows" ;;
        linux) echo "linux" ;;
        *) echo "unknown" ;;
      esac
      ;;
  esac
}

if [[ -z "$TARGET" ]]; then
  echo "Usage: $0 <daemon|studio>"
  exit 1
fi

case "$TARGET" in
  daemon)
    APP_NAME="CortexDaemon.app"
    BUILD_CMD="./scripts/build_daemon.sh"
    ;;
  studio)
    APP_NAME="cortex-studio.app"
    BUILD_CMD="./scripts/build_studio.sh"
    ;;
  *)
    echo "Unknown target: $TARGET (expected: daemon | studio)"
    exit 1
    ;;
esac

PLATFORM="$(detect_platform)"
if [[ "$PLATFORM" == "unknown" ]]; then
  echo "ERROR: unsupported platform: ${OSTYPE:-unknown}"
  exit 1
fi

if [[ "$PLATFORM" != "macos" ]]; then
  echo "==> install_app.sh is a macOS app installer."
  echo "==> Building $TARGET so platform artifacts are available..."
  cd "$ROOT_DIR"
  "$BUILD_CMD"
  echo "==> Install step skipped on $PLATFORM. Use the generated package in target/release/bundle/."
  exit 0
fi

CANDIDATES=(
  "$ROOT_DIR/target/release/bundle/macos/$APP_NAME"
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
  echo "==> Bundle not found — building first with: $BUILD_CMD"
  cd "$ROOT_DIR"
  "$BUILD_CMD"
  for candidate in "${CANDIDATES[@]}"; do
    if [[ -d "$candidate" ]]; then
      APP_PATH="$candidate"
      break
    fi
  done
fi

if [[ -z "$APP_PATH" ]]; then
  echo "ERROR: build finished but $APP_NAME was not found."
  exit 1
fi

if [[ "$TARGET" == "daemon" ]]; then
  PROXY_BIN="$ROOT_DIR/target/release/cortex-proxy"
  if [[ ! -f "$PROXY_BIN" ]]; then
    echo "==> Building cortex-proxy..."
    cd "$ROOT_DIR" && cargo build --release -p cortex-proxy
  fi
  if [[ -f "$PROXY_BIN" ]]; then
    mkdir -p "$HOME/.cortex/bin"
    cp "$PROXY_BIN" "$HOME/.cortex/bin/cortex-proxy"
    echo "==> Installed cortex-proxy -> ~/.cortex/bin/cortex-proxy"
    codesign -s - --force "$HOME/.cortex/bin/cortex-proxy" 2>/dev/null && \
      echo "==> Codesigned cortex-proxy (ad-hoc)" || true
  fi

  MCP_BIN="$ROOT_DIR/target/release/cortex-mcp"
  if [[ -f "$MCP_BIN" ]]; then
    mkdir -p "$HOME/.cortex/bin"
    cp "$MCP_BIN" "$HOME/.cortex/bin/cortex-mcp"
    echo "==> Installed cortex-mcp   -> ~/.cortex/bin/cortex-mcp (proxy fallback)"
    codesign -s - --force "$HOME/.cortex/bin/cortex-mcp" 2>/dev/null && \
      echo "==> Codesigned cortex-mcp (ad-hoc)" || true
  fi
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