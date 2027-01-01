// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Review points from #1026: frame-less drivers, an app that quit counted as freed memory, the demo killing foreign
// processes.
import { expect, test } from "bun:test";
// @ts-ignore untyped .mjs
import { sampleProblem, stillOurs } from "./proc.mjs";
// @ts-ignore untyped .mjs
import { FRAME_METRICS, frameSkips } from "./schema.mjs";

test("a driver without frame data skips only the frame metrics of a view", () => {
  const skips = frameSkips("view.viz-2d.", { frames: false });
  expect(skips.map((s) => s.id)).toEqual(FRAME_METRICS.map((m) => "view.viz-2d." + m));
  expect(skips.map((s) => s.id)).not.toContain("view.viz-2d.open_ms");
  expect(skips.every((s) => s.reason.length > 0)).toBe(true);
  expect(frameSkips("view.viz-2d.", { frames: true })).toEqual([]);
});

test("an app whose tree is gone after a view closed is an invalid sample, not saved memory", () => {
  expect(sampleProblem({ exited: false }, { processes: 0, unreadable: 0 })).toMatch(/empty/);
  expect(sampleProblem({ exited: true }, { processes: 3, unreadable: 0 })).toMatch(/exited/);
  expect(sampleProblem({ exited: false }, { processes: 3, unreadable: 0 })).toBeNull();
});

test("only processes the bench started (same pid and start time) may be stopped", () => {
  const owned = new Map([[10, "100"], [11, "110"]]);
  const start = (pid: number) => ({ 10: "100", 11: "999", 12: "120" } as Record<number, string>)[pid] ?? null;
  // 11 was recycled, 12 merely mentions the work dir (a tail -f on the log): neither is ours
  expect(stillOurs([10, 11, 12], owned, start)).toEqual([10]);
});
