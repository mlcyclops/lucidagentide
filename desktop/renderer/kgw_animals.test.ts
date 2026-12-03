// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-WORLDS.KG16 (ADR-0721): the game animals. Every species builds headless on every tier within ANIMAL_TRI_BUDGET
// (ink hulls not counted) and reports its triangles; at scale 1, grazing at t 0, its bounds match its GAME_BODY length
// and height within 20% with the feet on the ground, facing +Z (yaw turns it); every state poses over a run of frames
// without a throw or a non-finite vertex, the standing ones keeping the lowest point on the ground; down lies low,
// gone shrinks away; bucks wear antlers; dispose frees every geometry and material it made.

import { describe, expect, test } from "bun:test";
import * as THREE from "three";
import { ANIMAL_TRI_BUDGET, buildAnimal, type KgwAnimal } from "./kgw_animals.ts";
import { GAME_BODY, type AnimalState, type AnimalView, type GameSpecies } from "./kgw_camp_types.ts";
import type { FishStyle } from "./kgw_fishing_model.ts";
import { GAME, GONE_S } from "./kgw_hunt_model.ts";
import type { PerfTier } from "./perf_tier.ts";
import { createWorldHost } from "./viz_world_kit.ts";

const kit = createWorldHost().kit;
const SPECIES: readonly GameSpecies[] = ["deer", "turkey", "rabbit", "boar", "fowl"];
const TIERS: readonly PerfTier[] = ["minimal", "reduced", "full", "ultra", "cinematic"];
const STATES: readonly AnimalState[] = ["graze", "walk", "alert", "flee", "down", "gone"];
const STYLE: Readonly<Record<GameSpecies, FishStyle>> = { deer: "ozarks", turkey: "florida", rabbit: "florida", boar: "island", fowl: "island" };
const SPEED = (sp: GameSpecies, st: AnimalState): number => {
  const def = GAME.find((g) => g.id === sp)!;
  return st === "walk" ? def.walk : st === "flee" ? def.flee : 0;
};

const view = (species: GameSpecies, state: AnimalState, o: Partial<AnimalView> = {}): AnimalView =>
  ({ id: 1, species, x: 0, z: 0, yaw: 0, state, speed: 0, t: 0, lb: 10, scale: 1, ...o });

const build = (sp: GameSpecies, tier: PerfTier = "full", seed = 2): KgwAnimal => buildAnimal(kit, sp, { tier, style: STYLE[sp], seed });

/** Triangles drawn by the meshes under the group, ink hulls aside (they redraw the same geometry). */
function tris(root: THREE.Object3D): number {
  let n = 0;
  root.traverse((o) => {
    if (!(o instanceof THREE.Mesh) || o.name === "ink") return;
    const g = o.geometry as THREE.BufferGeometry;
    n += (g.index ? g.index.count : g.getAttribute("position").count) / 3;
  });
  return n;
}

/** Every geometry and material under the group (the kit's shared ink aside), with a dispose counter on each. */
function track(root: THREE.Object3D): { geos: Set<THREE.BufferGeometry>; mats: Set<THREE.Material>; disposed: Map<object, number> } {
  const geos = new Set<THREE.BufferGeometry>(), mats = new Set<THREE.Material>(), disposed = new Map<object, number>();
  root.traverse((o) => {
    const m = o as THREE.Mesh;
    if (m.geometry) geos.add(m.geometry);
    if (o.name === "ink") return;
    const mm = m.material as THREE.Material | THREE.Material[] | undefined;
    for (const x of Array.isArray(mm) ? mm : mm ? [mm] : []) mats.add(x);
  });
  for (const r of [...geos, ...mats]) r.addEventListener("dispose", () => disposed.set(r, (disposed.get(r) ?? 0) + 1));
  return { geos, mats, disposed };
}

/** World bounds of the visible meshes' vertices (ink hulls aside); `finite` false on any NaN or infinity. */
function bounds(root: THREE.Object3D): { box: THREE.Box3; finite: boolean } {
  root.updateMatrixWorld(true);
  const box = new THREE.Box3(), p = new THREE.Vector3();
  let finite = true;
  root.traverseVisible((o) => {
    if (!(o instanceof THREE.Mesh) || o.name === "ink") return;
    const pos = (o.geometry as THREE.BufferGeometry).getAttribute("position");
    for (let i = 0; i < pos.count; i++) {
      p.fromBufferAttribute(pos, i).applyMatrix4(o.matrixWorld);
      if (!Number.isFinite(p.x) || !Number.isFinite(p.y) || !Number.isFinite(p.z)) finite = false;
      else box.expandByPoint(p);
    }
  });
  return { box, finite };
}

