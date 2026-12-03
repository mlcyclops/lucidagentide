// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_animals.ts - P-WORLDS.KG16 (ADR-0721): the game of the woods behind the cabin, one cute toon
// model per animal in the gators' finish (the kit's toon ramp on vertex colors, ink hulls): a white-tailed deer (tan
// coat, white belly, throat and rump, antlers on bucks), a wild turkey (barred bronze, a fan tail that spreads when it
// is alert, a red wattle under a bluish head), a cottontail (brown-grey, long ears, a white cotton tail), a wild boar
// (dark bristly coat, a crest, small tusks, a snout) and the island's jungle fowl rooster (red and gold, a green
// arching tail, a red comb). Each is built to its GAME_BODY (length, height, the capsule at cy and the head sphere)
// so what the hunter sees is what the hit test hits, facing +Z with its feet at y 0.
//
// The rig is plain Object3D pivots (neck and head, ears, tail, upper and lower legs) posed procedurally from the
// AnimalView every frame: the gait phase advances by ground distance over the stride so the feet do not slide (a walk
// and a gallop for the deer and the boar, a hop for the rabbit, a head-bobbing strut for the birds) and the lowest foot
// is kept on the ground; graze lowers the head to nibble and looks up now and then, alert freezes with the head, ears
// and tail up (the turkey fans), flee runs flat out (the deer flags its white tail), down eases onto its side with the
// eyes closed and gone shrinks it away in a soft sparkle. No blood, ever. pose() allocates nothing.

import * as THREE from "three";
import { GAME_BODY, type AnimalView, type GameBody, type GameSpecies } from "./kgw_camp_types.ts";
import type { FishStyle } from "./kgw_fishing_model.ts";
import { DOWN_S, GONE_S } from "./kgw_hunt_model.ts";
import type { PerfTier } from "./perf_tier.ts";
import type { WorldKit } from "./viz_world_api.ts";

export interface KgwAnimal {
  readonly group: THREE.Group;
  /** Place and pose the model from the hunt's view of the animal (`t` the clock, `dt` the step, `motion` false for
   *  reduced motion: no idle life or twinkle, the gait still runs). Sets x, z, yaw and scale on `group`, never y. */
  pose(a: AnimalView, t: number, dt: number, motion: boolean): void;
  dispose(): void;
  /** Triangles the model draws, the ink hulls (which redraw the same geometry) not counted. */
  readonly tris: number;
}

export interface KgwAnimalOptions { tier: PerfTier; style: FishStyle; seed: number }

/** Triangles per animal (ink hulls aside), by tier. */
export const ANIMAL_TRI_BUDGET: Readonly<Record<PerfTier, number>> = Object.freeze({
  minimal: 700, reduced: 700, full: 1800, ultra: 1800, cinematic: 1800,
});

// ------------------------------------------------------------------------------------------------ detail per tier

type Seg = readonly [number, number];

interface Detail {
  /** Sphere segments (width, height) for the torso, the head, small parts, tiny parts and dots. */
  readonly big: Seg; readonly mid: Seg; readonly small: Seg; readonly tiny: Seg; readonly dot: Seg;
  /** Radial segments for limbs and for sticks (antlers, toes, tusks, beaks). */
  readonly rad: number; readonly stick: number;
  /** Eye glints, shoulder and thigh blobs, hooves, nostrils, a beard and the finer extras. */
  readonly fine: boolean;
  readonly sparks: number; readonly fan: number; readonly crest: number; readonly feathers: number;
  readonly tube: number; readonly tubeRad: number;
}

const FULL: Detail = {
  big: [14, 10], mid: [10, 7], small: [8, 5], tiny: [6, 4], dot: [5, 3], rad: 7, stick: 5, fine: true,
  sparks: 8, fan: 16, crest: 9, feathers: 5, tube: 8, tubeRad: 4,
};
const LOW: Detail = {
  big: [8, 6], mid: [6, 5], small: [5, 4], tiny: [4, 3], dot: [4, 3], rad: 5, stick: 3, fine: false,
  sparks: 4, fan: 8, crest: 5, feathers: 3, tube: 5, tubeRad: 3,
};

// ------------------------------------------------------------------------------------------------ motion per species

type Kind = "quad" | "hop" | "bird";

// Mood rows of the pose tables.
const M_REST = 0, M_GRAZE = 1, M_ALERT = 2, M_FLEE = 3, M_WALK = 4, M_DOWN = 5;

interface Tune {
  readonly kind: Kind;
  /** Meters per gait cycle walking and running, and the stance share of a cycle (for the rabbit: the airborne share). */
  readonly strideW: number; readonly strideR: number; readonly dutyW: number; readonly dutyR: number;
  /** Ground speeds (m/s) between which the gait turns from walk to run (gallop, sprint). */
  readonly runLo: number; readonly runHi: number;
  /** Knee fold at the top of a swing, walking and running (the rabbit: leg reach in a hop); +1 folds back, -1 forward. */
  readonly kneeW: number; readonly kneeR: number; readonly kneeSign: number;
  /** Standing hip and knee angles (the birds stand on folded legs). */
  readonly restHip: number; readonly restKnee: number;
  /** Suspension at full run (m) and the rabbit's walking hop height. */
  readonly lift: number; readonly hop: number;
  /** Targets by mood (rest, graze, alert, flee, walk, down): neck pitch, head pitch below level (absolute), ear pitch
   *  and tail pitch. */
  readonly neck: readonly number[]; readonly head: readonly number[];
  readonly ear: readonly number[]; readonly tail: readonly number[];
  /** Neck stretch while grazing, and the neck's droop toward the ground lying down. */
  readonly stretch: number; readonly droop: number;
  /** Nibble (or peck) size, the birds peck, the strut's head thrust (m), breathing and tail swish. */
  readonly nib: number; readonly peck: boolean; readonly bob: number; readonly breathe: number; readonly swish: number;
  /** Relaxed leg angles lying down. */
  readonly relaxF: number; readonly relaxH: number; readonly relaxKnee: number;
}

const NO_EARS = [0, 0, 0, 0, 0, 0];

