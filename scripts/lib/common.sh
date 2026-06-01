#!/usr/bin/env bash

if [[ -z "${ROOT_DIR:-}" ]]; then
  ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
fi

cortex_pass() { printf "\033[32m%s\033[0m\n" "[ok] $*"; }
cortex_info() { printf "\033[34m%s\033[0m\n" "[info] $*"; }
cortex_warn() { printf "\033[33m%s\033[0m\n" "[warn] $*"; }
cortex_die() { printf "\033[31m%s\033[0m\n" "[error] $*" >&2; exit 1; }
cortex_banner() { printf "\n\033[1;36m=== %s ===\033[0m\n" "$*"; }

cortex_detect_platform() {
  case "${OSTYPE:-$(uname | tr '[:upper:]' '[:lower:]')}" in
    darwin*) echo "macos" ;;
    msys*|cygwin*|win32*) echo "windows" ;;
    linux*|linux-gnu*) echo "linux" ;;
    *)
      case "$(uname -s 2>/dev/null | tr '[:upper:]' '[:lower:]')" in
        darwin) echo "macos" ;;
        mingw*|msys*|cygwin*) echo "windows" ;;
        linux) echo "linux" ;;
        *) echo "unknown" ;;
      esac
      ;;
  esac
}

cortex_home_dir() {
  if [[ -n "${HOME:-}" ]]; then
    printf '%s\n' "$HOME"
  elif [[ -n "${USERPROFILE:-}" ]]; then
    printf '%s\n' "$USERPROFILE"
  else
    printf '%s\n' "$(cd ~ && pwd)"
  fi
}

cortex_windows_path() {
  local path="$1"
  if command -v cygpath >/dev/null 2>&1; then
    cygpath -w "$path"
  else
    printf '%s\n' "$path"
  fi
}

cortex_run_with_sudo() {
  if [[ ${EUID:-$(id -u)} -eq 0 ]]; then
    "$@"
  elif command -v sudo >/dev/null 2>&1; then
    sudo "$@"
  else
    cortex_die "This install step requires elevated privileges: $*"
  fi
}

cortex_ensure_tauri_cli() {
  if command -v cargo-tauri >/dev/null 2>&1; then
    return 0
  fi

  cortex_info "Installing missing Tauri CLI with cargo"
  cargo install tauri-cli --locked
}

cortex_ensure_node_toolchain() {
  if command -v node >/dev/null 2>&1 && command -v npm >/dev/null 2>&1; then
    return 0
  fi

  local platform
  platform="$(cortex_detect_platform)"

  case "$platform" in
    linux)
      if command -v apt-get >/dev/null 2>&1; then
        cortex_info "Installing Node.js and npm with apt"
        cortex_run_with_sudo apt-get update
        cortex_run_with_sudo apt-get install -y nodejs npm
        return 0
      fi
      ;;
    macos)
      if command -v brew >/dev/null 2>&1; then
        cortex_info "Installing Node.js with Homebrew"
        brew install node
        return 0
      fi
      ;;
  esac

  cortex_die "Missing required command: node/npm. Install Node.js and npm before building this target."
}

cortex_rollup_native_package() {
  local platform arch package
  platform="$(cortex_detect_platform)"
  arch="$(uname -m 2>/dev/null || echo unknown)"

  case "$platform:$arch" in
    linux:x86_64|linux:amd64)
      package="@rollup/rollup-linux-x64-gnu"
      ;;
    linux:aarch64|linux:arm64)
      package="@rollup/rollup-linux-arm64-gnu"
      ;;
    macos:arm64|macos:aarch64)
      package="@rollup/rollup-darwin-arm64"
      ;;
    macos:x86_64|macos:amd64)
      package="@rollup/rollup-darwin-x64"
      ;;
    *)
      return 1
      ;;
  esac

  printf '%s\n' "$package"
}

cortex_ensure_rollup_native() {
  local project_dir="$1"
  local package version package_dir

  package="$(cortex_rollup_native_package)" || return 0
  package_dir="$project_dir/node_modules/$package"

  if [[ -d "$package_dir" ]]; then
    return 0
  fi

  if [[ ! -f "$project_dir/node_modules/rollup/package.json" ]]; then
    cortex_die "Rollup is not installed in $project_dir/node_modules"
  fi

  version="$(node -p "require('$project_dir/node_modules/rollup/package.json').optionalDependencies['$package']" 2>/dev/null || true)"
  if [[ -z "$version" ]]; then
    cortex_die "Could not resolve the optional Rollup package version for $package"
  fi

  cortex_info "Installing missing Rollup native package: $package@$version"
  (cd "$project_dir" && npm install --no-save --include=optional "$package@$version")
}

