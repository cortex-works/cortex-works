#!/usr/bin/env bash
# =============================================================================
# release.sh — Bump patch version + build + install cortex-chat extension
# =============================================================================
# Usage:
#   ./release.sh              # bump patch (1.0.18 → 1.0.19), build, install all IDEs
#   ./release.sh --minor      # bump minor (1.0.18 → 1.1.0)
#   ./release.sh --major      # bump major (1.0.18 → 2.0.0)
#   ./release.sh --build-only # bump patch + build .vsix, skip install
#   ./release.sh --no-bump    # keep version, build + install (re-release same ver)
# =============================================================================
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")" && pwd)"
cd "$REPO_ROOT"

# ── Colour helpers ─────────────────────────────────────────────────────────────
pass()   { printf "\033[32m✅  %s\033[0m\n"  "$*"; }
info()   { printf "\033[34m──  %s\033[0m\n"  "$*"; }
warn()   { printf "\033[33m⚠️   %s\033[0m\n"  "$*"; }
banner() { printf "\n\033[1;36m=== %s ===\033[0m\n" "$*"; }
die()    { printf "\033[31m❌  %s\033[0m\n"  "$*" >&2; exit 1; }

# ── Parse flags ───────────────────────────────────────────────────────────────
BUMP="patch"
BUILD_ONLY=false

for arg in "$@"; do
  case "$arg" in
    --major)      BUMP="major" ;;
    --minor)      BUMP="minor" ;;
    --patch)      BUMP="patch" ;;
    --build-only) BUILD_ONLY=true ;;
    --no-bump)    BUMP="none" ;;
    *) die "Unknown flag: $arg. Use --major | --minor | --patch | --build-only | --no-bump" ;;
  esac
done

# ── Bump version in package.json ──────────────────────────────────────────────
bump_version() {
  local current; current="$(node -p "require('./package.json').version")"

  if [[ "$1" == "none" ]]; then
    echo "$current"
    return
  fi

  node - <<'NODE' "$1" "$current"
const fs = require('fs');

const bump = process.argv[2];
const current = process.argv[3];
const match = current.match(/^(\d+)\.(\d+)\.(\d+)(-.+)?$/);

if (!match) {
  console.error(`Unsupported version format: ${current}`);
  process.exit(1);
}

let major = Number(match[1]);
let minor = Number(match[2]);
let patch = Number(match[3]);
const suffix = match[4] || '';

switch (bump) {
  case 'major':
    major += 1;
    minor = 0;
    patch = 0;
    break;
  case 'minor':
    minor += 1;
    patch = 0;
    break;
  case 'patch':
    patch += 1;
    break;
  default:
    console.error(`Unsupported bump type: ${bump}`);
    process.exit(1);
}

const newVersion = `${major}.${minor}.${patch}${suffix}`;
const pkg = JSON.parse(fs.readFileSync('package.json', 'utf8'));
pkg.version = newVersion;
fs.writeFileSync('package.json', JSON.stringify(pkg, null, 4) + '\n');
process.stdout.write(newVersion);
NODE
}

banner "Cortex Chat Extension — Release Script"

if [[ "$BUMP" == "none" ]]; then
  VERSION="$(node -p "require('./package.json').version")"
  info "Keeping version at ${VERSION}"
else
  OLD_VER="$(node -p "require('./package.json').version")"
  VERSION="$(bump_version "$BUMP")"
  pass "Version bumped: ${OLD_VER} → ${VERSION}"
fi

VSIX_FILE="cortex-chat-${VERSION}.vsix"

# ── Install deps ──────────────────────────────────────────────────────────────
banner "Step 1 — npm install"
npm install

# ── Resolve vsce ──────────────────────────────────────────────────────────────
resolve_vsce() {
  if command -v vsce &>/dev/null; then
    echo "vsce"
  elif [[ -x "./node_modules/.bin/vsce" ]]; then
    echo "./node_modules/.bin/vsce"
  else
    warn "vsce not found — installing @vscode/vsce locally..."
    npm install --save-dev @vscode/vsce >/dev/null 2>&1
    [[ -x "./node_modules/.bin/vsce" ]] || die "Could not install vsce. Run: npm install -g @vscode/vsce"
    echo "./node_modules/.bin/vsce"
  fi
}

# ── Package ───────────────────────────────────────────────────────────────────
banner "Step 2 — Package → ${VSIX_FILE}"
VSCE="$(resolve_vsce)"
"$VSCE" package --allow-missing-repository --allow-star-activation --out "$VSIX_FILE"
pass "Built: ${VSIX_FILE}  ($(du -sh "$VSIX_FILE" | cut -f1))"

if $BUILD_ONLY; then
  info "Build-only mode — skipping install."
  info "VSIX: ${REPO_ROOT}/${VSIX_FILE}"
  exit 0
fi

# ── Detect IDEs ───────────────────────────────────────────────────────────────
declare -A IDE_MAP=(
  ["VS Code"]="code"
  ["VS Code Insiders"]="code-insiders"
  ["VSCodium"]="codium"
  ["Cursor"]="cursor"
  ["Windsurf"]="windsurf"
  ["Gitpod (openvscode-server)"]="openvscode-server"
)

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
    command -v "$cmd" &>/dev/null && found+=("$label|$cmd")
  done
  for label in "${!IDE_APP_PATHS[@]}"; do
    local app_bin="${IDE_APP_PATHS[$label]}"
    if [[ -x "$app_bin" ]]; then
      local already=false
      for entry in "${found[@]:-}"; do [[ "$entry" == "$label|"* ]] && already=true && break; done
      $already || found+=("$label|$app_bin")
    fi
  done
  printf '%s\n' "${found[@]:-}"
}

# ── Install ───────────────────────────────────────────────────────────────────
banner "Step 3 — Install into IDEs"
mapfile -t IDES < <(detect_ides)

if [[ ${#IDES[@]} -eq 0 ]]; then
  warn "No IDE detected. Install manually:"
  warn "  code --install-extension ${VSIX_FILE}"
  exit 1
fi

INSTALL_COUNT=0
for entry in "${IDES[@]}"; do
  label="${entry%%|*}"; cmd="${entry##*|}"
  info "Installing into ${label} (${cmd})..."
  if "$cmd" --install-extension "$VSIX_FILE" 2>&1; then
    pass "${label} — done"
    (( INSTALL_COUNT++ )) || true
  else
    warn "${label} — install failed (may already be loaded from disk)"
  fi
done

banner "Done"
pass "v${VERSION} installed into ${INSTALL_COUNT}/${#IDES[@]} IDE(s)"
info "VSIX kept at: ${REPO_ROOT}/${VSIX_FILE}"
info "Reload your IDE window (Ctrl+Shift+P → 'Reload Window') to activate."
