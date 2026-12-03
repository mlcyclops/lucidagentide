// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_sasquatch.ts - P-WORLDS.KG19 (ADR-0734): the Sasquatch's model, procedural, in the woods'
// toon finish (the kit's toon ramp on vertex colors, ink hulls). About 2.4 m tall and shaggy: a dark reddish-brown
// coat of hanging locks (flat tapers that flow down over each part along gravity and hang past it, dark at the root to
// warmer chestnut tips; long on the flanks, shoulders and forearms, short on the chest, none over the face; each part's
// hair one mesh with no ink hull, so it reads as hair, not spines; FUR_TUFTS per tier). Massive shoulders and chest
// over a hump, long arms that hang to the knees, big flat bare feet and leathery hands, a pointed crown and a heavy
// brow over a bare dark face with deep-set eyes that glint amber in the dark: the wary face. The friend face swaps them for large,
// bright blue eyes and a huge smile (the "beam" after a shared meal is bigger still). The eyes, the mouth and the
// teeth are unlit (they read at night); setGlow() scales them for daylight.
//
// The rig is plain Object3D pivots (the hips; legs with knees and ankles; the spine; shoulders, elbows and wrists;
// the neck, the head and the jaw) posed procedurally every frame from SqPoseIn: a heavy ape-like walk and run by
// ground distance over the stride (the lowest foot on the ground, a forward hunch that deepens at a run, a rolling
// twist, the arms pumping), crouch-and-lean-out peeking, kneeling to cup water to its mouth, sitting on a bench (hands
// on its knees, a wave, a hummed sway), pounding the house with both fists over its head, catching and snapping an
// arrow, flinching as one glances off, dodging, and carrying a bundle. Mode poses ease; the gait is exact (no lag).
// pose() allocates nothing.

import * as THREE from "three";
import { STOMP_THUDS, type SqFace, type SqReact } from "./kgw_sasquatch_model.ts";
import type { PerfTier } from "./perf_tier.ts";
import type { WorldKit } from "./viz_world_api.ts";

export type SqPoseMode = "hidden" | "stand" | "peek" | "drink" | "sit" | "stomp" | "react" | "steal";

/** What the model shows this frame (filled by the owner; read only). */
export interface SqPoseIn {
  mode: SqPoseMode;
  /** Ground speed (m/s) and the gait's phase 0..1 (by distance). */
  speed: number;
  phase: number;
  /** Seconds in the mode. */
  t: number;
  /** Peeking: how far it leans out 0..1, and to which side (its local x). */
  peek: number;
  side: number;
  react: SqReact | null;
  face: SqFace;
  /** A bundle in its arms. */
  carry: boolean;
  /** Sitting: waving now, humming 0..1. */
  wave: boolean;
  hum: number;
}

export interface KgwSasquatchModel {
  readonly group: THREE.Group;
  /** Pose from `p` (`time` the clock, `dt` the step; `motion` false: no idle sway, no blink). Never moves the group. */
  pose(p: SqPoseIn, time: number, dt: number, motion: boolean): void;
  /** Scale the unlit eyes and mouth (1 at night, less by day); `lift` 0..1 the night lift on the coat (0 by a lit fire). */
  setGlow(k: number, lift?: number): void;
  /** The face shown and whether the big blue eyes are up (the probe's). */
  probe(): { face: SqFace; blueEyes: boolean; carry: boolean; arrow: boolean };
  dispose(): void;
  readonly tris: number;
}

/** Locks of hair on the whole body, by tier. */
export const FUR_TUFTS: Readonly<Record<PerfTier, number>> = Object.freeze({ minimal: 160, reduced: 300, full: 620, ultra: 620, cinematic: 620 });

// ------------------------------------------------------------------------------------------------ sizes

/** Thigh and shin, and the ankle's height over the sole (the foot's ellipsoid reaches 0.095 under the ankle). */
const L1 = 0.56, L2 = 0.52, FOOT_H = 0.095;
const HIP_DROP = 0.05, HIP_X = 0.19;
const UARM = 0.62, FARM = 0.58;
const SHOULDER = { x: 0.58, y: 0.76, z: -0.02 };
/** The hips' height seated on a bench (its seat about 0.45 up). */
const SEAT_HY = 0.67;
const TAU = Math.PI * 2;

// joints of the pose arrays
const R_X = 0, SP_X = 1, SP_Z = 2, SP_Y = 3, NK_X = 4, HD_X = 5, HD_Z = 6;
const LS_X = 7, LS_Z = 8, LE_X = 9, RS_X = 10, RS_Z = 11, RE_X = 12;
const LH_X = 13, LK_X = 14, RH_X = 15, RK_X = 16, LH_Z = 17, RH_Z = 18, KNEEL = 19, JAW = 20, SITW = 21;
const J = 22;
/** Carrying the bundle: (joint, angle) pairs for the arms. */
const CARRY_ARMS: readonly number[] = [LS_X, -0.85, RS_X, -0.85, LS_Z, -0.32, RS_Z, 0.32, LE_X, 1.5, RE_X, 1.5];

const clamp01 = (x: number): number => (x < 0 ? 0 : x > 1 ? 1 : x);
const lerp = (a: number, b: number, t: number): number => a + (b - a) * t;
const frac = (x: number): number => x - Math.floor(x);
const smooth = (a: number, b: number, x: number): number => { const t = clamp01((x - a) / (b - a)); return t * t * (3 - 2 * t); };

// ------------------------------------------------------------------------------------------------ colors

const col = (hex: number, k = 1): THREE.Color => new THREE.Color(hex).multiplyScalar(k);
// a dark reddish-brown to chestnut coat, the tips of the locks a little warmer and lighter (moonlit, never grey); a
// darker leathery face, palms and soles
// (brown more than red: the fire's orange light on a redder coat read as a red glow)
const FUR_ROOT = col(0x2a1a10), FUR_MID = col(0x4f3321), FUR_TIP = col(0x6b4c33);
const COAT = col(0x3e2a1e);
const SKIN = col(0x2b1d17), SKIN_LIGHT = col(0x3f2b21), SOLE = col(0x1f1510);
const NAIL = col(0x5a4a3c);
/** A faint warm lift so the body never sinks to black against the trunks at night (night only, see setGlow). */
const MOON_LIFT = 0x1a0e08;
/** The eyeshine's halo around each amber glint (additive, so it carries at 15 m). */
const SHINE_R = 0.045;

