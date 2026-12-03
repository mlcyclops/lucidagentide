// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-WORLDS.KG16 (ADR-0721): the hunting graphics keep one animal model per id and free it when it leaves or has faded,
// pool the arrows (a hit arrow hides, a stuck one fades out), draw the path while there is one, stay inside the
// effects' triangle budget at every tier, pull the bow's nock back to BOW_DRAW_Z in world space and free everything
// they made on dispose.

import { describe, expect, test } from "bun:test";
import * as THREE from "three";
import type { AnimalState, AnimalView, ArrowState, ArrowView, GameSpecies, HuntView } from "./kgw_camp_types.ts";
import { ARROW_FADE_S, GONE_S } from "./kgw_hunt_model.ts";
import { BOW_DRAW_Z, BOW_NOCK_Y, BOW_REST_Z, createHuntGfx, HUNT_FX_TRI_BUDGET } from "./kgw_hunt_gfx.ts";
import type { PerfTier } from "./perf_tier.ts";
import { createWorldHost } from "./viz_world_kit.ts";

const kit = createWorldHost().kit;
const TIERS: PerfTier[] = ["minimal", "reduced", "full", "ultra", "cinematic"];

const animal = (id: number, species: GameSpecies, x: number, z: number, state: AnimalState = "graze", t = 0): AnimalView =>
  ({ id, species, x, z, yaw: 0.4, state, speed: 0, t, lb: 10, scale: 1 });
const arrow = (id: number, state: ArrowState, t = 0, animalId: number | null = null): ArrowView =>
  ({ id, x: 2, y: state === "fly" ? 1 : 0, z: 5, vx: 0, vy: 1, vz: 20, state, t, animal: animalId });
const view = (animals: AnimalView[], arrows: ArrowView[], path: number[] = [], target: number | null = null): HuntView =>
  ({ animals, arrows, draw: 0, aim: null, target, path });

function tris(root: THREE.Object3D): number {
  let n = 0;
  root.traverse((o) => {
    const m = o as THREE.Mesh;
    if (!m.isMesh) return;
    const g = m.geometry;
    n += (g.index ? g.index.count : g.getAttribute("position").count) / 3;
  });
  return n;
}

