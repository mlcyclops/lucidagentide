// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-WORLDS.KG10 (ADR-0715): the detailed fish meshes. Every species (and an unknown id) builds a finite, non-indexed
// geometry with normals and vertex colors and no uvs, inside its triangle budget per tier, 1.0 long along z with its
// eyes (the only pure black vertices) toward +z; fishLengthM grows with the weight and stays plausible per species.

import { describe, expect, test } from "bun:test";
import type * as THREE from "three";
import { FISH_TRI_BUDGET, fishGeometry, fishLengthM } from "./kgw_fish_meshes.ts";
import type { PerfTier } from "./perf_tier.ts";

const NORMAL = [
  "largemouth-bass", "bluegill", "redear-sunfish", "black-crappie", "channel-catfish", "florida-gar", "old-moss",
  "smallmouth-bass", "rainbow-trout", "goggle-eye", "walleye", "brown-trout", "spring-ghost",
  "red-snapper", "parrotfish", "grouper", "mahi-mahi", "bonefish", "tarpon", "moon-marlin",
];
const MONSTERS = ["king-gator", "goliath-grouper", "tiger-shark", "loch-ness"];
const TIERS: readonly PerfTier[] = ["full", "reduced", "minimal", "ultra"];

interface Stats { tris: number; finite: boolean; len: number; pupils: number; pupilZ: number; avg: [number, number, number]; colorsOk: boolean; normalsOk: boolean }

function stats(g: THREE.BufferGeometry): Stats {
  const pos = g.getAttribute("position"), col = g.getAttribute("color"), nor = g.getAttribute("normal");
  let finite = true, colorsOk = true, normalsOk = true, z0 = Infinity, z1 = -Infinity, pupils = 0, pupilZ = 0;
  const avg: [number, number, number] = [0, 0, 0];
  for (let i = 0; i < pos.count; i++) {
    const x = pos.getX(i), y = pos.getY(i), z = pos.getZ(i);
    if (!Number.isFinite(x) || !Number.isFinite(y) || !Number.isFinite(z)) finite = false;
    z0 = Math.min(z0, z);
    z1 = Math.max(z1, z);
    const r = col.getX(i), gr = col.getY(i), b = col.getZ(i);
    if (![r, gr, b].every((c) => Number.isFinite(c) && c >= 0 && c <= 1)) colorsOk = false;
    avg[0] += r / pos.count; avg[1] += gr / pos.count; avg[2] += b / pos.count;
    if (r + gr + b === 0) { pupils++; pupilZ += z; }
    const nl = Math.hypot(nor.getX(i), nor.getY(i), nor.getZ(i));
    if (!(Math.abs(nl - 1) < 1e-3)) normalsOk = false;
  }
  return { tris: pos.count / 3, finite, len: z1 - z0, pupils, pupilZ: pupils ? pupilZ / pupils : 0, avg, colorsOk, normalsOk };
}

