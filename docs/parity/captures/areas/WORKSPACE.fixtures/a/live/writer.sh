#!/bin/bash
# parity fixture: rewrites live.html every 2 s with a new revision so a reopen shows fresh disk content
d=$(dirname "$0"); n=0; end=$((SECONDS+${1:-900}))
while [ $SECONDS -lt $end ]; do n=$((n+1)); c=$(( (n*47) % 360 ))
printf '<!doctype html><html><head><meta charset="utf-8"><title>Live file</title><style>body{margin:0;padding:28px;background:hsl(%d,45%%,14%%);color:#fff;font:20px/1.5 system-ui,sans-serif}b{font-size:64px;display:block}</style></head><body><p>live.html as saved on disk</p><b>revision %d</b><p>written at %s</p></body></html>\n' $c $n "$(date +%H:%M:%S)" > "$d/live.html.tmp" && mv "$d/live.html.tmp" "$d/live.html"
sleep 2; done
