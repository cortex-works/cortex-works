#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

pushd "$ROOT_DIR/apps/cortex-studio/src-tauri" >/dev/null
cargo tauri build
popd >/dev/null

echo "Built Studio bundle at:"
echo "  $ROOT_DIR/apps/cortex-studio/src-tauri/target/release/bundle/macos/cortex-studio.app"
