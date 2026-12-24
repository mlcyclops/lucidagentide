#!/usr/bin/env bash
# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1
#
# tools/package_start.sh <folder of cargo xtask package>: starts the built app from a folder with a blank and an umlaut
# in its name, with an empty home and a PATH that holds none of the programs it brings, waits for its engine, and
# checks that closing it leaves none of its processes. Give it a screen of its own: on Windows and macOS it uses the
# one of the session it runs in.
set -euo pipefail
work=$(mktemp -d)
place="$work/Meine Prögramme"
mkdir -p "$place" "$work/home"
case $(uname -s) in
Darwin) app="$place/Lucid Agent (Rust).app/Contents/MacOS/lucid-app"; ditto -x -k "$1"/LucidAgent-rust-macos-*.zip "$place" ;;
Linux) app="$place/lucid-agent-rust/lucid-app"; tar -xzf "$1"/LucidAgent-rust-linux-*.tar.gz -C "$place" ;;
*) app="$place/lucid-agent-rust/lucid-app.exe"; (cd "$1" && /c/Windows/System32/tar.exe -xf LucidAgent-rust-windows-*.zip -C "$(cygpath -w "$place")") ;;
esac

export HOME="$work/home" LUCID_JOB_OS_TASKS=0
# They would lead out of the empty home.
unset XDG_CONFIG_HOME XDG_DATA_HOME XDG_CACHE_HOME XDG_STATE_HOME
start=("$app")
case $(uname -s) in
Darwin) export PATH=/usr/bin:/bin:/usr/sbin:/sbin ;;
Linux)
    chmod -R a-w "$place"
    # A screen of its own, never the one somebody works at.
    start=(xvfb-run -a "$app")
    export PATH=/usr/bin:/bin LIBGL_ALWAYS_SOFTWARE=1 ;;
*)
    home=$(cygpath -w "$HOME")
    export USERPROFILE="$home" APPDATA="$home\\AppData\\Roaming" LOCALAPPDATA="$home\\AppData\\Local"
    export PATH="/usr/bin:/c/Windows/System32:/c/Windows" ;;
esac

"${start[@]}" >"$work/app.log" 2>&1 &
pid=$!
# A path as a pattern that means only itself: "(Rust)" is a group otherwise.
literal() { printf %s "$1" | sed 's/[][().*^$?+{}|\\]/\\&/g'; }
# The processes of the unpacked copy, and of no other LUCID on this machine; on Windows those named $1, if given.
ours() {
    case $(uname -s) in
    Darwin | Linux) pgrep -f "$(literal "$place")" || true ;;
    *) PLACE=$(cygpath -w "$place") ONLY=${1:-} /c/Windows/System32/WindowsPowerShell/v1.0/powershell.exe -NoProfile -Command "Get-CimInstance Win32_Process | Where-Object { \$_.ExecutablePath -and \$_.ExecutablePath.StartsWith(\$env:PLACE, 'OrdinalIgnoreCase') -and (-not \$env:ONLY -or \$_.Name -eq \$env:ONLY) } | ForEach-Object { \$_.ProcessId }" | tr -d '\r' ;;
    esac
}
# Without OpenGL, as on a CI runner, the Windows app ends and starts again to draw in software.
running() {
    kill -0 "$pid" 2>/dev/null && return
    case $(uname -s) in Darwin | Linux) false ;; *) [ -n "$(ours lucid-app.exe)" ] ;; esac
}
answer=
for _ in $(seq 1 300); do
    answer=$(curl -s -m 2 http://127.0.0.1:5329/api/health || true)
    # The front door answers before the engine behind it is up, with "ok":false.
    case $answer in *'"ok":true'*) break ;; esac
    running || break
    sleep 0.2
done
echo "engine: ${answer:-no answer}"
running || echo "the app has ended: $(wait "$pid" && echo 0 || echo $?)"
sleep 3
alive=$(running && echo yes || echo no)
# The app itself, not xvfb-run around it. Ending it hard is the worse case: the engine has to notice by itself.
case $(uname -s) in
Darwin | Linux) pkill -f "$(literal "$app")" || true ;;
*) for p in $(ours lucid-app.exe); do taskkill.exe //PID "$p" //F >/dev/null 2>&1 || true; done ;;
esac
for _ in $(seq 1 100); do
    left=$(ours)
    [ -n "$left" ] || break
    sleep 0.2
done
cat "$work/app.log"
find "$work/home" -name engine.log -exec tail -n 20 {} +
chmod -R u+w "$work" && rm -rf "$work" || true
[[ $answer == *'"ok":true'* ]] || { echo "::error::the engine did not answer"; exit 1; }
[ "$alive" = yes ] || { echo "::error::the app ended by itself"; exit 1; }
[ -z "$left" ] || { echo "::error::left running: $left"; exit 1; }
