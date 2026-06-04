#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"

# Load config: .env.tunnel if present, else .env.tunnel.example defaults
ENV_FILE="$REPO_ROOT/.env.tunnel"
ENV_EXAMPLE="$REPO_ROOT/.env.tunnel.example"

if [ -f "$ENV_FILE" ]; then
  set -a; source "$ENV_FILE"; set +a
elif [ -f "$ENV_EXAMPLE" ]; then
  set -a; source "$ENV_EXAMPLE"; set +a
fi

# Defaults
CLOUDFLARED_BIN="${CLOUDFLARED_BIN:-cloudflared}"
CORTEX_TUNNEL_MODE="${CORTEX_TUNNEL_MODE:-token}"
CORTEX_STUDIO_URL="${CORTEX_STUDIO_URL:-http://127.0.0.1:5173}"
CORTEX_WORK_API_URL="${CORTEX_WORK_API_URL:-http://127.0.0.1:47474}"
CORTEX_DB_GRPC_ADDR="${CORTEX_DB_GRPC_ADDR:-127.0.0.1:47477}"
CORTEX_TUNNEL_LOG_DIR="${CORTEX_TUNNEL_LOG_DIR:-/tmp}"
CORTEX_TUNNEL_LOG_LEVEL="${CORTEX_TUNNEL_LOG_LEVEL:-info}"
CORTEX_TUNNEL_REQUIRE_ACCESS="${CORTEX_TUNNEL_REQUIRE_ACCESS:-true}"
DRY_RUN=false
NO_HEALTH_CHECK=false

for arg in "$@"; do
  case "$arg" in
    --dry-run) DRY_RUN=true ;;
    --no-health-check) NO_HEALTH_CHECK=true ;;
  esac
done

echo "=== Cortex Cloudflare Tunnel ==="
echo ""
echo "Local endpoints:"
echo "  Studio:   $CORTEX_STUDIO_URL"
echo "  Work API: $CORTEX_WORK_API_URL"
echo "  DB gRPC:  $CORTEX_DB_GRPC_ADDR"
echo ""

if [ "$CORTEX_TUNNEL_REQUIRE_ACCESS" = "true" ]; then
  echo "WARNING: Do not expose Work API publicly without Cloudflare Access."
  echo ""
fi

# Dry-run: print config and exit, no prerequisites needed
if [ "$DRY_RUN" = "true" ]; then
  LOG_FILE="$CORTEX_TUNNEL_LOG_DIR/cortex-cloudflared.log"
  echo "[dry-run] Mode: $CORTEX_TUNNEL_MODE"
  echo "[dry-run] Binary: $CLOUDFLARED_BIN"
  echo "[dry-run] Log file: $LOG_FILE"
  if [ "$CORTEX_TUNNEL_MODE" = "token" ]; then
    if [ -n "${CLOUDFLARE_TUNNEL_TOKEN:-}" ]; then
      echo "[dry-run] Token: <set, redacted>"
    else
      echo "[dry-run] Token: <not set>"
    fi
    echo "[dry-run] Would execute:"
    echo "  $CLOUDFLARED_BIN tunnel --no-autoupdate --loglevel $CORTEX_TUNNEL_LOG_LEVEL run --token <REDACTED>"
  fi
  exit 0
fi

# ── Real run: check prerequisites ──────────────────────────────────────

# Check cloudflared
if ! command -v "$CLOUDFLARED_BIN" &>/dev/null; then
  echo "ERROR: $CLOUDFLARED_BIN not found. Install from https://developers.cloudflare.com/cloudflare-one/connections/connect-networks/downloads/"
  exit 1
fi

# Health check (warning only, does not block)
if [ "$NO_HEALTH_CHECK" = "false" ]; then
  HEALTH_URL=$(echo "$CORTEX_WORK_API_URL" | sed 's|/api/work$||')/api/health
  if ! curl -sf "$HEALTH_URL" >/dev/null 2>&1; then
    echo "WARNING: Work API not healthy at $HEALTH_URL"
    echo "  Start cortex-db-server and cortex-sync first."
    echo "  Use --no-health-check to skip this warning."
    echo ""
  else
    echo "Work API health: OK"
    echo ""
  fi
fi

# Token mode
if [ "$CORTEX_TUNNEL_MODE" = "token" ]; then
  if [ -z "${CLOUDFLARE_TUNNEL_TOKEN:-}" ]; then
    echo "ERROR: CLOUDFLARE_TUNNEL_TOKEN is empty."
    echo ""
    echo "To set up:"
    echo "  1. Go to Cloudflare Zero Trust dashboard"
    echo "  2. Networks > Tunnels > Create a tunnel"
    echo "  3. Choose 'Cloudflared' connector"
    echo "  4. Copy the token into .env.tunnel"
    echo "  5. Add a public hostname pointing to $CORTEX_STUDIO_URL"
    exit 2
  fi

  LOG_FILE="$CORTEX_TUNNEL_LOG_DIR/cortex-cloudflared.log"
  echo "Starting tunnel (log: $LOG_FILE)..."
  exec "$CLOUDFLARED_BIN" tunnel \
    --no-autoupdate \
    --loglevel "$CORTEX_TUNNEL_LOG_LEVEL" \
    run --token "$CLOUDFLARE_TUNNEL_TOKEN" \
    2>&1 | tee "$LOG_FILE"
fi

echo "ERROR: Unknown CORTEX_TUNNEL_MODE=$CORTEX_TUNNEL_MODE (expected: token)"
exit 1
