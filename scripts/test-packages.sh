#!/usr/bin/env bash
# Installs the packages in dist/ on the distributions they are for, each in a
# container, starts AndroLinx there, and removes it again.
#
#   scripts/test-packages.sh                      all of them
#   scripts/test-packages.sh debian:12 archlinux  only these images
#
# Needs Docker, and the packages from scripts/package.sh.
set -u
root=$(cd "$(dirname "$0")/.." && pwd)
dist="${DIST:-$root/dist}"
images=("$@")
[ $# -gt 0 ] || images=(debian:12 debian:13 ubuntu:22.04 ubuntu:24.04 fedora:latest opensuse/tumbleweed archlinux:latest)

# What happens inside the container. $1: the package manager, $2: the version.
inside=$(cat <<'EOF'
set -eu
case "$1" in
    apt)
        export DEBIAN_FRONTEND=noninteractive
        apt-get update -qq
        add="apt-get install -y -qq --no-install-recommends /dist/*.deb"
        del="apt-get purge -y -qq androlinx" ;;
    dnf)
        add="dnf install -y -q --setopt=install_weak_deps=False /dist/*.rpm"
        del="dnf remove -y -q androlinx" ;;
    zypper)
        # Nobody that the system knows has signed the package.
        add="zypper --non-interactive --quiet --no-gpg-checks install --no-recommends --allow-unsigned-rpm /dist/*.rpm"
        del="zypper --non-interactive --quiet remove androlinx" ;;
    pacman)
        pacman -Syu --noconfirm >/dev/null 2>&1
        add="pacman -U --noconfirm /dist/*.pkg.tar.zst"
        del="pacman -R --noconfirm androlinx" ;;
esac
$add >/tmp/log 2>&1 || { tail -n 20 /tmp/log; echo "it cannot be installed"; exit 1; }
[ "$(androlinx --version)" = "androlinx $2" ] || { echo "wrong version: $(androlinx --version)"; exit 1; }
for p in androlinx androlinx-ui; do
    if ldd "/usr/bin/$p" | grep "not found"; then echo "$p misses libraries"; exit 1; fi
done
for f in /usr/share/applications/androlinx.desktop /usr/lib/systemd/user/androlinx.service; do
    [ -f "$f" ] || { echo "$f is missing"; exit 1; }
done
grep -q '^ExecStart=/usr/bin/androlinx daemon$' /usr/lib/systemd/user/androlinx.service || { echo "the service starts something else"; exit 1; }
export XDG_RUNTIME_DIR=/tmp
androlinx daemon --no-ui --no-clipboard --no-mdns --data-dir /tmp/data >/tmp/daemon.log 2>&1 &
sleep 2
androlinx status >/tmp/status 2>&1 || { cat /tmp/daemon.log /tmp/status; echo "it does not start"; exit 1; }
kill $!
$del >/tmp/log 2>&1 || { tail -n 20 /tmp/log; echo "it cannot be removed"; exit 1; }
for f in /usr/bin/androlinx /usr/bin/androlinx-ui /usr/lib/systemd/user/androlinx.service; do
    [ ! -e "$f" ] || { echo "$f is left behind"; exit 1; }
done
EOF
)

version=$("$root/scripts/bump-version.sh")
failed=0
for image in "${images[@]}"; do
    case "$image" in
        debian*|ubuntu*) manager=apt ;;
        fedora*) manager=dnf ;;
        opensuse*) manager=zypper ;;
        archlinux*) manager=pacman ;;
        *) echo "unknown distribution: $image" >&2; exit 2 ;;
    esac
    if out=$(docker run --rm -v "$dist:/dist:ro" "$image" sh -c "$inside" sh "$manager" "$version" 2>&1); then
        echo "  ok    $image"
    else
        echo "  FAIL  $image"
        printf '%s\n' "$out" | tail -n 25 | sed 's/^/          /'
        failed=1
    fi
done
exit $failed
