// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_follow_cam.ts - P-WORLDS.KG15 (ADR-0720): the Knowledge World's camera while the avatar is on
// its feet, in the manner of the classic third-person camera players know from Roblox:
// - The view turns around the avatar's head and nowhere else: either mouse button dragged turns it (a click without a
//   drag still walks or picks), the wheel zooms between `min` and `max`, one finger turns and two fingers pinch and
//   turn. There is no pan: the avatar is always the middle of the view.
// - The camera does not turn with the avatar; walking keys move it relative to the camera (the scene's job), so the
//   user aims with the mouse and walks with the keys.
// - What stands between the head and the camera (a wall, a trunk) pulls the camera in at once, in front of it; the
//   camera eases back out to the user's distance once the way is clear. It never goes under the ground.
// - Engaging it eases the view's middle onto the head over ENGAGE_S (a camera far off glides in, no jump), then holds
//   it there exactly, so walking never drags the view behind the avatar.
// The scene engages it when the avatar starts walking (or stands up, or comes through the door) and releases it for
// any scripted view (a flight to a leaf, a station, the fire, the harmonica's close-up, a climb). While released the
// controls are the scene's free orbit again, exactly as they were. Allocation-free per frame.

import * as THREE from "three";

/** The part of OrbitControls this camera drives (structural, so tests can pass a plain object). */
export interface FollowControls {
  target: THREE.Vector3;
  enablePan: boolean;
  dampingFactor: number;
  minDistance: number;
  maxDistance: number;
  minPolarAngle: number;
  maxPolarAngle: number;
  mouseButtons: { LEFT?: THREE.MOUSE | null; MIDDLE?: THREE.MOUSE | null; RIGHT?: THREE.MOUSE | null };
  touches: { ONE?: THREE.TOUCH | null; TWO?: THREE.TOUCH | null };
}

/** Zoom and tilt for the place the avatar is in (polar angles from straight down: 0 above, pi/2 level), and the
 *  distance a camera coming from a wider view (farther than 1.5 times it) settles to. */
export interface FollowLimits { min: number; max: number; start: number; minPolar: number; maxPolar: number }

/** The distance (m) from `from` along the unit `dir` to the first thing in the way, Infinity when clear to `far`. */
export type FollowBlock = (from: THREE.Vector3, dir: THREE.Vector3, far: number) => number;

export interface FollowCam {
  /** Following (engaged); it acts only on frames the scene calls it active. */
  readonly on: boolean;
  /** The distance the user zoomed to, and the one shown (shorter while something is in the way). */
  readonly dist: number;
  readonly shown: number;
  /** The avatar started walking (or stood up): follow from now on. */
  engage(): void;
  /** A scripted view takes the camera: hand the controls back as they were. */
  release(): void;
  /** Before controls.update(), on a frame the avatar is on its feet with no flight running: the view's middle onto
   *  `head`, the camera moved with it and put back at the user's distance (undoing last frame's pull-in); the
   *  controls set for following. With `active` false the controls are handed back (when they were taken). */
  before(dt: number, head: THREE.Vector3, limits: FollowLimits, active: boolean, motion: boolean): void;
  /** After controls.update() on an active frame: the user's zoom read back, then the camera pulled in front of what
   *  blocks the view and kept `lift` above `floor(x, z)`. */
  after(dt: number, block: FollowBlock, floor: (x: number, z: number) => number, motion: boolean): void;
}

/** The view's middle glides onto the head over this long when following starts. */
export const ENGAGE_S = 0.6;
/** The camera stays this far in front of what blocks the view, this close to the head at most, this high over the ground. */
const PAD = 0.25, NEAR = 0.6, LIFT = 0.35;

