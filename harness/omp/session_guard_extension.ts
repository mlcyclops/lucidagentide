// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/session_guard_extension.ts - the last extension of every LUCID session (P-GATE.2, ADR-0853).
//
// 1. A session needs every extension that protects it. This one runs after the others and compares their marks
//    (loaded_marks.ts) with the files omp was started with. For each main session it reports the marked ones to the
//    engine, which sends no prompt before that report has every part (desktop/session_start.ts).
// 2. In a session where a part is missing, a sub-agent's included, every tool call is denied.
// 3. An extension that never finishes loading ends omp after WAIT_MS, with the names of the ones that are missing.

import * as fs from "node:fs";
import { forgetRecent, GUARD, loadedMarks, partsGiven, recentMarks, START_ENV, STARTED } from "./loaded_marks.ts";
import { protectionRefusal } from "./protection_refusal.ts";
import { writeStderrNotice } from "./stderr_notice.ts";

/** How long omp may wait for the next extension. The app gives up on a session after 30 s and quotes omp's last line. */
const WAIT_MS = 25_000;

interface Pi {
  events?: object;
  on?(event: "tool_call", handler: () => { block: true; reason: string }): void;
  on?(event: "session_start", handler: (event: unknown, ctx: { sessionManager: { getSessionId(): string } }) => void): void;
}

// The engine's value for this omp process. It is overwritten as this file is read, so no program omp starts for a session
// inherits it. Empty, not deleted: Bun keeps a deleted variable in the environment omp's shell starts from. omp evaluates this file again for each main session, so what writes the line stays on globalThis.
const REPORT = Symbol.for("lucid.reportStarted");
const g = globalThis as { [REPORT]?: (session: string, parts: string[]) => void };
const start = process.env[START_ENV];
process.env[START_ENV] = "";
g[REPORT] ??= start ? (session, parts) => writeStderrNotice(`\n${STARTED}${JSON.stringify({ start, session, parts })}\n`) : () => {};

// omp evaluates this file once for a main session and calls the function below again for each of its sub-agents.
let mainSessionLoaded = false;
let waiting: ReturnType<typeof setInterval> | undefined;
if (partsGiven(process.argv).length > 0) {
  const since = Date.now();
  waiting = setInterval(() => {
    const recent = recentMarks();
    if (Date.now() - Math.max(since, recent.at) < WAIT_MS) return;
    const missing = partsGiven(process.argv).filter((n) => !recent.names.has(n));
    try { fs.writeSync(2, `\n${protectionRefusal(missing.length > 0 ? missing : [GUARD])}\n`); } catch { /* the reader is gone */ }
    process.exit(1);
  }, 1000);
  waiting.unref?.();
}

export default function sessionGuardExtension(pi: Pi): void {
  clearInterval(waiting);
  forgetRecent();
  const loaded = loadedMarks(pi);
  const absent = partsGiven(process.argv).filter((n) => !loaded.has(n));
  if (absent.length > 0) pi.on?.("tool_call", () => ({ block: true, reason: protectionRefusal(absent) }));
  if (mainSessionLoaded) return;
  mainSessionLoaded = true;
  pi.on?.("session_start", (_event, ctx) => g[REPORT]?.(ctx.sessionManager.getSessionId(), [...loaded]));
}
