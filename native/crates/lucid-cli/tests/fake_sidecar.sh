#!/bin/sh
# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1
#
# Stands in for the scanner's Python in tests/preflight.rs and in native/fixtures/lucid-cli/export.ts: it is what
# SCANNER_PYTHON names, so it is started as `fake_sidecar.sh -E -s -B server.py`. SCANNER_FAKE says how it behaves;
# the request has the id s1.
good='{"id":"s1","findings":[],"scanner_version":"fake"}'
other='{"id":"s2","findings":[],"scanner_version":"fake"}'
case "$SCANNER_FAKE" in
  early_exit) exit 3 ;;
esac
read -r request
case "$SCANNER_FAKE" in
  ok) printf '%s\n' "$good" ;;
  spawn)
    {
      for a in "$@"; do printf 'arg=%s\n' "$a"; done
      printf 'cwd=%s\n' "$(pwd -P)"
      printf 'request=%s\n' "$request"
      env | sort
    } > "$SCANNER_FAKE_OUT"
    printf '%s\n' "$good" ;;
  noisy)
    printf 'not json\n\n[1]\n{"id":7}\n{"id":null,"error":"invalid-json"}\n%s\n' "$other"
    head -c 2000000 /dev/zero | tr '\0' 'x'
    printf '\n  %s  \n' "$good" ;;
  error) printf '{"id":"s1","error":"scan-failed: ValueError: boom"}\n' ;;
  error_null) printf '{"id":"s1","error":null,"findings":[],"scanner_version":"fake"}\n' ;;
  malformed) printf '{"id":"s1","findings":"none","scanner_version":"fake"}\n' ;;
  no_version) printf '{"id":"s1","findings":[]}\n' ;;
  garbage_exit) printf 'not json\n'; exit 0 ;;
  wrong_id_exit) printf '%s\n' "$other"; exit 0 ;;
  exit3) exit 3 ;;
  killed) kill -9 $$ ;;
  bus) kill -BUS $$ ;;
  # One line of the test's choosing, and time for the reader to take it before the exit is seen.
  line) printf '%s\n' "$SCANNER_FAKE_LINE"; sleep 0.5; exit 0 ;;
  # A good answer that is more than 2 MB long, and one whose line never ends.
  long_reply)
    printf '{"id":"s1","findings":[],"scanner_version":"fake","pad":"'
    head -c 2000000 /dev/zero | tr '\0' 'x'
    printf '"}\n'; sleep 0.5; exit 0 ;;
  no_line_end) printf '%s' "$good"; sleep 0.5; exit 0 ;;
  # The three that never answer leave their process id in SCANNER_FAKE_OUT when that names a file.
  hang) [ -n "$SCANNER_FAKE_OUT" ] && echo $$ > "$SCANNER_FAKE_OUT"; exec sleep 30 ;;
  garbage_hang) [ -n "$SCANNER_FAKE_OUT" ] && echo $$ > "$SCANNER_FAKE_OUT"; printf 'not json\n'; exec sleep 30 ;;
  wrong_id_hang) [ -n "$SCANNER_FAKE_OUT" ] && echo $$ > "$SCANNER_FAKE_OUT"; printf '%s\n' "$other"; exec sleep 30 ;;
  # Lines that are not answers, without an end in the time a probe has.
  flood) [ -n "$SCANNER_FAKE_OUT" ] && echo $$ > "$SCANNER_FAKE_OUT"; yes 'not json' | head -c 100000000 ;;
  *) exit 64 ;;
esac
# Like the real one, it stays until its input ends.
while read -r _; do :; done
