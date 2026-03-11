#!/usr/bin/env bash
set -euo pipefail

export CARGO_TERM_COLOR=always

DRY_RUN=false
[[ "${1:-}" == "--dry-run" ]] && DRY_RUN=true

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DIST="$REPO_ROOT/dist"
WORKSPACE_CARGO="$REPO_ROOT/Cargo.toml"
CHANGELOG="$REPO_ROOT/CHANGELOG.md"

TARGETS=(
  "aarch64-apple-darwin"
  "x86_64-apple-darwin"
  "x86_64-unknown-linux-gnu"
  "x86_64-pc-windows-gnullvm"
)

BINARIES=(
  "cortex-mcp"
  "cortex-proxy"
)

pass() { printf "\033[32m%s\033[0m\n" "[ok] $*"; }
info() { printf "\033[34m%s\033[0m\n" "[info] $*"; }
warn() { printf "\033[33m%s\033[0m\n" "[warn] $*"; }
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

extract_unreleased_notes() {
  awk '
    /^## Unreleased[[:space:]]*$/ {in_unreleased=1; next}
    /^##[[:space:]]+/ {if (in_unreleased) exit}
    {if (in_unreleased) print}
  ' "$CHANGELOG" 2>/dev/null || true
}

promote_changelog() {
  local version="$1"
  local date="$2"
  local tmp
  tmp="$(mktemp)"
  awk -v ver="$version" -v dt="$date" '
    !replaced && /^## Unreleased[[:space:]]*$/ {
      print "## " ver " (" dt ")"
      replaced=1
      next
    }
    {print}
  ' "$CHANGELOG" > "$tmp"
  mv "$tmp" "$CHANGELOG"
}

repo_slug_from_origin() {
  local origin
  origin="$(git -C "$REPO_ROOT" remote get-url origin 2>/dev/null || true)"
  [[ -n "$origin" ]] || return 1
  origin="${origin%.git}"
  origin="${origin#https://github.com/}"
  origin="${origin#http://github.com/}"
  origin="${origin#git@github.com:}"
  if [[ "$origin" =~ ^[^/]+/[^/]+$ ]]; then
    printf '%s' "$origin"
    return 0
  fi
  return 1
}

build_target() {
  local target="$1"
  info "Building target $target"
  case "$target" in
    aarch64-apple-darwin|x86_64-apple-darwin)
      cargo build --release --locked --target "$target" -p cortex-mcp -p cortex-proxy
      ;;
    *)
      cargo zigbuild --release --locked --target "$target" -p cortex-mcp -p cortex-proxy
      ;;
  esac
}

package_tarball() {
  local target="$1"
  local label="$2"
  local release_dir="$REPO_ROOT/target/$target/release"
  local package_dir="$DIST/cortex-works-$VERSION-$label"

  rm -rf "$package_dir"
  mkdir -p "$package_dir"

  for binary in "${BINARIES[@]}"; do
    cp "$release_dir/$binary" "$package_dir/"
  done

  cp "$REPO_ROOT/README.md" "$REPO_ROOT/CHANGELOG.md" "$package_dir/"
  if [[ -f "$REPO_ROOT/LICENSE" ]]; then
    cp "$REPO_ROOT/LICENSE" "$package_dir/"
  fi
  printf '%s\n' "$VERSION" > "$package_dir/VERSION"

  tar -C "$package_dir" -czf "$DIST/cortex-works-$VERSION-$label.tar.gz" .
  rm -rf "$package_dir"
  pass "Packaged $label.tar.gz"
}

package_zip() {
  local target="$1"
  local label="$2"
  local release_dir="$REPO_ROOT/target/$target/release"
  local package_dir="$DIST/cortex-works-$VERSION-$label"

  rm -rf "$package_dir"
  mkdir -p "$package_dir"

  for binary in "${BINARIES[@]}"; do
    cp "$release_dir/$binary.exe" "$package_dir/"
  done

  cp "$REPO_ROOT/README.md" "$REPO_ROOT/CHANGELOG.md" "$package_dir/"
  if [[ -f "$REPO_ROOT/LICENSE" ]]; then
    cp "$REPO_ROOT/LICENSE" "$package_dir/"
  fi
  printf '%s\n' "$VERSION" > "$package_dir/VERSION"

  (cd "$package_dir" && zip -qr "$DIST/cortex-works-$VERSION-$label.zip" .)
  rm -rf "$package_dir"
  pass "Packaged $label.zip"
}

