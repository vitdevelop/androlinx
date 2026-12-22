#!/usr/bin/env bash
# End-to-end test against Android emulators.
#
#   scripts/e2e-emulator.sh [phone-serial] [tablet-serial]
#
# Needs: a running emulator with a simulated modem (default emulator-5554),
# built binaries (cargo build in linux/, ./gradlew assembleDebug in android/).
# Starts a throwaway daemon on port 47310 with its own identity, without the
# popup and without touching the desktop clipboard, and unpairs at the end.
# With a second serial, that device is tested as a call client (tablet role).
set -u

ROOT=$(cd "$(dirname "$0")/.." && pwd)
PHONE=${1:-emulator-5554}
TABLET=${2:-}
PORT=47310
APK=$ROOT/android/app/build/outputs/apk/debug/app-debug.apk
BIN=$ROOT/linux/target/debug/androlinx
WORK=$(mktemp -d)
export ANDROLINX_SOCK=$WORK/sock
pass=0
fail=0

ok() { pass=$((pass + 1)); echo "  ok    $1"; }
bad() { fail=$((fail + 1)); echo "  FAIL  $1"; }
# expect "description" command args...
expect() { local what=$1; shift; if "$@"; then ok "$what"; else bad "$what"; fi; }
ctl() { local serial=$1; shift; adb -s "$serial" shell am broadcast -n dev.androlinx/.ControlReceiver "$@" >/dev/null; }
linux() { "$BIN" "$@"; }
# Value of a Python expression over the daemon's JSON status `d`.
st() { linux status --json | python3 -c "import sys,json; d=json.load(sys.stdin); print($1)" 2>/dev/null; }
# Same for an app: it logs one JSON status line per control broadcast.
app() {
    ctl "$1" --es cmd status
    sleep 1
    adb -s "$1" logcat -d -s AndroLinx:I | grep STATUS | tail -1 | python3 -c "
import sys,json
l=sys.stdin.read(); d=json.loads(l[l.index('{'):]); print($2)" 2>/dev/null
}
# Poll until the expression is True (about 10 s).
lwait() { for _ in $(seq 20); do [ "$(st "$1")" = True ] && return 0; sleep 0.5; done; return 1; }
await() { for _ in $(seq 8); do [ "$(app "$1" "$2")" = True ] && return 0; sleep 0.3; done; return 1; }
same() { [ -n "$1" ] && [ "$1" = "$2" ]; }
grows() { local a b; a=$(st "$1"); sleep 2; b=$(st "$1"); [ "${b:-0}" -gt "${a:-0}" ]; }

# Ends whatever calls are left, so one failed step does not spoil the next ones.
clear_calls() {
    for _ in 1 2 3 4 5; do
        [ "$(st "len(d['calls'])")" = 0 ] && return 0
        linux hangup >/dev/null 2>&1
        sleep 1.5
    done
}

