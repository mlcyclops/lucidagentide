#!/bin/bash
# Spike driver, run inside the spikeweb container: drive.sh <name> [env...]
# Xvfb + page server + host; screenshots and focus checks on a fixed timeline.
set -u
name=$1; shift
out=/out/runs/$name; rm -rf "$out"; mkdir -p "$out"
export DISPLAY=:91 GDK_BACKEND=x11 WINIT_UNIX_BACKEND=x11 LIBGL_ALWAYS_SOFTWARE=1
Xvfb :91 -screen 0 1100x760x24 >/dev/null 2>&1 & xv=$!
sleep 0.5; openbox >/dev/null 2>&1 & sleep 0.5
python3 -m http.server 8765 --bind 127.0.0.1 -d www >/dev/null 2>&1 & srv=$!
sleep 1
env "$@" /out/target/release/lucid-webview-host > "$out/log.txt" 2>"$out/stderr.txt" & app=$!
shot() { import -window root "$out/$1.png"; }
rss() { echo "$1 host_rss_kb=$(ps -o rss= -p $app) webkit_rss_kb=$(ps -C WebKitWebProcess,WebKitNetworkProcess -o rss= | awk '{s+=$1} END{print s+0}') webkit_procs=$(ps -C WebKitWebProcess -o pid= | wc -l) pss_total_kb=$(for p in $app $(pgrep -f 'WebKit(Web|Network)Process'); do awk '/^Pss:/{print $2}' /proc/$p/smaps_rollup 2>/dev/null; done | awk '{s+=$1} END{print s+0}')" >> "$out/rss.txt"; }
sleep 0.4; rss before-views
sleep 3.6; shot 1-initial; rss after-4-views
a=$(grep -m1 "visible A true" "$out/log.txt" | sed -E 's/.*x: (-?[0-9]+), y: (-?[0-9]+), w: ([0-9]+), h: ([0-9]+).*/\1 \2 \3 \4/')
wid=$(xdotool search --name "lucid-webview spike" | head -1)
eval "$(xdotool getwindowgeometry --shell "$wid")"; ox=$X; oy=$Y; echo "window $ox,$oy" >> "$out/rss.txt"
if [ -n "$a" ]; then set -- $a; xdotool mousemove $(( ox + $1 + $3/2 )) $(( oy + $2 + $4/2 + 14 )) click 1; sleep 0.2; xdotool type --delay 30 abc; fi
sleep 0.5; xdotool mousemove $(( ox + 90 )) $(( oy + 37 )) click 1; sleep 0.2; xdotool type --delay 30 xyz
sleep 0.5; shot 2-focus
sleep 2.5; shot 3-popup
sleep 5; shot 4-scrolled
sleep 3; shot 5-resized
wait $app; echo "exit=$?" >> "$out/log.txt"
kill $srv $xv 2>/dev/null
