#!/bin/sh
# Builds everything and writes ready-to-install packages to dist/:
#
#   androlinx-<version>-linux-<arch>.tar.gz   programs, install.sh, uninstall.sh
#   androlinx_<version>-1_<arch>.deb          for Debian, Ubuntu and others
#   androlinx-<version>-1.<arch>.rpm          for Fedora and openSUSE
#   androlinx-<version>-1-<arch>.pkg.tar.zst  for Arch
#   AndroLinx-<version>.apk                   the app, for phone and tablet
#   androlinx-<version>-android.tar.gz        the app with install-android.sh
#   SHA256SUMS
#
# Whoever installs from these needs no compiler, Rust, JDK or Android SDK.
# The .deb, .rpm and Arch packages are made by nfpm (https://nfpm.goreleaser.com)
# and left out when it is not installed. scripts/test-packages.sh tries them.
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

# The packages for the package managers, from the programs in $1.
distro_packages() {
    if ! command -v nfpm >/dev/null 2>&1; then
        [ -z "${CI:-}" ] || { echo "nfpm is not installed" >&2; exit 1; }
        echo "note: nfpm is not installed: no .deb, .rpm and Arch packages"
        return
    fi
    files="$dist/files"
    mkdir -p "$files"
    cp "$1/androlinx" "$1/androlinx-ui" "$root/contrib/androlinx.desktop" "$root/LICENSE" "$root/NOTICE" "$files/"
    # The service of a package is in place already, and starts /usr/bin.
    sed -e 's|%h/.local/bin/|/usr/bin/|' -e '/install -Dm644/d' -e 's|Install with:|Start it with:|' "$root/contrib/androlinx.service" > "$files/androlinx.service"
    { cat "$root/NOTICE"; printf '\nOn Debian systems, the GNU General Public License is in\n/usr/share/common-licenses/GPL-3.\n'; } > "$files/copyright"
    case "$arch" in
        x86_64) goarch=amd64 ;;
        aarch64) goarch=arm64 ;;
        *) goarch=$arch ;;
    esac
    # The files carry the date of the last commit, not of this build.
    built=$(git -C "$root" log -1 --format=%ct 2>/dev/null) || built=$(date +%s)
    for kind in deb rpm archlinux; do
        (cd "$files" && VERSION="$version" ARCH="$goarch" SOURCE_DATE_EPOCH="$built" nfpm package --config "$root/packaging/nfpm.yaml" --packager "$kind" --target "$dist/")
    done
    rm -rf "$files"
}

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
    distro_packages "$stage/bin"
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
