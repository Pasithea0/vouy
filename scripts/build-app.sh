#!/usr/bin/env bash
# Builds the Vouy desktop app for macOS, Linux or Windows, and installs it when asked.
# Usage: scripts/build-app.sh <mac|linux|windows> [--install]
set -euo pipefail

ZIG_VERSION="0.17.1"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP="$ROOT/app"
DIST="$APP/dist"
TARGET="${1:-}"
INSTALL="no"
[ "${2:-}" = "--install" ] && INSTALL="yes"

say() { printf '\n\033[1m%s\033[0m\n' "$*"; }
info() { printf '  %s\n' "$*"; }
fail() { printf '\n\033[31mError:\033[0m %s\n' "$*" >&2; exit 1; }

case "$TARGET" in
  mac|linux|windows) ;;
  *) fail "Pick a target: mac, linux or windows. Example: bun run build:linux" ;;
esac

HOST="$(uname -s)"
ARCH="$(uname -m)"
case "$ARCH" in arm64) ARCH="aarch64" ;; esac

SUDO=""
if [ "$(id -u)" != "0" ] && command -v sudo >/dev/null 2>&1; then SUDO="sudo"; fi

PKG=""
DISTRO="unknown"
if [ "$HOST" = "Linux" ] && [ -r /etc/os-release ]; then
  . /etc/os-release
  DISTRO="${PRETTY_NAME:-$ID}"
  LIKE=" ${ID:-} ${ID_LIKE:-} "
  case "$LIKE" in
    *" fedora "*|*" rhel "*|*" centos "*) PKG="dnf" ;;
    *" debian "*|*" ubuntu "*) PKG="apt" ;;
    *" arch "*) PKG="pacman" ;;
    *" suse "*|*" opensuse "*) PKG="zypper" ;;
  esac
fi

pkg_install() {
  [ $# -eq 0 ] && return 0
  info "Installing system packages: $*"
  case "$PKG" in
    apt) $SUDO apt-get update -y && $SUDO apt-get install -y "$@" ;;
    dnf) $SUDO dnf install -y "$@" ;;
    pacman) $SUDO pacman -S --needed --noconfirm "$@" ;;
    zypper) $SUDO zypper --non-interactive install "$@" ;;
    *) fail "Unknown Linux distro ($DISTRO). Install these yourself: $*" ;;
  esac
}

linux_deps() {
  say "Checking Linux packages for $DISTRO"
  case "$PKG" in
    apt) pkg_install build-essential clang cmake pkg-config curl xz-utils file libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libvulkan-dev libx11-xcb-dev libxcb1-dev libfontconfig1-dev libfreetype6-dev libssl-dev libasound2-dev libfuse2t64 || pkg_install libfuse2 ;;
    dnf) pkg_install gcc gcc-c++ clang cmake pkgconf-pkg-config curl xz file libxkbcommon-devel libxkbcommon-x11-devel wayland-devel vulkan-loader-devel libxcb-devel fontconfig-devel freetype-devel openssl-devel alsa-lib-devel fuse fuse-libs ;;
    pacman) pkg_install base-devel clang cmake pkgconf curl xz file libxkbcommon libxkbcommon-x11 wayland vulkan-icd-loader libxcb fontconfig freetype2 openssl alsa-lib fuse2 ;;
    zypper) pkg_install gcc gcc-c++ clang cmake pkg-config curl xz file libxkbcommon-devel libxkbcommon-x11-devel wayland-devel vulkan-devel libxcb-devel fontconfig-devel freetype2-devel libopenssl-devel alsa-devel fuse ;;
    *) info "Unknown distro, skipping package install" ;;
  esac
}

windows_cross_deps() {
  say "Checking the Windows cross compiler"
  case "$PKG" in
    apt) pkg_install mingw-w64 nsis ;;
    dnf) pkg_install mingw64-gcc mingw64-winpthreads-static mingw32-nsis ;;
    pacman) pkg_install mingw-w64-gcc nsis ;;
    zypper) pkg_install mingw64-cross-gcc nsis ;;
  esac
}

