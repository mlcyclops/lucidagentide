// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The environment of every process a capture run starts: the QA engine, Chromium, the native app, Xvfb, the buses and
// the helper tools (ffmpeg, ffprobe, fc-match, xdotool, import, busctl, gdbus, ss, git). It is built from an allow
// list, never copied from the recorder's shell: the stills are published, the app under the camera shows parts of what
// it finds in its environment (Settings shows the last characters of a provider key), and a variable nobody thought of
// must not travel by default.
//
// Taken from the caller: where programs and the home folder are, locale, time zone, terminal type, the temp folder, and
// the two variables Windows needs to start a process at all. Everything else (DISPLAY, bus addresses, XDG folders,
// LUCID_* variables) reaches a child only when the harness sets it for that child in `set`.
const ALLOW = /^(PATH|HOME|LANG|LANGUAGE|LC_[A-Z_]+|TZ|TERM|TMPDIR|TEMP|TMP|SYSTEMROOT|PATHEXT)$/i;

/** The environment for a child process: the allow-listed variables of `base`, then `set` (undefined removes a name). */
export function childEnv(set = {}, base = process.env) {
  const env = {};
  for (const [k, v] of Object.entries(base)) if (v !== undefined && ALLOW.test(k)) env[k] = v;
  for (const [k, v] of Object.entries(set)) { if (v === undefined) delete env[k]; else env[k] = String(v); }
  return env;
}
