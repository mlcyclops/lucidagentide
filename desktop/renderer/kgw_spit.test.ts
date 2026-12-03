// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-WORLDS.KG16 (ADR-0721): the spit roast. It builds headless for every style and tier; the rig, a fish or any game
// roast and the effects stay within SPIT_TRI_BUDGET (ink hulls not counted); the fish lies head toward -x on the rod
// and every roast fits between the uprights, growing with its weight; the rod turns with the angle and rises when
// raised; set() rebuilds only when the food's id changes and set(null) empties the spit; detachFood hands the food over
// and leaves the spit empty; drips fall while it sizzles; dispose frees every geometry and material it made.

import { describe, expect, test } from "bun:test";
import * as THREE from "three";
import { COOK_SECTORS, type GameSpecies, type LarderItem, type SpitView } from "./kgw_camp_types.ts";
import type { KgwCabinStyle } from "./kgw_parts.ts";
import { SPIT_ROD_Y, SPIT_ROD_Y_RAISED, SPIT_TRI_BUDGET, createSpit, type KgwSpit } from "./kgw_spit.ts";
import type { PerfTier } from "./perf_tier.ts";
import { createWorldHost } from "./viz_world_kit.ts";

const kit = createWorldHost().kit;
const TIERS: readonly PerfTier[] = ["minimal", "reduced", "full", "ultra", "cinematic"];
const STYLES: readonly KgwCabinStyle[] = ["florida", "ozarks", "island"];
const GAME: readonly [GameSpecies, number][] = [["deer", 180], ["turkey", 24], ["rabbit", 4], ["boar", 220], ["fowl", 4]];

const fish = (id: string, species = "largemouth-bass", lb = 4): LarderItem =>
  ({ id, kind: "fish", species, name: "Fish", lb, rarity: "common", style: "florida", at: 0 });
const game = (id: string, species: GameSpecies, lb: number): LarderItem =>
  ({ id, kind: "game", species, name: species, lb, rarity: "common", style: "ozarks", at: 0 });

function view(food: LarderItem | null, o: Partial<Omit<SpitView, "food">> = {}): SpitView {
  return { food, angle: 0, sectors: new Array<number>(COOK_SECTORS).fill(0), raised: false, sizzle: 0, flare: 0, lit: true, ...o };
}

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

/** The food mesh's bounding box in the food's own frame (the rod is its x axis). */
function box(s: KgwSpit): THREE.Box3 {
  const m = s.foodMesh() as THREE.Mesh | null;
  expect(m).not.toBeNull();
  const g = m!.geometry as THREE.BufferGeometry;
  g.computeBoundingBox();
  return g.boundingBox!.clone();
}

function frames(s: KgwSpit, v: SpitView | null, n: number, motion = true): void {
  for (let i = 0; i < n; i++) {
    s.set(v);
    s.update(i / 30, 1 / 30, motion);
  }
}