ensure_zig() {
  if command -v zig >/dev/null 2>&1 && zig version | grep -q "^0\.17\."; then
    info "Zig $(zig version) found"
    return
  fi
  local os
  case "$HOST" in Linux) os="linux" ;; Darwin) os="macos" ;; MINGW*|MSYS*|CYGWIN*) os="windows" ;; esac
  local dir="$HOME/.local/zig-$ZIG_VERSION"
  if [ ! -x "$dir/zig" ] && [ ! -x "$dir/zig.exe" ]; then
    say "Installing Zig $ZIG_VERSION to $dir"
    local name="zig-$ARCH-$os-$ZIG_VERSION"
    local ext="tar.xz"
    [ "$os" = "windows" ] && ext="zip"
    local tmp
    tmp="$(mktemp -d)"
    curl -fL --progress-bar -o "$tmp/zig.$ext" "https://ziglang.org/download/$ZIG_VERSION/$name.$ext" || fail "Could not download Zig $ZIG_VERSION"
    mkdir -p "$dir"
    if [ "$ext" = "zip" ]; then unzip -q "$tmp/zig.$ext" -d "$tmp"; else tar -xf "$tmp/zig.$ext" -C "$tmp"; fi
    cp -R "$tmp/$name/." "$dir/"
    rm -rf "$tmp"
  fi
  export PATH="$dir:$PATH"
  info "Zig $(zig version) ready. To keep it, add to your shell profile: export PATH=\"$dir:\$PATH\""
}

# gpui compiles Metal shaders through `xcrun metal`, and that tool lives in Xcode, not in the
# Command Line Tools. Without it the Rust build dies inside gpui's build script, which says nothing
# about Xcode — so say it here, before an hour of building.
ensure_xcode() {
  command -v xcrun >/dev/null 2>&1 || fail "xcrun is missing. Install Xcode and run: sudo xcode-select -s /Applications/Xcode.app/Contents/Developer"
  if ! xcrun --find metal >/dev/null 2>&1; then
    fail "The Metal compiler is missing, and gpui needs it to build its shaders. Install Xcode (the whole app, not just the Command Line Tools), then run: sudo xcode-select -s /Applications/Xcode.app/Contents/Developer && sudo xcodebuild -license accept"
  fi
  info "Metal compiler: $(xcrun --find metal)"
}

