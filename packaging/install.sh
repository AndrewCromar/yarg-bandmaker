#!/bin/sh
# Install Chartmaker for the current user, or remove it with: ./install.sh --uninstall
set -eu

data=${XDG_DATA_HOME:-$HOME/.local/share}
lib=$HOME/.local/lib/yarg-chartmaker
bin=$HOME/.local/bin
entry=$data/applications/yarg-chartmaker.desktop
icon=$data/icons/hicolor/512x512/apps/yarg-chartmaker.png

refresh() {
    # Not every desktop has these, and most notice by themselves.
    update-desktop-database "$data/applications" 2>/dev/null || true
    gtk-update-icon-cache -q -t "$data/icons/hicolor" 2>/dev/null || true
}

if [ "${1:-}" = --uninstall ]; then
    rm -rf "$lib"
    rm -f "$entry" "$icon"
    # The engine is big and easy to get again.
    rm -rf "$data/yarg-chartmaker/engine" "$data/yarg-chartmaker/models"
    for name in yarg-chartmaker chartmaker; do
        if [ "$(readlink "$bin/$name" 2>/dev/null)" = "$lib/$name" ]; then rm "$bin/$name"; fi
    done
    refresh
    echo "Chartmaker was removed. Your songs, settings and backups were left alone."
    exit
fi

# It was called Bandmaker at first.
if [ -d "$HOME/.local/lib/yarg-bandmaker" ]; then
    for name in yarg-bandmaker bandmaker; do
        if [ "$(readlink "$bin/$name" 2>/dev/null)" = "$HOME/.local/lib/yarg-bandmaker/$name" ]; then rm "$bin/$name"; fi
    done
    rm -rf "$HOME/.local/lib/yarg-bandmaker"
    rm -f "$data/applications/yarg-bandmaker.desktop" "$data/icons/hicolor/512x512/apps/yarg-bandmaker.png"
fi

cd "$(dirname "$0")"
mkdir -p "$lib" "$bin" "$(dirname "$entry")" "$(dirname "$icon")"
for name in yarg-chartmaker chartmaker; do
    # Moved into place, so updating works while the app is open.
    cp "$name" "$lib/$name.new"
    chmod 755 "$lib/$name.new"
    mv -f "$lib/$name.new" "$lib/$name"
    if [ -e "$bin/$name" ] && [ ! -L "$bin/$name" ]; then
        echo "Left $bin/$name alone, because something else put it there."
    else
        ln -sfn "$lib/$name" "$bin/$name"
    fi
done
cp install.sh LICENSE.txt THIRD-PARTY-LICENSES.txt "$lib/"
cp icon.png "$icon"
cat > "$entry" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Chartmaker
Comment=Turn songs into full band charts for YARG
Exec="$lib/yarg-chartmaker" %F
Icon=yarg-chartmaker
Categories=AudioVideo;Audio;
MimeType=audio/mpeg;audio/ogg;audio/flac;audio/x-wav;audio/mp4;
StartupWMClass=yarg-chartmaker
Terminal=false
DESKTOP
refresh
echo "Chartmaker is installed. Look for it in your start menu."
echo "To remove it: $lib/install.sh --uninstall"
