#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
STUDIO_DIR="$ROOT_DIR/apps/cortex-studio"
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

if [[ ! -x "$STUDIO_DIR/node_modules/.bin/tsc" ]]; then
	echo "==> Installing CortexStudio frontend dependencies..."
	if command -v bun >/dev/null 2>&1; then
		pushd "$STUDIO_DIR" >/dev/null
		bun install --frozen-lockfile
		popd >/dev/null
	elif command -v npm >/dev/null 2>&1; then
		pushd "$STUDIO_DIR" >/dev/null
		if [[ -f package-lock.json ]]; then
			npm ci
		else
			npm install
		fi
		popd >/dev/null
	else
		echo "ERROR: bun or npm is required to install CortexStudio frontend dependencies."
		exit 1
	fi
fi

echo "==> Building CortexStudio bundle for $PLATFORM..."
pushd "$STUDIO_DIR/src-tauri" >/dev/null
cargo tauri build
popd >/dev/null

case "$PLATFORM" in
  macos)
    echo "Built Studio bundle at:"
    echo "  $ROOT_DIR/target/release/bundle/macos/cortex-studio.app"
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
	"$ROOT_DIR/scripts/install_app.sh" studio
fi