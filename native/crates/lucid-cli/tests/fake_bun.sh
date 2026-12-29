#!/bin/sh
# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1
#
# Stands in for Bun in tests/lucid.rs. It prints its arguments, one per line, then two variables of its
# environment and its working folder, and exits 7. With FAKE_BUN_WAIT set it waits for SIGTERM (exit 42),
# SIGHUP (exit 43) or SIGINT (exit 44) instead; with FAKE_BUN_WAIT=kill it ends itself with SIGKILL.
if [ "$FAKE_BUN_WAIT" = kill ]; then
  kill -9 $$
fi
if [ -n "$FAKE_BUN_WAIT" ]; then
  trap 'exit 42' TERM
  trap 'exit 43' HUP
  trap 'exit 44' INT
  echo ready
  while :; do sleep 0.05; done
fi
for a in "$@"; do printf '%s\n' "$a"; done
printf 'mark=%s\n' "$LUCID_CLI_TEST_MARK"
printf 'bun_options=%s\n' "${BUN_OPTIONS-unset}"
printf 'cwd=%s\n' "$(pwd -P)"
exit 7