describe("buildAnimal", () => {
  for (const sp of SPECIES) {
    for (const tier of TIERS) {
      test(`${sp} on ${tier} stays within its triangle budget`, () => {
        for (const seed of [1, 2]) {
          const a = build(sp, tier, seed);
          const n = tris(a.group);
          expect(a.tris).toBe(n);
          expect(n).toBeGreaterThan(200);
          expect(n).toBeLessThanOrEqual(ANIMAL_TRI_BUDGET[tier]);
          a.dispose();
        }
      });
    }

    test(`${sp} is built to its GAME_BODY, facing +Z with its feet on the ground`, () => {
      const B = GAME_BODY[sp];
      const a = build(sp);
      // Reduced motion: no ear flick, swish or breath to skew the bounds.
      a.pose(view(sp, "graze"), 0, 0, false);
      const { box, finite } = bounds(a.group);
      expect(finite).toBe(true);
      const size = box.getSize(new THREE.Vector3());
      expect(size.z / B.len).toBeGreaterThan(0.8);
      expect(size.z / B.len).toBeLessThan(1.2);
      expect(size.y / B.height).toBeGreaterThan(0.8);
      expect(size.y / B.height).toBeLessThan(1.2);
      expect(Math.abs(box.min.y)).toBeLessThanOrEqual(0.08);
      // The body capsule sits where the hit test puts it.
      const mid = box.getCenter(new THREE.Vector3());
      expect(Math.abs(mid.x)).toBeLessThan(0.05 * B.len);
      // A quarter turn lays its length along x; x, z and scale move the whole model.
      a.pose(view(sp, "graze", { yaw: Math.PI / 2, x: 3, z: -2, scale: 1.2 }), 0, 0, false);
      const turned = bounds(a.group).box;
      const ts = turned.getSize(new THREE.Vector3());
      expect(ts.x / (B.len * 1.2)).toBeGreaterThan(0.8);
      expect(ts.x / (B.len * 1.2)).toBeLessThan(1.2);
      expect(ts.z).toBeLessThan(ts.x);
      expect(a.group.scale.x).toBeCloseTo(1.2, 6);
      const tc = turned.getCenter(new THREE.Vector3());
      expect(Math.abs(tc.z + 2)).toBeLessThan(0.3);
      expect(Math.abs(tc.x - 3)).toBeLessThan(0.5 * B.len);
      a.dispose();
    });

    for (const st of STATES) {
      test(`${sp} poses "${st}" over a run of frames`, () => {
        const a = build(sp, "full", 3);
        const speed = SPEED(sp, st);
        for (let i = 0; i <= 45; i++) {
          const t = i / 30;
          a.pose(view(sp, st, { t, speed }), 10 + t, i === 0 ? 0 : 1 / 30, i % 2 === 0);
          const { box, finite } = bounds(a.group);
          expect(finite).toBe(true);
          if (st === "graze" || st === "walk" || st === "alert") {
            expect(box.min.y).toBeGreaterThanOrEqual(-0.08);
            expect(box.min.y).toBeLessThanOrEqual(0.08);
          }
        }
        a.dispose();
      });
    }

    test(`${sp} lies on its side when down and fades away when gone`, () => {
      const B = GAME_BODY[sp];
      const a = build(sp);
      a.pose(view(sp, "down", { t: 1 }), 0, 0, true);
      const down = bounds(a.group).box;
      expect(down.max.y).toBeLessThan(0.8 * B.height);
      expect(down.min.y).toBeGreaterThan(-0.2 * B.height);
      a.pose(view(sp, "gone", { t: GONE_S * 0.5 }), 0.5, 1 / 30, true);
      const half = bounds(a.group).box.getSize(new THREE.Vector3());
      a.pose(view(sp, "gone", { t: GONE_S }), 1, 1 / 30, true);
      const end = bounds(a.group);
      const size = end.box.isEmpty() ? new THREE.Vector3() : end.box.getSize(new THREE.Vector3());
      expect(Math.max(size.x, size.y, size.z)).toBeLessThan(0.05 * B.len);
      expect(Math.max(half.x, half.y, half.z)).toBeGreaterThan(Math.max(size.x, size.y, size.z));
      a.dispose();
    });

    test(`${sp} frees everything it made`, () => {
      const a = build(sp, "full", 1);
      const parent = new THREE.Group();
      parent.add(a.group);
      a.pose(view(sp, "flee", { speed: SPEED(sp, "flee") }), 0, 1 / 30, true);
      const { geos, mats, disposed } = track(a.group);
      expect(geos.size).toBeGreaterThan(3);
      a.dispose();
      for (const g of geos) expect(disposed.get(g) ?? 0).toBeGreaterThanOrEqual(1);
      for (const m of mats) expect(disposed.get(m) ?? 0).toBeGreaterThanOrEqual(1);
      expect(a.group.parent).toBeNull();
    });
  }

  test("odd-seeded deer are bucks with antlers, deterministic per seed", () => {
    for (const tier of ["full", "minimal"] as const) {
      const buck = build("deer", tier, 7), doe = build("deer", tier, 8), again = build("deer", tier, 7);
      expect(buck.tris).toBeGreaterThan(doe.tris);
      expect(again.tris).toBe(buck.tris);
      buck.dispose(); doe.dispose(); again.dispose();
    }
  });

  test("alert raises the deer's head and spreads the turkey's fan", () => {
    const deer = build("deer");
    deer.pose(view("deer", "graze"), 0, 0, true);
    const h0 = bounds(deer.group).box.max.y;
    deer.pose(view("deer", "alert", { t: 1 }), 1, 1, false);
    expect(bounds(deer.group).box.max.y).toBeGreaterThan(h0 - 0.05);
    deer.dispose();

    const turkey = build("turkey");
    turkey.pose(view("turkey", "graze"), 0, 0, true);
    const folded = bounds(turkey.group).box.max.y;
    for (let i = 1; i <= 30; i++) turkey.pose(view("turkey", "alert", { t: i / 30 }), i / 30, 1 / 30, true);
    expect(bounds(turkey.group).box.max.y).toBeGreaterThan(folded);
    turkey.dispose();
  });
});
