// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-WORLDS.KG10 (ADR-0715): the tackle meshes and drawings: every lure kind, hook and size is finite, non-indexed,
// vertex-colored and within budget; every rod reel, handle and blank too, with its tip at lengthM; the rack's slots
// sit inside it; the SVG strings are safe to inline and carry the build's colors.

import { describe, expect, test } from "bun:test";
import type * as THREE from "three";
import {
  RACK_MAX, type LureBuild, type LureFinish, type LureHooks, type LureKind, type LurePattern, type LureSize,
  type RodBlank, type RodBuild, type RodHandle, type RodReel,
} from "./kgw_tackle.ts";
import { cacheGeometry, lureGeometry, lureSvg, RACK_LEAN, RACK_SIZE, rackGeometry, rackSlot, rodGeometry, rodSvg } from "./kgw_tackle_meshes.ts";

const KINDS: LureKind[] = ["spinner", "crankbait", "spoon", "jig", "popper", "soft-worm", "fly", "leviathan"];
const HOOKS: LureHooks[] = ["single", "treble", "weedless"];
const SIZES: LureSize[] = ["small", "medium", "large"];
const PATTERNS: LurePattern[] = ["solid", "stripe", "spots", "scale", "tiger", "glitter"];
const FINISHES: LureFinish[] = ["matte", "metal", "glow"];
const REELS: RodReel[] = ["spincast", "spinning", "baitcast", "fly", "big-game"];
const HANDLES: RodHandle[] = ["cork", "foam", "wood", "wrap"];
const BLANKS: RodBlank[] = ["bamboo", "fiberglass", "graphite", "carbon", "driftwood"];

const lure = (o: Partial<LureBuild> = {}): LureBuild => ({
  kind: "spinner", body: 0x3a7bd5, accent: 0xd8452f, pattern: "stripe", size: "medium", hooks: "treble", finish: "matte", ...o,
});
const rod = (o: Partial<RodBuild> = {}): RodBuild => ({
  blank: "graphite", lengthM: 2.4, power: "medium", action: "moderate", handle: "cork", reel: "spinning", color: 0x2d6a4f, wrap: 0xc0392b, ...o,
});
const hex = (n: number): string => `#${n.toString(16).padStart(6, "0")}`;

/** Asserts the attribute rules and returns the triangle count. */
function checkGeometry(g: THREE.BufferGeometry): number {
  expect(g.index).toBeNull();
  const pos = g.getAttribute("position"), nor = g.getAttribute("normal"), col = g.getAttribute("color");
  expect(pos).toBeDefined();
  expect(nor).toBeDefined();
  expect(col).toBeDefined();
  expect(g.getAttribute("uv")).toBeUndefined();
  expect(pos.count).toBeGreaterThan(0);
  expect(pos.count % 3).toBe(0);
  expect(nor.count).toBe(pos.count);
  expect(col.count).toBe(pos.count);
  let bad = 0;
  for (const a of [pos, nor, col]) for (let i = 0; i < a.array.length; i++) if (!Number.isFinite(a.array[i])) bad++;
  expect(bad).toBe(0);
  let off = 0;
  for (let i = 0; i < col.array.length; i++) if (!(col.array[i]! >= 0 && col.array[i]! <= 1.05)) off++;
  expect(off).toBe(0);
  return pos.count / 3;
}

function maxY(g: THREE.BufferGeometry): number {
  const p = g.getAttribute("position");
  let m = -Infinity;
  for (let i = 0; i < p.count; i++) m = Math.max(m, p.getY(i));
  return m;
}

describe("lureGeometry", () => {
  test("every kind x hooks x size is finite, non-indexed, colored and within budget", () => {
    for (const kind of KINDS) for (const hooks of HOOKS) for (const size of SIZES) {
      const full = checkGeometry(lureGeometry(lure({ kind, hooks, size }), "full"));
      expect(full).toBeLessThanOrEqual(600);
      const min = checkGeometry(lureGeometry(lure({ kind, hooks, size }), "minimal"));
      expect(min).toBeLessThanOrEqual(full);
    }
  });

  test("every pattern and finish paints finite colors", () => {
    for (const kind of KINDS) for (const pattern of PATTERNS) for (const finish of FINISHES) {
      checkGeometry(lureGeometry(lure({ kind, pattern, finish }), "full"));
    }
  });

  test("the size scales the lure, about 0.08 m long at medium, line eye near the origin", () => {
    const len = (size: LureSize): number => {
      const g = lureGeometry(lure({ kind: "crankbait", size }), "full");
      g.computeBoundingBox();
      const b = g.boundingBox!;
      expect(b.min.z).toBeLessThan(0.001);
      return b.max.z - b.min.z;
    };
    const s = len("small"), m = len("medium"), l = len("large");
    expect(m).toBeGreaterThan(0.06);
    expect(m).toBeLessThan(0.1);
    expect(s).toBeLessThan(m);
    expect(l).toBeGreaterThan(m);
  });

  test("the body color reaches the vertex colors and differs by color", () => {
    const sum = (body: number): number => {
      const c = lureGeometry(lure({ kind: "crankbait", body, pattern: "solid" }), "full").getAttribute("color");
      let r = 0;
      for (let i = 0; i < c.count; i++) r += c.getX(i);
      return r;
    };
    expect(sum(0xff0000)).toBeGreaterThan(sum(0x0000ff));
  });
});

