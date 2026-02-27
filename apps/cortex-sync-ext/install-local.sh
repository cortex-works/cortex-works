#!/usr/bin/env bash
# =============================================================================
# install-local.sh — Build & install the extension into any local VS Code-
#                    compatible IDE (VS Code, VSCodium, Cursor, Windsurf, …)
# =============================================================================
# Usage:
#   ./install-local.sh                 # build + install into all detected IDEs
#   ./install-local.sh --build-only    # only produce .vsix, don't install
#   ./install-local.sh --list          # list detected IDEs and exit
# =============================================================================
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")" && pwd)"
cd "$REPO_ROOT"

BUILD_ONLY=false
LIST_ONLY=false
[[ "${1:-}" == "--build-only" ]] && BUILD_ONLY=true
[[ "${1:-}" == "--list"       ]] && LIST_ONLY=true

# ── Colour helpers ────────────────────────────────────────────────────────────
pass()   { printf "\033[32m✅  %s\033[0m\n"  "$*"; }
info()   { printf "\033[34m──  %s\033[0m\n"  "$*"; }
warn()   { printf "\033[33m⚠️   %s\033[0m\n"  "$*"; }
banner() { printf "\n\033[1;36m=== %s ===\033[0m\n" "$*"; }
die()    { printf "\033[31m❌  %s\033[0m\n"  "$*" >&2; exit 1; }

APP_NAME="cortex-sync-extension"
VERSION="$(node -p "require('./package.json').version")"
VSIX_FILE="${APP_NAME}-${VERSION}.vsix"

# ── Detect IDE CLI commands ───────────────────────────────────────────────────
# Maps "human label" → "CLI binary"
declare -A IDE_MAP=(
  ["VS Code"]="code"
  ["VS Code Insiders"]="code-insiders"
  ["VSCodium"]="codium"
  ["Cursor"]="cursor"
  ["Windsurf"]="windsurf"
  ["Gitpod (openvscode-server)"]="openvscode-server"
)

# Also check common macOS app bundle paths for IDEs whose CLI might not be in PATH
declare -A IDE_APP_PATHS=(
  ["VS Code"]="/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code"
  ["VS Code Insiders"]="/Applications/Visual Studio Code - Insiders.app/Contents/Resources/app/bin/code"
  ["VSCodium"]="/Applications/VSCodium.app/Contents/Resources/app/bin/codium"
  ["Cursor"]="/Applications/Cursor.app/Contents/Resources/app/bin/cursor"
  ["Windsurf"]="/Applications/Windsurf.app/Contents/Resources/app/bin/windsurf"
)

detect_ides() {
  local -a found=()

  for label in "${!IDE_MAP[@]}"; do
    local cmd="${IDE_MAP[$label]}"
    if command -v "$cmd" &>/dev/null; then
      found+=("$label|$cmd")
    fi
  done

  # Fall back to app bundle paths
  for label in "${!IDE_APP_PATHS[@]}"; do
    local app_bin="${IDE_APP_PATHS[$label]}"
    if [[ -x "$app_bin" ]]; then
      # Only add if not already found via PATH
      local already=false
      for entry in "${found[@]:-}"; do
        [[ "$entry" == "$label|"* ]] && already=true && break
      done
      $already || found+=("$label|$app_bin")
    fi
  done

  printf '%s\n' "${found[@]:-}"
}

# ── Resolve vsce binary ───────────────────────────────────────────────────────
# After npm install the local devDep is always at node_modules/.bin/vsce
resolve_vsce() {
  if command -v vsce &>/dev/null; then
    echo "vsce"
  elif [[ -x "./node_modules/.bin/vsce" ]]; then
    echo "./node_modules/.bin/vsce"
  else
    warn "vsce not found. Installing @vscode/vsce locally…"
    npm install --save-dev @vscode/vsce >/dev/null 2>&1
    if [[ -x "./node_modules/.bin/vsce" ]]; then
      echo "./node_modules/.bin/vsce"
    else
      die "Could not install vsce. Run: npm install -g @vscode/vsce"
    fi
  fi
}

# ════════════════════════════════════════════════════════════════════════════ #
banner "cortex-sync Bridge  v${VERSION} — Local Installer"

# ── List mode ─────────────────────────────────────────────────────────────────
if $LIST_ONLY; then
  banner "Detected VS Code-compatible IDEs"
  mapfile -t IDES < <(detect_ides)
  if [[ ${#IDES[@]} -eq 0 ]]; then
    warn "No compatible IDE found in PATH or /Applications."
  else
    for entry in "${IDES[@]}"; do
      label="${entry%%|*}"; cmd="${entry##*|}"
      printf "  %-30s  %s\n" "$label" "$cmd"
    done
  fi
  exit 0
fi

# ── Build ─────────────────────────────────────────────────────────────────────
banner "Step 1 — Install npm dependencies"
npm install

banner "Step 2 — Package extension → ${VSIX_FILE}"
VSCE="$(resolve_vsce)"

VSCE_FLAGS=(--allow-missing-repository --allow-star-activation --out "$VSIX_FILE")
"$VSCE" package "${VSCE_FLAGS[@]}"

pass "Built: ${VSIX_FILE}  ($(du -sh "$VSIX_FILE" | cut -f1))"

if $BUILD_ONLY; then
  info "Build-only mode — skipping installation."
  exit 0
fi

# ── Install ───────────────────────────────────────────────────────────────────
banner "Step 3 — Install into detected IDEs"
mapfile -t IDES < <(detect_ides)

if [[ ${#IDES[@]} -eq 0 ]]; then
  warn "No VS Code-compatible IDE detected."
  warn "Install manually with:"
  warn "  code --install-extension ${VSIX_FILE}"
  warn "  cursor --install-extension ${VSIX_FILE}"
  warn "  codium --install-extension ${VSIX_FILE}"
  exit 1
fi

INSTALL_COUNT=0
for entry in "${IDES[@]}"; do
  label="${entry%%|*}"; cmd="${entry##*|}"
  info "Installing into ${label} (${cmd})…"
  if "$cmd" --install-extension "$VSIX_FILE" 2>&1; then
    pass "${label} — done"
    (( INSTALL_COUNT++ )) || true
  else
    warn "${label} — install failed (extension may already be loaded)"
  fi
done

banner "Summary"
pass "Installed into ${INSTALL_COUNT} of ${#IDES[@]} IDE(s)"
info "VSIX kept at: ${REPO_ROOT}/${VSIX_FILE}"
info "Restart/reload your IDE to activate the extension."