const TUNE: Readonly<Record<GameSpecies, Tune>> = {
  deer: {
    kind: "quad", strideW: 1.1, strideR: 3.0, dutyW: 0.65, dutyR: 0.38, runLo: 2.2, runHi: 2.8,
    kneeW: 0.7, kneeR: 1.3, kneeSign: 1, restHip: 0, restKnee: 0, lift: 0.1, hop: 0,
    neck: [0.64, 2.5, 0.35, 1.1, 0.85, 1.45], head: [0.35, 1.7, 0.2, 0.55, 0.45, 0.2],
    ear: [0.1, -0.1, 0.35, -0.6, 0.05, -0.5], tail: [0.2, 0.2, 1.1, 2.5, 0.3, 0.2],
    stretch: 1.4, droop: 0.2, nib: 0.07, peck: false, bob: 0, breathe: 0.015, swish: 0.3,
    relaxF: -0.5, relaxH: 0.5, relaxKnee: 0.6,
  },
  boar: {
    kind: "quad", strideW: 0.55, strideR: 1.8, dutyW: 0.65, dutyR: 0.38, runLo: 2.2, runHi: 2.8,
    kneeW: 0.8, kneeR: 1.2, kneeSign: 1, restHip: 0, restKnee: 0, lift: 0.06, hop: 0,
    neck: [1.4, 2.2, 1.25, 1.55, 1.45, 1.6], head: [0.15, 1.2, -0.05, 0.35, 0.3, 0.3],
    ear: [0.35, 0.45, 0.1, -0.4, 0.3, 0.5], tail: [0.35, 0.35, 0.9, 2.2, 0.5, 0.2],
    stretch: 1, droop: 0.3, nib: 0.1, peck: false, bob: 0, breathe: 0.02, swish: 0.5,
    relaxF: -0.5, relaxH: 0.5, relaxKnee: 0.5,
  },
  rabbit: {
    kind: "hop", strideW: 0.3, strideR: 1.2, dutyW: 0.45, dutyR: 0.6, runLo: 1.2, runHi: 3.0,
    kneeW: 0.35, kneeR: 0.9, kneeSign: 1, restHip: 0, restKnee: 0, lift: 0.14, hop: 0.035,
    neck: [0.7, 1.8, 0.35, 1.2, 0.9, 1.4], head: [0.2, 0.9, 0, 0.4, 0.3, 0.4],
    ear: [-0.35, -0.6, 0.15, -1.0, -0.45, -0.9], tail: [0.3, 0.3, 0.8, 1.0, 0.5, 0.2],
    stretch: 1, droop: 0.3, nib: 0.06, peck: false, bob: 0, breathe: 0.03, swish: 0,
    relaxF: -0.5, relaxH: 0.6, relaxKnee: 0,
  },
  turkey: {
    kind: "bird", strideW: 0.5, strideR: 1.3, dutyW: 0.6, dutyR: 0.4, runLo: 1.2, runHi: 3.0,
    kneeW: 0.6, kneeR: 1.0, kneeSign: -1, restHip: 0.4, restKnee: -0.8, lift: 0.05, hop: 0,
    neck: [0.055, 2.35, 0, 0.7, 0.3, 1.5], head: [0.1, 1.5, -0.05, 0.4, 0.15, 0.3],
    ear: NO_EARS, tail: NO_EARS,
    stretch: 1.3, droop: 0.3, nib: 0.25, peck: true, bob: 0.035, breathe: 0.02, swish: 0,
    relaxF: 1.0, relaxH: 1.0, relaxKnee: -1.6,
  },
  fowl: {
    kind: "bird", strideW: 0.34, strideR: 0.9, dutyW: 0.6, dutyR: 0.4, runLo: 1.0, runHi: 2.6,
    kneeW: 0.6, kneeR: 1.0, kneeSign: -1, restHip: 0.4, restKnee: -0.8, lift: 0.04, hop: 0,
    neck: [0.27, 2.35, 0.15, 0.8, 0.4, 1.5], head: [0.05, 1.5, -0.05, 0.4, 0.1, 0.3],
    ear: NO_EARS, tail: [0, 0, 0.15, -0.25, 0.05, -0.1],
    stretch: 1.35, droop: 0.3, nib: 0.25, peck: true, bob: 0.025, breathe: 0.02, swish: 0,
    relaxF: 1.0, relaxH: 1.0, relaxKnee: -1.6,
  },
};

/** Seconds to ease onto its side when downed. */
const LIE_S = 0.6;
/** The sparkle starts this long before "down" ends and runs through "gone". */
const SPARK_LEAD = 0.5;
/** How far it rises (share of its height) as it fades on "gone". */
const RISE = 0.12;
/** Leg droop toward the ground lying down (rad). */
const LEG_DROOP = 0.15;
/** Seconds of each look-up while grazing. */
const LOOK_S = 1.3;
/** The turkey's fan: folded back and down, and spread upright. */
const FAN_FOLD = -1.85, FAN_UP = -0.25;

const TAU = Math.PI * 2;
const SIDES = [1, -1] as const;

const clamp01 = (x: number): number => (x < 0 ? 0 : x > 1 ? 1 : x);
const lerp = (a: number, b: number, t: number): number => a + (b - a) * t;
const frac = (x: number): number => x - Math.floor(x);
const smooth = (a: number, b: number, x: number): number => {
  const u = clamp01((x - a) / (b - a));
  return u * u * (3 - 2 * u);
};
/** A brief positive blip once per 2 pi of x, narrower as n grows. */
const pulse = (x: number, n: number): number => {
  const s = Math.sin(x);
  return s > 0 ? Math.pow(s, n) : 0;
};
/** A leg's forward reach (-1..1) at cycle position p: a steady sweep back in stance, an eased return in swing. */
function reach(p: number, duty: number): number {
  if (p < duty) return 1 - (2 * p) / duty;
  const s = (p - duty) / (1 - duty);
  return -1 + 2 * s * s * (3 - 2 * s);
}
/** How far a leg folds (0..1) at cycle position p: only in swing. */
const raise = (p: number, duty: number): number => (p < duty ? 0 : Math.sin((Math.PI * (p - duty)) / (1 - duty)));

// ------------------------------------------------------------------------------------------------ geometry helpers

const _v = new THREE.Vector3();
const _q = new THREE.Quaternion();
const _up = new THREE.Vector3(0, 1, 0);

/** An ellipsoid()'s radius factor at vz (-1 back .. 1 front); floored so a full taper never collapses the normals. */
const taper = (vz: number, f: number, b: number): number => Math.max(0.12, vz >= 0 ? 1 - f * vz : 1 + b * vz);

/** A unit sphere stretched to an ellipsoid (long axis Z), optionally tapering toward its front or back, with the
 *  analytic normals (as kgw_gators.ts). */
function ellipsoid(rx: number, ry: number, rz: number, seg: Seg, tf = 0, tb = 0): THREE.BufferGeometry {
  const g = new THREE.SphereGeometry(1, seg[0], seg[1]);
  const p = g.getAttribute("position") as THREE.BufferAttribute;
  const n = g.getAttribute("normal") as THREE.BufferAttribute;
  for (let i = 0; i < p.count; i++) {
    const vx = p.getX(i), vy = p.getY(i), vz = p.getZ(i);
    const k = taper(vz, tf, tb);
    p.setXYZ(i, vx * rx * k, vy * ry * k, vz * rz);
    _v.set(vx / (rx * k), vy / (ry * k), vz / rz).normalize();
    n.setXYZ(i, _v.x, _v.y, _v.z);
  }
  return g;
}

/** The top of an ellipsoid() centered at the origin, on its midline at z. */
function topY(z: number, ry: number, rz: number, tf: number, tb: number): number {
  const vz = z / rz;
  if (vz <= -1 || vz >= 1) return 0;
  return Math.sqrt(1 - vz * vz) * ry * taper(vz, tf, tb);
}

/** A closed limb hanging from the origin down to -len. */
const limb = (rt: number, rb: number, len: number, rad: number): THREE.BufferGeometry =>
  new THREE.CylinderGeometry(rt, rb, len, rad, 1).translate(0, -len / 2, 0);

