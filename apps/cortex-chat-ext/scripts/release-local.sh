#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

LEVEL="patch"
RUN_LIVE=false
SKIP_TESTS=false
INSTALL=true

for arg in "$@"; do
  case "$arg" in
    --level=patch|--level=minor|--level=major)
      LEVEL="${arg#*=}"
      ;;
    --live)
      RUN_LIVE=true
      ;;
    --skip-tests)
      SKIP_TESTS=true
      ;;
    --build-only|--no-install)
      INSTALL=false
      ;;
    *)
      echo "Unknown option: $arg" >&2
      echo "Usage: $0 [--level=patch|minor|major] [--live] [--skip-tests] [--build-only]" >&2
      exit 1
      ;;
  esac
done

echo "==> npm install"
npm install >/dev/null

OLD_VERSION="$(node -p "require('./package.json').version")"
echo "==> bump version: ${OLD_VERSION} -> ${LEVEL}"
npm version "$LEVEL" --no-git-tag-version >/dev/null
NEW_VERSION="$(node -p "require('./package.json').version")"
echo "==> new version: ${NEW_VERSION}"

if [[ "$SKIP_TESTS" == false ]]; then
  echo "==> offline regression"
  npm run test:regression

  if [[ "$RUN_LIVE" == true ]]; then
    echo "==> live regression (runs=3)"
    node scripts/regression.js --mode=live --port=8080 --runs=3
  fi
else
  echo "==> tests skipped"
fi

if [[ "$INSTALL" == true ]]; then
  echo "==> build + install local"
  npm run install:local
else
  echo "==> build only"
  npm run build
fi

echo "==> done: cortex-chat ${NEW_VERSION}"
