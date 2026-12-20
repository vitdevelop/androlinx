#!/bin/sh
# Installs the AndroLinx app on a phone or tablet from a computer and starts
# its helper. Needs adb (Android platform tools) and the device connected by
# USB or wireless debugging.
#
#   ./install-android.sh [adb-serial]
#
# Without a computer: copy the .apk to the device and open it there, then
# use "Set up on this device" in the app to start the helper.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
serial="${1:-}"
command -v adb >/dev/null 2>&1 || { echo "adb is not installed (Android platform tools)" >&2; exit 1; }
apk=$(ls "$here"/AndroLinx-*.apk "$here"/android/AndroLinx-*.apk 2>/dev/null | head -n1)
[ -n "$apk" ] || { echo "no AndroLinx .apk next to this script" >&2; exit 1; }
adb_() { if [ -n "$serial" ]; then adb -s "$serial" "$@"; else adb "$@"; fi; }

echo "installing $(basename "$apk")"
adb_ install -r "$apk"
adb_ shell am start -n dev.androlinx/.MainActivity >/dev/null
sleep 2
for s in "$here/start-helper.sh" "$here/android/start-helper.sh"; do
    if [ -f "$s" ]; then
        sh "$s" $serial
        break
    fi
done
echo "Open AndroLinx on the device, allow what it asks for, and pair it."