/** A tapered rod from a (radius r0) to b (radius r1; 0 makes a cone). */
function stick(ax: number, ay: number, az: number, bx: number, by: number, bz: number, r0: number, r1: number, rad: number): THREE.BufferGeometry {
  _v.set(bx - ax, by - ay, bz - az);
  const len = _v.length();
  const g = new THREE.CylinderGeometry(r1, r0, len, rad, 1).translate(0, len / 2, 0);
  _q.setFromUnitVectors(_up, _v.normalize());
  return g.applyQuaternion(_q).translate(ax, ay, az);
}

type Painter = (x: number, y: number, z: number, nx: number, ny: number, nz: number) => THREE.Color;

/** Vertex colors from position and normal. */
function paintFn(g: THREE.BufferGeometry, f: Painter): THREE.BufferGeometry {
  const p = g.getAttribute("position"), n = g.getAttribute("normal");
  const a = new Float32Array(p.count * 3);
  for (let i = 0; i < p.count; i++) {
    const c = f(p.getX(i), p.getY(i), p.getZ(i), n.getX(i), n.getY(i), n.getZ(i));
    a[i * 3] = c.r; a[i * 3 + 1] = c.g; a[i * 3 + 2] = c.b;
  }
  g.setAttribute("color", new THREE.BufferAttribute(a, 3));
  return g;
}

/** Vertex colors by facing: the back, the flank and the underside. */
const paint = (g: THREE.BufferGeometry, top: THREE.Color, side: THREE.Color, under: THREE.Color, hi = 0.15, lo = -0.5): THREE.BufferGeometry =>
  paintFn(g, (_x, _y, _z, _nx, ny) => (ny > hi ? top : ny > lo ? side : under));

const fill = (g: THREE.BufferGeometry, c: THREE.Color): THREE.BufferGeometry => paintFn(g, () => c);

/** Speckle the vertex colors (a bristly or feathery coat). */
function speckle(g: THREE.BufferGeometry, rnd: () => number, amt: number): THREE.BufferGeometry {
  const c = g.getAttribute("color") as THREE.BufferAttribute;
  for (let i = 0; i < c.count; i++) {
    const k = 1 - amt + 2 * amt * rnd();
    c.setXYZ(i, c.getX(i) * k, c.getY(i) * k, c.getZ(i) * k);
  }
  return g;
}

const col = (hex: number, k = 1): THREE.Color => new THREE.Color(hex).multiplyScalar(k);

/** The turkey's fan: a scalloped half disk in the XY plane spreading up from the origin, two-sided, banded from the
 *  bronze base through a dark bar to pale tips. `cols`: the center and four rings out. */
function fanGeo(R: number, n: number, cols: readonly THREE.Color[]): THREE.BufferGeometry {
  const rings = [0.45, 0.8, 0.86, 1];
  const spread = 1.45;
  const pos: number[] = [], nor: number[] = [], rgb: number[] = [], idx: number[] = [];
  for (const face of SIDES) {
    const base = pos.length / 3;
    const z = face * 0.004;
    const c0 = cols[0]!;
    pos.push(0, 0, z); nor.push(0, 0, face); rgb.push(c0.r, c0.g, c0.b);
    for (let k = 0; k < rings.length; k++) {
      const c = cols[k + 1]!;
      for (let i = 0; i <= n; i++) {
        const a = -spread + (2 * spread * i) / n;
        const r = R * rings[k]! * (k === rings.length - 1 && i % 2 === 0 ? 0.92 : 1);
        pos.push(Math.sin(a) * r, Math.cos(a) * r, z); nor.push(0, 0, face); rgb.push(c.r, c.g, c.b);
      }
    }
    const at = (k: number, i: number): number => base + 1 + k * (n + 1) + i;
    for (let i = 0; i < n; i++) {
      if (face > 0) idx.push(base, at(0, i + 1), at(0, i));
      else idx.push(base, at(0, i), at(0, i + 1));
      for (let k = 0; k < rings.length - 1; k++) {
        const a = at(k, i), b = at(k, i + 1), c = at(k + 1, i), d = at(k + 1, i + 1);
        if (face > 0) idx.push(a, b, c, b, d, c);
        else idx.push(a, c, b, b, c, d);
      }
    }
  }
  const g = new THREE.BufferGeometry();
  g.setAttribute("position", new THREE.Float32BufferAttribute(pos, 3));
  g.setAttribute("normal", new THREE.Float32BufferAttribute(nor, 3));
  g.setAttribute("color", new THREE.Float32BufferAttribute(rgb, 3));
  g.setIndex(idx);
  return g;
}

// ------------------------------------------------------------------------------------------------ the rig

interface Leg {
  readonly hip: THREE.Object3D;
  readonly knee: THREE.Object3D | null;
  readonly l1: number; readonly l2: number;
  readonly front: boolean;
  /** Cycle offsets walking and running, and the hip swing amplitudes that match the stride. */
  readonly ow: number; readonly or: number; readonly aw: number; readonly ar: number;
}

interface Rig {
  readonly torso: THREE.Mesh;
  readonly neck: THREE.Object3D;
  readonly neckMesh: THREE.Object3D | null;
  readonly neckLen: number;
  readonly head: THREE.Object3D;
  readonly eyes: THREE.Object3D;
  readonly ears: readonly THREE.Object3D[];
  readonly earSplay: readonly number[];
  readonly tail: THREE.Object3D | null;
  /** The deer's tail grows a little as it flags. */
  readonly flag: boolean;
  readonly fan: THREE.Object3D | null;
  readonly legs: readonly Leg[];
  /** The body center's height lying on its side. */
  readonly lieH: number;
}

interface Ctx {
  readonly D: Detail;
  readonly T: Tune;
  readonly rnd: () => number;
  readonly style: FishStyle;
  readonly buck: boolean;
  /** One mesh of the merged parts (vertex-colored toon), an ink hull when `ink` > 0. */
  mesh(parent: THREE.Object3D, parts: THREE.BufferGeometry[], ink: number, x?: number, y?: number, z?: number): THREE.Mesh;
}

function node(parent: THREE.Object3D, x: number, y: number, z: number): THREE.Object3D {
  const o = new THREE.Object3D();
  o.position.set(x, y, z);
  parent.add(o);
  return o;
}

/** A jointed leg whose foot rests on the ground when straight: hip at height l1 + l2, knee l1 below it. */
function addLeg(c: Ctx, rig: THREE.Object3D, x: number, z: number, l1: number, l2: number, front: boolean, ow: number, or: number,
  upper: THREE.BufferGeometry[], lower: THREE.BufferGeometry[], ink: number): Leg {
  const hip = node(rig, x, l1 + l2, z);
  c.mesh(hip, upper, ink);
  const knee = node(hip, 0, -l1, 0);
  c.mesh(knee, lower, ink);
  const L = l1 + l2;
  const amp = (duty: number, stride: number): number => Math.asin(Math.min(0.8, (duty * stride) / (2 * L)));
  return { hip, knee, l1, l2, front, ow, or, aw: amp(c.T.dutyW, c.T.strideW), ar: amp(c.T.dutyR, c.T.strideR) };
}

