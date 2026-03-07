#!/usr/bin/env bash

set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"

MODE="all"
CONFIG_PATH=""

while (($# > 0)); do
  case "$1" in
    --release-only)
      MODE="release"
      ;;
    --config-only)
      MODE="config"
      ;;
    --config)
      shift
      CONFIG_PATH="${1:-}"
      if [[ -z "${CONFIG_PATH}" ]]; then
        printf 'Missing value for --config\n' >&2
        exit 1
      fi
      ;;
    *)
      printf 'Unknown argument: %s\n' "$1" >&2
      exit 1
      ;;
  esac
  shift
done

if [[ "${MODE}" == "all" || "${MODE}" == "release" ]]; then
  "${SCRIPT_DIR}/test_cortexworks_release.sh"
fi

if [[ "${MODE}" == "all" || "${MODE}" == "config" ]]; then
  if [[ -n "${CONFIG_PATH}" ]]; then
    "${SCRIPT_DIR}/verify_cortexworks_mcp_setup.py" --config "${CONFIG_PATH}"
  else
    "${SCRIPT_DIR}/verify_cortexworks_mcp_setup.py"
  fi
fi

printf 'All requested cortex-works checks passed.\n'