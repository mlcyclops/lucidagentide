// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, test } from "bun:test";
import { GENIE_MAX_LOAD_PCT, genieAllowed, genieFrames, type Box } from "./dock_genie.ts";

describe("genieAllowed (P-FLEET.MIN1)", () => {
  test("OS reduced motion always wins", () => {
    expect(genieAllowed({ cpuPct: 5, memPct: 5 }, true)).toBe(false);
  });
  test("high CPU or high memory skips the animation; just under the line keeps it", () => {
    expect(genieAllowed({ cpuPct: GENIE_MAX_LOAD_PCT, memPct: 10 }, false)).toBe(false);
    expect(genieAllowed({ cpuPct: 10, memPct: 97 }, false)).toBe(false);
    expect(genieAllowed({ cpuPct: GENIE_MAX_LOAD_PCT - 1, memPct: GENIE_MAX_LOAD_PCT - 1 }, false)).toBe(true);
  });
  test("unknown load never blocks (degrade only on evidence)", () => {
    expect(genieAllowed(null, false)).toBe(true);
    expect(genieAllowed({ cpuPct: null, memPct: null }, false)).toBe(true);
  });
});

describe("genieFrames (P-FLEET.MIN1)", () => {
  const dock: Box = { left: 300, top: 40, width: 900, height: 600 };
  const pill: Box = { left: 1320, top: 870, width: 90, height: 24 };
  const parse = (t: string): number[] => (t.match(/-?\d+(\.\d+)?/g) ?? []).map(Number);

  test("the last frame lands the dock exactly on the pill", () => {
    const frames = genieFrames(dock, pill)!;
    const [dx, dy, sx, sy] = parse(String(frames.at(-1)!.transform));
    expect(dock.left + dx!).toBeCloseTo(pill.left, 0);
    expect(dock.top + dy!).toBeCloseTo(pill.top, 0);
    expect(dock.width * sx!).toBeCloseTo(pill.width, 0);
    expect(dock.height * sy!).toBeCloseTo(pill.height, 0);
  });

  test("a pill beyond the dock's right edge points the spout at the right side, never pinched to a point", () => {
    const funnel = String(genieFrames(dock, pill)![1]!.clipPath);
    const [, , , , r, , l] = parse(funnel);
    expect(r).toBe(100);
    expect(r! - l!).toBeGreaterThanOrEqual(30);
  });

  test("no size, no animation", () => {
    expect(genieFrames({ ...dock, width: 0 }, pill)).toBeNull();
    expect(genieFrames(dock, { ...pill, height: 0 })).toBeNull();
  });
});