/** A pair of eyes (with glints on fine tiers) on a node that squashes them shut. */
function addEyes(c: Ctx, head: THREE.Object3D, y: number, z: number, ex: number, er: number): THREE.Object3D {
  const n = node(head, 0, y, z);
  const parts: THREE.BufferGeometry[] = [];
  for (const s of SIDES) {
    parts.push(fill(ellipsoid(er * 0.8, er, er, c.D.tiny).translate(s * ex, 0, 0), EYE));
    if (c.D.fine) parts.push(fill(ellipsoid(er * 0.32, er * 0.32, er * 0.32, c.D.dot).translate(s * (ex + er * 0.55), er * 0.4, er * 0.4), GLINT));
  }
  c.mesh(n, parts, 0);
  return n;
}

/** Quadruped leg phases: a lateral-sequence walk and a transverse gallop. */
const QUAD_PHASE = { frontL: [0.25, 0.6], frontR: [0.75, 0.5], hindL: [0, 0], hindR: [0.5, 0.1] } as const;

const EYE = col(0x15110e);
const GLINT = col(0xffffff);

function buildDeer(c: Ctx, rig: THREE.Object3D, B: GameBody): Rig {
  const { D } = c;
  const v = 0.94 + 0.12 * c.rnd();
  const coat = col(c.style === "ozarks" ? 0x9b7653 : 0xb27c46, v);
  const back = coat.clone().multiplyScalar(0.78);
  const cream = col(0xf4eddf);
  const light = coat.clone().lerp(cream, 0.25);
  const nose = col(0x1d1612);
  const hoof = col(0x342a23);
  const inner = col(0xe9cdbf);
  const antler = col(0xdccaa0);
  const ink = 0.012, inkS = 0.008;

  const torso = c.mesh(rig, [paintFn(ellipsoid(0.26, 0.29, 0.72, D.big, 0.12, 0.05), (_x, _y, z, _nx, ny) =>
    ny < -0.55 ? cream : z < -0.6 && ny < 0.6 ? cream : ny > 0.45 ? back : coat)], ink, 0, B.cy, 0);

  const neckLen = 0.55;
  const neck = node(rig, 0, 0.98, 0.45);
  const neckMesh = c.mesh(neck, [paintFn(new THREE.CylinderGeometry(0.085, 0.13, neckLen, D.rad, 1).translate(0, neckLen / 2, 0),
    (_x, _y, _z, _nx, _ny, nz) => (nz > 0.5 ? cream : coat))], ink);
  const head = node(neck, 0, neckLen, 0);
  const hp: THREE.BufferGeometry[] = [
    paint(ellipsoid(0.11, 0.12, 0.15, D.mid, 0.1, 0).translate(0, 0.01, 0), back, coat, light),
    paintFn(ellipsoid(0.07, 0.075, 0.13, D.small, 0.25, 0).translate(0, -0.045, 0.15), (_x, _y, _z, _nx, ny) => (ny < -0.3 ? cream : light)),
    fill(ellipsoid(0.042, 0.032, 0.03, D.tiny).translate(0, -0.03, 0.275), nose),
  ];
  if (c.buck) {
    for (const s of SIDES) {
      hp.push(fill(stick(s * 0.05, 0.1, -0.03, s * 0.15, 0.27, -0.02, 0.022, 0.016, D.stick), antler));
      hp.push(fill(stick(s * 0.15, 0.27, -0.02, s * 0.17, 0.4, 0.12, 0.016, 0.006, D.stick), antler));
      hp.push(fill(stick(s * 0.12, 0.22, -0.025, s * 0.1, 0.36, 0.01, 0.012, 0.004, D.stick), antler));
      if (D.fine) hp.push(fill(stick(s * 0.16, 0.33, 0.04, s * 0.12, 0.45, 0.06, 0.011, 0.004, D.stick), antler));
    }
  }
  c.mesh(head, hp, ink);
  const eyes = addEyes(c, head, 0.035, 0.06, 0.1, 0.03);

  const ears: THREE.Object3D[] = [], earSplay: number[] = [];
  for (const s of SIDES) {
    const e = node(head, s * 0.075, 0.09, -0.05);
    c.mesh(e, [paintFn(ellipsoid(0.055, 0.115, 0.022, D.small).translate(0, 0.1, 0), (_x, _y, _z, _nx, _ny, nz) => (nz > 0.3 ? inner : coat))], inkS);
    ears.push(e);
    earSplay.push(-s * 0.85);
  }

  const tail = node(rig, 0, 1.04, -0.69);
  c.mesh(tail, [paintFn(ellipsoid(0.06, 0.1, 0.035, D.small).translate(0, -0.09, -0.01), (_x, _y, _z, _nx, _ny, nz) => (nz > -0.1 ? cream : back))], inkS);

  const lower = (l2: number): THREE.BufferGeometry[] => D.fine
    ? [fill(limb(0.045, 0.034, l2 - 0.06, D.rad), coat), fill(limb(0.036, 0.046, 0.06, D.rad).translate(0, -(l2 - 0.06), 0), hoof)]
    : [fill(limb(0.045, 0.04, l2, D.rad), coat)];
  const legs: Leg[] = [];
  for (const s of SIDES) {
    const fu = [fill(limb(0.075, 0.05, 0.42, D.rad), coat)];
    if (D.fine) fu.push(paint(ellipsoid(0.075, 0.16, 0.11, D.small).translate(0, -0.06, 0), back, coat, light));
    const pf = s > 0 ? QUAD_PHASE.frontL : QUAD_PHASE.frontR;
    legs.push(addLeg(c, rig, s * 0.12, 0.42, 0.42, 0.44, true, pf[0], pf[1], fu, lower(0.44), inkS));
    const hu = [fill(limb(0.08, 0.055, 0.44, D.rad), coat)];
    if (D.fine) hu.push(paint(ellipsoid(0.09, 0.2, 0.14, D.small).translate(0, -0.06, 0), back, coat, light));
    const ph = s > 0 ? QUAD_PHASE.hindL : QUAD_PHASE.hindR;
    legs.push(addLeg(c, rig, s * 0.13, -0.44, 0.44, 0.44, false, ph[0], ph[1], hu, lower(0.44), inkS));
  }
  return { torso, neck, neckMesh, neckLen, head, eyes, ears, earSplay, tail, flag: true, fan: null, legs, lieH: 0.26 };
}

