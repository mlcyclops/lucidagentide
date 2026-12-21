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
