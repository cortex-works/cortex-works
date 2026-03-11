#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
INSTALL=false
for arg in "$@"; do [[ "$arg" == "--install" ]] && INSTALL=true; done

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

PLATFORM="$(detect_platform)"
if [[ "$PLATFORM" == "unknown" ]]; then
  echo "ERROR: unsupported platform: ${OSTYPE:-unknown}"
  exit 1
fi

echo "==> Building CortexDaemon bundle for $PLATFORM..."
pushd "$ROOT_DIR/apps/cortex-daemon" >/dev/null
cargo tauri build
popd >/dev/null

case "$PLATFORM" in
  macos)
    APP_PATH="$ROOT_DIR/target/release/bundle/macos/CortexDaemon.app"
    if [[ ! -d "$APP_PATH" ]]; then
      echo "ERROR: Build finished but bundle not found at: $APP_PATH"
      exit 1
    fi
    echo "==> Bundle ready: $APP_PATH"
    ;;
  windows)
    echo "==> Windows artifacts:"
    find "$ROOT_DIR/target/release/bundle" -maxdepth 2 \( -name '*.msi' -o -name '*.exe' \) -print
    ;;
  linux)
    echo "==> Linux artifacts:"
    find "$ROOT_DIR/target/release/bundle" -maxdepth 2 \( -name '*.AppImage' -o -name '*.deb' -o -name '*.rpm' \) -print
    ;;
esac

if [[ "$INSTALL" == true ]]; then
  "$ROOT_DIR/scripts/install_app.sh" daemon
fi