#!/bin/bash
# Run a command in the spike image (podman build -t spikeweb env/) with this repo, the host's
# cargo and rustup, and OUT (default /tmp/spikeweb: target dir and runs/) mounted.
# Example, from examples/host: env/run.sh cargo build --release && ./runall.sh
set -eu
repo=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)
out=${OUT:-/tmp/spikeweb}; mkdir -p "$out"
exec podman run --rm --userns=keep-id --network=host \
  -v "$repo:/w" -v "$HOME/.cargo:$HOME/.cargo" -v "$HOME/.rustup:$HOME/.rustup" -v "$out:/out" \
  -e HOME="$HOME" -e PATH="$HOME/.cargo/bin:/usr/bin" -e CARGO_TARGET_DIR=/out/target \
  -w /w/native/crates/lucid-webview/examples/host spikeweb "$@"
