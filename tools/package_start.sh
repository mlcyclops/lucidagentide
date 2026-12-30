#!/usr/bin/env bash
# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1
#
# tools/package_start.sh <folder of cargo xtask package>: starts the built app from a folder with a blank and an umlaut
# in its name, with an empty home and a PATH that holds none of the programs it brings, waits for its engine, and
# checks that closing it leaves none of its processes. Then runs the packaged `lucid`. Give it a screen of its own: on
# Windows and macOS it uses the one of the session it runs in.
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

# What an app can leave in the system for after it is gone: started with the session, by a time, for a link, by a
# browser. Listed before the start and after the end; the app has to leave them as they were.
places() {
    case $(uname -s) in
    Linux)
        for d in .config/systemd/user .config/autostart .local/share/applications .config/google-chrome/NativeMessagingHosts .config/chromium/NativeMessagingHosts; do
            echo "$d: $(find "$HOME/$d" \( -type f -o -type l \) 2>/dev/null | sort | tr '\n' ' ')"
        done
        echo "mimeapps.list: $(cat "$HOME/.config/mimeapps.list" 2>/dev/null | tr '\n' ' ')" ;;
    Darwin)
        for d in "Library/LaunchAgents" "Library/Application Support/Google/Chrome/NativeMessagingHosts" "Library/Application Support/Chromium/NativeMessagingHosts"; do
            echo "$d: $(find "$HOME/$d" -type f 2>/dev/null | sort | tr '\n' ' ')"
        done
        echo "launchd: $(launchctl list 2>/dev/null | grep -ci lucid || true)"
        echo "login items: $(osascript -e 'tell application "System Events" to get the name of every login item' 2>/dev/null || echo 'not readable here')"
        echo "lucid:// handler: $(/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -dump 2>/dev/null | grep -c 'lucid:' || true)" ;;
    *)
        for k in 'HKCU\Software\Microsoft\Windows\CurrentVersion\Run' 'HKCU\Software\Microsoft\Windows\CurrentVersion\RunOnce' 'HKCU\Software\Classes\lucid' 'HKCU\Software\Google\Chrome\NativeMessagingHosts' 'HKCU\Software\Chromium\NativeMessagingHosts' 'HKCU\Software\Microsoft\Edge\NativeMessagingHosts'; do
            echo "$k: $(reg.exe query "$k" //s 2>/dev/null | tr -d '\r' | grep -v '^$' | tr '\n' ' ')"
        done
        echo "tasks: $(schtasks.exe //Query //FO CSV //NH 2>/dev/null | tr -d '\r' | grep -i lucid | tr '\n' ' ')" ;;
    esac
}
places >"$work/places.before"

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
# The packaged `lucid`, with the same empty home and PATH: no Bun, no checkout, no account. `check` starts the gate's
# scanner on the package's Python; `--version` goes through to the package's omp on its Bun.
cli=yes
case $(uname -s) in
Darwin) lucid="$place/Lucid Agent (Rust).app/Contents/Resources/repo/bin/lucid" ;;
Linux) lucid="$place/lucid-agent-rust/resources/repo/bin/lucid" ;;
*) lucid="$place/lucid-agent-rust/resources/repo/bin/lucid.exe" ;;
esac
for args in "--help" "check" "--no-engine --version"; do
    # shellcheck disable=SC2086 # several words
    if said=$(cd "$work/home" && "$lucid" $args </dev/null 2>&1); then code=0; else code=$?; cli=no; fi
    printf 'lucid %s: exit %s\n%s\n' "$args" "$code" "$said"
done
# The last one is omp's answer: the version the package holds.
omp=$(sed -n 's/^[[:space:]]*"version": *"\([^"]*\)".*/\1/p' "${lucid%/bin/lucid*}/node_modules/@oh-my-pi/pi-coding-agent/package.json" | head -1)
# A start that is not contained says so first, on stderr.
[ -n "$omp" ] && [ "$(printf '%s\n' "$said" | tail -n 1 | tr -d '\r')" = "$omp" ] || cli=no
places >"$work/places.after"
echo "what stays in the system after the app, before its start:"
sed 's/^/  /' "$work/places.before"
same=yes
diff "$work/places.before" "$work/places.after" || same=no
cat "$work/app.log"
find "$work/home" -name engine.log -exec tail -n 20 {} +
chmod -R u+w "$work" && rm -rf "$work" || true
[[ $answer == *'"ok":true'* ]] || { echo "::error::the engine did not answer"; exit 1; }
[ "$alive" = yes ] || { echo "::error::the app ended by itself"; exit 1; }
[ "$same" = yes ] || { echo "::error::the app changed what stays in the system (the lines above)"; exit 1; }
[ "$cli" = yes ] || { echo "::error::the packaged lucid did not run (the lines above)"; exit 1; }
[ -z "$left" ] || { echo "::error::left running: $left"; exit 1; }
