#!/usr/bin/env bash
# Install the finished package, check it and remove it: try-installer.sh linux|windows|mac
# Meant for a throwaway machine: on Windows and Mac it uses the real account.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
dist=$PWD/dist

case $1 in
linux)
  home=$(mktemp -d)
  tar -C "$home" -xzf "$dist/yarg-bandmaker-linux.tar.gz"
  run() { env -u XDG_DATA_HOME HOME="$home" "$@"; }
  # Twice, because updating installs over an older version.
  run "$home/yarg-bandmaker-linux/install.sh"
  run "$home/yarg-bandmaker-linux/install.sh"
  test "$("$home/.local/bin/bandmaker" --version)" = "bandmaker $version"
  entry=$home/.local/share/applications/yarg-bandmaker.desktop
  test -f "$entry"
  test -f "$home/.local/share/icons/hicolor/512x512/apps/yarg-bandmaker.png"
  if command -v desktop-file-validate > /dev/null; then desktop-file-validate "$entry"; fi
  run "$home/.local/lib/yarg-bandmaker/install.sh" --uninstall
  test -z "$(find "$home/.local" -name '*bandmaker*')"
  rm -r "$home"
  ;;
windows)
  setup=$dist/yarg-bandmaker-windows-setup.exe
  place=$(cygpath "$LOCALAPPDATA")/Programs/Bandmaker
  entry=$(cygpath "$APPDATA")/Microsoft/Windows/Start\ Menu/Programs/Bandmaker.lnk
  export MSYS_NO_PATHCONV=1
  for _ in first update; do
    "$setup" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART
    test "$("$place/bandmaker.exe" --version | tr -d '\r')" = "bandmaker $version"
    test -f "$entry"
  done
  taskkill /F /IM yarg-bandmaker.exe || true
  "$place/unins000.exe" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART
  # The uninstaller finishes in the background.
  for _ in $(seq 30); do [ -e "$place/bandmaker.exe" ] || break; sleep 1; done
  test ! -e "$place/bandmaker.exe"
  test ! -e "$entry"
  ;;
mac)
  BANDMAKER_PACKAGE=$dist/yarg-bandmaker-mac.dmg \
    cargo test --release --locked -p bandmaker --lib installs_a_package -- --ignored
  disk=$(mktemp -d)
  hdiutil attach -quiet -nobrowse -readonly -mountpoint "$disk" "$dist/yarg-bandmaker-mac.dmg"
  test "$("$disk/Bandmaker.app/Contents/MacOS/bandmaker" --version)" = "bandmaker $version"
  codesign --verify --strict "$disk/Bandmaker.app"
  test -L "$disk/Applications"
  hdiutil detach -quiet "$disk"
  ;;
esac
echo "The $1 installer works."
