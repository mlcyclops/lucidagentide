#!/bin/sh
# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1
#
# usage: test_packages.sh <folder> deb|rpm|appimage [released package of the same kind]
#
# Checks what `cargo xtask package linux --release` put into <folder>, as root inside ONE clean container or machine:
# it installs and removes the package there. deb: Debian 13 or Ubuntu 24.04; rpm: Fedora; appimage: any of these with
# the app's libraries, xvfb and curl installed. With a released package (kept outside <folder>) the upgrade from it is
# checked too. Without /proc (a chroot that may not mount it) the engine cannot run: only --version of the app does.
set -eu
name=lucidagentide-desktop
app=/opt/LucidAgentIDE
link=/usr/bin/$name
entry=/usr/share/applications/$name.desktop
fail() { echo "FAIL: $*" >&2; exit 1; }

[ $# -ge 2 ] || fail "usage: $0 <folder> deb|rpm|appimage [released package]"
[ "$(id -u)" = 0 ] || fail "run as root in a clean container"
dir=$(cd "$1" && pwd)
kind=$2
old=${3:-}
[ -z "$old" ] || old=$(realpath -e -- "$old")

# The one file of <folder> that the pattern names.
one() {
    # shellcheck disable=SC2086 # the pattern is meant to be expanded
    set -- "$dir"/$1
    { [ $# = 1 ] && [ -f "$1" ]; } || fail "not one file: $*"
    echo "$1"
}

installed_ok() {
    [ "$(readlink -f "$link")" = "$app/$name" ] || fail "$link does not lead to the program"
    said=$("$link" --version) || fail "$name --version"
    [ "$said" = "$version" ] || fail "$name --version says $said, not $version"
    if [ -e /proc/self/exe ]; then
        "$link" --check-install || fail "$name --check-install"
        said=$("$app/resources/repo/bin/lucid" --version) || fail "lucid --version"
        echo "lucid --version: $said"
        case $said in *[0-9].[0-9]*) ;; *) fail "lucid --version names no version" ;; esac
    else
        echo "SKIPPED: --check-install and lucid --version (no /proc here)"
    fi
    [ "$(cat "$app/resources/install-kind")" = "$kind" ] || fail "install-kind is not $kind"
    grep -qx "Exec=$app/$name %U" "$entry" || fail "the menu entry starts something else"
    grep -qx 'MimeType=x-scheme-handler/lucid;' "$entry" || fail "the menu entry takes no lucid: links"
    for s in 16 32 48 256 512; do
        [ -f "/usr/share/icons/hicolor/${s}x$s/apps/$name.png" ] || fail "no icon of $s pixels"
    done
}

removed_ok() {
    for p in "$app" "$link" "$entry"; do
        { [ ! -e "$p" ] && [ ! -L "$p" ]; } || { find "$p" | head -n 8 >&2; fail "$p is left"; }
    done
    left=$(find /usr/bin /usr/share -name "*$name*")
    [ -z "$left" ] || fail "left: $left"
    [ -f "$mine" ] || fail "a file in the home folder is gone"
}

# A home of root's own: a CI container's HOME belongs to the runner's user, and lucid refuses such a folder.
HOME=$(mktemp -d)
export HOME

# What a removal must leave alone.
mine=$HOME/.config/LucidAgentIDE/test-keeps-this
mkdir -p "${mine%/*}"
: >"$mine"

case $kind in
deb | rpm)
    if [ "$kind" = deb ]; then
        export DEBIAN_FRONTEND=noninteractive
        new=$(one "${name}_*_amd64.deb")
        version=$(dpkg-deb -f "$new" Version)
        add() { apt-get install -y --reinstall --allow-downgrades "$1"; }
        take() { apt-get remove -y "$name"; }
        apt-get update
    else
        new=$(one "$name-*.x86_64.rpm")
        version=$(rpm -qp --qf '%{VERSION}' "$new")
        add() {
            # dnf does nothing for the version that is there; `reinstall` does what an upgrade does to the scripts.
            if [ "$(rpm -q --qf '%{VERSION}-%{RELEASE}' "$name")" = "$(rpm -qp --qf '%{VERSION}-%{RELEASE}' "$1")" ]; then
                dnf reinstall -y "$1"
            else
                dnf install -y "$1"
            fi
        }
        take() { dnf remove -y "$name"; }
    fi

    echo "== install"
    add "$new"
    installed_ok
    echo "== upgrade over this package"
    add "$new"
    installed_ok
    echo "== remove"
    take
    removed_ok

    if [ -n "$old" ]; then
        echo "== upgrade over the released package"
        add "$old"
        [ -e "$link" ] || fail "the released package made no command"
        add "$new"
        installed_ok
        take
        removed_ok
    else
        echo "SKIPPED: upgrade over a released package (none given)"
    fi
    ;;
appimage)
    work=$(mktemp -d)
    # The app's last processes may still write there as they end.
    trap 'rm -rf -- "$work" 2>/dev/null || true' EXIT
    cp -- "$dir/LucidAgent-x86_64.AppImage" "$work/app.AppImage"
    chmod +x "$work/app.AppImage"
    cd "$work"
    ./app.AppImage --appimage-extract >/dev/null
    version=$(sed -n 's/^X-AppImage-Version=//p' "squashfs-root/$name.desktop")
    [ -n "$version" ] || fail "the image names no version"
    [ "$(cat squashfs-root/resources/install-kind)" = appimage ] || fail "install-kind is not appimage"
    # Without FUSE, and each argument goes through AppRun to the program.
    said=$(./app.AppImage --appimage-extract-and-run --version) || fail "--version"
    [ "$said" = "$version" ] || fail "--version says $said, not $version"
    said=$(./app.AppImage --appimage-extract-and-run --check-install) || fail "--check-install: $said"
    echo "$said"
    case $said in *"/resources/runtimes/bun"*) ;; *) fail "the engine is not the image's own" ;; esac
    # The updater puts a new AppImage in place only when it answers 0 here.
    said=$(./app.AppImage --appimage-extract-and-run --check-package) || fail "--check-package: $said"
    # And it starts: a screen of its own, an empty home, until its engine answers.
    mkdir home
    HOME="$work/home" LUCID_JOB_OS_TASKS=0 LIBGL_ALWAYS_SOFTWARE=1 \
        setsid xvfb-run -a ./app.AppImage --appimage-extract-and-run >app.log 2>&1 &
    pid=$!
    up=
    for _ in $(seq 1 900); do
        case $(curl -s -m 2 http://127.0.0.1:5319/api/health || true) in *'"ok":true'*) up=1; break ;; esac
        kill -0 "$pid" 2>/dev/null || break
        sleep 0.2
    done
    kill -TERM -- "-$pid" 2>/dev/null || true
    [ -n "$up" ] || { cat app.log >&2; fail "the app's engine did not answer"; }
    ;;
*) fail "unknown kind $kind" ;;
esac
echo "PASS: $kind $version"