cortex_linux_tauri_dev_packages() {
  local webkit_package

  if apt-cache show libwebkit2gtk-4.1-dev >/dev/null 2>&1; then
    webkit_package="libwebkit2gtk-4.1-dev"
  else
    webkit_package="libwebkit2gtk-4.0-dev"
  fi

  printf '%s\n' \
    build-essential \
    curl \
    wget \
    file \
    libssl-dev \
    libglib2.0-dev \
    libgtk-3-dev \
    libayatana-appindicator3-dev \
    librsvg2-dev \
    pkg-config \
    "$webkit_package"
}

cortex_ensure_linux_tauri_deps() {
  if [[ "$(cortex_detect_platform)" != "linux" ]]; then
    return 0
  fi

  if pkg-config --exists glib-2.0 && (pkg-config --exists webkit2gtk-4.1 || pkg-config --exists webkit2gtk-4.0); then
    return 0
  fi

  local packages=()
  mapfile -t packages < <(cortex_linux_tauri_dev_packages)
  cortex_info "Installing Linux desktop build dependencies"
  cortex_run_with_sudo apt-get update
  cortex_run_with_sudo apt-get install -y "${packages[@]}"
}

cortex_host_target_triple() {
  rustc -vV 2>/dev/null | sed -n 's/^host: //p' | head -n 1
}

cortex_prepare_tauri_sidecar() {
  local source_bin="$1"
  local sidecar_dir="$2"
  local sidecar_name="$3"
  local target_triple suffix dest

  target_triple="$(cortex_host_target_triple)"
  [[ -n "$target_triple" ]] || cortex_die "Could not determine Rust host target triple"

  suffix=""
  case "$source_bin" in
    *.exe) suffix=".exe" ;;
  esac

  mkdir -p "$sidecar_dir"
  dest="$sidecar_dir/$sidecar_name-$target_triple$suffix"
  cp "$source_bin" "$dest"
  chmod +x "$dest"
  cortex_info "Prepared Tauri sidecar: $dest"
}

cortex_app_bundle_name() {
  case "$1" in
    daemon) echo "CortexDaemon.app" ;;
    studio) echo "cortex-studio.app" ;;
    chat-app) echo "CortexChatApp.app" ;;
    *) cortex_die "Unknown desktop app target: $1" ;;
  esac
}

cortex_app_build_script() {
  case "$1" in
    daemon) echo "$ROOT_DIR/scripts/build/apps/daemon.sh" ;;
    studio) echo "$ROOT_DIR/scripts/build/apps/studio.sh" ;;
    chat-app) echo "$ROOT_DIR/scripts/build/apps/chat-app.sh" ;;
    *) cortex_die "Unknown desktop app target: $1" ;;
  esac
}

cortex_app_bundle_roots() {
  case "$1" in
    daemon)
      printf '%s\n' \
        "$ROOT_DIR/target/release/bundle" \
        "$ROOT_DIR/apps/cortex-daemon/target/release/bundle"
      ;;
    studio)
      printf '%s\n' \
        "$ROOT_DIR/target/release/bundle" \
        "$ROOT_DIR/apps/cortex-studio/src-tauri/target/release/bundle"
      ;;
    chat-app)
      printf '%s\n' \
        "$ROOT_DIR/target/release/bundle" \
        "$ROOT_DIR/apps/cortex-chat-app/src-tauri/target/release/bundle"
      ;;
    *) cortex_die "Unknown desktop app target: $1" ;;
  esac
}

cortex_find_bundle_root() {
  local target="$1"
  local candidate
  while IFS= read -r candidate; do
    if [[ -d "$candidate" ]]; then
      printf '%s\n' "$candidate"
      return 0
    fi
  done < <(cortex_app_bundle_roots "$target")
  return 1
}

cortex_find_installer() {
  local target="$1"
  local platform="$2"
  local bundle_root
  bundle_root="$(cortex_find_bundle_root "$target" || true)"
  [[ -n "$bundle_root" ]] || return 1

  case "$platform" in
    macos)
      local app_name
      app_name="$(cortex_app_bundle_name "$target")"
      if [[ -d "$bundle_root/macos/$app_name" ]]; then
        printf '%s\n' "$bundle_root/macos/$app_name"
        return 0
      fi
      ;;
    windows)
      local installer
      installer="$(find "$bundle_root" -maxdepth 2 -type f -name '*.msi' | sort | head -n 1)"
      if [[ -n "$installer" ]]; then
        printf '%s\n' "$installer"
        return 0
      fi
      installer="$(find "$bundle_root" -maxdepth 2 -type f -name '*.exe' | sort | head -n 1)"
      if [[ -n "$installer" ]]; then
        printf '%s\n' "$installer"
        return 0
      fi
      ;;
    linux)
      local installer
      for pattern in '*.deb' '*.rpm' '*.AppImage'; do
        installer="$(find "$bundle_root" -maxdepth 2 -type f -name "$pattern" | sort | head -n 1)"
        if [[ -n "$installer" ]]; then
          printf '%s\n' "$installer"
          return 0
        fi
      done
      ;;
  esac

  return 1
}

