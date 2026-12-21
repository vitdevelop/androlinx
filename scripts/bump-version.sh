#!/bin/sh
# Sets the version of AndroLinx in every place that carries it, or checks
# that they agree.
#
#   scripts/bump-version.sh 0.3.0           set it
#   scripts/bump-version.sh --check         check that all places agree
#   scripts/bump-version.sh --check v0.3.0  ... and that they match this tag
#   scripts/bump-version.sh                 print it
#
# The places: both Cargo.toml files and Cargo.lock (the programs), and
# versionName in the app's build.gradle.kts. The app's versionCode follows
# versionName there (1.2.3 -> 10203), so it goes up with every release.
#
# A release then is:
#   scripts/bump-version.sh 0.3.0
#   git commit -am "Release 0.3.0"
#   git tag -a v0.3.0 -m "AndroLinx 0.3.0"
#   git push origin main v0.3.0
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
cargo_files="$root/linux/androlinx/Cargo.toml $root/linux/androlinx-ui/Cargo.toml"
gradle="$root/android/app/build.gradle.kts"
lock="$root/linux/Cargo.lock"

# The version in the [package] section: its first "version =" line.
cargo_version() { sed -n 's/^version *= *"\(.*\)".*/\1/p' "$1" | head -n1; }
# The version Cargo.lock records for a package of this workspace.
lock_version() { awk -v n="$1" '$0 == "name = \"" n "\"" { getline; gsub(/version = |"/, ""); print; exit }' "$lock"; }
gradle_version() { sed -n 's/^ *versionName *= *"\(.*\)".*/\1/p' "$gradle" | head -n1; }

check() {
    want=$(gradle_version)
    [ -n "$want" ] || { echo "no versionName in $gradle" >&2; exit 1; }
    bad=0
    for f in $cargo_files; do
        v=$(cargo_version "$f")
        [ "$v" = "$want" ] || { echo "${f#"$root"/} has $v, the app has $want" >&2; bad=1; }
    done
    for p in androlinx androlinx-ui; do
        v=$(lock_version "$p")
        [ "$v" = "$want" ] || { echo "linux/Cargo.lock has $p $v, expected $want (run cargo build)" >&2; bad=1; }
    done
    if [ -n "${1:-}" ] && [ "$1" != "v$want" ]; then
        echo "the tag is $1 but the version in the files is $want" >&2
        bad=1
    fi
    [ "$bad" = 0 ] || exit 1
    echo "version $want${1:+, tag $1}: consistent"
}

case "${1:-}" in
"")
    gradle_version
    exit 0
    ;;
--check)
    check "${2:-}"
    exit 0
    ;;
-h | --help)
    sed -n '2,18p' "$0" | sed 's/^# \{0,1\}//'
    exit 0
    ;;
esac

new=$1
# versionCode is major*10000 + minor*100 + patch: minor and patch stay below 100.
echo "$new" | grep -Eq '^[0-9]+\.[0-9]{1,2}\.[0-9]{1,2}$' ||
    { echo "expected a version like 0.3.0 (minor and patch below 100), not $new" >&2; exit 1; }

for f in $cargo_files; do
    awk -v v="$new" '!done && /^version *= *"/ { print "version = \"" v "\""; done = 1; next } { print }' "$f" > "$f.tmp"
    mv "$f.tmp" "$f"
done
sed "s/^\( *versionName *= *\)\".*\"/\1\"$new\"/" "$gradle" > "$gradle.tmp"
mv "$gradle.tmp" "$gradle"

# Records the new versions of the workspace's own packages in Cargo.lock;
# the dependencies stay as they are.
if command -v cargo > /dev/null; then
    (cd "$root/linux" && { cargo update --workspace --offline -q 2> /dev/null || cargo update --workspace -q; })
else
    echo "cargo is not installed: run cargo build in linux/ to update Cargo.lock" >&2
fi

echo "version $new set"
check
