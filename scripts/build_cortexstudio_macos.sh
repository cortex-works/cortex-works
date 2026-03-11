#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
STUDIO_DIR="$ROOT_DIR/apps/cortex-studio"
INSTALL=false
for arg in "$@"; do [[ "$arg" == "--install" ]] && INSTALL=true; done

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

pushd "$STUDIO_DIR/src-tauri" >/dev/null
cargo tauri build
popd >/dev/null

echo "Built Studio bundle at:"
echo "  $ROOT_DIR/target/release/bundle/macos/cortex-studio.app"

if [[ "$INSTALL" == true ]]; then
	"$ROOT_DIR/scripts/install_macos_app.sh" studio
fi