describe("createHuntGfx", () => {
  test("the effects and the bow stay within the triangle budget at every tier", () => {
    for (const tier of TIERS) {
      const gfx = createHuntGfx(kit, { tier, style: "ozarks" });
      const n = tris(gfx.group) + tris(gfx.bow);
      expect(n).toBeGreaterThan(0);
      expect(n).toBeLessThanOrEqual(HUNT_FX_TRI_BUDGET);
      gfx.dispose();
    }
  });

  test("one model per animal id, freed when it leaves or has faded out", () => {
    const gfx = createHuntGfx(kit, { tier: "full", style: "ozarks" });
    const base = gfx.group.children.length;
    gfx.sync(view([animal(1, "deer", 0, 4), animal(2, "turkey", 3, 6), animal(3, "rabbit", -2, 5)], [arrow(10, "fly", 0.2), arrow(11, "stuck", 1)]));
    gfx.update(0, 1 / 60, true);
    expect(gfx.probe()).toEqual({ animals: 3, arrows: 2, path: false });
    expect(gfx.group.children.length).toBe(base + 3);
    const first = gfx.group.children.slice(base);

    // The same ids keep their models.
    gfx.update(0.02, 1 / 60, true);
    expect(gfx.group.children.length).toBe(base + 3);
    for (let i = 0; i < 3; i++) expect(gfx.group.children[base + i]).toBe(first[i]!);

    // Animal 1 is gone but still fading, animal 3 has left the list.
    gfx.sync(view([animal(1, "deer", 0, 4, "gone", GONE_S * 0.5), animal(2, "turkey", 3, 6)], []));
    gfx.update(0.04, 1 / 60, true);
    expect(gfx.probe().animals).toBe(2);
    gfx.sync(view([animal(1, "deer", 0, 4, "gone", GONE_S + 0.1), animal(2, "turkey", 3, 6)], []));
    gfx.update(0.06, 1 / 60, true);
    expect(gfx.probe().animals).toBe(1);

    gfx.sync(view([], []));
    gfx.update(0.08, 1 / 60, true);
    expect(gfx.probe()).toEqual({ animals: 0, arrows: 0, path: false });
    expect(gfx.group.children.length).toBe(base);
    gfx.dispose();
  });

  test("a hit arrow hides, a stuck one is gone after ARROW_FADE_S, the path shows while there is one", () => {
    const gfx = createHuntGfx(kit, { tier: "reduced", style: "florida" });
    const deer = animal(1, "deer", 2, 5);
    gfx.sync(view([deer], [arrow(10, "fly", 0.1)], [0, 1.5, 0, 0, 1.6, 1, 0, 1.6, 2, 0, 1.5, 3], 1));
    gfx.update(0, 1 / 60, true);
    expect(gfx.probe()).toEqual({ animals: 1, arrows: 1, path: true });
    gfx.sync(view([{ ...deer, state: "down" }], [arrow(10, "hit", 0, 1), arrow(11, "stuck", ARROW_FADE_S - 0.5)]));
    gfx.update(0.02, 1 / 60, true);
    expect(gfx.probe()).toEqual({ animals: 1, arrows: 1, path: false });
    gfx.sync(view([{ ...deer, state: "down" }], [arrow(10, "hit", 0.5, 1), arrow(11, "stuck", ARROW_FADE_S + 0.1)]));
    gfx.update(0.04, 1 / 60, true);
    expect(gfx.probe().arrows).toBe(0);
    gfx.dispose();
  });

  test("setDraw pulls the nock back to BOW_DRAW_Z, in world space under a scaled parent", () => {
    const gfx = createHuntGfx(kit, { tier: "full", style: "ozarks" });
    const hand = new THREE.Group();
    hand.position.set(3, 1, -2);
    hand.rotation.y = 0.7;
    hand.scale.setScalar(2);
    hand.add(gfx.bow);
    const grip = gfx.bowGrip(new THREE.Vector3());
    expect(grip.distanceTo(new THREE.Vector3(3, 1, -2))).toBeLessThan(1e-6);
    gfx.setDraw(0);
    const rest = gfx.bowNock(new THREE.Vector3());
    expect(rest.distanceTo(grip)).toBeCloseTo(2 * Math.hypot(BOW_NOCK_Y, BOW_REST_Z), 5);
    gfx.setDraw(1);
    const full = gfx.bowNock(new THREE.Vector3());
    expect(full.distanceTo(grip)).toBeCloseTo(2 * Math.hypot(BOW_NOCK_Y, BOW_DRAW_Z), 5);
    // Straight back along the bow's -Z (local), so the pull is 2 x (rest - draw) long.
    expect(full.distanceTo(rest)).toBeCloseTo(2 * (BOW_REST_Z - BOW_DRAW_Z), 5);
    const back = new THREE.Vector3(0, 0, -1).applyQuaternion(gfx.bow.getWorldQuaternion(new THREE.Quaternion()));
    expect(full.clone().sub(rest).normalize().dot(back)).toBeCloseTo(1, 5);
    gfx.dispose();
  });

  test("dispose frees every geometry and material it made", () => {
    const gfx = createHuntGfx(kit, { tier: "full", style: "island" });
    const geos = new Set<THREE.BufferGeometry>(), mats = new Set<THREE.Material>();
    for (const root of [gfx.group, gfx.bow]) {
      root.traverse((o) => {
        const m = o as THREE.Mesh;
        if (!m.isMesh && !(o as THREE.Points).isPoints) return;
        geos.add(m.geometry);
        // Ink hulls wear the kit's shared ink materials, which a part never frees.
        if (o.name !== "ink") for (const x of Array.isArray(m.material) ? m.material : [m.material]) mats.add(x);
      });
    }
    let freed = 0;
    for (const g of geos) g.addEventListener("dispose", () => { freed++; });
    for (const m of mats) m.addEventListener("dispose", () => { freed++; });
    gfx.dispose();
    expect(freed).toBe(geos.size + mats.size);
  });
});