# Answers the ringing call. The emulator's simulated modem now and then reports
# a call as missed at the moment it is answered, also without this app (11 of
# 65 calls answered with the call key): such a call is placed again, twice at
# most, so that a real fault still shows.
answer_call() { # number, command that answers (default: linux answer)
    local try number=$1
    shift
    [ $# -gt 0 ] || set -- linux answer
    for try in 1 2 3; do
        "$@"
        sleep 2
        [ "$(st "len(d['calls'])")" = 0 ] || return 0
        [ "$try" = 3 ] && return 0
        echo "        the emulator dropped the call as it was answered; ringing again"
        adb -s "$PHONE" emu gsm cancel "$number" >/dev/null 2>&1
        sleep 1
        adb -s "$PHONE" emu gsm call "$number" >/dev/null
        lwait "any(c['state']=='ringing' for c in d['calls'])"
    done
}

cleanup() {
    clear_calls
    linux forget e2e-phone >/dev/null 2>&1
    [ -n "$TABLET" ] && linux forget e2e-tablet >/dev/null 2>&1
    adb -s "$PHONE" emu gsm cancel 5550100 >/dev/null 2>&1
    [ -n "${DAEMON:-}" ] && kill "$DAEMON" 2>/dev/null
    rm -rf "$WORK"
}
trap cleanup EXIT

[ -x "$BIN" ] || { echo "build the daemon first: (cd linux && cargo build)"; exit 2; }
[ -f "$APK" ] || { echo "build the app first: (cd android && ./gradlew assembleDebug)"; exit 2; }

RUST_LOG=debug "$BIN" daemon --port $PORT --name e2e-linux --data-dir "$WORK" --no-ui --no-clipboard --no-mdns >"$WORK/log" 2>&1 &
DAEMON=$!
sleep 1

setup_device() { # serial name
    # A clean app: pairings left by an interrupted run would make names ambiguous.
    adb -s "$1" shell pm clear dev.androlinx >/dev/null 2>&1
    adb -s "$1" install -r -g "$APK" >/dev/null || { echo "install failed on $1"; exit 2; }
    adb -s "$1" shell am start -n dev.androlinx/.MainActivity >/dev/null
    sleep 3
    ctl "$1" --es cmd name --es name "$2"
    ctl "$1" --es cmd connect --es addr "10.0.2.2:$PORT"
    lwait "any(p['name']=='$2' for p in d['pairing'])"
}

echo "pairing"
setup_device "$PHONE" e2e-phone
code_linux=$(st "[p['code'] for p in d['pairing'] if p['name']=='e2e-phone'][0]")
code_phone=$(app "$PHONE" "[p['code'] for p in d['pairing'] if p['name']=='e2e-linux'][0]")
expect "both sides show the same code ($code_linux)" same "$code_linux" "$code_phone"
expect "not usable before both accept" same "$(st "len(d['peers'])")" 0
linux pair e2e-phone
ctl "$PHONE" --es cmd pair --es id e2e-linux --ez accept true
expect "paired after both accept" lwait "any(p['name']=='e2e-phone' and p['connected'] for p in d['peers'])"

echo "clipboard"
adb -s "$PHONE" logcat -c
linux clip "e2e-to-phone-$$"
sleep 1
expect "linux -> phone" sh -c "adb -s '$PHONE' logcat -d -s AndroLinx:D | grep -q 'remote clipboard: '"
ctl "$PHONE" --es cmd clip --es text "e2e-to-linux-$$"
sleep 1
expect "phone -> linux" grep -q "clipboard from" "$WORK/log"

echo "helper"
"$ROOT/scripts/android-helper.sh" "$PHONE" >/dev/null
expect "helper attaches to the app" await "$PHONE" "d['helper']['connected']"
expect "the helper switches on call control (hold, merge)" await "$PHONE" "d['provider']['control']"
cap=$(app "$PHONE" "d['helper']['audio']")
echo "        call audio capability reported by this device: $cap"

echo "calls"
ctl "$PHONE" --es cmd provider --ez on true
clear_calls
adb -s "$PHONE" emu gsm call 5550100 >/dev/null
expect "incoming call is announced with its number" lwait "any(c['state']=='ringing' and c['number']=='5550100' for c in d['calls'])"
answer_call 5550100
expect "answer from linux" lwait "any(c['state']=='active' for c in d['calls'])"
if [ "$cap" != none ]; then
    expect "call audio starts" lwait "bool(d['audio'] and d['audio']['on'])"
    expect "caller audio is arriving" grows "d['audio']['rx_frames']"
    [ "$cap" = full ] && expect "microphone audio is leaving" grows "d['audio']['tx_frames']"
    [ "$cap" = full ] && expect "key tones are accepted during the call" linux dtmf 12#
    linux audio off
    sleep 1
    expect "audio can be handed back to the phone" same "$(st "d['audio']")" None
fi
linux hangup
expect "hang up from linux" lwait "len(d['calls'])==0"

adb -s "$PHONE" emu gsm call 5550100 >/dev/null
lwait "len(d['calls'])==1"
linux reject
expect "decline from linux" lwait "len(d['calls'])==0"

linux dial 5550199 --no-audio
expect "dial from linux" lwait "any(c['number']=='5550199' for c in d['calls'])"
linux hangup
lwait "len(d['calls'])==0"

echo "hold, second call, merge"
clear_calls
linux dial 5550101 --no-audio
lwait "any(c['number']=='5550101' for c in d['calls'])"
adb -s "$PHONE" emu gsm accept 5550101 >/dev/null
expect "the call can be held" lwait "any('hold' in c['can'] for c in d['calls'])"
linux hold
expect "hold from linux" lwait "any(c['state']=='held' for c in d['calls'])"
# The simulated modem drops a call that is resumed right after being held.
sleep 2
linux resume
expect "resume from linux" lwait "any(c['state']=='active' for c in d['calls'])"
sleep 1
expect "key tones go through the phone without audio here" linux dtmf 1
sleep 2
linux dial 5550102 --no-audio
lwait "any(c['number']=='5550102' for c in d['calls'])"
adb -s "$PHONE" emu gsm accept 5550102 >/dev/null
expect "a second call holds the first" lwait "sorted(c['state'] for c in d['calls'])==['active','held']"
expect "the two calls can be merged" lwait "any('merge' in c['can'] for c in d['calls'])"
linux merge
expect "merge into a conference" lwait "len(d['calls'])==1 and d['calls'][0]['conference']"
linux hangup
expect "hanging up the conference ends both" lwait "len(d['calls'])==0"

echo "contacts and call log"
adb -s "$PHONE" shell content delete --uri content://com.android.contacts/raw_contacts --where "account_type=\'e2e\'" >/dev/null 2>&1
adb -s "$PHONE" shell content insert --uri content://com.android.contacts/raw_contacts --bind account_type:s:e2e --bind account_name:s:e2e >/dev/null
raw=$(adb -s "$PHONE" shell content query --uri content://com.android.contacts/raw_contacts --projection _id --where "account_type=\'e2e\'" | sed -n 's/.*_id=\([0-9]*\).*/\1/p' | tail -1)
adb -s "$PHONE" shell content insert --uri content://com.android.contacts/data --bind raw_contact_id:i:"$raw" --bind mimetype:s:vnd.android.cursor.item/name --bind data1:s:E2eContact >/dev/null
adb -s "$PHONE" shell content insert --uri content://com.android.contacts/data --bind raw_contact_id:i:"$raw" --bind mimetype:s:vnd.android.cursor.item/phone_v2 --bind data1:s:5550123 --bind data2:i:2 >/dev/null
sleep 1
expect "contacts are listed" same "$(linux contacts e2econtact | awk '{print $1, $2}')" "E2eContact 5550123"
sleep 2
log=$(linux log)
expect "call log has the incoming call" grep -q "in .*5550100" <<<"$log"
expect "call log has the dialed call" grep -q "out .*5550199" <<<"$log"

if [ -n "$TABLET" ]; then
    echo "tablet as a call client"
    adb -s "$PHONE" forward tcp:$((PORT + 1)) tcp:47110 >/dev/null
    setup_device "$TABLET" e2e-tablet
    ctl "$TABLET" --es cmd sim --ez present false
    expect "a device without a SIM is only a client" await "$TABLET" "not d['provider']['sim'] and not d['provider']['enabled']"
    linux pair e2e-tablet
    ctl "$TABLET" --es cmd pair --es id e2e-linux --ez accept true
    ctl "$TABLET" --es cmd connect --es addr "10.0.2.2:$((PORT + 1))"
    await "$TABLET" "any(p['name']=='e2e-phone' for p in d['pairing'])"
    await "$PHONE" "any(p['name']=='e2e-tablet' for p in d['pairing'])"
    ctl "$TABLET" --es cmd pair --es id e2e-phone --ez accept true
    ctl "$PHONE" --es cmd pair --es id e2e-tablet --ez accept true
    expect "tablet paired with phone and linux" await "$TABLET" "sum(p['connected'] for p in d['peers'])>=2"
    clear_calls
    adb -s "$PHONE" emu gsm call 5550100 >/dev/null
    expect "tablet sees the phone ringing" await "$TABLET" "any(c['state']=='ringing' for c in d['client']['calls'])"
    answer_call 5550100 ctl "$TABLET" --es cmd call --es action answer --ez audio false
    expect "tablet answers the call" await "$TABLET" "any(c['state']=='active' for c in d['client']['calls'])"
    sleep 2
    ctl "$TABLET" --es cmd call --es action hold
    expect "tablet holds the call" await "$TABLET" "any(c['state']=='held' for c in d['client']['calls'])"
    sleep 2
    ctl "$TABLET" --es cmd call --es action unhold
    expect "tablet resumes the call" await "$TABLET" "any(c['state']=='active' for c in d['client']['calls'])"
    ctl "$TABLET" --es cmd call --es action hangup
    expect "tablet hangs up" await "$TABLET" "len(d['client']['calls'])==0"
    ctl "$TABLET" --es cmd forget --es id e2e-linux
    ctl "$TABLET" --es cmd forget --es id e2e-phone
fi

ctl "$PHONE" --es cmd forget --es id e2e-linux
echo
echo "$pass passed, $fail failed"
[ "$fail" = 0 ]
