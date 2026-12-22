// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Acceptance tests for bench_parity/stats.mjs, written from the spec (summarize contract).
import { expect, test } from "bun:test";
// @ts-ignore untyped .mjs
import { summarize } from "./stats.mjs";

test("summarize([5,1,3,2,4]) is nearest rank", () => {
  const s = summarize([5, 1, 3, 2, 4]);
  expect(s.n).toBe(5);
  expect(s.min).toBe(1);
  expect(s.median).toBe(3);
  expect(s.p95).toBe(5);
  expect(s.max).toBe(5);
});

test("summarize does not mutate its input", () => {
  const a = [3, 1, 2];
  summarize(a);
  expect(a).toEqual([3, 1, 2]);
});

test("nearest rank percentiles over 1..100", () => {
  const a = Array.from({ length: 100 }, (_, i) => i + 1);
  const s = summarize(a);
  expect(s.p95).toBe(95);
  expect(s.p99).toBe(99);
  expect(s.max).toBe(100);
  expect(s.min).toBe(1);
});

test("single sample", () => {
  const s = summarize([7]);
  expect([s.n, s.min, s.median, s.p95, s.max]).toEqual([1, 7, 7, 7, 7]);
});

test("empty list throws", () => {
  expect(() => summarize([])).toThrow();
});

// @ts-ignore untyped .mjs
import { droppedFrames } from "./stats.mjs";

test("droppedFrames (R7): sum of round(interval / period) - 1 over intervals above 1.5 periods", () => {
  expect(droppedFrames([16.7, 16.7, 5000], 16.667)).toBe(299);
  expect(droppedFrames([16.7, 16.7, 16.7], 16.667)).toBe(0);
  expect(droppedFrames([], 16.667)).toBe(0);
  // 25 ms is exactly 1.5 periods: not over the threshold; 33.4 ms is two periods: one dropped
  expect(droppedFrames([25], 16.667)).toBe(0);
  expect(droppedFrames([33.4, 33.4], 16.667)).toBe(2);
});
