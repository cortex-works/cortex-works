#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")" && pwd)/.."
ROOT_DIR="$(cd "$ROOT_DIR" && pwd)"

exec bash "$ROOT_DIR/scripts/install/extensions/all.sh" "$@"