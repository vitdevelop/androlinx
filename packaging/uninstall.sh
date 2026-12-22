#!/bin/sh
# Removes what install.sh installed. Pairings and settings are kept unless
# --purge is given.
#
#   ./uninstall.sh [--purge]
set -eu
prefix="${PREFIX:-$HOME/.local}"
rm -f "$prefix/bin/androlinx" "$prefix/bin/androlinx-ui" "$prefix/share/applications/androlinx.desktop"
# Only what install.sh put there: in ~/.local, the pairings and the key are in
# the same folder.
rm -f "$prefix/share/androlinx/start-helper.sh" "$prefix/share/androlinx/androlinx.service"
rmdir "$prefix/share/androlinx" 2>/dev/null || true
rm -f "${XDG_CONFIG_HOME:-$HOME/.config}/autostart/androlinx.desktop"
echo "removed from $prefix"
if [ "${1:-}" = --purge ]; then
    rm -rf "${XDG_DATA_HOME:-$HOME/.local/share}/androlinx"
    echo "removed pairings and settings"
fi
