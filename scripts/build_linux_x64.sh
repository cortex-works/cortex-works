#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
WORKSPACE_CARGO="$REPO_ROOT/Cargo.toml"
DIST="$REPO_ROOT/dist-linux-x64"
TARGET="x86_64-unknown-linux-gnu"

pass() { printf "\033[32m%s\033[0m\n" "[ok] $*"; }
info() { printf "\033[34m%s\033[0m\n" "[info] $*"; }
die() { printf "\033[31m%s\033[0m\n" "[error] $*" >&2; exit 1; }

extract_workspace_version() {
  python3 - <<'PY' "$WORKSPACE_CARGO"
import pathlib
import re
import sys

content = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
match = re.search(r"\[workspace\.package\][\s\S]*?^version\s*=\s*\"([^\"]+)\"", content, re.MULTILINE)
if not match:
    raise SystemExit(1)
print(match.group(1))
PY
}

command -v cargo >/dev/null 2>&1 || die "Missing required command: cargo"
command -v rustup >/dev/null 2>&1 || die "Missing required command: rustup"
command -v python3 >/dev/null 2>&1 || die "Missing required command: python3"
command -v tar >/dev/null 2>&1 || die "Missing required command: tar"

if [[ "$(uname -s)" != "Linux" ]]; then
  die "scripts/build_linux_x64.sh must be run on a Linux host"
fi

if [[ "$(uname -m)" != "x86_64" ]]; then
  die "scripts/build_linux_x64.sh is intended for x86_64 Linux hosts"
fi

VERSION="$(extract_workspace_version)"
ARCHIVE_DIR="$DIST/cortex-works-$VERSION-linux-x64"
ARCHIVE_PATH="$DIST/cortex-works-$VERSION-linux-x64.tar.gz"

if ! rustup target list --installed | grep -qx "$TARGET"; then
  info "Installing missing Rust target $TARGET"
  rustup target add "$TARGET"
fi

info "Building cortex-mcp and cortex-proxy for $TARGET"
cd "$REPO_ROOT"
cargo build --release --locked --target "$TARGET" -p cortex-mcp -p cortex-proxy

rm -rf "$DIST"
mkdir -p "$ARCHIVE_DIR"
cp "$REPO_ROOT/target/$TARGET/release/cortex-mcp" "$ARCHIVE_DIR/"
cp "$REPO_ROOT/target/$TARGET/release/cortex-proxy" "$ARCHIVE_DIR/"
cp "$REPO_ROOT/README.md" "$REPO_ROOT/CHANGELOG.md" "$ARCHIVE_DIR/"
if [[ -f "$REPO_ROOT/LICENSE" ]]; then
  cp "$REPO_ROOT/LICENSE" "$ARCHIVE_DIR/"
fi
printf '%s\n' "$VERSION" > "$ARCHIVE_DIR/VERSION"
tar -C "$ARCHIVE_DIR" -czf "$ARCHIVE_PATH" .

pass "Built linux-x64 archive: $ARCHIVE_PATH"