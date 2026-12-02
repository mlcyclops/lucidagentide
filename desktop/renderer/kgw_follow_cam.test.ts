// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-WORLDS.KG15 (ADR-0720): the third-person follow camera (kgw_follow_cam.ts).

import { describe, expect, test } from "bun:test";
import * as THREE from "three";
import { createFollowCam, ENGAGE_S, type FollowCam, type FollowControls, type FollowLimits } from "./kgw_follow_cam.ts";

const LIM: FollowLimits = { min: 2.5, max: 30, start: 8, minPolar: 0.15, maxPolar: 1.62 };
const DT = 1 / 60;
const clear = (): number => Infinity;
const flat = (): number => 0;

interface Rig { camera: THREE.PerspectiveCamera; controls: FollowControls; f: FollowCam }

function rig(cam: [number, number, number], target: [number, number, number]): Rig {
  const camera = new THREE.PerspectiveCamera();
  camera.position.set(...cam);
  const controls: FollowControls = {
    target: new THREE.Vector3(...target), enablePan: true, dampingFactor: 0.08, minDistance: 3, maxDistance: 140,
    minPolarAngle: 0, maxPolarAngle: Math.PI * 0.47,
    mouseButtons: { LEFT: THREE.MOUSE.ROTATE, MIDDLE: THREE.MOUSE.DOLLY, RIGHT: THREE.MOUSE.PAN },
    touches: { ONE: THREE.TOUCH.ROTATE, TWO: THREE.TOUCH.DOLLY_PAN },
  };
  return { camera, controls, f: createFollowCam(camera, controls) };
}

/** One frame as the scene runs it, with the user's controls standing still. */
function step(r: Rig, head: THREE.Vector3, active = true, block = clear): void {
  r.f.before(DT, head, LIM, active, true);
  r.f.after(DT, block, flat, true);
}

