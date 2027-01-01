#!/bin/bash
# Wayland session, app forced onto XWayland: drive-xwayland.sh <name> [env...]
set -u
name=$1; shift
out=/out/runs/$name; rm -rf "$out"; mkdir -p "$out"
export XDG_RUNTIME_DIR=$(mktemp -d) LIBGL_ALWAYS_SOFTWARE=1
weston --backend=headless --xwayland --socket=wl-spike --width=1100 --height=760 >"$out/weston.txt" 2>&1 & w=$!
python3 -m http.server 8765 --bind 127.0.0.1 -d www >/dev/null 2>&1 & srv=$!
for _ in $(seq 50); do d=$(ls /tmp/.X11-unix 2>/dev/null | sed -n 's/^X/:/p' | head -1); [ -n "$d" ] && break; sleep 0.1; done
# What a LUCID launcher would do on a Wayland desktop: hide WAYLAND_DISPLAY from winit and GDK.
env -u WAYLAND_DISPLAY DISPLAY="$d" GDK_BACKEND=x11 "$@" timeout 30 /out/target/release/lucid-webview-host > "$out/log.txt" 2>"$out/stderr.txt"
echo "exit=$? display=$d" >> "$out/log.txt"
kill $srv $w 2>/dev/null
