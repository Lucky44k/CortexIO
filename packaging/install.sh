#!/bin/sh
# Install CortexIO for the current user from an extracted release, or remove it with --uninstall.
set -eu
cd "$(dirname "$0")"
bin=${XDG_BIN_HOME:-$HOME/.local/bin}
data=${XDG_DATA_HOME:-$HOME/.local/share}
files="$bin/cortexio $data/applications/cortexio.desktop $data/icons/hicolor/scalable/apps/cortexio.svg"
if [ "${1:-}" = --uninstall ]; then
    rm -f $files
    echo "Removed CortexIO. Settings stay in ${XDG_CONFIG_HOME:-$HOME/.config}/cortexio."
    exit 0
fi
install -Dm755 cortexio "$bin/cortexio"
install -Dm644 cortexio.desktop "$data/applications/cortexio.desktop"
install -Dm644 cortexio.svg "$data/icons/hicolor/scalable/apps/cortexio.svg"
echo "Installed $bin/cortexio. Keep $bin on your PATH; uninstall with ./install.sh --uninstall."
