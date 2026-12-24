// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/open_work_extension.ts - omp says itself what it still has open (docs/parity/lean-start.md).
//
// The engine stops an idle omp. What omp still does without a turn lives in omp: a background job of its own shell
// (`cmd &`, a loop, `sleep`) is no process, so nothing outside can see it. This part runs inside omp and posts
// `{ spawn, session, open }` every LUCID_OPEN_WORK_MS, where `open` names what the session has open and is empty when there is
// nothing. The engine stops omp only after an answer with an empty list that came after it asked itself the question.
//
// No answer keeps omp: an omp without `ctx.getAsyncJobSnapshot`, a session that has had no event yet, a failed POST.
// Only the master chat's omp gets LUCID_OPEN_WORK_URL, LUCID_OPEN_WORK_SPAWN and LUCID_OPEN_WORK_MS, and only when the
// engine stops omp when idle; without them nothing here runs. The first two are read once and then emptied, so that what
// the agent starts does not inherit them.

import { engineFetch } from "./engine_channel.ts";

/** The events whose context is kept: the first one of a session, and whatever comes while it works. */
const EVENTS = ["session_start", "session_switch", "agent_start", "agent_end", "turn_end", "tool_execution_end"] as const;

interface Jobs {
  running?: { type?: unknown }[];
  delivery?: { queued?: unknown; delivering?: unknown; pendingJobIds?: unknown };
}
interface Ctx {
  getAsyncJobSnapshot?: () => Jobs | null;
  isIdle?: () => boolean;
  hasPendingMessages?: () => boolean;
  sessionManager?: { getSessionId?: () => unknown };
}

/** What the session behind `ctx` has open, in words without any text of the user's; empty when nothing is. Null when
 *  this omp cannot say. Pure. */
export function openWork(ctx: unknown): string[] | null {
  const c = (ctx ?? {}) as Ctx;
  if (typeof c.getAsyncJobSnapshot !== "function" || typeof c.isIdle !== "function") return null;
  const jobs = c.getAsyncJobSnapshot();
  if (!jobs || !Array.isArray(jobs.running)) return null;
  const open: string[] = [];
  if (!c.isIdle()) open.push("a turn runs");
  if (typeof c.hasPendingMessages === "function" && c.hasPendingMessages()) open.push("a message waits");
  if (jobs.running.length > 0) {
    const kinds = [...new Set(jobs.running.map((j) => (typeof j?.type === "string" ? j.type : "job")))].sort().join(", ");
    open.push(`${jobs.running.length} background ${jobs.running.length === 1 ? "job runs" : "jobs run"} (${kinds})`);
  }
  const d = jobs.delivery;
  if (d && (Number(d.queued) > 0 || d.delivering === true || (Array.isArray(d.pendingJobIds) && d.pendingJobIds.length > 0))) open.push("the result of a job is not delivered");
  return open;
}

/** The session id of `ctx`, or null. */
export function sessionOf(ctx: unknown): string | null {
  try {
    const id = (ctx as Ctx | null)?.sessionManager?.getSessionId?.();
    return typeof id === "string" && id.trim() ? id.trim() : null;
  } catch {
    return null; // a session manager in the middle of a switch: the next report tries again
  }
}

/** Where this process posts. omp loads this file again for every session; the values are in the environment only the
 *  first time. Emptied, not deleted: omp's shell inherits the environment the process began with, and what omp lays
 *  over it can replace a value but not remove a name. */
const KEPT = Symbol.for("lucid.open_work");
interface Target { url: string; spawn: string; every: number }

function target(): Target | undefined {
  const kept = globalThis as { [KEPT]?: Target };
  const url = (process.env.LUCID_OPEN_WORK_URL ?? "").trim();
  const spawn = (process.env.LUCID_OPEN_WORK_SPAWN ?? "").trim();
  if (url && spawn) kept[KEPT] = { url, spawn, every: Number(process.env.LUCID_OPEN_WORK_MS) };
  if (process.env.LUCID_OPEN_WORK_URL !== undefined) process.env.LUCID_OPEN_WORK_URL = "";
  if (process.env.LUCID_OPEN_WORK_SPAWN !== undefined) process.env.LUCID_OPEN_WORK_SPAWN = "";
  return kept[KEPT];
}

export default function openWorkExtension(pi: unknown): void {
  try {
    const api = (pi ?? {}) as { on?: (event: string, handler: (event: unknown, ctx: unknown) => void) => void };
    const { url, spawn, every } = target() ?? { url: "", spawn: "", every: 0 };
    if (typeof api.on !== "function" || !url || !spawn || !(every >= 50)) return;
    let ctx: unknown = null;
    for (const event of EVENTS) api.on(event, (_event, c) => { ctx = c; });
    const timer = setInterval(() => {
      try {
        const session = sessionOf(ctx);
        const open = session ? openWork(ctx) : null;
        if (!session || !open) return;
        void engineFetch(url, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ spawn, session, open }) }).catch(() => { /* no answer keeps omp */ });
      } catch { /* no answer keeps omp */ }
    }, every);
    timer.unref?.(); // never the reason omp stays
  } catch { /* no answer keeps omp */ }
}
