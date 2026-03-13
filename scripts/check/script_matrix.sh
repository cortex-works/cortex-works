#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

required_scripts=(
  "scripts/build/workspace.sh"
  "scripts/build/all.sh"
  "scripts/build/apps/daemon.sh"
  "scripts/build/apps/studio.sh"
  "scripts/install/apps/daemon.sh"
  "scripts/install/apps/studio.sh"
  "scripts/install/apps/all.sh"
  "scripts/release/cli.sh"
  "scripts/build_all.sh"
  "scripts/install_all_apps.sh"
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
printf '%-12s %-16s %-42s %-18s %s\n' "build" "desktop-all" "scripts/build/all.sh" "macOS/Linux/Windows" "crates + apps"
printf '%-12s %-16s %-42s %-18s %s\n' "build" "daemon-app" "scripts/build/apps/daemon.sh" "macOS/Linux/Windows" "native Tauri bundle"
printf '%-12s %-16s %-42s %-18s %s\n' "build" "studio-app" "scripts/build/apps/studio.sh" "macOS/Linux/Windows" "native Tauri bundle"
printf '%-12s %-16s %-42s %-18s %s\n' "install" "daemon-app" "scripts/install/apps/daemon.sh" "macOS/Linux/Windows" "installs native artifact"
printf '%-12s %-16s %-42s %-18s %s\n' "install" "studio-app" "scripts/install/apps/studio.sh" "macOS/Linux/Windows" "installs native artifact"
printf '%-12s %-16s %-42s %-18s %s\n' "install" "apps-all" "scripts/install/apps/all.sh" "macOS/Linux/Windows" "daemon + studio"
printf '%-12s %-16s %-42s %-18s %s\n' "release" "cli" "scripts/release/cli.sh" "macOS host" "cross-target CLI packaging"

if [[ $missing -ne 0 ]]; then
  exit 1
fi

echo "OK: script matrix files are present"