ensure_rust() {
  [ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
  if command -v cargo >/dev/null 2>&1; then
    info "Rust $(rustc --version | cut -d' ' -f2) found"
    return
  fi
  say "Installing Rust with rustup"
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
  . "$HOME/.cargo/env"
}

build_linux() {
  [ "$HOST" = "Linux" ] || fail "Build the Linux version on a Linux machine"
  linux_deps
  ensure_zig
  ensure_rust
  say "Building Vouy for Linux ($ARCH)"
  (cd "$APP" && cargo build --release)
  say "Packing the AppImage"
  local d
  d="$(mktemp -d)/AppDir"
  mkdir -p "$d/usr/bin" "$d/usr/share/icons/hicolor/512x512/apps"
  cp "$APP/target/release/vouy-app" "$d/usr/bin/vouy"
  mkdir -p "$d/usr/share/doc/vouy"
  cp "$ROOT/LICENSE" "$ROOT"/LICENSES/*.txt "$APP"/assets/licenses/*.txt "$d/usr/share/doc/vouy/"
  node "$ROOT/scripts/check-release.mjs" "$d"
  cp "$APP/assets/icon/vouy-full.png" "$d/vouy.png"
  cp "$APP/assets/icon/vouy-full.png" "$d/usr/share/icons/hicolor/512x512/apps/vouy.png"
  printf '[Desktop Entry]\nType=Application\nName=Vouy\nExec=vouy\nIcon=vouy\nCategories=Development;\nTerminal=false\nStartupWMClass=uy.vo.app\n' > "$d/uy.vo.app.desktop"
  printf '#!/bin/sh\nHERE="$(dirname "$(readlink -f "$0")")"\nif [ "$#" -eq 0 ] || { [ "$#" -eq 1 ] && [ -z "$1" ]; }; then\n  exec "$HERE/usr/bin/vouy" --gui\nfi\nexec "$HERE/usr/bin/vouy" "$@"\n' > "$d/AppRun"
  chmod +x "$d/AppRun"
  local tool="$HOME/.local/bin/appimagetool"
  if [ ! -x "$tool" ]; then
    info "Downloading appimagetool to $tool"
    mkdir -p "$HOME/.local/bin"
    curl -fL --progress-bar -o "$tool" "https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-$ARCH.AppImage"
    chmod +x "$tool"
  fi
  mkdir -p "$DIST"
  local out="$DIST/Vouy-$ARCH.AppImage"
  ARCH="$ARCH" APPIMAGE_EXTRACT_AND_RUN=1 "$tool" "$d" "$out" >/dev/null
  say "Done"
  info "AppImage: $out"
  info "Run it:   $out"
  if [ "$INSTALL" = "yes" ]; then
    mkdir -p "$HOME/Applications" "$HOME/.local/share/applications" "$HOME/.local/share/icons/hicolor/512x512/apps"
    cp "$out" "$HOME/Applications/Vouy.AppImage"
    chmod +x "$HOME/Applications/Vouy.AppImage"
    cp "$APP/assets/icon/vouy-full.png" "$HOME/.local/share/icons/hicolor/512x512/apps/vouy.png"
    printf '[Desktop Entry]\nType=Application\nName=Vouy\nExec=%s\nIcon=vouy\nCategories=Development;\nTerminal=false\nStartupWMClass=uy.vo.app\n' "$HOME/Applications/Vouy.AppImage" > "$HOME/.local/share/applications/uy.vo.app.desktop"
    command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$HOME/.local/share/applications" >/dev/null 2>&1 || true
    say "Installed"
    info "App:      $HOME/Applications/Vouy.AppImage"
    info "Menu:     $HOME/.local/share/applications/uy.vo.app.desktop"
  fi
}

build_windows() {
  ensure_zig
  ensure_rust
  local exe
  case "$HOST" in
    MINGW*|MSYS*|CYGWIN*)
      say "Building Vouy for Windows"
      (cd "$APP" && cargo build --release)
      exe="$APP/target/release/vouy-app.exe"
      ;;
    Linux)
      if [ -z "${GPUI_SHADERS_DIR:-}" ]; then
        fail "The Windows version needs GPU shaders compiled by Microsoft's fxc.exe, which only runs on Windows. Build on Windows with 'bun run build:windows' in Git Bash, or copy the .cso files from a Windows build (target/release/build/gpui_renderer_d3d11-*/out) and set GPUI_SHADERS_DIR to that folder."
      fi
      windows_cross_deps
      rustup target add x86_64-pc-windows-gnu
      say "Cross-building Vouy for Windows from $DISTRO"
      (cd "$APP" && VOUY_ZIG_TARGET=x86_64-windows-gnu cargo build --release --target x86_64-pc-windows-gnu)
      exe="$APP/target/x86_64-pc-windows-gnu/release/vouy-app.exe"
      ;;
    *) fail "Build the Windows version on Windows or Linux" ;;
  esac
  mkdir -p "$DIST"
  cp "$exe" "$DIST/Vouy.exe"
  say "Done"
  info "Program: $DIST/Vouy.exe"
  if command -v makensis >/dev/null 2>&1; then
    makensis -V2 -DVERSION="$(grep -m1 '^version' "$APP/Cargo.toml" | cut -d'"' -f2)" "$APP/installer/vouy.nsi"
    info "Installer: $DIST/VouySetup.exe"
  else
    info "No makensis found, so no installer was made. Install NSIS to get VouySetup.exe."
  fi
  if [ "$INSTALL" = "yes" ]; then
    case "$HOST" in
      MINGW*|MSYS*|CYGWIN*) [ -f "$DIST/VouySetup.exe" ] && cmd.exe /c start "" "$(cygpath -w "$DIST/VouySetup.exe")" ;;
      *) info "Copy $DIST/VouySetup.exe to your Windows PC and run it there." ;;
    esac
  fi
}

build_mac() {
  [ "$HOST" = "Darwin" ] || fail "Build the macOS version on a Mac"
  ensure_zig
  ensure_rust
  ensure_xcode
  say "Building Vouy for macOS"
  "$APP/bundle.sh"
  "$APP/installer/make-dmg.sh" || info "Disk image step failed, the app itself is still built"
  say "Done"
  info "App:        $DIST/Vouy.app"
  info "Disk image: $(ls "$DIST"/Vouy-*.dmg 2>/dev/null | head -1)"
  if [ "$INSTALL" = "yes" ]; then
    osascript -e 'quit app "Vouy"' >/dev/null 2>&1 || true
    sleep 1
    rm -rf /Applications/Vouy.app.new
    ditto "$DIST/Vouy.app" /Applications/Vouy.app.new
    rm -rf /Applications/Vouy.app
    mv /Applications/Vouy.app.new /Applications/Vouy.app
    say "Installed"
    info "App: /Applications/Vouy.app"
  fi
}

say "Vouy build: $TARGET on $HOST${PKG:+ ($DISTRO)}"
case "$TARGET" in
  linux) build_linux ;;
  windows) build_windows ;;
  mac) build_mac ;;
esac
