#!/bin/sh
# Builds everything and writes ready-to-install packages to dist/:
#
#   androlinx-<version>-linux-<arch>.tar.gz   programs, install.sh, uninstall.sh
#   AndroLinx-<version>.apk                   the app, for phone and tablet
#   androlinx-<version>-android.tar.gz        the app with install-android.sh
#   SHA256SUMS
#
# Whoever installs from these needs no compiler, Rust, JDK or Android SDK.
#
#   scripts/package.sh [--linux-only | --android-only]
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
want_linux=yes
want_android=yes
case "${1:-}" in
    --linux-only) want_android=no ;;
    --android-only) want_linux=no ;;
    "") ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
esac
version=$(sed -n 's/^ *versionName *= *"\(.*\)".*/\1/p' "$root/android/app/build.gradle.kts" | head -n1)
[ -n "$version" ] || { echo "cannot read the version" >&2; exit 1; }
arch=$(uname -m)
dist="$root/dist"
rm -rf "$dist"
mkdir -p "$dist"

if [ "$want_linux" = yes ]; then
    (cd "$root/linux" && cargo build --release --locked)
    name="androlinx-$version-linux-$arch"
    stage="$dist/$name"
    mkdir -p "$stage/bin" "$stage/share" "$stage/android"
    cp "$root/linux/target/release/androlinx" "$root/linux/target/release/androlinx-ui" "$stage/bin/"
    strip "$stage/bin/androlinx" "$stage/bin/androlinx-ui" 2>/dev/null || true
    cp "$root/contrib/androlinx.desktop" "$root/contrib/androlinx.service" "$stage/share/"
    cp "$root/scripts/android-helper.sh" "$stage/android/start-helper.sh"
    cp "$root/packaging/install.sh" "$root/packaging/uninstall.sh" "$stage/"
    cp "$root/LICENSE" "$root/NOTICE" "$root/README.md" "$stage/"
    chmod +x "$stage/install.sh" "$stage/uninstall.sh" "$stage/android/start-helper.sh"
    tar -C "$dist" -czf "$dist/$name.tar.gz" "$name"
    rm -rf "$stage"
fi

if [ "$want_android" = yes ]; then
    # The release key, when this machine has one (see android/app/build.gradle.kts):
    # a file that exports the ANDROLINX_KEYSTORE… variables.
    keyenv="${ANDROLINX_RELEASE_ENV:-${XDG_CONFIG_HOME:-$HOME/.config}/androlinx-release/release.env}"
    if [ -z "${ANDROLINX_KEYSTORE:-}" ] && [ -f "$keyenv" ]; then
        . "$keyenv"
    fi
    if [ -n "${ANDROLINX_KEYSTORE:-}" ]; then
        echo "signing the app with the release key"
    else
        echo "no release key: signing the app with this machine's debug key"
    fi
    (cd "$root/android" && ./gradlew -q assembleRelease)
    apk="$dist/AndroLinx-$version.apk"
    cp "$root/android/app/build/outputs/apk/release/app-release.apk" "$apk"
    name="androlinx-$version-android"
    stage="$dist/$name"
    mkdir -p "$stage"
    cp "$apk" "$stage/"
    cp "$root/packaging/install-android.sh" "$stage/"
    cp "$root/scripts/android-helper.sh" "$stage/start-helper.sh"
    cp "$root/LICENSE" "$root/NOTICE" "$stage/"
    chmod +x "$stage/install-android.sh" "$stage/start-helper.sh"
    tar -C "$dist" -czf "$dist/$name.tar.gz" "$name"
    rm -rf "$stage"
fi

(cd "$dist" && sha256sum * > SHA256SUMS)
echo
ls -lh "$dist"