function buildBoar(c: Ctx, rig: THREE.Object3D, B: GameBody): Rig {
  const { D } = c;
  const v = 0.92 + 0.16 * c.rnd();
  const fur = col(c.style === "island" ? 0x5b3d2b : c.style === "ozarks" ? 0x3c2f28 : 0x4a3a2f, v);
  const back = fur.clone().multiplyScalar(0.7);
  const belly = fur.clone().lerp(col(0x8a7462), 0.35);
  const bristle = col(0x1e1713);
  const snout = col(0x9b766a);
  const tusk = col(0xf1e7cf);
  const dark = col(0x1b1411);
  const hoof = col(0x241b17);
  const inner = col(0x7a5a52);
  const ink = 0.012, inkS = 0.008;

  const rx = 0.26, ry = 0.3, rz = 0.64, tf = -0.12, tb = 0.3;
  const tp: THREE.BufferGeometry[] = [speckle(paint(ellipsoid(rx, ry, rz, D.big, tf, tb), back, fur, belly, 0.4, -0.5), c.rnd, 0.18)];
  for (let i = 0; i < D.crest; i++) {
    const z = 0.42 - (0.84 * i) / (D.crest - 1);
    const y = topY(z, ry, rz, tf, tb);
    tp.push(fill(stick(0, y - 0.03, z, 0, y + 0.075, z - 0.04, 0.028, 0, D.stick), bristle));
  }
  const torso = c.mesh(rig, tp, ink, 0, B.cy, 0);

  const neckLen = 0.14;
  const neck = node(rig, 0, 0.6, 0.42);
  const head = node(neck, 0, neckLen, 0);
  const hp: THREE.BufferGeometry[] = [
    speckle(paint(ellipsoid(0.17, 0.18, 0.26, D.mid, 0.45, 0.05).translate(0, -0.03, 0.12), back, fur, belly), c.rnd, 0.12),
    fill(new THREE.CylinderGeometry(0.075, 0.08, 0.05, D.rad, 1).rotateX(Math.PI / 2).translate(0, -0.08, 0.4), snout),
  ];
  for (const s of SIDES) {
    hp.push(fill(stick(s * 0.07, -0.11, 0.3, s * 0.105, -0.02, 0.35, 0.018, 0, D.stick), tusk));
    if (D.fine) hp.push(fill(ellipsoid(0.016, 0.02, 0.01, D.dot).translate(s * 0.03, -0.08, 0.425), dark));
  }
  c.mesh(head, hp, ink);
  const eyes = addEyes(c, head, 0.04, 0.2, 0.12, 0.022);

  const ears: THREE.Object3D[] = [], earSplay: number[] = [];
  for (const s of SIDES) {
    const e = node(head, s * 0.09, 0.1, 0);
    c.mesh(e, [paintFn(ellipsoid(0.05, 0.09, 0.02, D.small).translate(0, 0.08, 0), (_x, _y, _z, _nx, _ny, nz) => (nz > 0.3 ? inner : back))], inkS);
    ears.push(e);
    earSplay.push(-s * 0.55);
  }

  const tail = node(rig, 0, 0.6, -0.6);
  c.mesh(tail, [fill(limb(0.018, 0.012, 0.15, D.rad), fur), fill(ellipsoid(0.028, 0.05, 0.028, D.tiny).translate(0, -0.17, 0), dark)], inkS);

  const lower = (l2: number): THREE.BufferGeometry[] => D.fine
    ? [fill(limb(0.045, 0.035, l2 - 0.04, D.rad), back), fill(limb(0.034, 0.04, 0.04, D.rad).translate(0, -(l2 - 0.04), 0), hoof)]
    : [fill(limb(0.045, 0.038, l2, D.rad), back)];
  const legs: Leg[] = [];
  for (const s of SIDES) {
    const fu = [fill(limb(0.07, 0.05, 0.17, D.rad), fur)];
    if (D.fine) fu.push(paint(ellipsoid(0.08, 0.14, 0.11, D.small).translate(0, -0.02, 0), back, fur, belly));
    const pf = s > 0 ? QUAD_PHASE.frontL : QUAD_PHASE.frontR;
    legs.push(addLeg(c, rig, s * 0.13, 0.36, 0.17, 0.17, true, pf[0], pf[1], fu, lower(0.17), inkS));
    const hu = [fill(limb(0.075, 0.05, 0.18, D.rad), fur)];
    if (D.fine) hu.push(paint(ellipsoid(0.09, 0.15, 0.12, D.small).translate(0, -0.02, 0), back, fur, belly));
    const ph = s > 0 ? QUAD_PHASE.hindL : QUAD_PHASE.hindR;
    legs.push(addLeg(c, rig, s * 0.13, -0.36, 0.18, 0.18, false, ph[0], ph[1], hu, lower(0.18), inkS));
  }
  return { torso, neck, neckMesh: null, neckLen, head, eyes, ears, earSplay, tail, flag: false, fan: null, legs, lieH: 0.27 };
}

function buildRabbit(c: Ctx, rig: THREE.Object3D, B: GameBody): Rig {
  const { D } = c;
  const v = 0.94 + 0.12 * c.rnd();
  const fur = col(c.style === "ozarks" ? 0x8e8274 : c.style === "island" ? 0x9a8066 : 0x8a7663, v);
  const back = fur.clone().multiplyScalar(0.8);
  const belly = col(0xe7dfd2);
  const light = fur.clone().lerp(belly, 0.4);
  const inner = col(0xdba3a3);
  const nose = col(0xc98a8a);
  const white = col(0xf7f4ee);
  const ink = 0.005;

  const torso = c.mesh(rig, [paint(ellipsoid(0.1, 0.115, 0.17, D.big, 0.25, -0.05), back, fur, belly, 0.4, -0.45)], ink, 0, B.cy, -0.01);

  const neckLen = 0.09;
  const neck = node(rig, 0, 0.17, 0.12);
  const head = node(neck, 0, neckLen, 0);
  c.mesh(head, [
    paint(ellipsoid(0.065, 0.065, 0.08, D.mid), back, fur, belly),
    paint(ellipsoid(0.042, 0.036, 0.042, D.small).translate(0, -0.022, 0.058), light, light, belly),
    fill(ellipsoid(0.014, 0.011, 0.009, D.tiny).translate(0, -0.006, 0.098), nose),
  ], ink);
  const eyes = addEyes(c, head, 0.012, 0.022, 0.055, 0.016);

  const ears: THREE.Object3D[] = [], earSplay: number[] = [];
  for (const s of SIDES) {
    const e = node(head, s * 0.025, 0.045, -0.025);
    c.mesh(e, [paintFn(ellipsoid(0.024, 0.085, 0.012, D.small).translate(0, 0.08, 0), (_x, _y, _z, _nx, _ny, nz) => (nz > 0.3 ? inner : fur))], ink);
    ears.push(e);
    earSplay.push(-s * 0.18);
  }

  const tail = node(rig, 0, 0.16, -0.17);
  c.mesh(tail, [fill(ellipsoid(0.04, 0.04, 0.035, D.small).translate(0, 0, -0.02), white)], ink);

  // Hop legs: one pivot each (the hind haunch with its long foot, the slim front leg with its paw), feet at y 0.
  const legs: Leg[] = [];
  for (const s of SIDES) {
    const hind = node(rig, s * 0.065, 0.085, -0.08);
    c.mesh(hind, [
      paint(ellipsoid(0.045, 0.07, 0.085, D.small), back, fur, belly),
      paint(ellipsoid(0.028, 0.017, 0.07, D.small).translate(0, -0.068, 0.035), fur, fur, belly),
    ], ink);
    legs.push({ hip: hind, knee: null, l1: 0.085, l2: 0, front: false, ow: 0, or: 0, aw: 0, ar: 0 });
    const front = node(rig, s * 0.042, 0.1, 0.1);
    c.mesh(front, [fill(limb(0.017, 0.015, 0.085, D.rad), fur), fill(ellipsoid(0.02, 0.015, 0.025, D.tiny).translate(0, -0.085, 0.01), light)], ink);
    legs.push({ hip: front, knee: null, l1: 0.1, l2: 0, front: true, ow: 0, or: 0, aw: 0, ar: 0 });
  }
  return { torso, neck, neckMesh: null, neckLen, head, eyes, ears, earSplay, tail, flag: false, fan: null, legs, lieH: 0.1 };
}

