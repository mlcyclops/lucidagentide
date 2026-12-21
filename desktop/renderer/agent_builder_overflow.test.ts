// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
import { expect, test } from "bun:test";
import { abOverflow } from "./agent_builder.ts";

test("everything fits: nothing overflows", () => {
  expect(abOverflow([50, 50, 50], 300, 30, 6, new Set())).toEqual([]);
});
test("overflow drops trailing unpinned buttons, reserving room for More", () => {
  // 5 x 50 + 4 gaps = 274 > 200. Keep k buttons: 50k + 6(k-1) + 6 + 30 <= 200 -> k = 3
  expect(abOverflow([50, 50, 50, 50, 50], 200, 30, 6, new Set())).toEqual([3, 4]);
});
test("pinned buttons stay on the bar even when they are last", () => {
  expect(abOverflow([50, 50, 50, 50, 50], 200, 30, 6, new Set([4]))).toEqual([2, 3]);
});
test("too narrow: only pinned remain", () => {
  expect(abOverflow([50, 50, 50], 10, 30, 6, new Set([1]))).toEqual([0, 2]);
});
