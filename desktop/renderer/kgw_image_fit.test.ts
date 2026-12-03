// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-WORLDS.KG5 (ADR-0711): the picture frames' image math: the cover crop, zoom and pan ranges, and the paint fill.

import { describe, expect, test } from "bun:test";
import { clampPan, clampZoom, coverRect, fitInside, floodFill, panBy, ZOOM_MAX } from "./kgw_image_fit.ts";

const C = { x: 0, y: 0 };

describe("coverRect", () => {
  test("a wider source crops its sides, centered", () => {
    const r = coverRect({ w: 2000, h: 1000 }, 4 / 3, 1, C);
    expect(r.sh).toBe(1000);
    expect(r.sw).toBeCloseTo(1333.333, 2);
    expect(r.sx).toBeCloseTo(333.333, 2);
    expect(r.sy).toBe(0);
  });

  test("a taller source crops top and bottom, centered", () => {
    const r = coverRect({ w: 900, h: 1600 }, 16 / 9, 1, C);
    expect(r.sw).toBe(900);
    expect(r.sh).toBeCloseTo(506.25, 6);
    expect(r.sx).toBe(0);
    expect(r.sy).toBeCloseTo((1600 - 506.25) / 2, 6);
  });

  test("an exact aspect takes the whole source", () => {
    expect(coverRect({ w: 1280, h: 800 }, 16 / 10, 1, C)).toEqual({ sx: 0, sy: 0, sw: 1280, sh: 800 });
    expect(coverRect({ w: 768, h: 1024 }, 3 / 4, 1, { x: 1, y: -1 })).toEqual({ sx: 0, sy: 0, sw: 768, sh: 1024 });
  });

  test("the result always has the target aspect", () => {
    for (const src of [{ w: 3000, h: 400 }, { w: 400, h: 3000 }, { w: 1000, h: 1000 }]) {
      for (const aspect of [4 / 3, 3 / 4, 16 / 9, 16 / 10]) {
        const r = coverRect(src, aspect, 2.5, { x: 0.3, y: -0.7 });
        expect(r.sw / r.sh).toBeCloseTo(aspect, 9);
        expect(r.sx).toBeGreaterThanOrEqual(0);
        expect(r.sy).toBeGreaterThanOrEqual(0);
        expect(r.sx + r.sw).toBeLessThanOrEqual(src.w + 1e-9);
        expect(r.sy + r.sh).toBeLessThanOrEqual(src.h + 1e-9);
      }
    }
  });

  test("zoom shrinks the rect around the center", () => {
    const r = coverRect({ w: 1000, h: 1000 }, 1, 2, C);
    expect(r).toEqual({ sx: 250, sy: 250, sw: 500, sh: 500 });
  });

  test("pan reaches the edges and no further", () => {
    const src = { w: 1000, h: 1000 };
    expect(coverRect(src, 1, 2, { x: -1, y: -1 })).toEqual({ sx: 0, sy: 0, sw: 500, sh: 500 });
    expect(coverRect(src, 1, 2, { x: 1, y: 1 })).toEqual({ sx: 500, sy: 500, sw: 500, sh: 500 });
    expect(coverRect(src, 1, 2, { x: 5, y: -9 })).toEqual({ sx: 500, sy: 0, sw: 500, sh: 500 });
  });

  test("zoom below 1 or past the max is clamped", () => {
    const src = { w: 1000, h: 1000 };
    expect(coverRect(src, 1, 0.25, C)).toEqual(coverRect(src, 1, 1, C));
    expect(coverRect(src, 1, 100, C)).toEqual(coverRect(src, 1, ZOOM_MAX, C));
    expect(coverRect(src, 1, Number.NaN, C)).toEqual(coverRect(src, 1, 1, C));
  });
});

