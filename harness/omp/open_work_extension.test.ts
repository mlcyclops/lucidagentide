// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/open_work_extension.test.ts - what omp says it has open. With the real omp:
// desktop/scripts/demo_lean_work.ts.

import { describe, expect, test } from "bun:test";
import openWorkExtension, { openWork, sessionOf } from "./open_work_extension.ts";

const none = { queued: 0, delivering: false, pendingJobIds: [] };
const ctx = (over: object = {}) => ({
  getAsyncJobSnapshot: () => ({ running: [], recent: [], delivery: none }),
  isIdle: () => true,
  hasPendingMessages: () => false,
  sessionManager: { getSessionId: () => " s1 " },
  ...over,
});
const jobs = (running: object[], delivery: object = none) => ({ getAsyncJobSnapshot: () => ({ running, recent: [], delivery }) });

describe("what a session of omp has open", () => {
  test("nothing", () => {
    expect(openWork(ctx())).toEqual([]);
  });

  test("a turn, a waiting message, jobs and a result that is not delivered, without any text of theirs", () => {
    expect(openWork(ctx({ isIdle: () => false }))).toEqual(["a turn runs"]);
    expect(openWork(ctx({ hasPendingMessages: () => true }))).toEqual(["a message waits"]);
    expect(openWork(ctx(jobs([{ id: "sleep-2", type: "bash", label: "rm -rf $SECRET" }])))).toEqual(["1 background job runs (bash)"]);
    expect(openWork(ctx(jobs([{ type: "task" }, { type: "bash" }, { type: "bash" }, {}])))).toEqual(["4 background jobs run (bash, job, task)"]);
    for (const delivery of [{ ...none, queued: 1 }, { ...none, delivering: true }, { ...none, pendingJobIds: ["a"] }]) {
      expect(openWork(ctx(jobs([], delivery)))).toEqual(["the result of a job is not delivered"]);
    }
    expect(openWork(ctx({ isIdle: () => false, ...jobs([{ type: "eval" }]) }))).toEqual(["a turn runs", "1 background job runs (eval)"]);
  });

  test("an omp that cannot say: no answer, which keeps it", () => {
    expect(openWork(null)).toBeNull();
    expect(openWork({})).toBeNull();
    expect(openWork(ctx({ getAsyncJobSnapshot: undefined }))).toBeNull();
    expect(openWork(ctx({ isIdle: undefined }))).toBeNull();
    expect(openWork(ctx({ hasPendingMessages: undefined }))).toBeNull();
    expect(openWork(ctx({ getAsyncJobSnapshot: () => null }))).toBeNull();
    expect(openWork(ctx({ getAsyncJobSnapshot: () => ({}) }))).toBeNull();
  });

  test("where to post is read once and emptied in the environment; a later session of the same omp still reports", async () => {
    const got: { spawn: string; session: string }[] = [];
    const server = Bun.serve({ port: 0, hostname: "127.0.0.1", async fetch(req) { got.push(await req.json() as { spawn: string; session: string }); return Response.json({ ok: true }); } });
    // The extension never stops its timer (omp ends with it). Here the timers are kept and stopped, or they would go
    // on posting through `fetch` in every test file that runs after this one.
    const timers: ReturnType<typeof setInterval>[] = [];
    const realSetInterval = globalThis.setInterval;
    globalThis.setInterval = ((...args: Parameters<typeof setInterval>) => {
      const timer = realSetInterval(...args);
      timers.push(timer);
      return timer;
    }) as typeof setInterval;
    try {
      Object.assign(process.env, { LUCID_OPEN_WORK_URL: `http://127.0.0.1:${server.port}/x`, LUCID_OPEN_WORK_SPAWN: "omp-1", LUCID_OPEN_WORK_MS: "50" });
      const load = (id: string): void => openWorkExtension({ on: (_event: string, handler: (event: unknown, c: unknown) => void) => handler({}, ctx({ sessionManager: { getSessionId: () => id } })) });
      load("a");
      expect([process.env.LUCID_OPEN_WORK_URL, process.env.LUCID_OPEN_WORK_SPAWN]).toEqual(["", ""]);
      load("b");
      for (let i = 0; i < 100 && new Set(got.map((g) => g.session)).size < 2; i++) await Bun.sleep(20);
      expect([...new Set(got.map((g) => `${g.spawn} ${g.session}`))].sort()).toEqual(["omp-1 a", "omp-1 b"]);
      expect(timers.length).toBe(2);
    } finally {
      globalThis.setInterval = realSetInterval;
      for (const timer of timers) clearInterval(timer);
      delete (globalThis as Record<symbol, unknown>)[Symbol.for("lucid.open_work")];
      for (const name of ["LUCID_OPEN_WORK_URL", "LUCID_OPEN_WORK_SPAWN", "LUCID_OPEN_WORK_MS"]) delete process.env[name];
      await server.stop(true);
    }
  });

  test("the session it speaks for", () => {
    expect(sessionOf(ctx())).toBe("s1");
    expect(sessionOf(null)).toBeNull();
    expect(sessionOf({ sessionManager: { getSessionId: () => { throw new Error("switching"); } } })).toBeNull();
    expect(sessionOf({ sessionManager: { getSessionId: () => "" } })).toBeNull();
  });
});
