#!/usr/bin/env bash
# install_remote.sh — Zero-touch cortex-remote fleet daemon installer
#
# Usage:
#   sudo bash install_remote.sh [OPTIONS]
#
# Options:
#   --hub-host HOST      Hostname/IP of the cortex-mcp hub  (default: hub)
#   --hub-port PORT      WebSocket port on the hub           (default: 9100)
#   --node-name NAME     Identifier for this node            (default: hostname)
#   --install-dir DIR    Binary install dir                  (default: /usr/local/bin)
#   --user               Install as user service (no root required; Linux systemd --user / macOS launchd ~/)
#   --version VERSION    Release tag to install              (default: latest)
#   --skip-service       Install binary only; do not create service unit
#
# Examples:
#   sudo bash install_remote.sh --hub-host 10.0.0.5
#   bash install_remote.sh --user --hub-host mybox.local --hub-port 9100

set -euo pipefail

# ── helpers ──────────────────────────────────────────────────────────────────
pass()   { printf "\033[32m%s\033[0m\n"     "[ok]    $*"; }
info()   { printf "\033[34m%s\033[0m\n"     "[info]  $*"; }
warn()   { printf "\033[33m%s\033[0m\n"     "[warn]  $*"; }
banner() { printf "\n\033[1;36m=== %s ===\033[0m\n" "$*"; }
die()    { printf "\033[31m%s\033[0m\n"     "[error] $*" >&2; exit 1; }

# ── defaults ─────────────────────────────────────────────────────────────────
HUB_HOST="hub"
HUB_PORT="9100"
NODE_NAME="$(hostname -s 2>/dev/null || hostname)"
INSTALL_DIR="/usr/local/bin"
VERSION="latest"
USER_MODE=false
SKIP_SERVICE=false

GITHUB_ORG="cortex-works"
GITHUB_REPO="cortex-works"
BINARY_NAME="cortex-remote"

# ── argument parsing ──────────────────────────────────────────────────────────
while [[ $# -gt 0 ]]; do
  case "$1" in
    --hub-host)    HUB_HOST="$2";    shift 2 ;;
    --hub-port)    HUB_PORT="$2";    shift 2 ;;
    --node-name)   NODE_NAME="$2";   shift 2 ;;
    --install-dir) INSTALL_DIR="$2"; shift 2 ;;
    --version)     VERSION="$2";     shift 2 ;;
    --user)        USER_MODE=true;   shift   ;;
    --skip-service) SKIP_SERVICE=true; shift ;;
    --help|-h)
      sed -n '3,20p' "$0"
      exit 0
      ;;
    *) die "Unknown option: $1" ;;
  esac
done

# ── OS / arch detection ───────────────────────────────────────────────────────
detect_os() {
  case "$(uname -s)" in
    Darwin) echo "macos" ;;
    Linux)  echo "linux" ;;
    *)      die "Unsupported OS: $(uname -s)" ;;
  esac
}

detect_arch() {
  case "$(uname -m)" in
    x86_64|amd64)   echo "x86_64" ;;
    aarch64|arm64)  echo "aarch64" ;;
    *)              die "Unsupported arch: $(uname -m)" ;;
  esac
}

OS="$(detect_os)"
ARCH="$(detect_arch)"

# Map to Rust target triple suffix used in release archives
case "${OS}-${ARCH}" in
  macos-aarch64)  TRIPLE="aarch64-apple-darwin" ;;
  macos-x86_64)   TRIPLE="x86_64-apple-darwin" ;;
  linux-aarch64)  TRIPLE="aarch64-unknown-linux-gnu" ;;
  linux-x86_64)   TRIPLE="x86_64-unknown-linux-gnu" ;;
  *) die "No pre-built binary for ${OS}-${ARCH}" ;;
esac

# ── pick download URL ─────────────────────────────────────────────────────────
if [[ "$VERSION" == "latest" ]]; then
  RELEASE_URL="https://github.com/${GITHUB_ORG}/${GITHUB_REPO}/releases/latest/download"
else
  RELEASE_URL="https://github.com/${GITHUB_ORG}/${GITHUB_REPO}/releases/download/${VERSION}"
fi

ARCHIVE_NAME="${BINARY_NAME}-${TRIPLE}.tar.gz"
DOWNLOAD_URL="${RELEASE_URL}/${ARCHIVE_NAME}"

# ── download ──────────────────────────────────────────────────────────────────
banner "cortex-remote fleet daemon installer"
info "Platform : ${OS} / ${ARCH} (${TRIPLE})"
info "Hub      : ${HUB_HOST}:${HUB_PORT}"
info "Node     : ${NODE_NAME}"
info "Dest     : ${INSTALL_DIR}/${BINARY_NAME}"

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

info "Downloading ${DOWNLOAD_URL} …"
if command -v curl >/dev/null 2>&1; then
  curl -fsSL --retry 3 --retry-delay 2 \
    -o "${TMP_DIR}/${ARCHIVE_NAME}" \
    "${DOWNLOAD_URL}"
