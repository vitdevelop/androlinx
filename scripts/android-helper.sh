#!/bin/sh
# Starts the AndroLinx helper on a phone over adb. Needed once after each
# reboot of the phone; it keeps running after the cable is unplugged.
#
#   scripts/android-helper.sh [adb-serial]
set -u
serial="${1:-}"
adb_() { if [ -n "$serial" ]; then adb -s "$serial" "$@"; else adb "$@"; fi; }

path=$(adb_ shell pm path dev.androlinx | sed -n 's/^package://p' | tr -d '\r' | head -n1)
if [ -z "$path" ]; then
    echo "AndroLinx is not installed on the device" >&2
    exit 1
fi
# [M] keeps pkill and pgrep from matching the shell that runs them.
adb_ shell "pkill -f 'dev.androlinx.helper.[M]ain'" >/dev/null 2>&1
adb_ shell "CLASSPATH='$path' setsid app_process / dev.androlinx.helper.Main >/dev/null 2>&1 </dev/null &"
sleep 2
if adb_ shell "pgrep -f 'dev.androlinx.helper.[M]ain'" >/dev/null; then
    echo "helper is running"
else
    echo "helper did not start; check: adb logcat -s AndroLinxHelper" >&2
    exit 1
fi
