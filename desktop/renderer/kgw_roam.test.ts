// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-WORLDS.KG15 (ADR-0720): the roam world's ground height (ramp, floor, walkway), what a body can stand on, the mover
// that slides along walls, and the click-to-walk router: around boxes and circles, around or across a lake by its
// walkway, null when the goal cannot be reached, a goal inside a solid snapped to the nearest standable point, and
// bounded work.

import { describe, expect, test } from "bun:test";
import type { KgwBox } from "./kgw_parts.ts";
import { groundY, moveRoam, routeRoam, standable, type RoamCircle, type RoamWorld } from "./kgw_roam.ts";

const R = 0.24;

function world(over: Partial<RoamWorld> = {}): RoamWorld {
  return {
    land: () => true,
    boxes: [],
    circles: [],
    walkways: [],
    ramps: [],
    floors: [],
    bounds: { minX: -50, maxX: 50, minZ: -50, maxZ: 50 },
    ...over,
  };
}

/** Every point of the polyline from the start, 0.1 m apart, is standable; returns the length. The router checks every
 *  0.2 m, so a grazing chord may dip a hair (under 1 cm) into the body's clearance between its samples: 2 cm of slack. */
function walkable(w: RoamWorld, x0: number, z0: number, path: number[], r = R - 0.02): number {
  let px = x0, pz = z0, len = 0;
  for (let i = 0; i < path.length; i += 2) {
    const qx = path[i]!, qz = path[i + 1]!;
    const d = Math.hypot(qx - px, qz - pz);
    const n = Math.max(1, Math.ceil(d / 0.1));
    for (let k = 1; k <= n; k++) {
      const t = k / n;
      expect(standable(w, px + (qx - px) * t, pz + (qz - pz) * t, r)).toBe(true);
    }
    len += d;
    px = qx; pz = qz;
  }
  return len;
}

describe("groundY", () => {
  const w = world({
    ramps: [{ minX: -1, maxX: 1, minZ: 4, maxZ: 5.2, axis: "z", y0: 0, y1: 0.55 }],
    floors: [{ minX: -4, maxX: 4, minZ: 5.2, maxZ: 7, y: 0.55 }],
    walkways: [{ minX: -0.85, maxX: 0.85, minZ: 12, maxZ: 16, y: 0.32 }],
  });
  test("a ramp is linear from y0 at the min edge to y1 at the max edge", () => {
    expect(groundY(w, 0, 4)).toBeCloseTo(0, 6);
    expect(groundY(w, 0.5, 4.6)).toBeCloseTo(0.275, 6);
    expect(groundY(w, 0, 5.2)).toBeCloseTo(0.55, 6);
  });
  test("an x-axis ramp runs along x", () => {
    const wx = world({ ramps: [{ minX: 0, maxX: 2, minZ: 0, maxZ: 1, axis: "x", y0: 1, y1: 3 }] });
    expect(groundY(wx, 0.5, 0.2)).toBeCloseTo(1.5, 6);
    expect(groundY(wx, 1.5, 0.9)).toBeCloseTo(2.5, 6);
  });
  test("a floor and a walkway give their height, elsewhere 0", () => {
    expect(groundY(w, 2, 6)).toBe(0.55);
    expect(groundY(w, 0, 14)).toBe(0.32);
    expect(groundY(w, 10, 10)).toBe(0);
  });
  test("a ramp wins over a floor where they overlap", () => {
    const o = world({
      ramps: [{ minX: 0, maxX: 1, minZ: 0, maxZ: 1, axis: "z", y0: 0, y1: 0.5 }],
      floors: [{ minX: -1, maxX: 2, minZ: -1, maxZ: 2, y: 9 }],
    });
    expect(groundY(o, 0.5, 0.5)).toBeCloseTo(0.25, 6);
  });
});

