#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
APP_DIR="$ROOT_DIR/apps/cortex-daemon"
TARGET_TRIPLE="${CARGO_BUILD_TARGET:-$(rustc -vV | awk '/host:/ {print $2}')}"
MCP_RELEASE_BIN="$ROOT_DIR/target/release/cortex-mcp"
SIDECAR_DIR="$APP_DIR/binaries"
SIDECAR_BIN="$SIDECAR_DIR/cortex-mcp-$TARGET_TRIPLE"

if [[ ! -x "$MCP_RELEASE_BIN" ]]; then
	echo "[daemon-build] cortex-mcp binary not found, building release binary first..."
	(cd "$ROOT_DIR" && cargo build --release -p cortex-mcp)
fi

mkdir -p "$SIDECAR_DIR"
cp "$MCP_RELEASE_BIN" "$SIDECAR_BIN"
chmod +x "$SIDECAR_BIN"
echo "[daemon-build] Prepared sidecar: $SIDECAR_BIN"

cd "$APP_DIR"
if [[ $# -eq 0 ]]; then
	set -- --bundles app
fi
exec cargo tauri build "$@"