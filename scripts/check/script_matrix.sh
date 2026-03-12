#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

required_scripts=(
  "scripts/build/workspace.sh"
  "scripts/build/all.sh"
  "scripts/build/apps/daemon.sh"
  "scripts/build/apps/studio.sh"
  "scripts/build/extensions/chat.sh"
  "scripts/build/extensions/sync.sh"
  "scripts/build/extensions/all.sh"
  "scripts/install/apps/daemon.sh"
  "scripts/install/apps/studio.sh"
  "scripts/install/apps/all.sh"
  "scripts/install/extensions/all.sh"
  "scripts/release/cli.sh"
  "scripts/release/extensions/chat.sh"
  "scripts/release/extensions/sync.sh"
  "scripts/build_all.sh"
  "scripts/install_all_apps.sh"
  "scripts/install_all_extensions.sh"
  "scripts/check_script_matrix.sh"
)

missing=0
for script in "${required_scripts[@]}"; do
  if [[ ! -f "$ROOT_DIR/$script" ]]; then
    echo "missing: $script"
    missing=1
  fi
done

printf '%-12s %-16s %-42s %-18s %s\n' "category" "state" "script" "os" "notes"
printf '%-12s %-16s %-42s %-18s %s\n' "build" "workspace" "scripts/build/workspace.sh" "macOS/Linux/Windows" "Rust crates"
printf '%-12s %-16s %-42s %-18s %s\n' "build" "desktop-all" "scripts/build/all.sh" "macOS/Linux/Windows" "crates + apps + extensions"
printf '%-12s %-16s %-42s %-18s %s\n' "build" "daemon-app" "scripts/build/apps/daemon.sh" "macOS/Linux/Windows" "native Tauri bundle"
printf '%-12s %-16s %-42s %-18s %s\n' "build" "studio-app" "scripts/build/apps/studio.sh" "macOS/Linux/Windows" "native Tauri bundle"
printf '%-12s %-16s %-42s %-18s %s\n' "build" "extensions" "scripts/build/extensions/all.sh" "macOS/Linux/Windows" "build VSIX only"
printf '%-12s %-16s %-42s %-18s %s\n' "install" "daemon-app" "scripts/install/apps/daemon.sh" "macOS/Linux/Windows" "installs native artifact"
printf '%-12s %-16s %-42s %-18s %s\n' "install" "studio-app" "scripts/install/apps/studio.sh" "macOS/Linux/Windows" "installs native artifact"
printf '%-12s %-16s %-42s %-18s %s\n' "install" "apps-all" "scripts/install/apps/all.sh" "macOS/Linux/Windows" "daemon + studio"
printf '%-12s %-16s %-42s %-18s %s\n' "install" "extensions-all" "scripts/install/extensions/all.sh" "macOS/Linux/Windows" "installs both VSIXs into detected IDEs"
printf '%-12s %-16s %-42s %-18s %s\n' "release" "cli" "scripts/release/cli.sh" "macOS host" "cross-target CLI packaging"
printf '%-12s %-16s %-42s %-18s %s\n' "release" "chat-ext" "scripts/release/extensions/chat.sh" "macOS/Linux/Windows" "local VSIX release helper"
printf '%-12s %-16s %-42s %-18s %s\n' "release" "sync-ext" "scripts/release/extensions/sync.sh" "macOS/Linux/Windows" "GitHub release helper"

if [[ $missing -ne 0 ]]; then
  exit 1
fi

echo "OK: script matrix files are present"