describe("standable", () => {
  const box: KgwBox = { minX: 2, maxX: 4, minZ: -1, maxZ: 1 };
  const circle: RoamCircle = { x: -3, z: 0, r: 0.5 };
  const w = world({ boxes: [box], circles: [circle], bounds: { minX: -10, maxX: 10, minZ: -10, maxZ: 10 } });
  test("clear of boxes and circles by the body radius", () => {
    expect(standable(w, 0, 0, R)).toBe(true);
    expect(standable(w, 1.7, 0, R)).toBe(true);
    expect(standable(w, 1.8, 0, R)).toBe(false);
    expect(standable(w, 3, 0, R)).toBe(false);
    expect(standable(w, -3.6, 0, R)).toBe(false);
    expect(standable(w, -3.8, 0, R)).toBe(true);
  });
  test("outside the bounds is not standable", () => {
    expect(standable(w, 10.5, 0, R)).toBe(false);
    expect(standable(w, 0, -10.5, R)).toBe(false);
  });
  test("water refuses, a walkway, floor or ramp over it allows", () => {
    const lake = world({
      land: (x, z) => Math.hypot(x, z) > 5,
      walkways: [{ minX: -1, maxX: 1, minZ: -6, maxZ: 6, y: 0.3 }],
      floors: [{ minX: 2, maxX: 3, minZ: 0, maxZ: 1, y: 0.5 }],
      ramps: [{ minX: -3, maxX: -2, minZ: 0, maxZ: 1, axis: "x", y0: 0, y1: 0.5 }],
    });
    expect(standable(lake, 3.5, 0, R)).toBe(false);
    expect(standable(lake, 0, 0, R)).toBe(true);
    expect(standable(lake, 2.5, 0.5, R)).toBe(true);
    expect(standable(lake, -2.5, 0.5, R)).toBe(true);
    expect(standable(lake, 0, 7, R)).toBe(true);
  });
});

describe("moveRoam", () => {
  const wall: KgwBox = { minX: 2, maxX: 3, minZ: -10, maxZ: 10 };
  const w = world({ boxes: [wall] });
  test("a free move is taken whole", () => {
    expect(moveRoam(w, 0, 0, 0.5, 0.3, R)).toEqual([0.5, 0.3]);
  });
  test("a move into a wall slides along it", () => {
    // x alone (1.9) is inside the wall's clearance, z alone is free
    expect(moveRoam(w, 1.5, 0, 1.9, 1, R)).toEqual([1.5, 1]);
  });
  test("a move that is blocked on both axes stays", () => {
    const tight = world({ boxes: [{ minX: 2, maxX: 3, minZ: -10, maxZ: 10 }, { minX: -10, maxX: 10, minZ: 2, maxZ: 3 }] });
    expect(moveRoam(tight, 1.74, 1.74, 1.9, 1.9, R)).toEqual([1.74, 1.74]);
  });
});

