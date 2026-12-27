#!/bin/sh
# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1
#
# Stands in for Bun in tests/delegate.rs. It prints its arguments, one per line, then one variable of its
# environment and its working folder, and exits 7. With FAKE_BUN_WAIT set it waits for SIGTERM (exit 42) or
# SIGHUP (exit 43) instead.
if [ -n "$FAKE_BUN_WAIT" ]; then
  trap 'exit 42' TERM
  trap 'exit 43' HUP
  echo ready
  while :; do sleep 0.05; done
fi
for a in "$@"; do printf '%s\n' "$a"; done
printf 'mark=%s\n' "$LUCID_CLI_TEST_MARK"
printf 'cwd=%s\n' "$(pwd -P)"
exit 7
