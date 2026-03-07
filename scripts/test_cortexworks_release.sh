#!/usr/bin/env bash

set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd -- "${SCRIPT_DIR}/.." && pwd)"

resolve_cargo() {
  if command -v cargo >/dev/null 2>&1; then
    command -v cargo
    return 0
  fi

  local stable_cargo="${HOME}/.rustup/toolchains/stable-aarch64-apple-darwin/bin/cargo"
  if [[ -x "${stable_cargo}" ]]; then
    printf '%s\n' "${stable_cargo}"
    return 0
  fi

  printf 'Unable to find cargo in PATH or stable toolchain fallback.\n' >&2
  return 1
}

CARGO_BIN="$(resolve_cargo)"

export PATH="$(dirname -- "${CARGO_BIN}"):${PATH}"

printf '[1/2] Building release binary...\n'
"${CARGO_BIN}" build --release -p cortex-mcp --manifest-path "${REPO_ROOT}/Cargo.toml"

printf '[2/2] Running full_stack_smoke against target/release/cortex-mcp...\n'
CORTEX_MCP_BIN="${REPO_ROOT}/target/release/cortex-mcp" \
  "${CARGO_BIN}" test -p cortex-mcp --manifest-path "${REPO_ROOT}/Cargo.toml" --test full_stack_smoke -- --nocapture

printf 'Release smoke passed.\n'