VERSION="$(extract_workspace_version)"
[[ -n "$VERSION" ]] || die "Failed to read workspace version from Cargo.toml"

TAG="v$VERSION"
RELEASE_DATE="$(date -u '+%Y-%m-%d')"

banner() {
  printf "\n\033[1;36m=== %s ===\033[0m\n" "$*"
}

banner "Cortex Works $TAG Release"
info "Repo: $REPO_ROOT"
$DRY_RUN && warn "Dry-run mode enabled: no git changes and no GitHub upload"

banner "Preflight"
for cmd in cargo cargo-zigbuild zig rustup python3 zip; do
  command -v "$cmd" >/dev/null 2>&1 || die "Missing required command: $cmd"
done
pass "Required tooling is installed"

if ! $DRY_RUN; then
  command -v gh >/dev/null 2>&1 || die "Missing required command: gh"
  gh auth status -h github.com >/dev/null 2>&1 || die "GitHub CLI is not authenticated"
fi

git -C "$REPO_ROOT" rev-parse --is-inside-work-tree >/dev/null 2>&1 || die "Not a git repository"
if [[ -n "$(git -C "$REPO_ROOT" status --porcelain)" ]]; then
  die "Working tree is dirty. Commit or stash changes before releasing."
fi

if ! grep -q '^## Unreleased[[:space:]]*$' "$CHANGELOG"; then
  die "CHANGELOG.md must contain a '## Unreleased' section"
fi

UNRELEASED_NOTES="$(extract_unreleased_notes | python3 -c 'import sys; print(sys.stdin.read().strip())')"
if [[ -z "${UNRELEASED_NOTES//[[:space:]]/}" ]]; then
  die "CHANGELOG.md '## Unreleased' section is empty"
fi

RELEASE_NOTES="$(printf '%s\n\n---\n\nCLI artifacts built on macOS with cargo-zigbuild. Desktop apps are built natively per OS; see README for Tauri prerequisites.\n' "$UNRELEASED_NOTES")"
pass "Changelog contains unreleased release notes"

REPO_SLUG=""
if ! $DRY_RUN; then
  REPO_SLUG="$(repo_slug_from_origin || true)"
  [[ -n "$REPO_SLUG" ]] || die "Could not resolve GitHub OWNER/REPO from origin"
  info "GitHub repo: $REPO_SLUG"
fi

banner "Promote changelog"
if $DRY_RUN; then
  warn "Skipping changelog promotion in dry-run mode"
else
  promote_changelog "$TAG" "$RELEASE_DATE"
  git -C "$REPO_ROOT" add CHANGELOG.md
  git -C "$REPO_ROOT" commit -m "chore: release $TAG"
  pass "Promoted and committed CHANGELOG.md"
fi

banner "Build"
cd "$REPO_ROOT"
for target in "${TARGETS[@]}"; do
  build_target "$target"
done
pass "Built cortex-mcp and cortex-proxy for all release targets"

banner "Package"
rm -rf "$DIST"
mkdir -p "$DIST"

package_tarball "aarch64-apple-darwin" "macos-arm64"
package_tarball "x86_64-apple-darwin" "macos-x64"
package_tarball "x86_64-unknown-linux-gnu" "linux-x64"
package_zip "x86_64-pc-windows-gnullvm" "windows-x64"

info "Artifacts:"
ls -lh "$DIST"

if $DRY_RUN; then
  warn "Skipping tag and GitHub release upload in dry-run mode"
  exit 0
fi

banner "Tag and upload"
git -C "$REPO_ROOT" tag -d "$TAG" 2>/dev/null && info "Deleted local tag $TAG" || true
git -C "$REPO_ROOT" push origin ":refs/tags/$TAG" 2>/dev/null && info "Deleted remote tag $TAG" || true
git -C "$REPO_ROOT" tag "$TAG"
git -C "$REPO_ROOT" push origin HEAD "$TAG"

NOTES_FILE="$(mktemp)"
printf '%s\n' "$RELEASE_NOTES" > "$NOTES_FILE"
gh release delete "$TAG" --repo "$REPO_SLUG" --yes 2>/dev/null || true
gh release create "$TAG" \
  "$DIST"/*.tar.gz \
  "$DIST"/*.zip \
  --title "Cortex Works $TAG" \
  --notes-file "$NOTES_FILE" \
  --repo "$REPO_SLUG"
rm -f "$NOTES_FILE"

pass "Release $TAG is published"