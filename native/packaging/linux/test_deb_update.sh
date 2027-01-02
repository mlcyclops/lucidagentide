#!/bin/sh
# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1
#
# usage: test_deb_update.sh <folder> <released deb>
#
# The update as the released app's electron-updater does it (DebUpdater.js: `dpkg -i`, and when that fails
# `apt-get install -f -y`), as root in a clean system with no WebKitGTK yet, so that the new package has a missing
# dependency. First with nothing apt can fetch: the app must still be installed. Then with the mirror: it is configured.
set -eu
name=lucidagentide-desktop
program=/opt/LucidAgentIDE/$name
fail() { echo "FAIL: $*" >&2; exit 1; }
[ $# = 2 ] || fail "usage: $0 <folder> <released deb>"
[ "$(id -u)" = 0 ] || fail "run as root in a clean system"
new=$(realpath -e -- "$1"/${name}_*_amd64.deb)
old=$(realpath -e -- "$2")
version=$(dpkg-deb -f "$new" Version)
# What keeps dpkg from touching an installed app on a system too old for the new one.
[ "$(dpkg-deb -f "$new" Pre-Depends)" = "libc6 (>= 2.35)" ] || fail "no Pre-Depends on libc6"
status() { dpkg-query -W -f '${db:Status-Status}' "$name" 2>/dev/null || true; }

export DEBIAN_FRONTEND=noninteractive
apt-get update
apt-get install -y "$old"
[ -e "$program" ] || fail "the released package has no program"
[ "$(dpkg-query -W -f '${db:Status-Status}' libwebkit2gtk-4.1-0 2>/dev/null)" != installed ] ||
    fail "WebKitGTK is there already: this system tests nothing"

echo "== dpkg -i with a missing dependency, apt with nothing to fetch from"
if dpkg -i "$new"; then fail "dpkg configured the package without its dependencies"; fi
apt-get -o Acquire::http::Proxy=http://127.0.0.1:9 -o Acquire::https::Proxy=http://127.0.0.1:9 install -f -y ||
    echo "apt fetched nothing"
case $(status) in
installed | unpacked | half-configured) echo "the app is $(status)" ;;
*) fail "apt left the app $(status)" ;;
esac
[ -e "$program" ] || fail "the program is gone"

echo "== the same with the mirror"
apt-get install -f -y
[ "$(status)" = installed ] || fail "after apt-get install -f the app is $(status)"
[ "$(dpkg-query -W -f '${Version}' "$name")" = "$version" ] || fail "not the new version"
said=$("$program" --version) || fail "--version"
[ "$said" = "$version" ] || fail "--version says $said"
apt-get remove -y "$name"
echo "PASS: update from $(basename "$old") on $(. /etc/os-release && echo "$PRETTY_NAME")"