/** Three forward toes at the foot of a bird's shank (length l2), laid flat for the standing fold. */
function toes(c: Ctx, l2: number, len: number, r: number, color: THREE.Color): THREE.BufferGeometry[] {
  const tilt = -(c.T.restHip + c.T.restKnee);
  const out: THREE.BufferGeometry[] = [];
  for (const [tx, tz] of [[-0.55, 0.85], [0, 1], [0.55, 0.85]] as const) {
    const dx = tx * len, dz = tz * len;
    out.push(fill(stick(0, -l2 + r, 0, dx, -l2 + r - dz * Math.sin(tilt), dz * Math.cos(tilt), r, r * 0.6, c.D.stick), color));
  }
  return out;
}

function buildTurkey(c: Ctx, rig: THREE.Object3D, B: GameBody): Rig {
  const { D } = c;
  const v = 0.94 + 0.12 * c.rnd();
  const bronze = col(0x6b4627, v);
  const dark = col(0x34210f, v);
  const sheen = col(0x5e5a2c, v);
  const wingW = col(c.style === "florida" ? 0xb8ab94 : 0xddd3bf);
  const wingD = col(0x3f2a18);
  const legC = col(0xc49d8a);
  const blue = col(0x9dbbe3);
  const red = col(0xc4322c);
  const skin = col(0xc75a5a);
  const beak = col(0xcdb98f);
  const ink = 0.008, inkS = 0.006;

  const tp: THREE.BufferGeometry[] = [paintFn(ellipsoid(0.2, 0.23, 0.34, D.big, 0.1, 0.1), (_x, y, z, _nx, ny, nz) =>
    ny < -0.6 ? dark : Math.sin(y * 60 + z * 18) > 0.35 ? dark : nz > 0.4 ? sheen : bronze)];
  for (const s of SIDES) {
    tp.push(paintFn(ellipsoid(0.045, 0.13, 0.22, D.small).rotateX(-0.12).translate(s * 0.17, 0.02, -0.04), (_x, _y, z) => (Math.sin(z * 45) > 0 ? wingW : wingD)));
  }
  if (D.fine) tp.push(fill(stick(0, 0.1, 0.3, 0, -0.06, 0.33, 0.014, 0.008, D.stick), dark));
  const torso = c.mesh(rig, tp, ink, 0, B.cy, -0.02);

  const neckLen = 0.36;
  const neck = node(rig, 0, 0.5, 0.22);
  const neckMesh = c.mesh(neck, [paintFn(new THREE.CylinderGeometry(0.04, 0.075, neckLen, D.rad, 2).translate(0, neckLen / 2, 0),
    (_x, y) => (y > 0.17 ? skin : bronze))], ink);
  const head = node(neck, 0, neckLen, 0);
  c.mesh(head, [
    paintFn(ellipsoid(0.055, 0.065, 0.075, D.mid), (_x, _y, _z, _nx, ny) => (ny > 0.25 ? blue : red)),
    fill(stick(0, -0.01, 0.06, 0, -0.025, 0.115, 0.02, 0, D.stick), beak),
    fill(stick(0, 0.04, 0.05, 0, -0.035, 0.1, 0.011, 0.007, D.stick), red),
    fill(ellipsoid(0.025, 0.05, 0.03, D.small).translate(0, -0.07, 0.035), red),
  ], inkS);
  const eyes = addEyes(c, head, 0.015, 0.03, 0.048, 0.012);

  const fan = node(rig, 0, 0.58, -0.3);
  c.mesh(fan, [fanGeo(0.42, D.fan, [col(0x4b2f1b, v), col(0x704726, v), col(0x2a1a0f), col(0xd9c49c), col(0xd9c49c)])], 0);

  const legs: Leg[] = [];
  for (const s of SIDES) {
    const up = [fill(limb(0.045, 0.032, 0.13, D.rad), dark)];
    if (D.fine) up.push(paint(ellipsoid(0.06, 0.09, 0.06, D.small).translate(0, -0.02, 0), bronze, bronze, dark));
    const lo = [fill(limb(0.016, 0.013, 0.17, D.rad), legC), ...toes(c, 0.17, 0.065, 0.011, legC)];
    const p = s > 0 ? 0 : 0.5;
    legs.push(addLeg(c, rig, s * 0.08, 0, 0.13, 0.17, false, p, p, up, lo, inkS));
  }
  return { torso, neck, neckMesh, neckLen, head, eyes, ears: [], earSplay: [], tail: null, flag: false, fan, legs, lieH: 0.2 };
}

function buildFowl(c: Ctx, rig: THREE.Object3D, B: GameBody): Rig {
  const { D } = c;
  const v = 0.94 + 0.12 * c.rnd();
  const hackle = col(0xe39a32, v);
  const saddle = col(0xd2702a, v);
  const red = col(0x9a2c1b, v);
  const redDark = col(0x7a2416, v);
  const breast = col(0x1b2620);
  const bar = col(0x1f5a5c);
  const comb = col(0xd62b22);
  const legC = col(0x7d8a84);
  const beak = col(0xd5bd7c);
  const tailG = [col(0x1d6b47), col(0x123f2c)];
  const ink = 0.006, inkS = 0.004;

  const tp: THREE.BufferGeometry[] = [paintFn(ellipsoid(0.12, 0.14, 0.22, D.big, 0.05, 0.15), (_x, _y, z, _nx, ny, nz) =>
    ny < -0.35 || (nz > 0.55 && ny < 0.3) ? breast : ny > 0.45 ? (z < -0.05 ? saddle : red) : red)];
  for (const s of SIDES) {
    tp.push(paintFn(ellipsoid(0.035, 0.08, 0.13, D.small).translate(s * 0.11, 0.01, -0.02), (_x, y) => (y < 0 ? bar : redDark)));
  }
  const torso = c.mesh(rig, tp, ink, 0, B.cy, -0.01);

  const neckLen = 0.19;
  const neck = node(rig, 0, 0.34, 0.11);
  const neckMesh = c.mesh(neck, [fill(new THREE.CylinderGeometry(0.035, 0.065, neckLen, D.rad, 1).translate(0, neckLen / 2, 0), hackle)], ink);
  const head = node(neck, 0, neckLen, 0);
  const hp: THREE.BufferGeometry[] = [
    paintFn(ellipsoid(0.045, 0.05, 0.055, D.mid), (_x, _y, _z, _nx, ny) => (ny > 0.45 ? hackle : comb)),
    fill(stick(0, -0.008, 0.045, 0, -0.02, 0.085, 0.013, 0, D.stick), beak),
  ];
  const lobes = D.fine ? 4 : 2;
  for (let j = 0; j < lobes; j++) {
    const z = 0.03 - (j * 0.06) / (lobes - 1);
    hp.push(fill(ellipsoid(0.012, 0.026, 0.016, D.dot).translate(0, 0.055 - 0.006 * Math.abs(j - (lobes - 1) / 2), z), comb));
  }
  for (const s of SIDES) hp.push(fill(ellipsoid(0.012, 0.022, 0.012, D.dot).translate(s * 0.012, -0.058, 0.035), comb));
  c.mesh(head, hp, inkS);
  const eyes = addEyes(c, head, 0.012, 0.022, 0.04, 0.01);

  // Sickle feathers arching up and back from the rump, flattened sideways.
  const tail = node(rig, 0, 0.36, -0.17);
  const tl: THREE.BufferGeometry[] = [];
  for (let j = 0; j < D.feathers; j++) {
    const off = j - (D.feathers - 1) / 2, a = Math.abs(off);
    const curve = new THREE.QuadraticBezierCurve3(
      new THREE.Vector3(off * 0.016, 0, 0),
      new THREE.Vector3(off * 0.02, 0.3 - 0.04 * a, -0.06),
      new THREE.Vector3(off * 0.03, -0.02 + 0.03 * a, -0.2 + 0.02 * a),
    );
    tl.push(fill(new THREE.TubeGeometry(curve, D.tube, 0.016, D.tubeRad, false).scale(0.55, 1, 1), tailG[j % 2]!));
  }
  c.mesh(tail, tl, inkS);

  const legs: Leg[] = [];
  for (const s of SIDES) {
    const up = [fill(limb(0.03, 0.022, 0.08, D.rad), redDark)];
    const lo = [fill(limb(0.011, 0.009, 0.11, D.rad), legC), ...toes(c, 0.11, 0.045, 0.007, legC)];
    const p = s > 0 ? 0 : 0.5;
    legs.push(addLeg(c, rig, s * 0.05, 0.01, 0.08, 0.11, false, p, p, up, lo, inkS));
  }
  return { torso, neck, neckMesh, neckLen, head, eyes, ears: [], earSplay: [], tail, flag: false, fan: null, legs, lieH: 0.12 };
}