// ------------------------------------------------------------------------------------------------ geometry helpers

const _c = new THREE.Color();
const _n = new THREE.Vector3();

type Seg = readonly [number, number];

/** A unit sphere stretched to an ellipsoid, normals kept right. */
const ellipsoid = (rx: number, ry: number, rz: number, seg: Seg): THREE.BufferGeometry => new THREE.SphereGeometry(1, seg[0], seg[1]).scale(rx, ry, rz);

/** A closed limb hanging from the origin down to -len. */
const limb = (rt: number, rb: number, len: number, rad: number): THREE.BufferGeometry =>
  new THREE.CylinderGeometry(rt, rb, len, rad, 1).translate(0, -len / 2, 0);

/** Vertex colors from position and normal. */
function paintFn(g: THREE.BufferGeometry, f: (x: number, y: number, z: number, nx: number, ny: number, nz: number) => THREE.Color): THREE.BufferGeometry {
  const p = g.getAttribute("position"), n = g.getAttribute("normal");
  const a = new Float32Array(p.count * 3);
  for (let i = 0; i < p.count; i++) {
    const c = f(p.getX(i), p.getY(i), p.getZ(i), n.getX(i), n.getY(i), n.getZ(i));
    a[i * 3] = c.r; a[i * 3 + 1] = c.g; a[i * 3 + 2] = c.b;
  }
  g.setAttribute("color", new THREE.BufferAttribute(a, 3));
  return g;
}

const fill = (g: THREE.BufferGeometry, c: THREE.Color): THREE.BufferGeometry => paintFn(g, () => c);

/** Speckle the vertex colors (a coarse, matted coat). */
function speckle(g: THREE.BufferGeometry, rnd: () => number, amt: number): THREE.BufferGeometry {
  const c = g.getAttribute("color") as THREE.BufferAttribute;
  for (let i = 0; i < c.count; i++) {
    const k = 1 - amt + 2 * amt * rnd();
    c.setXYZ(i, c.getX(i) * k, c.getY(i) * k, c.getZ(i) * k);
  }
  return g;
}

const _m = new THREE.Matrix4();
const _t = new THREE.Vector3(), _o = new THREE.Vector3();

/** One lock of hair rooted at (x, y, z) on a surface with outward normal (nx, ny, nz): a flat four-sided taper, wide
 *  at the root, that flows down over the surface (gravity's direction along it, lifted a little off it) and hangs
 *  past its edge; its broad side faces out. Dark at the root to a warmer tip (`light` 0..1). */
function lock(x: number, y: number, z: number, nx: number, ny: number, nz: number, len: number, w: number, light: number, rnd: () => number): THREE.BufferGeometry {
  // down along the surface: gravity minus its part along the normal (straight down where the surface faces down)
  _n.set(nx * ny, -1 + ny * ny, nz * ny);
  if (_n.lengthSq() < 0.04) _n.set(0, -1, 0);
  _n.normalize().addScaledVector(_o.set(nx, ny, nz), 0.22);
  _n.x += (rnd() - 0.5) * 0.25; _n.z += (rnd() - 0.5) * 0.25;
  _n.normalize();
  // its broad side out: the normal made square to the hang, and the side across it
  _o.set(nx, ny, nz).addScaledVector(_n, -(nx * _n.x + ny * _n.y + nz * _n.z));
  if (_o.lengthSq() < 1e-6) _o.set(0, 0, 1);
  _o.normalize();
  _t.crossVectors(_n, _o);
  _m.makeBasis(_t, _n, _o).setPosition(x - nx * 0.02, y - ny * 0.02, z - nz * 0.02);
  const g = new THREE.ConeGeometry(1, 1, 4, 1, true).rotateY(Math.PI / 4).translate(0, 0.5, 0).scale(w, len, w * 0.42).applyMatrix4(_m);
  const tip = _c.copy(FUR_MID).lerp(FUR_TIP, light);
  const tr = tip.r, tg = tip.g, tb = tip.b;
  const p = g.getAttribute("position");
  const a = new Float32Array(p.count * 3);
  for (let i = 0; i < p.count; i++) {
    // the apex (tip) is the vertex farthest along the hang from the root
    const u = clamp01(((p.getX(i) - x) * _n.x + (p.getY(i) - y) * _n.y + (p.getZ(i) - z) * _n.z) / len);
    a[i * 3] = lerp(FUR_ROOT.r, tr, u); a[i * 3 + 1] = lerp(FUR_ROOT.g, tg, u); a[i * 3 + 2] = lerp(FUR_ROOT.b, tb, u);
  }
  g.setAttribute("color", new THREE.BufferAttribute(a, 3));
  return g;
}

/** `n` locks over an ellipsoid (center c, radii r), `len` long (shorter over its front, `frontK`; longer on its flanks,
 *  `flankK`), none where `skip` says (the face). */
function coatEllipsoid(out: THREE.BufferGeometry[], rnd: () => number, n: number, cx: number, cy: number, cz: number, rx: number, ry: number, rz: number,
  len: number, o: { frontK?: number; flankK?: number; skip?: (x: number, y: number, z: number) => boolean } = {}): void {
  for (let i = 0; i < n; i++) {
    const u = rnd() * 2 - 1, a = rnd() * TAU, s = Math.sqrt(1 - u * u);
    const ux = s * Math.cos(a), uy = u, uz = s * Math.sin(a);
    const px = ux * rx, py = uy * ry, pz = uz * rz;
    if (o.skip?.(px, py, pz)) continue;
    let nx = ux / rx, ny = uy / ry, nz = uz / rz;
    const nl = Math.hypot(nx, ny, nz) || 1;
    nx /= nl; ny /= nl; nz /= nl;
    const k = (nz > 0.45 ? o.frontK ?? 1 : 1) * (Math.abs(nx) > 0.6 ? o.flankK ?? 1 : 1);
    out.push(lock(cx + px, cy + py, cz + pz, nx, ny, nz, len * k * (0.75 + 0.5 * rnd()), 0.055 + 0.035 * rnd(), rnd(), rnd));
  }
}

/** `n` locks along a hanging limb (radius r0 at the top to r1 at -len), hanging down it, `hair` long at the top to
 *  `hair * grow` at the bottom (the long hair of the forearms). */
