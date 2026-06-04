#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"

ENV_FILE="$REPO_ROOT/.env.tunnel"
if [ -f "$ENV_FILE" ]; then
  set -a; source "$ENV_FILE"; set +a
fi

CLOUDFLARED_BIN="${CLOUDFLARED_BIN:-cloudflared}"
CORTEX_STUDIO_URL="${CORTEX_STUDIO_URL:-http://127.0.0.1:5173}"

echo "=== Cortex Quick Tunnel (dev only) ==="
echo ""
echo "WARNING: Quick tunnels are temporary, generate a random URL,"
echo "and are NOT suitable for production or shared access."
echo ""
echo "Studio URL: $CORTEX_STUDIO_URL"
echo ""

if ! command -v "$CLOUDFLARED_BIN" &>/dev/null; then
  echo "ERROR: $CLOUDFLARED_BIN not found."
  exit 1
fi

exec "$CLOUDFLARED_BIN" tunnel --url "$CORTEX_STUDIO_URL"
