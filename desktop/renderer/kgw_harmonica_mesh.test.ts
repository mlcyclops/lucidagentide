// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-WORLDS.KG12 (ADR-0717): the harmonica mesh is finite, non-indexed, vertex-colored, within budget and 10.2 x 2.6 x
// 2.8 cm at every tier, with its metal and comb draw groups covering it; the holes run left to right, centered and
// inside the comb; the fit lands at a figure's mouth whatever its place, yaw and effects.

import { describe, expect, test } from "bun:test";
import * as THREE from "three";
import type { PerfTier } from "./perf_tier.ts";
import { HARMONICA_SIZE, HARMONICA_TRI_BUDGET, harmonicaFit, harmonicaGeometry, holeX } from "./kgw_harmonica_mesh.ts";

const TIERS: PerfTier[] = ["minimal", "reduced", "full", "ultra", "cinematic"];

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
  let unit = 0;
  for (let i = 0; i < nor.count; i++) if (Math.abs(Math.hypot(nor.getX(i), nor.getY(i), nor.getZ(i)) - 1) > 1e-3) unit++;
  expect(unit).toBe(0);
  return pos.count / 3;
}

describe("harmonicaGeometry", () => {
  test("every tier is finite, non-indexed, colored and within budget", () => {
    for (const tier of TIERS) {
      const tris = checkGeometry(harmonicaGeometry(tier));
      expect(tris).toBeGreaterThan(200);
      expect(tris).toBeLessThanOrEqual(HARMONICA_TRI_BUDGET);
    }
  });

  test("the lower tiers draw fewer triangles", () => {
    const n = (t: PerfTier): number => harmonicaGeometry(t).getAttribute("position").count;
    expect(n("minimal")).toBeLessThan(n("reduced"));
    expect(n("reduced")).toBeLessThan(n("full"));
  });

  test("it is 10.2 x 2.6 x 2.8 cm and centered on the origin", () => {
    for (const tier of TIERS) {
      const g = harmonicaGeometry(tier);
      g.computeBoundingBox();
      const b = g.boundingBox!, size = b.getSize(new THREE.Vector3()), mid = b.getCenter(new THREE.Vector3());
      expect(size.x).toBeCloseTo(HARMONICA_SIZE.x, 3);
      expect(size.y).toBeCloseTo(HARMONICA_SIZE.y, 3);
      expect(size.z).toBeCloseTo(HARMONICA_SIZE.z, 3);
      expect(HARMONICA_SIZE).toEqual({ x: 0.102, y: 0.026, z: 0.028 });
      for (const c of [mid.x, mid.y, mid.z]) expect(Math.abs(c)).toBeLessThan(5e-4);
    }
  });

  test("the metal and comb groups cover every vertex in order", () => {
    const g = harmonicaGeometry("full");
    expect(g.groups.length).toBe(2);
    const [a, b] = g.groups;
    expect(a!.start).toBe(0);
    expect(a!.materialIndex).toBe(0);
    expect(b!.start).toBe(a!.count);
    expect(b!.materialIndex).toBe(1);
    expect(a!.count % 3).toBe(0);
    expect(a!.count + b!.count).toBe(g.getAttribute("position").count);
  });

  test("the holes face +z: the front face (the comb's) is the farthest +z", () => {
    const p = harmonicaGeometry("full").getAttribute("position");
    let front = 0;
    for (let i = 0; i < p.count; i++) if (p.getZ(i) > HARMONICA_SIZE.z / 2 - 1e-6) front++;
    expect(front).toBeGreaterThan(30);
  });
});

describe("holeX", () => {
  test("holes run from -x to +x, evenly, centered, inside the harmonica", () => {
    const xs = Array.from({ length: 10 }, (_, i) => holeX(i + 1));
    for (let i = 1; i < xs.length; i++) {
      expect(xs[i]!).toBeGreaterThan(xs[i - 1]!);
      expect(xs[i]! - xs[i - 1]!).toBeCloseTo(xs[1]! - xs[0]!, 9);
    }
    expect(xs[0]! + xs[9]!).toBeCloseTo(0, 9);
    expect(holeX(5) + holeX(6)).toBeCloseTo(0, 9);
    expect(xs[0]!).toBeLessThan(0);
    expect(Math.abs(xs[0]!)).toBeLessThan(HARMONICA_SIZE.x / 2 - 0.005);
  });

  test("junk holes clamp and never throw", () => {
    expect(holeX(0)).toBe(holeX(1));
    expect(holeX(42)).toBe(holeX(10));
    expect(holeX(Number.NaN)).toBeCloseTo(0, 9);
  });
});