function coatLimb(out: THREE.BufferGeometry[], rnd: () => number, n: number, r0: number, r1: number, len: number, hair: number, grow = 1): void {
  for (let i = 0; i < n; i++) {
    const v = rnd(), a = rnd() * TAU;
    const r = lerp(r0, r1, v), y = -len * v * 0.92;
    const nx = Math.cos(a), nz = Math.sin(a);
    out.push(lock(nx * r, y, nz * r, nx, 0, nz, hair * lerp(1, grow, v) * (0.75 + 0.5 * rnd()), 0.05 + 0.03 * rnd(), rnd(), rnd));
  }
}

// ------------------------------------------------------------------------------------------------ the model

export function buildSasquatch(kit: WorldKit, o: { tier: PerfTier; seed: number }): KgwSasquatchModel {
  const low = o.tier === "minimal" || o.tier === "reduced";
  const BIG: Seg = low ? [10, 8] : [16, 12], MID: Seg = low ? [8, 6] : [12, 9], SMALL: Seg = low ? [6, 4] : [8, 6];
  const RAD = low ? 6 : 9;
  const F = FUR_TUFTS[o.tier] ?? FUR_TUFTS.full;
  const k = (share: number): number => Math.max(4, Math.round(F * share));
  const rnd = kit.random(((Math.round(o.seed) ^ 0x5a5c47) >>> 0) || 1);

  const group = new THREE.Group();
  group.name = "kgw-sasquatch";
  const geos: THREE.BufferGeometry[] = [];
  const mats: THREE.Material[] = [];
  // a faint cool moonlight lift, so the body never sinks to black against the trunks at night (scaled with the glow)
  const mat = kit.toon({ color: 0xffffff, emissive: MOON_LIFT, emissiveIntensity: 1 }, false);
  mat.vertexColors = true;
  mats.push(mat);
  // the hair: soft diffuse, without the world toon's rim (on a lock's thin edges seen side-on the rim drew a pale line
  // along every lock, strongest in the fire light, and the coat read spiky); the same night lift as the body
  const hairMat = new THREE.MeshLambertMaterial({ color: 0xffffff, vertexColors: true, emissive: MOON_LIFT, toneMapped: false });
  mats.push(hairMat);
  // the unlit face (eyes, mouth, teeth): vertex colors scaled by the glow
  const glowMat = new THREE.MeshBasicMaterial({ color: 0xffffff, vertexColors: true, toneMapped: false });
  mats.push(glowMat);
  let tris = 0;

  const mesh = (parent: THREE.Object3D, parts: THREE.BufferGeometry[], ink: number, m: THREE.Material = mat): THREE.Mesh => {
    let g: THREE.BufferGeometry;
    if (parts.length === 1) g = parts[0]!;
    else {
      const merged = kit.merge(parts);
      for (const p of parts) p.dispose();
      if (!merged) throw new Error("kgw_sasquatch: geometry merge failed");
      g = merged;
    }
    geos.push(g);
    tris += (g.index ? g.index.count : g.getAttribute("position").count) / 3;
    const out = new THREE.Mesh(g, m);
    parent.add(out);
    if (ink > 0) kit.outline(out, ink);
    return out;
  };
  const node = (parent: THREE.Object3D, x: number, y: number, z: number): THREE.Object3D => {
    const n = new THREE.Object3D();
    n.position.set(x, y, z);
    parent.add(n);
    return n;
  };
  const INK = 0.018, INK_S = 0.01;

  // ---- the hips and the legs
  // Each part is two meshes: its body with an ink hull, and its hair (locks, no ink: an inked lock reads as a spike).
  const part = (parent: THREE.Object3D, body: THREE.BufferGeometry[], hair: THREE.BufferGeometry[], ink: number): void => {
    mesh(parent, body, ink);
    if (hair.length) mesh(parent, hair, 0, hairMat);
  };
  const root = node(group, 0, 1.2, 0);
  {
    const hair: THREE.BufferGeometry[] = [];
    coatEllipsoid(hair, rnd, k(0.07), 0, 0, 0, 0.36, 0.25, 0.28, 0.2, { flankK: 1.3 });
    part(root, [speckle(fill(ellipsoid(0.36, 0.25, 0.28, MID), COAT), rnd, 0.1)], hair, INK);
  }
  const legs: { hip: THREE.Object3D; knee: THREE.Object3D; ankle: THREE.Object3D }[] = [];
  for (const sx of [1, -1]) {
    const hip = node(root, sx * HIP_X, -HIP_DROP, 0);
    const thighHair: THREE.BufferGeometry[] = [];
    coatLimb(thighHair, rnd, k(0.06), 0.18, 0.13, L1, 0.2, 1.2);
    part(hip, [speckle(fill(limb(0.18, 0.13, L1, RAD), COAT), rnd, 0.1)], thighHair, INK);
    const knee = node(hip, 0, -L1, 0);
    const shinHair: THREE.BufferGeometry[] = [];
    coatLimb(shinHair, rnd, k(0.04), 0.13, 0.1, L2 * 0.85, 0.16, 1.1);
    part(knee, [speckle(fill(limb(0.13, 0.1, L2, RAD), COAT), rnd, 0.1)], shinHair, INK);
    const ankle = node(knee, 0, -L2, 0);
    // a big, flat, bare foot: a long broad sole, a heel, five toes
    const foot = [paintFn(ellipsoid(0.13, 0.055, 0.23, MID).translate(0, -0.04, 0.09), (_x, y) => (y < -0.06 ? SOLE : SKIN))];
    foot.push(fill(ellipsoid(0.085, 0.06, 0.085, SMALL).translate(0, -0.03, -0.07), SKIN));
    for (let t = 0; t < 5; t++) {
      const tx = (t - 2) * 0.046 * sx, r = t === (sx > 0 ? 4 : 0) ? 0.036 : 0.027;
      foot.push(fill(ellipsoid(r, r * 0.75, r * 1.15, SMALL).translate(tx, -0.055, 0.31 - Math.abs(t - 2) * 0.014), SKIN_LIGHT));
    }
    mesh(ankle, foot, INK_S);
    legs.push({ hip, knee, ankle });
  }

  // ---- the spine: belly, a massive chest, the shoulder hump
  const spine = node(root, 0, 0.08, 0);
  const chest = new THREE.Object3D();
  spine.add(chest);
  {
    const hair: THREE.BufferGeometry[] = [];
    coatEllipsoid(hair, rnd, k(0.1), 0, 0.14, 0.05, 0.42, 0.3, 0.34, 0.22, { frontK: 0.45, flankK: 1.35 });
    coatEllipsoid(hair, rnd, k(0.2), 0, 0.48, 0.02, 0.55, 0.52, 0.38, 0.26, { frontK: 0.35, flankK: 1.3 });
    coatEllipsoid(hair, rnd, k(0.1), 0, 0.84, -0.08, 0.52, 0.24, 0.32, 0.3, { frontK: 0.5, flankK: 1.2 });
    part(chest, [
      speckle(fill(ellipsoid(0.42, 0.3, 0.34, BIG).translate(0, 0.14, 0.05), COAT), rnd, 0.1),
      speckle(fill(ellipsoid(0.55, 0.52, 0.38, BIG).translate(0, 0.48, 0.02), COAT), rnd, 0.1),
      speckle(fill(ellipsoid(0.52, 0.24, 0.32, MID).translate(0, 0.84, -0.08), COAT), rnd, 0.1),
      // the chest is barer: darker, leathery skin showing through in the middle
      fill(ellipsoid(0.26, 0.22, 0.08, MID).translate(0, 0.52, 0.34), SKIN_LIGHT),
    ], hair, INK);
  }
  const bundle = new THREE.Group();
  bundle.position.set(0, 0.32, 0.5);
  chest.add(bundle);
  {
    const burlap = col(0x8a6f45), knot = col(0x5e4a2c);
    mesh(bundle, [
      speckle(paintFn(ellipsoid(0.24, 0.2, 0.2, MID), (_x, y) => (y > 0.12 ? knot : burlap)), rnd, 0.18),
      fill(ellipsoid(0.07, 0.09, 0.07, SMALL).translate(0, 0.23, 0), knot),
    ], INK_S);
    bundle.visible = false;
  }

  // ---- the arms
  const arms: { sh: THREE.Object3D; el: THREE.Object3D; wr: THREE.Object3D }[] = [];
  const arrowHalves: THREE.Object3D[] = [];
  for (const sx of [1, -1]) {
    const sh = node(chest, sx * SHOULDER.x, SHOULDER.y, SHOULDER.z);
    const upHair: THREE.BufferGeometry[] = [];
    coatEllipsoid(upHair, rnd, k(0.03), 0, 0, 0, 0.19, 0.17, 0.18, 0.24); // the shoulder's mantle
    coatLimb(upHair, rnd, k(0.06), 0.17, 0.12, UARM, 0.22, 1.2);
    part(sh, [speckle(fill(limb(0.17, 0.12, UARM, RAD), COAT), rnd, 0.1), speckle(fill(ellipsoid(0.19, 0.17, 0.18, SMALL), COAT), rnd, 0.1)], upHair, INK);
    const el = node(sh, 0, -UARM, 0);
    const foreHair: THREE.BufferGeometry[] = [];
    coatLimb(foreHair, rnd, k(0.06), 0.13, 0.1, FARM, 0.22, 1.6); // long hair hanging off the forearms
    part(el, [speckle(fill(limb(0.13, 0.1, FARM, RAD), COAT), rnd, 0.1)], foreHair, INK);
    const wr = node(el, 0, -FARM, 0);
    // a leathery hand: the palm, three thick fingers and a thumb, dark nails
    const hand = [fill(ellipsoid(0.07, 0.11, 0.05, SMALL).translate(0, -0.09, 0.01), SKIN)];
    for (let f = 0; f < 3; f++) {
      hand.push(fill(limb(0.022, 0.018, 0.11, 5).translate((f - 1) * 0.038, -0.17, 0.02), SKIN));
      hand.push(fill(ellipsoid(0.017, 0.014, 0.017, [5, 3]).translate((f - 1) * 0.038, -0.285, 0.025), NAIL));
    }
    hand.push(fill(limb(0.022, 0.018, 0.09, 5).rotateZ(-sx * 0.7).translate(-sx * 0.06, -0.06, 0.04), SKIN));
    mesh(wr, hand, INK_S);
    // half of a snapped arrow in each hand (shown while it catches one)
    const half = new THREE.Group();
    half.position.set(0, -0.15, 0.06);
    wr.add(half);
    const shaft = col(0xb08a55), tip = col(0x3a3a3e), fletch = col(0xd84a3a);
    const hp = [fill(limb(0.008, 0.008, 0.36, 5).rotateX(Math.PI / 2).translate(0, 0, 0.18 * sx), shaft)];
    if (sx > 0) hp.push(fill(new THREE.ConeGeometry(0.02, 0.06, 5).rotateX(Math.PI / 2).translate(0, 0, 0.39), tip));
    else for (const a of [0, 2.09, 4.19]) hp.push(fill(new THREE.BoxGeometry(0.004, 0.035, 0.09).translate(0, 0.02, 0).rotateZ(a).translate(0, 0, -0.32), fletch));
    mesh(half, hp, 0);
    half.visible = false;
    arrowHalves.push(half);
    arms.push({ sh, el, wr });
  }

  // ---- the neck, the head, the faces
  const neck = node(chest, 0, 0.82, 0.12);
  const head = node(neck, 0, 0.17, 0.08);
  // the leathery face under the brow stays bare: no locks over its front
  const faceSkip = (x: number, y: number, z: number): boolean => z > 0.02 && y < 0.15 && Math.abs(x) < 0.19;
  {
    const hair: THREE.BufferGeometry[] = [];
    coatEllipsoid(hair, rnd, k(0.08), 0, 0.04, -0.02, 0.2, 0.22, 0.21, 0.15, { skip: faceSkip, flankK: 1.2 });
    const parts = [
      speckle(fill(ellipsoid(0.19, 0.21, 0.2, MID).translate(0, 0.04, -0.02), COAT), rnd, 0.1),
      // the pointed crown (a sagittal crest) leaning back
      fill(new THREE.ConeGeometry(0.11, 0.17, RAD).rotateX(-0.55).translate(0, 0.22, -0.08), COAT),
      // the muzzle and the face, dark bare leather
      paintFn(ellipsoid(0.15, 0.13, 0.11, MID).translate(0, -0.05, 0.11), (_x, y) => (y > 0.0 ? SKIN : SKIN_LIGHT)),
      // the heavy brow ridge
      fill(new THREE.CapsuleGeometry(0.045, 0.2, 4, RAD).rotateZ(Math.PI / 2).translate(0, 0.065, 0.165), SKIN),
      // a wide flat nose and its nostrils
      fill(ellipsoid(0.058, 0.036, 0.04, SMALL).translate(0, -0.02, 0.215), SKIN_LIGHT),
      fill(ellipsoid(0.014, 0.01, 0.01, [5, 3]).translate(0.024, -0.035, 0.248), SOLE),
      fill(ellipsoid(0.014, 0.01, 0.01, [5, 3]).translate(-0.024, -0.035, 0.248), SOLE),
    ];
    part(head, parts, hair, INK);
  }
  const jaw = node(head, 0, -0.11, 0.06);
  {
    mesh(jaw, [paintFn(ellipsoid(0.12, 0.05, 0.1, SMALL).translate(0, -0.03, 0.06), () => SKIN)], INK_S);
  }
  // the wary face: deep-set eyes that glint amber, a set mouth; the inside of the mouth and the teeth for a roar
  const wary = new THREE.Group();
  head.add(wary);
  const glintAmber = col(0xffa63a), eyeDark = col(0x0c0807), mouthDark = col(0x3a1210), teeth = col(0xe8dfcb, 0.9);
  const glow = (parent: THREE.Object3D, parts: THREE.BufferGeometry[]): THREE.Mesh => mesh(parent, parts, 0, glowMat);
  glow(wary, [
    fill(ellipsoid(0.034, 0.026, 0.02, SMALL).translate(0.066, 0.016, 0.185), eyeDark),
    fill(ellipsoid(0.034, 0.026, 0.02, SMALL).translate(-0.066, 0.016, 0.185), eyeDark),
    fill(ellipsoid(0.016, 0.015, 0.009, [6, 4]).translate(0.068, 0.014, 0.203), glintAmber),
    fill(ellipsoid(0.016, 0.015, 0.009, [6, 4]).translate(-0.064, 0.014, 0.203), glintAmber),
    fill(ellipsoid(0.07, 0.011, 0.02, SMALL).translate(0, -0.105, 0.205), mouthDark),
  ]);
  // eyeshine: a soft additive halo on each glint (it is what the dark woods give away first)
  const shineMat = new THREE.MeshBasicMaterial({ color: 0xffa83a, transparent: true, opacity: 0.6, blending: THREE.AdditiveBlending, depthWrite: false, toneMapped: false });
  mats.push(shineMat);
  const shine = mesh(wary, [
    new THREE.SphereGeometry(SHINE_R, 8, 6).translate(0.068, 0.014, 0.215),
    new THREE.SphereGeometry(SHINE_R, 8, 6).translate(-0.064, 0.014, 0.215),
  ], 0, shineMat);
  shine.renderOrder = 3;
  const roar = new THREE.Group();
  jaw.add(roar);
  glow(roar, [
    fill(ellipsoid(0.07, 0.05, 0.04, SMALL).translate(0, 0.02, 0.13), mouthDark),
    fill(new THREE.ConeGeometry(0.011, 0.04, 4).rotateX(Math.PI).translate(0.045, 0.06, 0.155), teeth),
    fill(new THREE.ConeGeometry(0.011, 0.04, 4).rotateX(Math.PI).translate(-0.045, 0.06, 0.155), teeth),
    fill(new THREE.ConeGeometry(0.009, 0.03, 4).translate(0.035, 0.0, 0.15), teeth),
    fill(new THREE.ConeGeometry(0.009, 0.03, 4).translate(-0.035, 0.0, 0.15), teeth),
  ]);
  // the friend face (Harry and the Hendersons): large round bright blue eyes with big white catchlights, brows raised
  // high, cheeks pushed up, and a huge open grin about two thirds of the face wide, curved round the muzzle, a row of
  // teeth along its top, a dark mouth and a tongue inside
  const friend = new THREE.Group();
  head.add(friend);
  const eyes = new THREE.Group();
  eyes.position.set(0, 0.035, 0.18);
  friend.add(eyes);
  // (the whites are a soft grey-white and the irises fill most of each eye: unlit at full white the whites bloomed and
  // washed the eyes white at night; this way they read blue, the catchlights the only pure white)
  const white = col(0xb9bec8), blue = col(0x2f8cff), blueDeep = col(0x1a52c8), pupil = col(0x04060b), spark = col(0xffffff);
  {
    const parts: THREE.BufferGeometry[] = [];
    for (const sx of [1, -1]) {
      const ex = sx * 0.077;
      parts.push(fill(ellipsoid(0.066, 0.068, 0.045, MID).translate(ex, 0, 0), white));
      parts.push(paintFn(ellipsoid(0.054, 0.056, 0.024, MID).translate(ex, -0.004, 0.032), (_x, y) => (y > 0.008 ? blueDeep : blue)));
      parts.push(fill(ellipsoid(0.022, 0.024, 0.01, SMALL).translate(ex, -0.004, 0.055), pupil));
      parts.push(fill(ellipsoid(0.016, 0.016, 0.006, [6, 4]).translate(ex + 0.018, 0.017, 0.064), spark));
      parts.push(fill(ellipsoid(0.008, 0.008, 0.004, [5, 3]).translate(ex - 0.016, -0.02, 0.062), spark));
    }
    glow(eyes, parts);
  }
  {
    // the brows, arched high over the eyes (outer ends lower)
    const brow = col(0x24160d);
    glow(friend, [1, -1].map((sx) => fill(new THREE.CapsuleGeometry(0.016, 0.075, 3, 6).rotateZ(Math.PI / 2 + sx * 0.38).translate(sx * 0.082, 0.128, 0.205), brow)));
  }
  /** Follow the muzzle's curve: points out to the sides sit further back. */
  const bend = (g: THREE.BufferGeometry, k: number): THREE.BufferGeometry => {
    const p = g.getAttribute("position") as THREE.BufferAttribute;
    for (let i = 0; i < p.count; i++) p.setZ(i, p.getZ(i) - k * p.getX(i) * p.getX(i));
    return g;
  };
  const smile = new THREE.Group();
  smile.position.set(0, -0.088, 0.245); // proud of the muzzle and the jaw
  friend.add(smile);
  glow(smile, [
    // the open grin (a lower half disc), its upper lip line, the teeth along the top, a tongue, the lips round it
    bend(fill(new THREE.CircleGeometry(0.1, 20, Math.PI, Math.PI), mouthDark), 3.5),
    bend(fill(new THREE.BoxGeometry(0.21, 0.012, 0.004).translate(0, 0.004, 0.004), col(0x24160d)), 3.5),
    bend(fill(new THREE.BoxGeometry(0.17, 0.03, 0.004).translate(0, -0.014, 0.003), teeth), 3.5),
    bend(fill(ellipsoid(0.048, 0.022, 0.004, SMALL).translate(0, -0.07, 0.002), col(0xc4525a)), 3.5),
    bend(fill(new THREE.TorusGeometry(0.1, 0.013, 5, 22, Math.PI).rotateZ(Math.PI).translate(0, 0, 0.002), col(0x24160d)), 3.5),
  ]);
  const cheeks = new THREE.Group();
  friend.add(cheeks);
  mesh(cheeks, [
    fill(ellipsoid(0.058, 0.044, 0.036, SMALL).translate(0.112, -0.045, 0.19), SKIN_LIGHT),
    fill(ellipsoid(0.058, 0.044, 0.036, SMALL).translate(-0.112, -0.045, 0.19), SKIN_LIGHT),
  ], 0);
  friend.visible = false;

  // ---- pose state
  const cur = new Float32Array(J), tgt = new Float32Array(J), gait = new Float32Array(J);
  let posed = false, moveW = 0, runW = 0, carryW = 0, faceNow: SqFace = "wary", glowK = 1, liftK = 1, arrowOn = false;
  const offA = rnd() * TAU;

  /** The resting stance: hunched, knees soft, arms hanging out a little from the shaggy flanks. */
  function rest(time: number, motion: boolean): void {
    tgt.fill(0);
    // (an arm's swing is against the leaning chest: -SP_X hangs it straight down)
    tgt[SP_X] = 0.3; tgt[NK_X] = -0.18; tgt[HD_X] = -0.05;
    tgt[LS_X] = -0.38; tgt[LS_Z] = 0.2; tgt[LE_X] = 0.28;
    tgt[RS_X] = -0.38; tgt[RS_Z] = -0.2; tgt[RE_X] = 0.28;
    tgt[LH_X] = -0.14; tgt[LK_X] = 0.28; tgt[RH_X] = -0.14; tgt[RK_X] = 0.28; tgt[LH_Z] = 0.06; tgt[RH_Z] = -0.06;
    if (motion) {
      tgt[HD_Z] = 0.12 * Math.sin(time * 0.31 + offA);
      tgt[SP_Y] = 0.05 * Math.sin(time * 0.23 + offA);
    }
  }

  function modePose(p: SqPoseIn, time: number, motion: boolean): void {
    rest(time, motion);
    const t = p.t;
    switch (p.mode) {
      case "peek": {
        const po = p.peek, side = p.side >= 0 ? 1 : -1;
        tgt[LH_X] = tgt[RH_X] = -0.6; tgt[LK_X] = tgt[RK_X] = 1.05;
        tgt[SP_X] = 0.42; tgt[SP_Z] = -side * 0.45 * po; tgt[R_X] = side * 0.7 * po; // head, shoulder and arm come out
        tgt[NK_X] = -0.32; tgt[HD_Z] = -side * 0.18 * po + (motion ? 0.05 * Math.sin(time * 1.7) : 0);
        // the arm away from the lean grips the trunk in front of it, the other hangs
        tgt[LS_X] = tgt[RS_X] = -0.45;
        if (side > 0) { tgt[RS_X] = -1.45; tgt[RS_Z] = -0.05; tgt[RE_X] = 0.75; } else { tgt[LS_X] = -1.45; tgt[LS_Z] = 0.05; tgt[LE_X] = 0.75; }
        break;
      }
      case "drink": {
        tgt[KNEEL] = 1;
        tgt[LH_X] = tgt[RH_X] = -0.25; tgt[LK_X] = tgt[RK_X] = 1.85; tgt[LH_Z] = 0.12; tgt[RH_Z] = -0.12;
        const a = frac(t / 3.2), up = smooth(0.35, 0.55, a) * (1 - smooth(0.78, 0.95, a));
        tgt[SP_X] = lerp(1.0, 0.6, up);
        tgt[NK_X] = lerp(-0.55, -0.35, up); tgt[HD_X] = lerp(0.1, -0.45, up);
        tgt[LS_X] = tgt[RS_X] = lerp(-1.3, -2.2, up);
        tgt[LS_Z] = lerp(0.14, -0.12, up); tgt[RS_Z] = -tgt[LS_Z];
        tgt[LE_X] = tgt[RE_X] = lerp(0.15, 2.05, up);
        tgt[JAW] = 0.12 * up;
        break;
      }
      case "sit": {
        tgt[SITW] = 1;
        tgt[LH_X] = tgt[RH_X] = -1.45; tgt[LK_X] = tgt[RK_X] = 1.35; tgt[LH_Z] = 0.2; tgt[RH_Z] = -0.2;
        tgt[SP_X] = p.face === "beam" ? 0.04 : 0.14; tgt[NK_X] = 0.02;
        tgt[LS_X] = tgt[RS_X] = -0.78; tgt[LS_Z] = 0.26; tgt[RS_Z] = -0.26; tgt[LE_X] = tgt[RE_X] = 0.72;
        if (p.wave) { tgt[RS_X] = -0.25; tgt[RS_Z] = -2.45 + (motion ? 0.32 * Math.sin(time * 7) : 0); tgt[RE_X] = 0.35; }
        if (p.hum > 0 && motion) { tgt[HD_Z] = 0.14 * p.hum * Math.sin(time * 2.4); tgt[SP_Z] = 0.05 * p.hum * Math.sin(time * 2.4 + 0.6); }
        tgt[JAW] = p.hum > 0 ? 0.05 + 0.04 * Math.sin(time * 4.8) : 0;
        break;
      }
      case "stomp": {
        tgt[LH_Z] = 0.16; tgt[RH_Z] = -0.16; tgt[LK_X] = tgt[RK_X] = 0.38;
        let up = 0, hit = 0;
        for (let i = 0; i < STOMP_THUDS.length; i++) {
          const d = t - STOMP_THUDS[i]!;
          up = Math.max(up, smooth(-0.45, -0.12, d) * (1 - smooth(-0.02, 0.05, d)));
          if (d >= 0 && d < 0.35) hit = Math.max(hit, 1 - d / 0.35);
        }
        tgt[LS_X] = tgt[RS_X] = lerp(lerp(-0.8, -2.75, up), -2.0, hit);
        tgt[LS_Z] = 0.12; tgt[RS_Z] = -0.12;
        tgt[LE_X] = tgt[RE_X] = lerp(0.45, 0.25, up);
        tgt[SP_X] = 0.25 - 0.25 * up + 0.35 * hit;
        tgt[RH_X] = -0.55 * up; tgt[RK_X] = 0.38 + 0.7 * up;
        tgt[JAW] = 0.35 * hit; tgt[NK_X] = -0.2 - 0.15 * up;
        break;
      }
      case "react": {
        const roarW = smooth(0.85, 1.05, t);
        if (p.react === "catch") {
          const grab = smooth(0, 0.1, t) * (1 - smooth(0.28, 0.42, t));
          const snap = smooth(0.28, 0.42, t) * (1 - roarW);
          tgt[RS_X] = lerp(tgt[RS_X]!, -1.95, grab); tgt[RS_Z] = lerp(tgt[RS_Z]!, -0.3, grab); tgt[RE_X] = lerp(tgt[RE_X]!, 0.3, grab);
          tgt[LS_X] = lerp(tgt[LS_X]!, -1.2, snap); tgt[RS_X] = lerp(tgt[RS_X]!, -1.2, snap);
          tgt[LS_Z] = lerp(tgt[LS_Z]!, -0.5, snap); tgt[RS_Z] = lerp(tgt[RS_Z]!, 0.5, snap);
          tgt[LE_X] = lerp(tgt[LE_X]!, 1.35, snap); tgt[RE_X] = lerp(tgt[RE_X]!, 1.35, snap);
        } else if (p.react === "glance") {
          const flinch = smooth(0, 0.08, t) * (1 - roarW);
          tgt[SP_X] = lerp(0.3, -0.2, flinch);
          tgt[LS_X] = tgt[RS_X] = lerp(-0.12, -1.45, flinch); tgt[LE_X] = tgt[RE_X] = lerp(0.28, 1.75, flinch);
          tgt[LS_Z] = lerp(0.2, -0.25, flinch); tgt[RS_Z] = -tgt[LS_Z];
        } else {
          const duck = smooth(0, 0.12, t) * (1 - smooth(0.9, 1.3, t)), side = p.side >= 0 ? 1 : -1;
          tgt[LH_X] = tgt[RH_X] = lerp(-0.14, -0.7, duck); tgt[LK_X] = tgt[RK_X] = lerp(0.28, 1.25, duck);
          tgt[R_X] = side * 0.55 * duck; tgt[SP_Z] = -side * 0.5 * duck; tgt[SP_X] = lerp(0.3, 0.6, duck);
        }
        if (p.react !== "dodge") {
          // the roar: arms flung out, chest up, mouth wide
          tgt[LS_X] = lerp(tgt[LS_X]!, -0.45, roarW); tgt[RS_X] = lerp(tgt[RS_X]!, -0.45, roarW);
          tgt[LS_Z] = lerp(tgt[LS_Z]!, 1.05, roarW); tgt[RS_Z] = lerp(tgt[RS_Z]!, -1.05, roarW);
          tgt[LE_X] = lerp(tgt[LE_X]!, 0.6, roarW); tgt[RE_X] = lerp(tgt[RE_X]!, 0.6, roarW);
          tgt[SP_X] = lerp(tgt[SP_X]!, 0.02, roarW); tgt[HD_X] = lerp(tgt[HD_X]!, -0.3, roarW);
          tgt[JAW] = 0.55 * roarW;
        } else tgt[JAW] = 0.25;
        break;
      }
      case "steal": {
        const reach = 1 - smooth(1.0, 1.4, t);
        tgt[SP_X] = lerp(0.35, 0.6, reach);
        tgt[LS_X] = tgt[RS_X] = lerp(-0.85, -1.5, reach);
        tgt[LS_Z] = lerp(-0.32, 0.1, reach); tgt[RS_Z] = -tgt[LS_Z];
        tgt[LE_X] = tgt[RE_X] = lerp(1.5, 0.25, reach);
        break;
      }
      default:
        break;
    }
  }

  /** The heavy ape walk and run (exact, by phase). */
  function gaitPose(p: SqPoseIn): void {
    gait.fill(0);
    const ph = p.phase, run = runW;
    const duty = lerp(0.6, 0.38, run), A = lerp(0.42, 0.55, run), K = lerp(0.95, 1.75, run);
    let sL = 0, sR = 0;
    for (let i = 0; i < 2; i++) {
      const u = frac(ph + i * 0.5);
      const s = u < duty ? 1 - (2 * u) / duty : -1 + 2 * smooth(0, 1, (u - duty) / (1 - duty));
      const knee = 0.22 + (u < duty ? 0.3 * run * Math.sin((Math.PI * u) / duty) : K * Math.sin((Math.PI * (u - duty)) / (1 - duty)));
      gait[i === 0 ? LH_X : RH_X] = -A * s - 0.08;
      gait[i === 0 ? LK_X : RK_X] = knee;
      if (i === 0) sL = s; else sR = s;
    }
    gait[LH_Z] = 0.06; gait[RH_Z] = -0.06;
    const armA = lerp(0.45, 1.05, run), w = TAU * ph;
    const lean = lerp(0.32, 0.58, run);
    gait[SP_X] = lean + 0.04 * Math.sin(2 * w);
    gait[LS_X] = -armA * sR - lean - 0.1; gait[RS_X] = -armA * sL - lean - 0.1;
    gait[LS_Z] = 0.2 + 0.15 * run; gait[RS_Z] = -0.2 - 0.15 * run;
    gait[LE_X] = lerp(0.35, 1.1, run) + 0.35 * Math.max(0, sR); gait[RE_X] = lerp(0.35, 1.1, run) + 0.35 * Math.max(0, sL);
    gait[SP_Y] = (0.14 - 0.04 * run) * Math.sin(w);
    gait[SP_Z] = (0.07 - 0.04 * run) * Math.sin(w);
    gait[NK_X] = -lean * 0.6; gait[HD_X] = -0.06 + 0.05 * Math.sin(2 * w);
    gait[JAW] = 0.18 * run * (0.5 + 0.5 * Math.sin(2 * w));
    if (carryW > 0) {
      // the bundle hugged to the chest: the arms stay with it
      for (let i = 0; i < CARRY_ARMS.length; i += 2) {
        const j = CARRY_ARMS[i]!;
        gait[j] = lerp(gait[j]!, CARRY_ARMS[i + 1]!, carryW);
      }
    }
  }

  /** A joint now: the eased mode pose blended into the exact gait by how much it moves. */
  const v = (i: number): number => lerp(cur[i]!, gait[i]!, moveW);

  const ROT_ORDER = "YXZ";
  for (const n of [spine, chest, neck, head, ...arms.map((a) => a.sh), ...legs.map((l) => l.hip)]) n.rotation.order = ROT_ORDER;

  function pose(p: SqPoseIn, time: number, dt: number, motion: boolean): void {
    group.visible = p.mode !== "hidden";
    if (!group.visible) { posed = false; return; }
    const h = dt > 0 ? dt : 0;
    const snap = !posed;
    posed = true;
    const kS = snap ? 1 : 1 - Math.exp(-h * 9);
    const moving = p.speed > 0.2 ? 1 : 0;
    moveW += (moving - moveW) * (snap ? 1 : 1 - Math.exp(-h * 12));
    runW += (smooth(1.8, 4.0, p.speed) - runW) * (snap ? 1 : 1 - Math.exp(-h * 6));
    const carry = p.carry || (p.mode === "steal" && p.t > 1.1);
    carryW += ((carry ? 1 : 0) - carryW) * kS;
    modePose(p, time, motion);
    for (let i = 0; i < J; i++) cur[i] = cur[i]! + (tgt[i]! - cur[i]!) * kS;
    gaitPose(p);

    // legs, and the hips' height that keeps the lower foot on the ground (or on the bench)
    let reachDown = 0;
    for (let i = 0; i < 2; i++) {
      const L = legs[i]!;
      const hx = v(i === 0 ? LH_X : RH_X), kx = v(i === 0 ? LK_X : RK_X), hz = v(i === 0 ? LH_Z : RH_Z);
      L.hip.rotation.set(hx, 0, hz);
      L.knee.rotation.x = kx;
      const kneel = v(KNEEL);
      L.ankle.rotation.x = -(hx + kx) * (1 - kneel) + 0.5 * kneel;
      reachDown = Math.max(reachDown, (L1 * Math.cos(hx) + L2 * Math.cos(hx + kx)) * Math.cos(hz));
    }
    const ground = HIP_DROP + FOOT_H * (1 - v(KNEEL)) + reachDown;
    const flight = 0.06 * runW * moveW * Math.sin(TAU * p.phase) ** 2;
    root.position.set(v(R_X), lerp(ground, SEAT_HY, v(SITW)) + flight, 0);

    spine.rotation.set(v(SP_X), v(SP_Y), v(SP_Z));
    const breath = motion ? (moveW > 0.5 ? 0.035 * runW : 0.015) * Math.sin(time * (moveW > 0.5 ? 9 : 2.2) + offA) : 0;
    chest.scale.set(1 + breath, 1 + breath * 0.5, 1 + breath);
    neck.rotation.set(v(NK_X), 0, 0);
    head.rotation.set(v(HD_X), 0, v(HD_Z));
    jaw.rotation.x = v(JAW);
    arms[0]!.sh.rotation.set(v(LS_X), 0, v(LS_Z));
    arms[0]!.el.rotation.x = -v(LE_X);
    arms[1]!.sh.rotation.set(v(RS_X), 0, v(RS_Z));
    arms[1]!.el.rotation.x = -v(RE_X);
    bundle.visible = carryW > 0.5;

    // the arrow it caught: whole in its hands, then snapped in two
    const catching = p.mode === "react" && p.react === "catch" && p.t > 0.12 && p.t < 1.4;
    arrowOn = catching;
    for (let i = 0; i < 2; i++) {
      const half = arrowHalves[i]!;
      half.visible = catching;
      if (catching) half.rotation.set(0, (i === 0 ? 1 : -1) * 1.2 * smooth(0.36, 0.48, p.t), 0);
    }

    // the face
    if (p.face !== faceNow) {
      faceNow = p.face;
      wary.visible = faceNow === "wary";
      friend.visible = !wary.visible;
    }
    const beam = faceNow === "beam" ? 1 : 0;
    const blink = motion && (time + offA) % 4.3 < 0.12 ? 0.15 : 1;
    eyes.scale.set(1 + 0.12 * beam, (1 + 0.14 * beam) * blink, 1 + 0.12 * beam);
    smile.scale.set(1 + 0.15 * beam, 1 + 0.3 * beam + 0.1 * Math.min(1, v(JAW) * 4), 1);
    cheeks.position.y = 0.014 * beam;
    roar.visible = wary.visible && v(JAW) > 0.12;
  }

  wary.visible = true;
  return {
    group,
    pose,
    tris,
    setGlow(kk: number, lift = 1): void {
      const g = Math.max(0, Math.min(1.5, Number.isFinite(kk) ? kk : 1));
      const l = Math.max(0, Math.min(1, Number.isFinite(lift) ? lift : 1));
      if (g === glowK && l === liftK) return;
      glowK = g;
      liftK = l;
      glowMat.color.setScalar(g);
      // the eyeshine and the night lift belong to the night (glow 1); by day (0.6) they all but go; the lift also goes
      // by a lit fire (`lift` 0), whose own light is warm enough
      const night = Math.max(0, Math.min(1, (g - 0.5) * 2));
      shineMat.opacity = 0.6 * night;
      mat.emissive.setHex(MOON_LIFT).multiplyScalar(night * l);
      hairMat.emissive.copy(mat.emissive);
    },
    probe: () => ({ face: faceNow, blueEyes: friend.visible, carry: bundle.visible, arrow: arrowOn }),
    dispose(): void {
      group.removeFromParent();
      for (const g of geos) g.dispose();
      for (const m of mats) m.dispose();
    },
  };
}