describe("routeRoam", () => {
  test("a clear line is one waypoint at the goal", () => {
    const w = world();
    expect(routeRoam(w, 0, 0, 5, 3, R)).toEqual([5, 3]);
  });

  test("goes around a box and a circle, every waypoint and sample standable", () => {
    const w = world({
      boxes: [{ minX: -1, maxX: 1, minZ: -1, maxZ: 1 }],
      circles: [{ x: 4, z: 0.5, r: 0.5 }],
    });
    const p = routeRoam(w, -5, 0, 8, 0, R);
    expect(p).not.toBeNull();
    expect(p![p!.length - 2]).toBeCloseTo(8, 6);
    expect(p![p!.length - 1]).toBeCloseTo(0, 6);
    expect(p!.length).toBeGreaterThanOrEqual(4);
    for (let i = 0; i < p!.length; i += 2) expect(standable(w, p![i]!, p![i + 1]!, R)).toBe(true);
    expect(walkable(w, -5, 0, p!)).toBeLessThan(17);
  });

  test("goes around a big circle (the fire ring)", () => {
    const w = world({ circles: [{ x: 0, z: 0, r: 1 }] });
    const p = routeRoam(w, -4, 0.05, 4, 0.05, R);
    expect(p).not.toBeNull();
    expect(walkable(w, -4, 0.05, p!)).toBeLessThan(12);
  });

  test("goes around a cabin-like box in an L of boxes", () => {
    const w = world({ boxes: [{ minX: -3, maxX: 3, minZ: -2, maxZ: 2 }, { minX: 3, maxX: 8, minZ: -3, maxZ: 3 }] });
    const p = routeRoam(w, 0, 6, 0, -6, R);
    expect(p).not.toBeNull();
    expect(walkable(w, 0, 6, p!)).toBeLessThan(26);
  });

  describe("a lake", () => {
    const land = (x: number, z: number): boolean => (x / 6) ** 2 + (z / 4) ** 2 > 1;
    test("crossed by a walkway: the route uses the walkway or goes around, never the water", () => {
      const w = world({ land, walkways: [{ minX: -0.85, maxX: 0.85, minZ: -5, maxZ: 5, y: 0.32 }], bounds: { minX: -30, maxX: 30, minZ: -30, maxZ: 30 } });
      const p = routeRoam(w, 3, -8, 3, 8, R);
      expect(p).not.toBeNull();
      expect(p![p!.length - 2]).toBeCloseTo(3, 6);
      expect(p![p!.length - 1]).toBeCloseTo(8, 6);
      const len = walkable(w, 3, -8, p!);
      expect(len).toBeGreaterThan(16);
      expect(len).toBeLessThan(28);
    });
    test("a walkway straight to the goal is walked directly and has its height", () => {
      const w = world({ land, walkways: [{ minX: -0.85, maxX: 0.85, minZ: -5, maxZ: 5, y: 0.32 }] });
      expect(routeRoam(w, 0, -8, 0, 8, R)).toEqual([0, 8]);
      expect(groundY(w, 0, 0)).toBe(0.32);
    });
    test("without a walkway the route goes around the water", () => {
      const w = world({ land, bounds: { minX: -30, maxX: 30, minZ: -30, maxZ: 30 } });
      const p = routeRoam(w, 0, -8, 0, 8, R);
      expect(p).not.toBeNull();
      const len = walkable(w, 0, -8, p!);
      expect(len).toBeGreaterThan(16);
      expect(len).toBeLessThan(32);
      // the water is never entered
      for (let i = 0; i < p!.length; i += 2) expect(land(p![i]!, p![i + 1]!)).toBe(true);
    });
    test("a goal in the water snaps to the nearest standable point within 2 m, else null", () => {
      const w = world({ land });
      const p = routeRoam(w, 0, -8, 0, -3.5, R);
      expect(p).not.toBeNull();
      const ex = p![p!.length - 2]!, ez = p![p!.length - 1]!;
      expect(standable(w, ex, ez, R)).toBe(true);
      expect(Math.hypot(ex, ez + 3.5)).toBeLessThanOrEqual(2);
      expect(routeRoam(w, 0, -8, 0, 0, R)).toBeNull();
    });
  });

  test("a goal inside a solid snaps to the nearest standable point, a deep one is null", () => {
    const w = world({ boxes: [{ minX: 4, maxX: 6, minZ: -1, maxZ: 1 }] });
    const p = routeRoam(w, 0, 0, 5, 0, R);
    expect(p).not.toBeNull();
    const ex = p![p!.length - 2]!, ez = p![p!.length - 1]!;
    expect(standable(w, ex, ez, R)).toBe(true);
    expect(Math.hypot(ex - 5, ez)).toBeLessThanOrEqual(2);
    const deep = world({ boxes: [{ minX: 0, maxX: 20, minZ: -10, maxZ: 10 }] });
    expect(routeRoam(deep, -5, 0, 10, 0, R)).toBeNull();
  });

  test("a start that is not standable (a seat against the ring) can still leave", () => {
    const w = world({ circles: [{ x: 0, z: 0, r: 1 }] });
    const p = routeRoam(w, 1.1, 0, 6, 0, R);
    expect(p).not.toBeNull();
    expect(p![p!.length - 2]).toBeCloseTo(6, 6);
  });

  test("an unreachable goal gives null", () => {
    const w = world({
      boxes: [
        { minX: -3, maxX: 3, minZ: 2.8, maxZ: 3 },
        { minX: -3, maxX: 3, minZ: -3, maxZ: -2.8 },
        { minX: -3, maxX: -2.8, minZ: -3, maxZ: 3 },
        { minX: 2.8, maxX: 3, minZ: -3, maxZ: 3 },
      ],
    });
    expect(routeRoam(w, 10, 0, 0, 0, R)).toBeNull();
  });

  test("work stays bounded: a goal sealed inside a lattice of trunks gives null within the sample budget", () => {
    const circles: RoamCircle[] = [];
    for (let i = -7; i <= 7; i++) for (let j = -7; j <= 7; j++) circles.push({ x: i * 1.2, z: j * 1.2, r: 0.4 });
    let calls = 0;
    const w = world({ circles, land: () => { calls++; return true; } });
    const t0 = Date.now();
    // (0.6, 0.6) is the middle of one lattice cell: four trunks close it in
    expect(routeRoam(w, -40, 0.6, 0.6, 0.6, R)).toBeNull();
    expect(Date.now() - t0).toBeLessThan(10_000);
    // sample budget 400000 plus candidate generation (corners, rings and the grid)
    expect(calls).toBeLessThan(420_000);
  });

  test("a busy grove with a lake still routes, with a bounded path", () => {
    const circles: RoamCircle[] = [];
    for (let i = 0; i < 60; i++) circles.push({ x: -30 + (i % 10) * 6.5, z: -30 + Math.floor(i / 10) * 9, r: 0.35 });
    const w = world({ circles, land: (x, z) => ((x - 5) / 8) ** 2 + ((z - 3) / 5) ** 2 > 1 });
    const p = routeRoam(w, -28, -28, 25, 20, R);
    expect(p).not.toBeNull();
    expect(p!.length / 2).toBeLessThanOrEqual(400);
    walkable(w, -28, -28, p!);
  });
});
