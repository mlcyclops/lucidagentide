#!/usr/bin/env sh
# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1
set -eu
if [ -n "${LUCID_BUN_BIN:-}" ] && [ -x "$LUCID_BUN_BIN" ]; then exec "$LUCID_BUN_BIN" "$@"; fi
if command -v bun >/dev/null 2>&1; then exec bun "$@"; fi
if command -v node >/dev/null 2>&1; then exec node "$@"; fi
printf '%s\n' 'No Bun or Node runtime found. Set LUCID_BUN_BIN to bundled Bun.' >&2
exit 1
