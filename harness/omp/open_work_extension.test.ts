// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/open_work_extension.test.ts - what omp says it has open. With the real omp:
// desktop/scripts/demo_lean_work.ts.

import { describe, expect, test } from "bun:test";
import { openWork, sessionOf } from "./open_work_extension.ts";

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
    expect(openWork(ctx({ getAsyncJobSnapshot: () => null }))).toBeNull();
    expect(openWork(ctx({ getAsyncJobSnapshot: () => ({}) }))).toBeNull();
  });

  test("the session it speaks for", () => {
    expect(sessionOf(ctx())).toBe("s1");
    expect(sessionOf(null)).toBeNull();
    expect(sessionOf({ sessionManager: { getSessionId: () => { throw new Error("switching"); } } })).toBeNull();
    expect(sessionOf({ sessionManager: { getSessionId: () => "" } })).toBeNull();
  });
});