elif command -v wget >/dev/null 2>&1; then
  wget -q --tries=3 --waitretry=2 \
    -O "${TMP_DIR}/${ARCHIVE_NAME}" \
    "${DOWNLOAD_URL}"
else
  die "Neither curl nor wget found. Install one and retry."
fi

tar -xzf "${TMP_DIR}/${ARCHIVE_NAME}" -C "${TMP_DIR}"
EXTRACTED_BIN="$(find "$TMP_DIR" -type f -name "${BINARY_NAME}" | head -1)"
[[ -n "$EXTRACTED_BIN" ]] || die "Binary not found in archive."

# ── install binary ────────────────────────────────────────────────────────────
mkdir -p "$INSTALL_DIR"
cp "$EXTRACTED_BIN" "${INSTALL_DIR}/${BINARY_NAME}"
chmod 755 "${INSTALL_DIR}/${BINARY_NAME}"
pass "Installed ${INSTALL_DIR}/${BINARY_NAME}"

if [[ "$SKIP_SERVICE" == "true" ]]; then
  pass "Skipping service setup (--skip-service)."
  exit 0
fi

# ── service setup ─────────────────────────────────────────────────────────────
EXEC="${INSTALL_DIR}/${BINARY_NAME}"
ARGS="--hub-host ${HUB_HOST} --hub-port ${HUB_PORT} --node-name ${NODE_NAME}"

case "$OS" in

  # ── Linux: systemd ──────────────────────────────────────────────────────────
  linux)
    if [[ "$USER_MODE" == "true" ]]; then
      UNIT_DIR="${HOME}/.config/systemd/user"
      UNIT_FILE="${UNIT_DIR}/cortex-remote.service"
      mkdir -p "$UNIT_DIR"
      cat > "$UNIT_FILE" <<EOF
[Unit]
Description=Cortex Remote Fleet Node
After=network-online.target
Wants=network-online.target

[Service]
ExecStart=${EXEC} ${ARGS}
Restart=always
RestartSec=5
StandardOutput=journal
StandardError=journal

[Install]
WantedBy=default.target
EOF
      systemctl --user daemon-reload
      systemctl --user enable  cortex-remote.service
      systemctl --user restart cortex-remote.service
      pass "User-scoped systemd unit enabled and started."
    else
      UNIT_FILE="/etc/systemd/system/cortex-remote.service"
      cat > "$UNIT_FILE" <<EOF
[Unit]
Description=Cortex Remote Fleet Node
After=network-online.target
Wants=network-online.target

[Service]
ExecStart=${EXEC} ${ARGS}
Restart=always
RestartSec=5
User=root
StandardOutput=journal
StandardError=journal

[Install]
WantedBy=multi-user.target
EOF
      systemctl daemon-reload
      systemctl enable  cortex-remote.service
      systemctl restart cortex-remote.service
      pass "System-wide systemd unit enabled and started."
    fi
    ;;

  # ── macOS: launchd ──────────────────────────────────────────────────────────
  macos)
    PLIST_LABEL="com.cortex.remote"
    if [[ "$USER_MODE" == "true" ]]; then
      AGENTS_DIR="${HOME}/Library/LaunchAgents"
      PLIST_FILE="${AGENTS_DIR}/${PLIST_LABEL}.plist"
    else
      AGENTS_DIR="/Library/LaunchDaemons"
      PLIST_FILE="${AGENTS_DIR}/${PLIST_LABEL}.plist"
    fi
    mkdir -p "$AGENTS_DIR"

    # Build <array> of arguments
    ARG_XML=""
    for arg in $ARGS; do
      ARG_XML="${ARG_XML}        <string>${arg}</string>\n"
    done

    cat > "$PLIST_FILE" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN"
  "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>${PLIST_LABEL}</string>

  <key>ProgramArguments</key>
  <array>
    <string>${EXEC}</string>
$(printf "$ARG_XML")  </array>

  <key>KeepAlive</key>
  <true/>

  <key>RunAtLoad</key>
  <true/>

  <key>StandardOutPath</key>
  <string>/tmp/cortex-remote.log</string>

  <key>StandardErrorPath</key>
  <string>/tmp/cortex-remote.err</string>
</dict>
</plist>
EOF

    # Unload silently if already running
    if [[ "$USER_MODE" == "true" ]]; then
      launchctl unload "$PLIST_FILE" 2>/dev/null || true
      launchctl load -w "$PLIST_FILE"
    else
      launchctl unload "$PLIST_FILE" 2>/dev/null || true
      launchctl load -w "$PLIST_FILE"
    fi
    pass "launchd plist installed at ${PLIST_FILE} and loaded."
    ;;
esac

banner "Installation complete"
info "Binary  : ${INSTALL_DIR}/${BINARY_NAME}"
info "Hub     : ${HUB_HOST}:${HUB_PORT}"
info "Node ID : ${NODE_NAME}"
case "$OS" in
  linux) info "Status  : systemctl status cortex-remote${USER_MODE:+ --user}" ;;
  macos) info "Logs    : tail -f /tmp/cortex-remote.log" ;;
esac
