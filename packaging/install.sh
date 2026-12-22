#!/bin/sh
# Installs AndroLinx for the current user from this unpacked package.
# Nothing is built and no toolchain is needed.
#
#   ./install.sh              into ~/.local
#   sudo PREFIX=/usr/local ./install.sh   for everyone on this computer
#   ./install.sh --autostart  also start the tray with the desktop session
set -eu
here=$(cd "$(dirname "$0")" && pwd)
prefix="${PREFIX:-$HOME/.local}"
autostart=no
for a in "$@"; do
    case "$a" in
        --autostart) autostart=yes ;;
        -h|--help) sed -n '2,7p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "unknown option: $a" >&2; exit 2 ;;
    esac
done

for f in bin/androlinx bin/androlinx-ui share/androlinx.desktop; do
    [ -f "$here/$f" ] || { echo "this is not a complete AndroLinx package: $f is missing" >&2; exit 1; }
done

install -Dm755 "$here/bin/androlinx" "$prefix/bin/androlinx"
install -Dm755 "$here/bin/androlinx-ui" "$prefix/bin/androlinx-ui"
install -Dm755 "$here/android/start-helper.sh" "$prefix/share/androlinx/start-helper.sh"
install -Dm644 "$here/share/androlinx.desktop" "$prefix/share/applications/androlinx.desktop"
install -Dm644 "$here/share/androlinx.service" "$prefix/share/androlinx/androlinx.service"
echo "installed to $prefix"

if [ "$autostart" = yes ]; then
    dir="${XDG_CONFIG_HOME:-$HOME/.config}/autostart"
    install -Dm644 "$here/share/androlinx.desktop" "$dir/androlinx.desktop"
    echo "the tray starts with the desktop session ($dir/androlinx.desktop)"
fi

# What the programs need at run time: shared libraries of the system.
missing=$(ldd "$prefix/bin/androlinx" "$prefix/bin/androlinx-ui" 2>/dev/null | awk '/not found/{print $1}' | sort -u)
if [ -n "$missing" ]; then
    echo
    echo "These libraries are missing on this system:"
    echo "$missing" | sed 's/^/  /'
    echo "Install GTK 3 and gtk-layer-shell with the package manager, for example:"
    echo "  Arch:          pacman -S gtk3 gtk-layer-shell"
    echo "  Debian/Ubuntu: apt install libgtk-3-0 libgtk-layer-shell0"
    echo "  Fedora:        dnf install gtk3 gtk-layer-shell"
fi
if ! command -v pw-cat >/dev/null 2>&1 && ! command -v pacat >/dev/null 2>&1; then
    echo "note: neither PipeWire (pw-cat) nor PulseAudio (pacat) is installed; calls cannot be taken on this computer without one"
fi
command -v adb >/dev/null 2>&1 || echo "note: adb is not installed; it is only needed to install the app or start its helper from this computer"
case ":$PATH:" in
    *":$prefix/bin:"*) ;;
    *) echo "note: $prefix/bin is not in PATH" ;;
esac

echo
echo "Start it with:  androlinx-ui tray"
echo "Then open AndroLinx on the phone, tap Add, and accept the request that pops up here."