describe("harmonicaFit", () => {
  const mat = (): THREE.MeshBasicMaterial => new THREE.MeshBasicMaterial();
  /** A 1.52 m figure facing +z: a 0.4 m wide body to 1.2 m, a 5 cm neck to 1.3 m, a 12 cm head centered at 1.4 m. */
  function figure(): THREE.Group {
    const g = new THREE.Group();
    const body = new THREE.Mesh(new THREE.BoxGeometry(0.4, 1.2, 0.3, 2, 24, 2), mat());
    body.position.y = 0.6;
    const neck = new THREE.Mesh(new THREE.CylinderGeometry(0.05, 0.05, 0.1, 12, 4), mat());
    neck.position.y = 1.25;
    const head = new THREE.Mesh(new THREE.SphereGeometry(0.12, 28, 18), mat());
    head.position.y = 1.4;
    g.add(body, neck, head);
    return g;
  }

  test("the mouth is just above the neck, the harmonica sized to the face and pressed to the lips", () => {
    const f = harmonicaFit(figure())!;
    expect(f).not.toBeNull();
    expect(f.top).toBeCloseTo(1.52, 4);
    expect(f.height).toBeCloseTo(1.52, 4);
    expect(f.mouthY).toBeGreaterThan(1.3);
    expect(f.mouthY).toBeLessThan(1.4); // under the head's middle (the eyes)
    expect(f.shoulderY).toBeGreaterThan(1.1);
    expect(f.shoulderY).toBeLessThan(1.25);
    expect(Math.abs(f.x)).toBeLessThan(1e-3);
    expect(f.faceW).toBeGreaterThan(0.15);
    expect(f.faceW).toBeLessThan(0.25);
    expect(f.scale * 0.102).toBeCloseTo(0.8 * f.faceW, 6);
    // the comb's front (1.4 cm ahead of the center at scale 1) reaches the face, the center stays outside it
    expect(f.z).toBeGreaterThan(0.1);
    expect(f.z - 0.014 * f.scale).toBeLessThan(0.12);
  });

  test("hair, horns or a hat above the head do not move the mouth", () => {
    const a = harmonicaFit(figure(), 1.52)!;
    const g = figure();
    for (const [x, y] of [[-0.25, 1.75], [0, 1.85], [0.25, 1.75]] as const) {
      const spike = new THREE.Mesh(new THREE.ConeGeometry(0.04, 0.5, 8, 6), mat());
      spike.position.set(x, y, 0);
      g.add(spike);
    }
    const b = harmonicaFit(g, 1.52)!;
    expect(b.top).toBeGreaterThan(2);
    expect(Math.abs(b.mouthY - a.mouthY)).toBeLessThan(0.03);
    expect(Math.abs(b.scale - a.scale)).toBeLessThan(0.25);
  });

  test("the root's place and yaw do not change it", () => {
    const a = harmonicaFit(figure())!;
    const g = figure();
    g.position.set(5, 0.4, -3);
    g.rotation.y = 0.8;
    const b = harmonicaFit(g)!;
    for (const k of ["top", "mouthY", "x", "z", "scale", "height", "faceW", "shoulderY"] as const) expect(b[k]).toBeCloseTo(a[k], 5);
  });

  test("hidden meshes and additive effects are not the body; a standing height scales the mouth's rise", () => {
    const a = harmonicaFit(figure())!;
    const g = figure();
    const hidden = new THREE.Mesh(new THREE.BoxGeometry(3, 3, 3), mat());
    hidden.visible = false;
    const aura = new THREE.Mesh(new THREE.BoxGeometry(1, 4, 1), new THREE.MeshBasicMaterial({ transparent: true, blending: THREE.AdditiveBlending, depthWrite: false }));
    g.add(hidden, aura);
    const b = harmonicaFit(g)!;
    expect(b.top).toBeCloseTo(a.top, 6);
    expect(b.mouthY).toBeCloseTo(a.mouthY, 6);
    expect(b.z).toBeCloseTo(a.z, 6);
    const c = harmonicaFit(figure(), 1.62)!;
    expect(c.height).toBe(1.62);
    expect(c.mouthY - a.mouthY).toBeCloseTo(0.045 * 0.1, 6);
  });

  test("skipped subtrees (the forearms and hands at the mouth, KG13) are left out", () => {
    const a = harmonicaFit(figure())!;
    const g = figure();
    const fore = new THREE.Group();
    const hands = new THREE.Mesh(new THREE.BoxGeometry(0.5, 0.2, 0.1, 8, 8, 2), mat());
    hands.position.set(0, a.mouthY, 0.15);
    fore.add(hands);
    g.add(fore);
    const raw = harmonicaFit(g)!;
    expect(Math.abs(raw.faceW - a.faceW) + Math.abs(raw.z - a.z) + Math.abs(raw.mouthY - a.mouthY)).toBeGreaterThan(0.02);
    const b = harmonicaFit(g, undefined, [fore])!;
    expect(b.faceW).toBeCloseTo(a.faceW, 6);
    expect(b.mouthY).toBeCloseTo(a.mouthY, 6);
  });

  test("a creature with no neck: 12% of its height under the top", () => {
    const g = new THREE.Group();
    const blob = new THREE.Mesh(new THREE.SphereGeometry(0.5, 24, 16), mat());
    blob.position.y = 0.5;
    g.add(blob);
    const f = harmonicaFit(g)!;
    expect(f.mouthY).toBeCloseTo(1 - 0.12, 4);
    expect(f.z).toBeGreaterThan(0.3);
  });

  test("a scaled figure scales the fit; an empty one gives null", () => {
    const a = harmonicaFit(figure())!;
    const g = figure();
    g.scale.setScalar(2);
    const f = harmonicaFit(g)!;
    expect(f.top).toBeCloseTo(3.04, 4);
    expect(f.mouthY).toBeCloseTo(2 * a.mouthY, 1);
    expect(f.z).toBeGreaterThan(0.2);
    expect(harmonicaFit(new THREE.Group())).toBeNull();
  });
});
