#!/bin/sh
# Builds FastMoji and installs it for this user, or elsewhere:
#   linux/install.sh                          into ~/.local
#   PREFIX=/usr DESTDIR=pkg linux/install.sh  into a package's tree
#   linux/install.sh --uninstall
set -eu
cd "$(dirname "$0")/.."

root="${DESTDIR:-}${PREFIX:-$HOME/.local}"
bin="$root/bin/fastmoji"
entry="$root/share/applications/dev.coprimal.FastMoji.desktop"
icon="$root/share/icons/hicolor/256x256/apps/dev.coprimal.FastMoji.png"
doc="$root/share/doc/fastmoji"

if [ "${1:-}" = "--uninstall" ]; then
    rm -f "$bin" "$entry" "$icon" "$doc/LICENSE" "$doc/EMOJI_LICENSE.txt"
    rmdir "$doc" 2>/dev/null || true
    echo "Removed. Your settings stay in ~/.config/fastmoji and ~/.local/share/fastmoji."
    exit
fi

cargo build --release --locked -p fastmoji-linux
install -Dm755 "${CARGO_TARGET_DIR:-target}/release/fastmoji" "$bin"
install -Dm644 linux/packaging/dev.coprimal.FastMoji.desktop "$entry"
install -Dm644 ../assets/new_logo_256.png "$icon"
install -Dm644 ../LICENSE "$doc/LICENSE"
install -Dm644 ../FastMoji/Resources/EMOJI_LICENSE.txt "$doc/EMOJI_LICENSE.txt"
echo "Installed $bin"
if [ -z "${DESTDIR:-}" ] && ! command -v fastmoji >/dev/null; then
    echo "Note: $root/bin is not in your PATH."
fi