describe("createSpit", () => {
  test("builds for every style and tier, empty, within budget", () => {
    for (const style of STYLES) {
      for (const tier of TIERS) {
        const s = createSpit(kit, { tier, style });
        frames(s, null, 3);
        expect(s.foodMesh()).toBeNull();
        expect(s.probe()).toEqual({ food: null, angle: 0, char: 0, drips: 0 });
        expect(tris(s.group)).toBeLessThan(SPIT_TRI_BUDGET[tier === "minimal" ? "minimal" : "full"] / 2);
        s.dispose();
      }
    }
  });

  test("a fish and every game roast stay within the budget on every tier", () => {
    for (const tier of TIERS) {
      const budget = SPIT_TRI_BUDGET[tier === "minimal" ? "minimal" : "full"];
      const s = createSpit(kit, { tier, style: "island" });
      const foods = [fish("f1"), fish("f2", "tarpon", 80), fish("f3", "moon-marlin", 400), ...GAME.map(([sp, lb], i) => game(`g${i}`, sp, lb))];
      for (const f of foods) {
        frames(s, view(f, { sizzle: 1, flare: 1 }), 3);
        expect(s.probe().food).toBe(f.id);
        const n = tris(s.group);
        expect(n).toBeGreaterThan(0);
        if (n > budget) throw new Error(`${tier} ${f.species}: ${n} triangles > ${budget}`);
      }
      s.dispose();
    }
  });

  test("the fish lies head toward -x, skewered, and every roast fits between the uprights", () => {
    const s = createSpit(kit, { tier: "full", style: "ozarks" });
    s.set(view(fish("f1", "largemouth-bass", 3)));
    const m = s.foodMesh() as THREE.Mesh;
    const g = m.geometry as THREE.BufferGeometry;
    const pos = g.getAttribute("position"), col = g.getAttribute("color");
    let eyes = 0, ex = 0;
    for (let i = 0; i < pos.count; i++) if (col.getX(i) === 0 && col.getY(i) === 0 && col.getZ(i) === 0) { eyes++; ex += pos.getX(i); }
    expect(eyes).toBeGreaterThan(0);
    expect(ex / eyes).toBeLessThan(0); // the pupils, toward -x
    const fb = box(s);
    expect(fb.min.y).toBeLessThan(0); // the rod passes through the body
    expect(fb.max.y).toBeGreaterThan(0);
    for (const [sp, lb] of GAME) {
      s.set(view(game(`${sp}-s`, sp, lb * 0.6)));
      const small = box(s);
      s.set(view(game(`${sp}-b`, sp, lb)));
      const big = box(s);
      expect(big.max.x - big.min.x).toBeGreaterThan(small.max.x - small.min.x); // sized from the weight
      expect(Math.max(-big.min.x, big.max.x)).toBeLessThan(0.85); // between the posts (x = +-0.95)
      expect(big.min.y).toBeLessThan(0);
      expect(big.max.y).toBeGreaterThan(0);
      expect(-big.min.y).toBeLessThan(0.4); // it hangs clear of the burning logs (their tops near y 0.58)
    }
    s.dispose();
  });

  test("the rod turns with the angle and rests on the raised notch", () => {
    const s = createSpit(kit, { tier: "full", style: "florida" });
    const turn = s.group.getObjectByName("kgw-spit-turn")!;
    expect(turn).toBeDefined();
    frames(s, view(fish("f1"), { angle: 1.25 }), 1, false);
    expect(turn.rotation.x).toBeCloseTo(1.25, 6);
    expect(turn.position.y).toBeCloseTo(SPIT_ROD_Y, 6);
    expect(s.probe().angle).toBeCloseTo(1.25, 6);
    expect(s.foodMesh()!.parent).toBe(turn);
    frames(s, view(fish("f1"), { angle: 2, raised: true }), 1, false);
    expect(turn.position.y).toBeCloseTo(SPIT_ROD_Y_RAISED, 6);
    frames(s, view(fish("f1"), { angle: 2, raised: false }), 90, true);
    expect(turn.position.y).toBeCloseTo(SPIT_ROD_Y, 3); // eases back down
    s.dispose();
  });

  test("set() rebuilds only when the food changes, and set(null) empties the spit", () => {
    const s = createSpit(kit, { tier: "reduced", style: "ozarks" });
    s.set(view(game("g1", "turkey", 15)));
    const a = s.foodMesh()!;
    const ta = track(a);
    s.set(view(game("g1", "turkey", 15), { angle: 0.5, sizzle: 0.6 }));
    expect(s.foodMesh()).toBe(a);
    s.set(view(game("g2", "boar", 150)));
    const b = s.foodMesh()!;
    expect(b).not.toBe(a);
    for (const r of [...ta.geos, ...ta.mats]) expect(ta.disposed.get(r)).toBe(1);
    const tb = track(b);
    s.set(null);
    expect(s.foodMesh()).toBeNull();
    expect(s.probe().food).toBeNull();
    expect(b.parent).toBeNull();
    for (const r of [...tb.geos, ...tb.mats]) expect(tb.disposed.get(r)).toBe(1);
    s.set(view(null));
    expect(s.foodMesh()).toBeNull();
    s.dispose();
  });

  test("detachFood hands the cooked food over and leaves the spit empty", () => {
    const s = createSpit(kit, { tier: "full", style: "island" });
    expect(s.detachFood()).toBeNull();
    const v = view(fish("f1"), { sectors: new Array<number>(COOK_SECTORS).fill(1.1), sizzle: 0.8 });
    frames(s, v, 5);
    const food = s.detachFood();
    expect(food).not.toBeNull();
    expect(food!.parent).toBeNull();
    expect(s.foodMesh()).toBeNull();
    expect(s.probe().food).toBeNull();
    frames(s, v, 3); // the panel may keep naming it: the spit stays empty
    expect(s.foodMesh()).toBeNull();
    const t = track(food!);
    s.dispose(); // the spit no longer owns it
    for (const r of [...t.geos, ...t.mats]) expect(t.disposed.get(r)).toBeUndefined();
    (food!.userData.dispose as () => void)();
    for (const r of [...t.geos, ...t.mats]) expect(t.disposed.get(r)).toBe(1);

    const s2 = createSpit(kit, { tier: "full", style: "island" });
    frames(s2, v, 1);
    s2.detachFood();
    frames(s2, view(fish("f2")), 1); // a new food goes on
    expect(s2.probe().food).toBe("f2");
    s2.dispose();
  });

  test("drips fall while it sizzles over the lit fire; char follows the worst sector", () => {
    const s = createSpit(kit, { tier: "full", style: "florida" });
    let most = 0;
    for (let i = 0; i < 120; i++) {
      s.set(view(game("g1", "deer", 140), { sizzle: 1, sectors: [2, 1, 1, 1, 1, 1, 1, 1] }));
      s.update(i / 30, 1 / 30, true);
      most = Math.max(most, s.probe().drips);
    }
    expect(most).toBeGreaterThan(0);
    expect(s.probe().char).toBe(1);
    s.set(view(game("g1", "deer", 140), { sectors: new Array<number>(COOK_SECTORS).fill(1) }));
    expect(s.probe().char).toBe(0);
    frames(s, null, 2, false);
    expect(s.probe().drips).toBe(0);
    s.dispose();
  });

  test("dispose frees every geometry and material it made, once, and leaves its parent", () => {
    for (const tier of ["minimal", "full"] as const) {
      const parent = new THREE.Group();
      const s = createSpit(kit, { tier, style: "ozarks" });
      parent.add(s.group);
      frames(s, view(game("g1", "rabbit", 3), { sizzle: 1, flare: 0.5 }), 3);
      const t = track(s.group);
      expect(t.geos.size).toBeGreaterThan(5);
      s.dispose();
      expect(s.group.parent).toBeNull();
      for (const r of [...t.geos, ...t.mats]) expect(t.disposed.get(r)).toBe(1);
      s.dispose(); // twice is harmless
      for (const r of [...t.geos, ...t.mats]) expect(t.disposed.get(r)).toBe(1);
    }
  });
});