export function createFollowCam(camera: THREE.Camera, controls: FollowControls): FollowCam {
  let on = false, taken = false, ease = 1, dist = 0, shown = 0;
  /** Just engaged (the first active frame decides `settle`); engaged from a wide view: the distance settles to
   *  limits.start (until the user zooms). */
  let fresh = false, settle = false;
  // the controls' own settings while free, put back on release
  const saved = {
    enablePan: true, dampingFactor: 0.08, minDistance: 0, maxDistance: Infinity, minPolarAngle: 0, maxPolarAngle: Math.PI,
    LEFT: null as THREE.MOUSE | null | undefined, MIDDLE: null as THREE.MOUSE | null | undefined, RIGHT: null as THREE.MOUSE | null | undefined,
    ONE: null as THREE.TOUCH | null | undefined, TWO: null as THREE.TOUCH | null | undefined,
  };
  const off = new THREE.Vector3(), dir = new THREE.Vector3();

  function take(): void {
    if (taken) return;
    taken = true;
    saved.enablePan = controls.enablePan; saved.dampingFactor = controls.dampingFactor;
    saved.minDistance = controls.minDistance; saved.maxDistance = controls.maxDistance;
    saved.minPolarAngle = controls.minPolarAngle; saved.maxPolarAngle = controls.maxPolarAngle;
    saved.LEFT = controls.mouseButtons.LEFT; saved.MIDDLE = controls.mouseButtons.MIDDLE; saved.RIGHT = controls.mouseButtons.RIGHT;
    saved.ONE = controls.touches.ONE; saved.TWO = controls.touches.TWO;
    controls.enablePan = false;
    controls.dampingFactor = 0.3; // turns stop where the mouse stops, with no drift
    controls.mouseButtons.LEFT = THREE.MOUSE.ROTATE;
    controls.mouseButtons.MIDDLE = THREE.MOUSE.DOLLY;
    controls.mouseButtons.RIGHT = THREE.MOUSE.ROTATE;
    controls.touches.ONE = THREE.TOUCH.ROTATE;
    controls.touches.TWO = THREE.TOUCH.DOLLY_ROTATE;
    dist = shown = camera.position.distanceTo(controls.target);
  }

  function give(): void {
    if (!taken) return;
    taken = false;
    // the camera at the user's distance (not pulled in), so the free orbit starts from the view they chose
    if (shown < dist - 1e-6) {
      off.subVectors(camera.position, controls.target).normalize();
      camera.position.copy(controls.target).addScaledVector(off, dist);
    }
    controls.enablePan = saved.enablePan; controls.dampingFactor = saved.dampingFactor;
    controls.minDistance = saved.minDistance; controls.maxDistance = saved.maxDistance;
    controls.minPolarAngle = saved.minPolarAngle; controls.maxPolarAngle = saved.maxPolarAngle;
    controls.mouseButtons.LEFT = saved.LEFT; controls.mouseButtons.MIDDLE = saved.MIDDLE; controls.mouseButtons.RIGHT = saved.RIGHT;
    controls.touches.ONE = saved.ONE; controls.touches.TWO = saved.TWO;
  }

  return {
    get on() { return on; },
    get dist() { return dist; },
    get shown() { return shown; },
    engage() {
      if (on) return;
      on = true;
      ease = 0;
      fresh = true;
    },
    release() {
      on = false;
      give();
    },
    before(dt, head, limits, active, motion) {
      if (!on || !active) { give(); return; }
      take();
      // the middle of the view onto the head (eased while engaging), the camera with it
      if (ease < 1) ease = motion ? Math.min(1, ease + dt / ENGAGE_S) : 1;
      const k = ease < 1 ? Math.min(1, dt * 6) : 1;
      const dx = (head.x - controls.target.x) * k, dy = (head.y - controls.target.y) * k, dz = (head.z - controls.target.z) * k;
      controls.target.x += dx; controls.target.y += dy; controls.target.z += dz;
      camera.position.x += dx; camera.position.y += dy; camera.position.z += dz;
      // the user's distance: a wheel turn since the last frame (OrbitControls applies it at the event) scales it, held
      // to the limits; a camera that came from a wider view glides in to limits.start; the pull-in undone
      off.subVectors(camera.position, controls.target);
      const len = off.length();
      if (shown > 1e-6 && Math.abs(len - shown) > 1e-6) { dist *= len / shown; settle = false; }
      if (fresh) { fresh = false; settle = dist > 1.5 * limits.start; }
      if (settle) {
        dist += (limits.start - dist) * (motion ? Math.min(1, dt * 3) : 1);
        if (Math.abs(dist - limits.start) < 0.05) settle = false;
      } else dist = Math.min(limits.max, Math.max(limits.min, dist));
      if (len > 1e-6) camera.position.copy(controls.target).addScaledVector(off, dist / len);
      controls.minDistance = Math.min(limits.min, dist);
      controls.maxDistance = Math.max(limits.max, dist);
      controls.minPolarAngle = limits.minPolar;
      controls.maxPolarAngle = limits.maxPolar;
    },
    after(dt, block, floor, motion) {
      if (!on || !taken) return;
      off.subVectors(camera.position, controls.target);
      dist = off.length();
      if (dist < 1e-6) return;
      dir.copy(off).divideScalar(dist);
      // in at once to what is in the way, back out eased
      const hit = block(controls.target, dir, dist);
      const clear = Number.isFinite(hit) ? Math.max(NEAR, hit - PAD) : dist;
      shown = clear < shown || !motion ? clear : shown + (clear - shown) * Math.min(1, dt * 5);
      if (shown > clear) shown = clear;
      // OrbitControls updates at a drag or wheel event too: its distance limits must neither move a pulled-in camera
      // (that would read as a zoom next frame) nor stop a wheel turn there from zooming in
      if (controls.minDistance > 0.5 * shown) controls.minDistance = 0.5 * shown;
      camera.position.copy(controls.target).addScaledVector(dir, shown);
      const fy = floor(camera.position.x, camera.position.z) + LIFT;
      if (camera.position.y < fy) {
        camera.position.y = fy;
        shown = camera.position.distanceTo(controls.target); // what was placed, so the next frame sees no zoom in it
      }
    },
  };
}
