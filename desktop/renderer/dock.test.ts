// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/dock.test.ts: #781, the default floating placement opens in the free area
// (below the title bar, left of the right rail, above the composer), never over them.

import { describe, expect, it } from "bun:test";
import { DOCK_LIMITS, defaultFloat, type Rect } from "./dock";

const inside = (r: Rect, f: Rect): boolean => r.x >= f.x && r.y >= f.y && r.x + r.w <= f.x + f.w && r.y + r.h <= f.y + f.h;

describe("defaultFloat", () => {
  it("fits 420x560 inside roomy free space", () => {
    const free = { x: 0, y: 40, w: 1440 - 300, h: 900 - 40 - 160 };
    const r = defaultFloat(free, { w: 1440, h: 900 });
    expect(r.w).toBe(420);
    expect(r.h).toBe(560);
    expect(inside(r, free)).toBe(true);
  });

  it("shrinks to the free space at 940x600", () => {
    const free = { x: 0, y: 40, w: 940 - 260, h: 470 - 40 };
    const r = defaultFloat(free, { w: 940, h: 600 });
    expect(inside(r, free)).toBe(true);
    expect(r.h).toBeLessThan(560);
  });

  it("never goes below the minimum size and stays on screen", () => {
    const vp = { w: 500, h: 400 };
    const r = defaultFloat({ x: 0, y: 300, w: 100, h: 50 }, vp);
    expect(r.w).toBe(DOCK_LIMITS.floatMinW);
    expect(r.h).toBe(DOCK_LIMITS.floatMinH);
    expect(inside(r, { x: 0, y: 0, ...vp })).toBe(true);
  });
});
