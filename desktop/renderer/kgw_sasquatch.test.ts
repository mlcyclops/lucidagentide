// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-WORLDS.KG19 (ADR-0734): the Sasquatch's model. It builds headless on every tier (more fur on the finer ones) and
// stands about 2.4 m with its feet on the ground; walking, its lowest foot stays on the ground; every pose runs over a
// stretch of frames with no non-finite vertex; the friend face brings the blue eyes up; dispose frees what it made.

import { describe, expect, test } from "bun:test";
import * as THREE from "three";
import { buildSasquatch, FUR_TUFTS, type SqPoseIn, type SqPoseMode } from "./kgw_sasquatch.ts";
import type { PerfTier } from "./perf_tier.ts";
import { createWorldHost } from "./viz_world_kit.ts";

const kit = createWorldHost().kit;
const TIERS: readonly PerfTier[] = ["minimal", "reduced", "full", "ultra", "cinematic"];
const MODES: readonly SqPoseMode[] = ["stand", "peek", "drink", "sit", "stomp", "react", "steal"];

const pose = (o: Partial<SqPoseIn> = {}): SqPoseIn =>
  ({ mode: "stand", speed: 0, phase: 0, t: 0, peek: 0, side: 1, react: null, face: "wary", carry: false, wave: false, hum: 0, ...o });

/** World bounds of the visible meshes (ink hulls aside); `finite` false on any NaN or infinity. */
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

describe("buildSasquatch", () => {
  test("every tier builds; the finer tiers carry more fur", () => {
    let low = 0, high = 0;
    for (const tier of TIERS) {
      const m = buildSasquatch(kit, { tier, seed: 3 });
      expect(m.tris).toBeGreaterThan(0);
      if (tier === "minimal") low = m.tris;
      if (tier === "full") high = m.tris;
      m.dispose();
    }
    expect(FUR_TUFTS.full).toBeGreaterThan(FUR_TUFTS.minimal);
    expect(high).toBeGreaterThan(low);
  });

  test("stands about 2.4 m tall with its feet on the ground", () => {
    const m = buildSasquatch(kit, { tier: "full", seed: 3 });
    for (let i = 0; i < 30; i++) m.pose(pose(), i / 30, 1 / 30, false);
    const { box, finite } = bounds(m.group);
    expect(finite).toBe(true);
    expect(box.max.y).toBeGreaterThan(2.25);
    expect(box.max.y).toBeLessThan(2.7);
    expect(box.min.y).toBeGreaterThan(-0.12);
    expect(box.min.y).toBeLessThan(0.05);
    m.dispose();
  });

  test("walking and running keep the lowest foot on the ground", () => {
    const m = buildSasquatch(kit, { tier: "reduced", seed: 3 });
    for (const speed of [1.5, 5]) {
      let phase = 0;
      for (let i = 0; i < 90; i++) {
        phase = (phase + (speed / 30) / (speed > 3 ? 2.8 : 1.8)) % 1;
        m.pose(pose({ speed, phase }), i / 30, 1 / 30, true);
        if (i < 30) continue;
        const { box, finite } = bounds(m.group);
        expect(finite).toBe(true);
        expect(box.min.y).toBeGreaterThan(-0.15);
        expect(box.min.y).toBeLessThan(speed > 3 ? 0.12 : 0.06);
      }
    }
    m.dispose();
  });

  test("every pose runs finite, hidden hides it, the friend face shows the blue eyes", () => {
    const m = buildSasquatch(kit, { tier: "full", seed: 5 });
    for (const mode of MODES) for (const react of [null, "catch", "glance", "dodge"] as const) {
      for (let i = 0; i < 40; i++) m.pose(pose({ mode, react, t: i * 0.05, peek: (i % 10) / 10, side: i % 2 ? 1 : -1, wave: mode === "sit", hum: 1 }), i * 0.05, 0.05, true);
      expect(bounds(m.group).finite).toBe(true);
    }
    m.pose(pose({ mode: "hidden" }), 0, 0.05, true);
    expect(m.group.visible).toBe(false);
    m.pose(pose({ face: "friend" }), 0, 0.05, true);
    expect(m.probe()).toMatchObject({ face: "friend", blueEyes: true });
    m.pose(pose({ face: "beam", mode: "sit" }), 0, 0.05, true);
    expect(m.probe().blueEyes).toBe(true);
    m.pose(pose({ face: "wary" }), 0, 0.05, true);
    expect(m.probe().blueEyes).toBe(false);
    m.pose(pose({ mode: "react", react: "catch", t: 0.5 }), 0, 0.05, true);
    expect(m.probe().arrow).toBe(true);
    for (let i = 0; i < 10; i++) m.pose(pose({ carry: true, speed: 4, phase: 0.3 + i * 0.02 }), i * 0.05, 0.05, true); // it eases the bundle up
    expect(m.probe().carry).toBe(true);
    m.dispose();
  });

  test("dispose frees every geometry and material it made", () => {
    const m = buildSasquatch(kit, { tier: "full", seed: 1 });
    const geos = new Set<THREE.BufferGeometry>(), mats = new Set<THREE.Material>();
    m.group.traverse((o) => {
      if (!(o instanceof THREE.Mesh)) return;
      geos.add(o.geometry);
      if (o.name !== "ink") mats.add(o.material as THREE.Material);
    });
    const freed = new Set<object>();
    for (const r of [...geos, ...mats]) r.addEventListener("dispose", () => freed.add(r));
    m.dispose();
    for (const g of geos) expect(freed.has(g)).toBe(true);
    for (const x of mats) expect(freed.has(x)).toBe(true);
    expect(m.group.parent).toBeNull();
  });
});