validate_macos_app_path() {
  local app_path="$1"
  [[ "$app_path" == /Applications/*.app ]]
}

install_macos_app_bundle() {
  local source_app="$1"
  local dest_app="$2"
  local incoming_app="${dest_app%.app}.incoming.$$.app"
  local backup_app="${dest_app%.app}.backup.$$.app"

  validate_macos_app_path "$dest_app" || cortex_die "Refusing to install to unsafe path: $dest_app"

  cleanup_failed_install() {
    rm -rf "$incoming_app"
    if [[ -d "$backup_app" && ! -d "$dest_app" ]]; then
      mv "$backup_app" "$dest_app"
    fi
  }

  trap cleanup_failed_install EXIT
  rm -rf "$incoming_app"
  cp -R "$source_app" "$incoming_app"

  if [[ -d "$dest_app" ]]; then
    mv "$dest_app" "$backup_app"
  fi

  mv "$incoming_app" "$dest_app"
  rm -rf "$backup_app"
  trap - EXIT
}

cortex_install_runtime_bins() {
  local platform="$1"
  local suffix=""
  if [[ "$platform" == "windows" ]]; then
    suffix=".exe"
  fi

  local mcp_bin="$ROOT_DIR/target/release/cortex-mcp$suffix"

  if [[ ! -f "$mcp_bin" ]]; then
    cortex_info "Building cortex-mcp runtime binary..."
    (cd "$ROOT_DIR" && cargo build --release -p cortex-mcp)
  fi

  local bin_dir
  bin_dir="$(cortex_home_dir)/.cortex/bin"
  mkdir -p "$bin_dir"

  cp "$mcp_bin" "$bin_dir/$(basename "$mcp_bin")"
  cortex_pass "Installed runtime binary to $bin_dir"

  if [[ "$platform" == "macos" ]]; then
    codesign -s - --force "$bin_dir/$(basename "$mcp_bin")" >/dev/null 2>&1 || true
  fi
}

cortex_install_desktop_app() {
  local target="$1"
  local platform
  platform="$(cortex_detect_platform)"
  [[ "$platform" != "unknown" ]] || cortex_die "Unsupported platform: ${OSTYPE:-unknown}"

  local installer
  installer="$(cortex_find_installer "$target" "$platform" || true)"
  if [[ -z "$installer" ]]; then
    cortex_info "No installer found for $target on $platform — building first"
    "$(cortex_app_build_script "$target")"
    installer="$(cortex_find_installer "$target" "$platform" || true)"
  fi
  [[ -n "$installer" ]] || cortex_die "Build finished but no installable artifact was found for $target on $platform"

  if [[ "$target" == "daemon" ]]; then
    cortex_install_runtime_bins "$platform"
  fi

  case "$platform" in
    macos)
      local dest_app="/Applications/$(cortex_app_bundle_name "$target")"
      install_macos_app_bundle "$installer" "$dest_app"
      xattr -dr com.apple.quarantine "$dest_app" >/dev/null 2>&1 || true
      open "$dest_app"
      cortex_pass "Installed $dest_app"
      ;;
    windows)
      local win_installer
      win_installer="$(cortex_windows_path "$installer")"
      if [[ "$installer" == *.msi ]]; then
        MSYS2_ARG_CONV_EXCL='*' msiexec.exe /i "$win_installer" /passive /norestart
      else
        cmd.exe /c start "" /wait "$win_installer"
      fi
      cortex_pass "Started Windows installer: $win_installer"
      ;;
    linux)
      case "$installer" in
        *.deb)
          if command -v apt >/dev/null 2>&1; then
            cortex_run_with_sudo apt install -y "$installer"
          else
            cortex_run_with_sudo dpkg -i "$installer"
          fi
          ;;
        *.rpm)
          cortex_run_with_sudo rpm -Uvh "$installer"
          ;;
        *.AppImage)
          local local_bin
          local_bin="$(cortex_home_dir)/.local/bin"
          mkdir -p "$local_bin"
          local appimage_name
          appimage_name="$(basename "$installer")"
          cp "$installer" "$local_bin/$appimage_name"
          chmod +x "$local_bin/$appimage_name"
          cortex_pass "Installed AppImage to $local_bin/$appimage_name"
          ;;
        *)
          cortex_die "Unsupported Linux installer artifact: $installer"
          ;;
      esac
      ;;
  esac
}