describe("rodGeometry", () => {
  test("every reel x handle x blank is valid and within budget at both ends of the length range", () => {
    for (const reel of REELS) for (const handle of HANDLES) for (const blank of BLANKS) for (const lengthM of [1.8, 3.6]) {
      const b = rod({ reel, handle, blank, lengthM, power: "x-heavy" });
      const full = checkGeometry(rodGeometry(b, "full"));
      expect(full).toBeLessThanOrEqual(1400);
      expect(checkGeometry(rodGeometry(b, "minimal"))).toBeLessThanOrEqual(full);
    }
  });

  test("the tip is at lengthM within 1% and the butt at the origin", () => {
    for (const blank of BLANKS) for (const lengthM of [1.8, 2.4, 3.0, 3.6]) {
      const g = rodGeometry(rod({ blank, lengthM }), "full");
      expect(Math.abs(maxY(g) - lengthM)).toBeLessThanOrEqual(lengthM * 0.01);
      g.computeBoundingBox();
      expect(g.boundingBox!.min.y).toBeGreaterThanOrEqual(-0.001);
    }
  });

  test("the reel and guides hang on the -z side", () => {
    for (const reel of REELS) {
      const g = rodGeometry(rod({ reel }), "full");
      g.computeBoundingBox();
      expect(-g.boundingBox!.min.z).toBeGreaterThan(g.boundingBox!.max.z);
    }
  });
});

describe("display rods (KG11)", () => {
  const width = (g: THREE.BufferGeometry): number => {
    g.computeBoundingBox();
    return g.boundingBox!.max.x - g.boundingBox!.min.x;
  };

  test("every reel x handle x blank is valid, within 1800 triangles, tip at lengthM", () => {
    for (const reel of REELS) for (const handle of HANDLES) for (const blank of BLANKS) for (const lengthM of [1.8, 3.6]) {
      const b = rod({ reel, handle, blank, lengthM, power: "x-heavy" });
      const g = rodGeometry(b, "full", { display: true });
      expect(checkGeometry(g)).toBeLessThanOrEqual(1800);
      expect(Math.abs(maxY(g) - lengthM)).toBeLessThanOrEqual(lengthM * 0.01);
      checkGeometry(rodGeometry(b, "minimal", { display: true }));
    }
  });

  test("the default rod is unchanged by an empty or false option", () => {
    const b = rod({ blank: "driftwood", reel: "baitcast", handle: "wrap" });
    const base = rodGeometry(b, "full").getAttribute("position").array;
    const opts: { display?: boolean }[] = [{}, { display: false }];
    for (const o of opts) expect(Array.from(rodGeometry(b, "full", o).getAttribute("position").array)).toEqual(Array.from(base));
  });

  test("the display rod is thicker and carries more wrap color than the default", () => {
    const b = rod({ wrap: 0xff0000, color: 0x0000ff, reel: "spinning" });
    const plain = rodGeometry(b, "full"), shown = rodGeometry(b, "full", { display: true });
    expect(width(shown)).toBeGreaterThan(width(plain));
    const redShare = (g: THREE.BufferGeometry): number => {
      const c = g.getAttribute("color");
      let n = 0;
      for (let i = 0; i < c.count; i++) if (c.getX(i) > 0.6 && c.getZ(i) < 0.3) n++;
      return n / c.count;
    };
    expect(redShare(shown)).toBeGreaterThan(redShare(plain));
  });
});

