#!/bin/bash
# Wayland check, inside the spikeweb container: drive-wayland.sh <name> [env...]
set -u
name=$1; shift
out=/out/runs/$name; rm -rf "$out"; mkdir -p "$out"
export XDG_RUNTIME_DIR=$(mktemp -d) WAYLAND_DISPLAY=wl-spike GDK_BACKEND=wayland LIBGL_ALWAYS_SOFTWARE=1
unset DISPLAY
weston --backend=headless --socket=wl-spike --width=1100 --height=760 >"$out/weston.txt" 2>&1 & w=$!
python3 -m http.server 8765 --bind 127.0.0.1 -d www >/dev/null 2>&1 & srv=$!
sleep 1.5
env "$@" timeout 30 /out/target/release/lucid-webview-host > "$out/log.txt" 2>"$out/stderr.txt"
echo "exit=$?" >> "$out/log.txt"
kill $srv $w 2>/dev/null
