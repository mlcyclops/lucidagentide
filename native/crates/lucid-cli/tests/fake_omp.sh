#!/bin/sh
# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1
#
# Stands in for omp in tests/run.rs: it is what LUCID_OMP_ONLY names. It prints its arguments, one per line
# as `arg=<argument>`, then `cwd=<its working folder>`, then its environment sorted, and exits with
# FAKE_OMP_EXIT (0 without it). With FAKE_OMP_WAIT set it prints `ready` and waits for SIGTERM (exit 42) or
# SIGHUP (exit 43) instead.
if [ -n "$FAKE_OMP_WAIT" ]; then
  trap 'exit 42' TERM
  trap 'exit 43' HUP
  echo ready
  while :; do sleep 0.05; done
fi
for a in "$@"; do printf 'arg=%s\n' "$a"; done
printf 'cwd=%s\n' "$(pwd -P)"
env | sort
exit "${FAKE_OMP_EXIT:-0}"
