#!/usr/bin/env bash
# Glassbar for Linux (GNOME): install, update or uninstall for this user. No root needed.
#   ./install.sh             install or update
#   ./install.sh --uninstall remove the program and the extension (your settings are kept)
set -euo pipefail

HERE="$(cd "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")" && pwd)"
UUID="glassbar@roguepilot.github.io"
BIN="$HOME/.local/bin/glassbar"
EXT="$HOME/.local/share/gnome-shell/extensions/$UUID"

if [ "${1:-}" = "--uninstall" ]; then
    gnome-extensions disable "$UUID" 2>/dev/null || true
    pkill -x glassbar 2>/dev/null || true
    rm -rf "$EXT"
    rm -f "$BIN"
    echo "Glassbar removed. Your settings are still in ~/.config/glassbar (delete that folder too if you like)."
    exit 0
fi

# the release archive has the program next to this script; a source checkout has it in rust/target
src_bin="$HERE/glassbar"
[ -x "$src_bin" ] || src_bin="$HERE/../rust/target/release/Glassbar"
[ -x "$src_bin" ] || { echo "glassbar program not found next to install.sh"; exit 1; }
src_ext="$HERE/gnome-extension"
[ -f "$src_ext/metadata.json" ] || { echo "gnome-extension folder not found next to install.sh"; exit 1; }

command -v gnome-shell >/dev/null || echo "Note: GNOME Shell was not found. Glassbar draws its graphs through a GNOME Shell extension."

mkdir -p "$(dirname "$BIN")" "$EXT"
# copy to a temporary name, then rename: a running copy keeps working until it is restarted
install -m755 "$src_bin" "$BIN.new" && mv -f "$BIN.new" "$BIN"
first=1; [ -f "$EXT/metadata.json" ] && first=0
cp -r "$src_ext/." "$EXT/"
pkill -x glassbar 2>/dev/null && echo "Restarted the running Glassbar." || true

echo "Installed $("$BIN" --version) to $BIN and the GNOME extension to $EXT"
echo
if [ "$first" = 1 ]; then
    echo "Next:"
    if [ "${XDG_SESSION_TYPE:-}" = x11 ]; then
        echo "  1. Restart GNOME Shell: Alt+F2, type r, Enter (your windows stay open)"
    else
        echo "  1. Log out and back in (GNOME on Wayland only finds new extensions at login)"
    fi
    echo "  2. gnome-extensions enable $UUID   (or switch it on in the Extensions app)"
else
    echo "Updated. Extension changes take effect after a GNOME Shell restart (X11: Alt+F2, r) or a new login."
fi
echo
echo "Settings: ~/.config/glassbar/Glassbar.ini (right-click the graphs > Edit look)"
echo "Check the numbers without the panel: glassbar --print"