describe("fishGeometry", () => {
  for (const id of [...NORMAL, ...MONSTERS, "no-such-fish"]) {
    test(`${id}: finite, colored, non-indexed, in budget, 1.0 long, head toward +z`, () => {
      for (const tier of TIERS) {
        const g = fishGeometry(id, tier);
        expect(g.index).toBeNull();
        expect(g.getAttribute("uv")).toBeUndefined();
        const pos = g.getAttribute("position");
        expect(pos.count % 3).toBe(0);
        expect(g.getAttribute("color").count).toBe(pos.count);
        expect(g.getAttribute("normal").count).toBe(pos.count);
        const s = stats(g);
        const budget = FISH_TRI_BUDGET[tier === "minimal" ? "minimal" : "full"] * (MONSTERS.includes(id) ? 3 : 1);
        expect(s.tris).toBeLessThanOrEqual(budget);
        expect(s.tris).toBeGreaterThan(budget * 0.3);
        expect(s.finite).toBe(true);
        expect(s.colorsOk).toBe(true);
        expect(s.normalsOk).toBe(true);
        expect(s.len).toBeGreaterThan(0.95);
        expect(s.len).toBeLessThan(1.05);
        // the pupils are the only pure black vertices: two eyes, toward the head end
        expect(s.pupils).toBeGreaterThan(6);
        expect(s.pupilZ).toBeGreaterThan(0.15);
        g.dispose();
      }
    });
  }

  test("an unknown id (and prototype names) is a gray fish, never a throw", () => {
    for (const id of ["no-such-fish", "", "constructor", "__proto__"]) {
      const s = stats(fishGeometry(id, "full"));
      expect(Math.abs(s.avg[0] - s.avg[1])).toBeLessThan(0.04);
      expect(Math.abs(s.avg[1] - s.avg[2])).toBeLessThan(0.04);
    }
  });

  test("species of one family differ by palette", () => {
    const pairs: [string, string][] = [["largemouth-bass", "smallmouth-bass"], ["rainbow-trout", "brown-trout"], ["bluegill", "redear-sunfish"], ["grouper", "goliath-grouper"]];
    for (const [a, b] of pairs) {
      const sa = stats(fishGeometry(a, "full")), sb = stats(fishGeometry(b, "full"));
      const d = Math.abs(sa.avg[0] - sb.avg[0]) + Math.abs(sa.avg[1] - sb.avg[1]) + Math.abs(sa.avg[2] - sb.avg[2]);
      expect(d).toBeGreaterThan(0.03);
    }
  });

  test("deterministic per species and tier", () => {
    const a = fishGeometry("rainbow-trout", "full").getAttribute("position");
    const b = fishGeometry("rainbow-trout", "full").getAttribute("position");
    expect(a.count).toBe(b.count);
    for (let i = 0; i < a.count; i += 97) expect(a.getZ(i)).toBe(b.getZ(i));
  });

  test("the minimal tier is coarser than full", () => {
    for (const id of ["walleye", "king-gator"]) {
      expect(stats(fishGeometry(id, "minimal")).tris).toBeLessThan(stats(fishGeometry(id, "full")).tris);
    }
  });
});

describe("fishLengthM", () => {
  // id, smallest and biggest weight (lb), shortest plausible length at the smallest, longest at the biggest (m)
  const RANGES: readonly [string, number, number, number, number][] = [
    ["largemouth-bass", 1, 10, 0.2, 0.85], ["bluegill", 0.2, 1.5, 0.08, 0.4], ["redear-sunfish", 0.3, 2, 0.1, 0.45],
    ["black-crappie", 0.3, 2.5, 0.1, 0.5], ["channel-catfish", 2, 20, 0.25, 1.3], ["florida-gar", 1, 7, 0.3, 1.3],
    ["old-moss", 12, 18, 0.5, 1.0], ["smallmouth-bass", 0.8, 6, 0.15, 0.75], ["rainbow-trout", 0.5, 8, 0.15, 0.9],
    ["goggle-eye", 0.2, 1.5, 0.08, 0.4], ["walleye", 1, 10, 0.2, 1.0], ["brown-trout", 1, 12, 0.2, 1.0],
    ["spring-ghost", 10, 16, 0.4, 1.1], ["red-snapper", 2, 20, 0.2, 1.1], ["parrotfish", 1, 8, 0.15, 0.8],
    ["grouper", 5, 50, 0.3, 1.4], ["mahi-mahi", 5, 40, 0.4, 1.8], ["bonefish", 2, 10, 0.25, 1.0], ["tarpon", 30, 150, 0.8, 2.6],
    ["moon-marlin", 200, 600, 2, 5], ["king-gator", 400, 1100, 2.2, 5.5], ["goliath-grouper", 150, 700, 1, 3],
    ["tiger-shark", 300, 1200, 2, 5.5], ["loch-ness", 2000, 4800, 4, 12],
  ];
  for (const [id, lo, hi, minM, maxM] of RANGES) {
    test(`${id}: grows with weight, plausible from ${lo} to ${hi} lb`, () => {
      const a = fishLengthM(id, lo), b = fishLengthM(id, hi);
      expect(a).toBeGreaterThanOrEqual(minM);
      expect(b).toBeLessThanOrEqual(maxM);
      let prev = 0;
      for (let k = 0; k <= 10; k++) {
        const l = fishLengthM(id, lo + ((hi - lo) * k) / 10);
        expect(l).toBeGreaterThan(prev);
        prev = l;
      }
    });
  }

  test("finite and positive for any input", () => {
    for (const lb of [0, -5, Number.NaN, Infinity, -Infinity, 1e9]) {
      for (const id of ["bluegill", "loch-ness", "no-such-fish"]) {
        const l = fishLengthM(id, lb);
        expect(Number.isFinite(l)).toBe(true);
        expect(l).toBeGreaterThan(0);
      }
    }
  });
});