describe("cacheGeometry (KG11)", () => {
  test("both kinds are valid and within 500 triangles on every tier", () => {
    for (const kind of ["lure", "rod"] as const) {
      const full = checkGeometry(cacheGeometry(kind, "full"));
      expect(full).toBeLessThanOrEqual(500);
      expect(checkGeometry(cacheGeometry(kind, "minimal"))).toBeLessThanOrEqual(full);
    }
  });

  test("the tackle box is about 0.28 m wide, the rod tube about 0.6 m long, both resting on y = 0", () => {
    const box = (kind: "lure" | "rod"): THREE.Box3 => {
      const g = cacheGeometry(kind, "full");
      g.computeBoundingBox();
      return g.boundingBox!;
    };
    const lure = box("lure"), tube = box("rod");
    expect(lure.max.x - lure.min.x).toBeGreaterThan(0.25);
    expect(lure.max.x - lure.min.x).toBeLessThan(0.33);
    expect(tube.max.x - tube.min.x).toBeGreaterThan(0.55);
    expect(tube.max.x - tube.min.x).toBeLessThan(0.65);
    for (const b of [lure, tube]) {
      expect(b.min.y).toBeGreaterThanOrEqual(-0.001);
      expect(b.min.y).toBeLessThan(0.01);
    }
  });
});

describe("the rack", () => {
  test("rackGeometry is valid and within budget", () => {
    expect(checkGeometry(rackGeometry("full"))).toBeLessThanOrEqual(3000);
    checkGeometry(rackGeometry("minimal"));
  });

  test("the rack fits RACK_SIZE", () => {
    const g = rackGeometry("full");
    g.computeBoundingBox();
    const b = g.boundingBox!;
    expect(b.max.x - b.min.x).toBeLessThanOrEqual(RACK_SIZE.w + 1e-6);
    expect(b.max.y).toBeLessThanOrEqual(RACK_SIZE.h + 1e-6);
    expect(b.min.y).toBeGreaterThanOrEqual(-1e-6);
    expect(b.max.z - b.min.z).toBeLessThanOrEqual(RACK_SIZE.d + 1e-6);
  });

  test("rackSlot gives RACK_MAX distinct points inside RACK_SIZE", () => {
    const seen = new Set<string>();
    for (let i = 0; i < RACK_MAX; i++) {
      const s = rackSlot(i);
      expect(Math.abs(s.x)).toBeLessThanOrEqual(RACK_SIZE.w / 2);
      expect(s.y).toBeGreaterThanOrEqual(0);
      expect(s.y).toBeLessThanOrEqual(RACK_SIZE.h);
      expect(Math.abs(s.z)).toBeLessThanOrEqual(RACK_SIZE.d / 2);
      seen.add(`${s.x.toFixed(4)},${s.y.toFixed(4)},${s.z.toFixed(4)}`);
    }
    expect(seen.size).toBe(RACK_MAX);
    expect(rackSlot(-5)).toEqual(rackSlot(0));
    expect(rackSlot(999)).toEqual(rackSlot(RACK_MAX - 1));
    expect(rackSlot(Number.NaN)).toEqual(rackSlot(0));
    expect(RACK_LEAN).toBeGreaterThan(0);
    expect(RACK_LEAN).toBeLessThan(0.4);
  });
});

describe("SVG drawings", () => {
  const safe = (s: string): void => {
    expect(s.startsWith("<svg")).toBe(true);
    expect(s.endsWith("</svg>")).toBe(true);
    expect(s).not.toContain("<script");
    expect(s).not.toContain("NaN");
    expect(s).not.toContain("undefined");
    expect(s).not.toContain("Infinity");
  };

  test("lureSvg is safe and carries the body color for every kind, pattern, finish and hook", () => {
    for (const kind of KINDS) for (const pattern of PATTERNS) for (const finish of FINISHES) for (const hooks of HOOKS) {
      const body = 0x12ab34;
      const s = lureSvg(lure({ kind, pattern, finish, hooks, body }));
      safe(s);
      expect(s).toContain('viewBox="0 0 120 48"');
      expect(s).toContain(hex(body));
    }
  });

  test("lureSvg ignores junk at runtime", () => {
    const junk = { ...lure(), kind: "<script>", body: Number.NaN, accent: -1, pattern: "x" } as unknown as LureBuild;
    safe(lureSvg(junk));
  });

  test("rodSvg is safe, carries the blank and wrap colors and scales with length", () => {
    for (const reel of REELS) for (const handle of HANDLES) for (const blank of BLANKS) {
      const s = rodSvg(rod({ reel, handle, blank, color: 0x0a1b2c, wrap: 0xfedcba }));
      safe(s);
      expect(s).toContain('viewBox="0 0 240 40"');
      expect(s).toContain(hex(0x0a1b2c));
      expect(s).toContain(hex(0xfedcba));
    }
    expect(rodSvg(rod({ lengthM: 1.8 }))).not.toBe(rodSvg(rod({ lengthM: 3.6 })));
  });
});
