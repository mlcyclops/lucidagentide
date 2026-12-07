// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/dock.test.ts: #781, the default floating placement opens in the free area
// (below the title bar, left of the right rail, above the composer), never over them.

import { describe, expect, it } from "bun:test";
import { DOCK_LIMITS, defaultFloat, placeFloat, settleRows, type Rect } from "./dock";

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

// #781 rework: the float must hold header + welcome + one whole suggestion row (minH, measured live).
describe("placeFloat", () => {
  const free1440 = { x: 0, y: 43, w: 1440 - 300, h: 900 - 43 - 160 };

  it("keeps the roomy placement identical to defaultFloat", () => {
    expect(placeFloat(free1440, 900 - 150, { w: 1440, h: 900 }, 380)).toEqual(defaultFloat(free1440, { w: 1440, h: 900 }));
  });

  it("grows down to just above the composer controls when the free area is too short", () => {
    const free = { x: 0, y: 43, w: 834, h: 440 - 43 };
    const r = placeFloat(free, 451, { w: 940, h: 600 }, 380);
    expect(r).not.toBeNull();
    expect(r!.h).toBeGreaterThanOrEqual(380);
    expect(r!.y).toBeGreaterThanOrEqual(43);
    expect(r!.y + r!.h).toBeLessThanOrEqual(451);
    expect(r!.x + r!.w).toBeLessThanOrEqual(834);
  });

  it("returns null (dock right) when even the extension cannot hold a suggestion row", () => {
    expect(placeFloat({ x: 0, y: 43, w: 834, h: 397 }, 451, { w: 940, h: 600 }, 420)).toBeNull();
  });
});

describe("settleRows", () => {
  const r = { x: 400, y: 100, w: 420, h: 300 };
  const rows = [{ t: 300, b: 330 }, { t: 340, b: 370 }, { t: 380, b: 410 }];

  it("leaves the rect alone when no row is cut by the log bottom", () => {
    expect(settleRows(r, rows, 375, 0, 600, 200)).toEqual(r);
  });

  it("grows to show the cut row whole when it stays above maxBottom", () => {
    expect(settleRows(r, rows, 355, 4, 600, 200)).toEqual({ ...r, h: 300 + (370 + 4 - 355) });
  });

  it("shrinks to end just below the last whole row when growing would cross maxBottom, keeping x and y", () => {
    expect(settleRows(r, rows, 355, 4, 405, 200)).toEqual({ ...r, h: 300 - (355 - 334) });
  });

  it("never shrinks below minH", () => {
    expect(settleRows(r, rows, 355, 4, 405, 290).h).toBe(290);
  });
});