describe("the follow camera", () => {
  test("eases the view's middle onto the head, then holds it there exactly as the avatar walks, keeping the user's angle", () => {
    const r = rig([0, 6, 10], [0, 1, 0]);
    r.f.engage();
    const head = new THREE.Vector3(3, 1.4, -2);
    const off0 = r.camera.position.clone().sub(r.controls.target).normalize();
    step(r, head);
    expect(r.controls.target.distanceTo(head)).toBeGreaterThan(1); // no jump on the first frame
    for (let i = 0; i < Math.ceil(ENGAGE_S / DT) + 1; i++) step(r, head);
    expect(r.controls.target.distanceTo(head)).toBeLessThan(1e-9);
    head.set(5, 1.4, -6); // walking
    step(r, head);
    expect(r.controls.target.distanceTo(head)).toBeLessThan(1e-9);
    const off = r.camera.position.clone().sub(r.controls.target).normalize();
    expect(off.angleTo(off0)).toBeLessThan(1e-6); // it does not turn with the avatar
  });

  test("a camera far out of a wide view glides in to the starting distance rather than jumping", () => {
    const r = rig([0, 20, 40], [0, 1, 0]);
    r.f.engage();
    const head = new THREE.Vector3(0, 1, 0);
    const d0 = r.camera.position.distanceTo(r.controls.target);
    step(r, head);
    expect(d0 - r.camera.position.distanceTo(r.controls.target)).toBeLessThan(0.06 * (d0 - 8)); // an eased glide, a few percent a frame
    for (let i = 0; i < 240; i++) step(r, head);
    expect(r.camera.position.distanceTo(r.controls.target)).toBeCloseTo(8, 1);
    expect(r.controls.maxDistance).toBe(30);
  });

  test("a wall between pulls the camera in at once; once clear it eases back out to the user's distance", () => {
    const r = rig([0, 1, 8], [0, 1, 0]);
    r.f.engage();
    const head = new THREE.Vector3(0, 1, 0);
    for (let i = 0; i < 60; i++) step(r, head);
    expect(r.f.dist).toBeCloseTo(8, 6);
    step(r, head, true, () => 3);
    expect(r.camera.position.distanceTo(head)).toBeCloseTo(2.75, 6);
    expect(r.f.dist).toBeCloseTo(8, 6); // the user's zoom is kept
    step(r, head);
    const back = r.camera.position.distanceTo(head);
    expect(back).toBeGreaterThan(2.75);
    expect(back).toBeLessThan(8);
    for (let i = 0; i < 120; i++) step(r, head);
    expect(r.camera.position.distanceTo(head)).toBeCloseTo(8, 3);
  });

  test("a wheel turn between frames (applied at the event) is kept, even while a wall pulls the camera in", () => {
    const r = rig([0, 1, 8], [0, 1, 0]);
    r.f.engage();
    const head = new THREE.Vector3(0, 1, 0);
    for (let i = 0; i < 60; i++) step(r, head);
    r.camera.position.sub(head).multiplyScalar(0.5).add(head); // the wheel: 8 m to 4 m
    step(r, head);
    expect(r.f.dist).toBeCloseTo(4, 6);
    expect(r.camera.position.distanceTo(head)).toBeCloseTo(4, 6);
    step(r, head, true, () => 2); // pulled in to 1.75
    r.camera.position.sub(head).multiplyScalar(2).add(head); // the wheel out: x2 of what is shown
    step(r, head, true, () => 2);
    expect(r.f.dist).toBeCloseTo(8, 6);
  });

  test("a wheel turn out while pulled in stops at the farthest zoom", () => {
    const r = rig([0, 1, 20], [0, 1, 0]);
    r.f.engage();
    const head = new THREE.Vector3(0, 1, 0);
    step(r, head, true, () => 3);
    for (let i = 0; i < 5; i++) {
      const o = r.camera.position.clone().sub(head);
      r.camera.position.copy(head).addScaledVector(o, 2); // each wheel turn doubles what is shown
      step(r, head, true, () => 3);
      expect(r.f.dist).toBeLessThan(30 + 1e-9);
    }
    expect(r.f.dist).toBeCloseTo(30, 6);
  });

  test("pulled in closer than the nearest zoom, a drag between frames (OrbitControls clamps at the event) is no zoom", () => {
    const r = rig([0, 1, 8], [0, 1, 0]);
    r.f.engage();
    const head = new THREE.Vector3(0, 1, 0);
    for (let i = 0; i < 60; i++) step(r, head);
    step(r, head, true, () => 0.5); // a roof right over it: in to 0.6 m
    expect(r.camera.position.distanceTo(head)).toBeCloseTo(0.6, 6);
    // OrbitControls.update at a pointer event: the radius clamped into [minDistance, maxDistance]
    const off = r.camera.position.clone().sub(head), len = off.length();
    const c = Math.min(r.controls.maxDistance, Math.max(r.controls.minDistance, len));
    r.camera.position.copy(head).addScaledVector(off, c / len);
    for (let i = 0; i < 10; i++) step(r, head, true, () => 0.5);
    expect(r.f.dist).toBeCloseTo(8, 6);
    // and a wheel turn in, applied at the event within the controls' limit, still zooms
    const o2 = r.camera.position.clone().sub(head), l2 = o2.length();
    r.camera.position.copy(head).addScaledVector(o2, Math.max(r.controls.minDistance, 0.8 * l2) / l2);
    step(r, head, true, () => 0.5);
    expect(r.f.dist).toBeCloseTo(6.4, 6);
  });

  test("it never goes under the ground, and lifting it does not read as a zoom", () => {
    const r = rig([0, -2, 6], [0, 1, 0]);
    r.f.engage();
    for (let i = 0; i < 5; i++) step(r, new THREE.Vector3(0, 1, 0));
    expect(r.camera.position.y).toBeGreaterThanOrEqual(0.35 - 1e-9);
    const d = r.f.dist;
    for (let i = 0; i < 30; i++) step(r, new THREE.Vector3(0, 1, 0));
    expect(r.f.dist).toBeLessThan(d * 1.2);
  });

  test("it takes the controls while following (both buttons turn, no pan) and gives them back exactly", () => {
    const r = rig([0, 1, 8], [0, 1, 0]);
    r.f.engage();
    step(r, new THREE.Vector3(0, 1, 0));
    expect(r.controls.enablePan).toBe(false);
    expect(r.controls.mouseButtons.RIGHT).toBe(THREE.MOUSE.ROTATE);
    expect(r.controls.touches.TWO).toBe(THREE.TOUCH.DOLLY_ROTATE);
    expect(r.controls.minPolarAngle).toBe(LIM.minPolar);
    step(r, new THREE.Vector3(0, 1, 0), true, () => 3); // pulled in when the view is handed back
    r.f.release();
    expect(r.f.on).toBe(false);
    expect(r.controls.enablePan).toBe(true);
    expect(r.controls.mouseButtons.RIGHT).toBe(THREE.MOUSE.PAN);
    expect(r.controls.touches.TWO).toBe(THREE.TOUCH.DOLLY_PAN);
    expect([r.controls.minDistance, r.controls.maxDistance, r.controls.dampingFactor]).toEqual([3, 140, 0.08]);
    expect(r.camera.position.distanceTo(r.controls.target)).toBeCloseTo(8, 6); // the view the user chose, not the pulled one
  });

  test("seated or framed (an inactive frame) it hands the controls back and takes them again on its feet", () => {
    const r = rig([0, 1, 8], [0, 1, 0]);
    r.f.engage();
    const head = new THREE.Vector3(0, 1, 0);
    step(r, head);
    step(r, head, false);
    expect(r.controls.enablePan).toBe(true);
    expect(r.f.on).toBe(true);
    step(r, head);
    expect(r.controls.enablePan).toBe(false);
  });
});