describe("clampPan", () => {
  test("keeps each axis in -1..1", () => {
    expect(clampPan({ x: 2, y: -3 })).toEqual({ x: 1, y: -1 });
    expect(clampPan({ x: -0.5, y: 0.25 })).toEqual({ x: -0.5, y: 0.25 });
    expect(clampPan({ x: 1, y: -1 })).toEqual({ x: 1, y: -1 });
  });

  test("a non-finite axis reads as centered", () => {
    expect(clampPan({ x: Number.NaN, y: Number.POSITIVE_INFINITY })).toEqual({ x: 0, y: 0 });
  });
});

describe("clampZoom", () => {
  test("keeps zoom in range", () => {
    expect(clampZoom(0)).toBe(1);
    expect(clampZoom(3)).toBe(3);
    expect(clampZoom(1e9)).toBe(ZOOM_MAX);
  });
});

describe("panBy", () => {
  const src = { w: 1000, h: 1000 };
  const view = { w: 400, h: 400 };

  test("dragging right shows more of the left side", () => {
    const p = panBy(src, 1, 2, C, 100, 0, view);
    expect(p.x).toBeLessThan(0);
    expect(p.y).toBe(0);
    // 100 screen px = 125 source px (500 shown in 400); the free span is 500, so pan moves 125 * 2 / 500.
    expect(p.x).toBeCloseTo(-0.5, 9);
  });

  test("stays clamped when dragged far", () => {
    expect(panBy(src, 1, 2, C, -10000, 10000, view)).toEqual({ x: 1, y: -1 });
  });

  test("an axis with nothing to pan into stays at 0", () => {
    const p = panBy({ w: 2000, h: 1000 }, 2, 1, { x: 0.4, y: 0.4 }, 50, 50, view);
    expect(p).toEqual({ x: 0, y: 0 });
  });
});

describe("fitInside", () => {
  test("fits by height in a wide area and by width in a tall one", () => {
    expect(fitInside(4 / 3, { w: 800, h: 300 })).toEqual({ w: 400, h: 300 });
    expect(fitInside(4 / 3, { w: 400, h: 900 })).toEqual({ w: 400, h: 300 });
  });
});

describe("floodFill", () => {
  function img(w: number, h: number, rgba: [number, number, number, number]): { width: number; height: number; data: Uint8ClampedArray } {
    const data = new Uint8ClampedArray(w * h * 4);
    for (let i = 0; i < w * h; i++) data.set(rgba, i * 4);
    return { width: w, height: h, data };
  }
  const at = (p: { width: number; data: Uint8ClampedArray }, x: number, y: number): number[] => [...p.data.subarray((y * p.width + x) * 4, (y * p.width + x) * 4 + 4)];

  test("fills a whole blank image", () => {
    const p = img(20, 10, [255, 255, 255, 255]);
    expect(floodFill(p, 3, 4, [10, 20, 30], 0)).toBe(200);
    expect(at(p, 19, 9)).toEqual([10, 20, 30, 255]);
  });

  test("stops at a wall and respects the tolerance", () => {
    const p = img(10, 10, [200, 200, 200, 255]);
    for (let y = 0; y < 10; y++) p.data.set([0, 0, 0, 255], (y * 10 + 5) * 4);
    p.data.set([210, 195, 200, 255], (2 * 10 + 1) * 4);
    expect(floodFill(p, 0, 0, [255, 0, 0], 16)).toBe(50);
    expect(at(p, 1, 2)).toEqual([255, 0, 0, 255]);
    expect(at(p, 5, 3)).toEqual([0, 0, 0, 255]);
    expect(at(p, 7, 3)).toEqual([200, 200, 200, 255]);
  });

  test("a seed outside or already the fill color paints nothing", () => {
    const p = img(4, 4, [1, 2, 3, 255]);
    expect(floodFill(p, -1, 0, [9, 9, 9], 0)).toBe(0);
    expect(floodFill(p, 0, 0, [1, 2, 3], 0)).toBe(0);
  });

  test("a large image fills without recursion", () => {
    const p = img(1280, 1024, [0, 0, 0, 255]);
    expect(floodFill(p, 640, 512, [255, 255, 255], 0)).toBe(1280 * 1024);
  });
});