const BUILD: Readonly<Record<GameSpecies, (c: Ctx, rig: THREE.Object3D, B: GameBody) => Rig>> = {
  deer: buildDeer, boar: buildBoar, rabbit: buildRabbit, turkey: buildTurkey, fowl: buildFowl,
};

// ------------------------------------------------------------------------------------------------ the animal

export function buildAnimal(kit: WorldKit, species: GameSpecies, o: KgwAnimalOptions): KgwAnimal {
  const B = GAME_BODY[species];
  const T = TUNE[species];
  const D = o.tier === "minimal" || o.tier === "reduced" ? LOW : FULL;
  const seed = Number.isFinite(o.seed) ? Math.round(o.seed) : 0;
  const rnd = kit.random(((seed ^ 0x2f6a1d) >>> 0) || 1);

  const group = new THREE.Group();
  group.name = `kgw-animal-${species}`;
  const geos: THREE.BufferGeometry[] = [];
  const mat = kit.toon({ color: 0xffffff }, false);
  mat.vertexColors = true;
  let tris = 0;

  const ctx: Ctx = {
    D, T, rnd, style: o.style, buck: species === "deer" && Math.abs(seed) % 2 === 1,
    mesh(parent, parts, ink, x = 0, y = 0, z = 0) {
      let g: THREE.BufferGeometry;
      if (parts.length === 1) g = parts[0]!;
      else {
        const merged = kit.merge(parts);
        for (const p of parts) p.dispose();
        if (!merged) throw new Error("kgw_animals: geometry merge failed");
        g = merged;
      }
      geos.push(g);
      tris += (g.index ? g.index.count : g.getAttribute("position").count) / 3;
      const m = new THREE.Mesh(g, mat);
      m.position.set(x, y, z);
      parent.add(m);
      if (ink > 0) kit.outline(m, ink);
      return m;
    },
  };

  // group (x, z, yaw, scale) > lift (the fade on "gone") > roll (onto its side, pivoting at the body center) > rig.
  const lift = new THREE.Object3D();
  const roll = new THREE.Object3D();
  roll.position.y = B.cy;
  const rig = new THREE.Object3D();
  rig.position.y = -B.cy;
  group.add(lift);
  lift.add(roll);
  roll.add(rig);
  const R = BUILD[species](ctx, rig, B);

  // The soft sparkle as it fades: tiny additive stars rising off where it lay.
  const sparkGeo = new THREE.OctahedronGeometry(1, 0);
  geos.push(sparkGeo);
  const sparkMat = new THREE.MeshBasicMaterial({
    color: 0xfff1c4, transparent: true, opacity: 0.9, blending: THREE.AdditiveBlending, depthWrite: false, toneMapped: false,
  });
  const sparks: THREE.Mesh[] = [];
  for (let i = 0; i < D.sparks; i++) {
    const m = new THREE.Mesh(sparkGeo, sparkMat);
    m.visible = false;
    m.position.y = R.lieH;
    m.renderOrder = 2;
    group.add(m);
    sparks.push(m);
    tris += 8;
  }
  const sparkR = B.r * 1.4, sparkZ = B.half + B.r, sparkS = Math.max(0.02, B.r * 0.12), sparkUp = B.height * 0.5;

  // Per-animal variety: lying side, idle offsets and the graze rhythm.
  const side = rnd() < 0.5 ? 1 : -1;
  const offA = rnd() * TAU, offB = rnd() * TAU;
  const lookP = 4.5 + 3 * rnd(), lookOff = rnd() * lookP;

  let posed = false, phase = 0, runW = 0, moveW = 0;
  let neckA = 0, headA = 0, stretchA = 1, earA = 0, tailA = 0, fanW = 0, closeW = 0;

  const pose = (a: AnimalView, t: number, dt: number, motion: boolean): void => {
    group.position.x = a.x;
    group.position.z = a.z;
    group.rotation.y = a.yaw;
    group.scale.setScalar(a.scale > 0 ? a.scale : 1);
    const st = a.state;
    const h = dt > 0 ? dt : 0;
    const snap = !posed;
    posed = true;
    const kS = snap ? 1 : 1 - Math.exp(-h * 6);
    const kF = snap ? 1 : 1 - Math.exp(-h * 14);
    const lying = st === "down" || st === "gone";
    const lieK = st === "gone" ? 1 : st === "down" ? kit.ease.inOut(clamp01(a.t / LIE_S)) : 0;
    const speed = (st === "walk" || st === "flee") && a.speed > 0 ? a.speed : 0;
    const calm = motion && (st === "graze" || st === "walk");

    // The gait: distance over stride, so the feet keep pace with the ground.
    runW += (smooth(T.runLo, T.runHi, speed) - runW) * kS;
    moveW += (clamp01(speed / 0.3) - moveW) * kF;
    phase = frac(phase + (speed * h) / lerp(T.strideW, T.strideR, runW));

    // The mood's targets; grazing blends from the resting head down to the grass, looking up now and then.
    let i0 = M_REST, i1 = M_REST, w = 0;
    if (st === "graze") {
      i1 = M_GRAZE;
      w = smooth(0, 0.6, a.t) * (frac((a.t + lookOff) / lookP) > 1 - LOOK_S / lookP ? 0 : 1);
    } else if (st === "walk") i0 = i1 = M_WALK;
    else if (st === "alert") i0 = i1 = M_ALERT;
    else if (st === "flee") i0 = i1 = M_FLEE;
    else if (lying) i0 = i1 = M_DOWN;
    neckA += (lerp(T.neck[i0]!, T.neck[i1]!, w) - neckA) * kS;
    headA += (lerp(T.head[i0]!, T.head[i1]!, w) - headA) * kS;
    stretchA += (lerp(1, T.stretch, w) - stretchA) * kS;
    earA += (lerp(T.ear[i0]!, T.ear[i1]!, w) - earA) * kF;
    tailA += (lerp(T.tail[i0]!, T.tail[i1]!, w) - tailA) * kF;
    fanW += ((st === "alert" ? 1 : 0) - fanW) * kS;
    closeW += (lieK - closeW) * kF;

    // Neck and head (the head's pitch is absolute: below level, pi/2 straight down).
    const phi = neckA + (T.kind === "quad" ? 0.05 * moveW * Math.sin(TAU * 2 * phase) : 0);
    let psi = headA;
    if (motion && st === "graze") psi += T.peck ? T.nib * w * pulse(t * 5 + offA, 3) : T.nib * w * Math.sin(t * 10 + offA);
    R.neck.rotation.set(phi, 0, side * T.droop * lieK);
    R.head.rotation.x = psi - phi;
    R.head.position.y = R.neckLen * stretchA;
    if (R.neckMesh) R.neckMesh.scale.y = stretchA;
    if (T.bob > 0) {
      // The strut: the head holds still in the world while the body walks under it, then thrusts forward.
      const f = frac(phase * 2);
      const saw = f < 0.7 ? 1 - (2 * f) / 0.7 : -1 + 2 * smooth(0.7, 1, f);
      R.head.position.z = T.bob * moveW * (1 - runW) * saw;
    }

    for (let i = 0; i < R.ears.length; i++) {
      const flick = calm ? 0.35 * pulse(t * 0.9 + offA + i * 2.1, 24) : 0;
      R.ears[i]!.rotation.set(earA, 0, R.earSplay[i]! + (i === 0 ? -flick : flick));
    }
    if (R.tail) {
      R.tail.rotation.set(tailA, 0, calm ? T.swish * Math.sin(t * 2.3 + offB) : 0);
      if (R.flag) R.tail.scale.setScalar(1 + 0.3 * clamp01((tailA - 1) / 1.4));
    }
    if (R.fan) {
      R.fan.rotation.x = lerp(FAN_FOLD, FAN_UP, fanW);
      R.fan.scale.x = lerp(0.3, 1, fanW);
    }
    const blink = motion && !lying ? pulse(t * 1.3 + offB, 60) : 0;
    R.eyes.scale.y = Math.max(0.08, (1 - 0.9 * closeW) * (1 - 0.85 * blink));

    // Legs. Walkers keep their lowest foot on the ground (the body bobs to suit); the rabbit hops.
    let bob = 0, pitch = 0, sway = 0;
    const droopL = -side * LEG_DROOP * lieK;
    if (T.kind === "hop") {
      const air = lerp(T.dutyW, T.dutyR, runW);
      const u = phase < air ? phase / air : -1;
      const arc = u >= 0 ? Math.sin(Math.PI * u) * moveW : 0;
      const ext = lerp(T.kneeW, T.kneeR, runW) * arc;
      for (let i = 0; i < R.legs.length; i++) {
        const L = R.legs[i]!;
        L.hip.rotation.set(lerp(L.front ? -1.2 * ext : ext, L.front ? T.relaxF : T.relaxH, lieK), 0, droopL);
      }
      bob = lerp(T.hop, T.lift, runW) * arc;
      pitch = u >= 0 ? -0.2 * moveW * Math.sin(TAU * u) : 0;
    } else {
      let low = Infinity;
      for (let i = 0; i < R.legs.length; i++) {
        const L = R.legs[i]!;
        const pw = frac(phase + L.ow), pr = frac(phase + L.or);
        const sw = (1 - runW) * L.aw * reach(pw, T.dutyW) + runW * L.ar * reach(pr, T.dutyR);
        const fold = (1 - runW) * T.kneeW * raise(pw, T.dutyW) + runW * T.kneeR * raise(pr, T.dutyR);
        const th1 = lerp(T.restHip - moveW * sw, L.front ? T.relaxF : T.relaxH, lieK);
        const th2 = lerp(T.restKnee + T.kneeSign * moveW * fold, T.relaxKnee, lieK);
        L.hip.rotation.set(th1, 0, droopL);
        if (L.knee) L.knee.rotation.x = th2;
        const fy = L.l1 * (1 - Math.cos(th1)) + L.l2 * (1 - Math.cos(th1 + th2));
        if (fy < low) low = fy;
      }
      const s = Math.sin(TAU * phase);
      bob = T.lift * runW * moveW * s * s - (low === Infinity ? 0 : low);
      if (T.kind === "quad") pitch = 0.07 * runW * moveW * s;
      else sway = 0.06 * moveW * (1 - runW) * s;
    }
    const br = motion && !lying ? 1 + T.breathe * Math.sin(t * (st === "alert" || st === "flee" ? 5.5 : 2.2) + offA) : 1;
    R.torso.scale.set(br, br, 1);
    R.torso.rotation.set(pitch * (1 - lieK), 0, sway * (1 - lieK));

    // Down: roll onto its side about the body center, settling the flank on the ground.
    roll.rotation.z = (side * lieK * Math.PI) / 2;
    roll.position.y = lerp(B.cy, R.lieH, lieK);
    rig.position.y = -B.cy + bob * (1 - lieK);

    // Gone: shrink away about the body center with a slight rise.
    let rise = 0;
    if (st === "gone") {
      const u = clamp01(a.t / GONE_S);
      const s = 1 - u * u * (3 - 2 * u);
      rise = RISE * B.height * u;
      lift.scale.setScalar(Math.max(1e-3, s));
      lift.position.y = R.lieH * (1 - s) + rise;
    } else {
      lift.scale.setScalar(1);
      lift.position.y = 0;
    }

    // The sparkle: from just before "down" ends through "gone".
    const life = SPARK_LEAD + GONE_S;
    const sparkT = st === "gone" ? SPARK_LEAD + a.t : st === "down" ? a.t - (DOWN_S - SPARK_LEAD) : -1;
    for (let i = 0; i < sparks.length; i++) {
      const m = sparks[i]!;
      const d = (i / sparks.length) * 0.45 * life;
      const u = sparkT < 0 ? -1 : (sparkT - d) / (life - d);
      if (u <= 0 || u >= 1) {
        m.visible = false;
        continue;
      }
      m.visible = true;
      const ang = i * 2.39996 + offA;
      const rr = 0.5 + 0.5 * frac(i * 0.618 + 0.3);
      m.position.set(Math.cos(ang) * sparkR * rr, R.lieH + rise + u * sparkUp, Math.sin(ang) * sparkZ * rr);
      m.scale.setScalar(sparkS * Math.sin(Math.PI * u) * (motion ? 0.75 + 0.25 * Math.sin(t * 11 + i * 1.7) : 1));
      m.rotation.y = u * 4 + i;
    }
  };

  return {
    group,
    pose,
    tris,
    dispose(): void {
      group.removeFromParent();
      for (const g of geos) g.dispose();
      mat.dispose();
      sparkMat.dispose();
    },
  };
}
