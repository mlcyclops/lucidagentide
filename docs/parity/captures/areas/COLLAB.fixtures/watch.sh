#!/usr/bin/env bash
# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1
# Waits for the QA engine data root of <port> and installs the remote-spokes fixture into it.
# Start it BEFORE the parity capture run, with the same TMPDIR the run uses (cli.mjs: join(tmpdir(), lucid-qa-fleet-<port>)).
# usage: TMPDIR=<same as the run> [MEETINGS_PORT=8129] [NO_SPOKES=1] watch.sh <port> [timeout-seconds, default 600]
# MEETINGS_PORT: also writes the Meeting Hub endpoint file into the QA home (the stub listens on that port).
set -u
port=${1:?usage: watch.sh <port> [timeout-seconds]}
limit=${2:-600}
here=$(cd "$(dirname "$0")" && pwd)
data="${TMPDIR:-/tmp}"; data="${data%/}/lucid-qa-fleet-${port}/data"
end=$(( $(date +%s) + limit ))
echo "watching $data"
# start_qa_fleet.mjs wipes the folder on a normal start, then creates data/ before it spawns the engine.
# Wait for a FRESH data dir: a leftover from an earlier run (same inode as at start) is ignored.
old=$(stat -c %i "$data" 2>/dev/null || echo none)
while :; do
  if [ -d "$data" ] && [ "$(stat -c %i "$data" 2>/dev/null)" != "$old" ]; then break; fi
  [ "$(date +%s)" -ge "$end" ] && { echo "timed out waiting for $data"; exit 1; }
  sleep 0.2
done
if [ -n "${MEETINGS_PORT:-}" ]; then
  home="${data%/data}/home/.lucid-meetings"; mkdir -p "$home"
  printf '{"v":1,"port":%s,"key":"%s"}\n' "$MEETINGS_PORT" "$(printf '0%.0s' $(seq 63))1" > "$home/hub-endpoint.json"
fi
[ -n "${NO_SPOKES:-}" ] && exit 0
exec bun "$here/install.mjs" "$data"
