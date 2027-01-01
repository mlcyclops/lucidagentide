#!/bin/bash
# WORKSPACE part A fixtures: creates the files that are too large or gitignored to commit.
# Run once before a capture: bash docs/parity/captures/areas/WORKSPACE.fixtures/a/setup.sh
set -eu  # no pipefail: `yes | head` ends on SIGPIPE by design
d=$(cd "$(dirname "$0")" && pwd)
line='2026-12-22T10:00:00Z INFO worker tick queue=12 latency_ms=41 status=ok request handled'
mkdir -p "$d/big"
# 1.5 MB: over the 1 MB text cap, so the preview truncates it with a note (WORKSPACE-097)
yes "$line" | head -c 1572864 > "$d/big/big.log"
# 6 MB: over the 5 MB text-kind limit, so the preview refuses it (WORKSPACE-098)
yes "$line" | head -c 6291456 > "$d/big/huge.log"
# A stand-in Electron runtime (does nothing) so Run with Electron is offered (WORKSPACE-119, 121, 127).
# node_modules is gitignored, so it is created here.
bin="$d/electron-app/node_modules/electron/dist/electron"
mkdir -p "$(dirname "$bin")"
printf '#!/bin/sh\n# parity fixture: stands in for the Electron binary, does nothing\nexit 0\n' > "$bin"
chmod +x "$bin"
echo "fixtures ready in $d"
