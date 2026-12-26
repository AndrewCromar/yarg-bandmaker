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
  tar -C "$home" -xzf "$dist/yarg-chartmaker-linux.tar.gz"
  run() { env -u XDG_DATA_HOME HOME="$home" "$@"; }
  # Once over the last version called Bandmaker.
  curl -sSfL https://github.com/AndrewCromar/yarg-chartmaker/releases/download/v1.0.0/yarg-bandmaker-linux.tar.gz | tar -C "$home" -xz
  run "$home/yarg-bandmaker-linux/install.sh"
  # Twice, because updating installs over an older version.
  run "$home/yarg-chartmaker-linux/install.sh"
  run "$home/yarg-chartmaker-linux/install.sh"
  test "$("$home/.local/bin/chartmaker" --version)" = "chartmaker $version"
  entry=$home/.local/share/applications/yarg-chartmaker.desktop
  test -f "$entry"
  test -f "$home/.local/share/icons/hicolor/512x512/apps/yarg-chartmaker.png"
  if command -v desktop-file-validate > /dev/null; then desktop-file-validate "$entry"; fi
  run "$home/.local/lib/yarg-chartmaker/install.sh" --uninstall
  test -z "$(find "$home/.local" -name '*chartmaker*' -o -name '*bandmaker*')"
  rm -r "$home"
  ;;
windows)
  setup=$dist/yarg-chartmaker-windows-setup.exe
  place=$(cygpath "$LOCALAPPDATA")/Programs/Chartmaker
  entry=$(cygpath "$APPDATA")/Microsoft/Windows/Start\ Menu/Programs/Chartmaker.lnk
  # Installs over the last version called Bandmaker, with its app open.
  curl -sSfLo dist/old-setup.exe https://github.com/AndrewCromar/yarg-chartmaker/releases/download/v1.0.0/yarg-bandmaker-windows-setup.exe
  export MSYS_NO_PATHCONV=1
  dist/old-setup.exe /VERYSILENT /SUPPRESSMSGBOXES /NORESTART
  test -e "${place%/*}/Bandmaker/bandmaker.exe"
  for _ in first update; do
    "$setup" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART
    test "$("$place/chartmaker.exe" --version | tr -d '\r')" = "chartmaker $version"
    test -f "$entry"
    test ! -e "${place%/*}/Bandmaker"
    test ! -e "${entry%/*}/Bandmaker.lnk"
  done
  rm dist/old-setup.exe
  taskkill /F /IM yarg-chartmaker.exe || true
  "$place/unins000.exe" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART
  # The uninstaller finishes in the background.
  for _ in $(seq 30); do [ -e "$place/chartmaker.exe" ] || break; sleep 1; done
  test ! -e "$place/chartmaker.exe"
  test ! -e "$entry"
  ;;
mac)
  CHARTMAKER_PACKAGE=$dist/yarg-chartmaker-mac.dmg \
    cargo test --release --locked -p chartmaker --lib installs_a_package -- --ignored
  disk=$(mktemp -d)
  hdiutil attach -quiet -nobrowse -readonly -mountpoint "$disk" "$dist/yarg-chartmaker-mac.dmg"
  test "$("$disk/Chartmaker.app/Contents/MacOS/chartmaker" --version)" = "chartmaker $version"
  codesign --verify --strict "$disk/Chartmaker.app"
  test -L "$disk/Applications"
  hdiutil detach -quiet "$disk"
  ;;
esac
echo "The $1 installer works."
