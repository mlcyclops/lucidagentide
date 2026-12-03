// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_gait.ts - P-WORLDS.KG15 (ADR-0720): a procedural walk and run for any avatar in the Knowledge
// World (the mini Lucid and every Agent World figure), found by structure alone like the KG13 arms.
//
// - `findGaitRig(root, height)`: the legs are the lowest mirrored pair of joint chains hanging down whose ends reach the
//   ground (the chain's last joint, or the lowest solid mesh under it, within 15% of `height` of the figure's lowest
//   point). Two links (hip, knee) with the boot a mesh under the knee is the mini Lucid (the hip swings and the knee
//   bends); a third joint (the ankle) is the Agent Worlds' foot, kept level. Two such pairs at about the same height
//   and well apart in z are a quadruped (front = larger z); the arms come from `findArms` (null when absent). Neither
//   legs: "none" (a blob, a robot on a wheel). Call it with the figure standing (heights and lengths are measured in
//   its current pose, in world units).
// - The cycle (phase p, the left leg; the right leg at p + 0.5): the foot's forward offset from the hip is driven, not
//   the hip angle: in stance (p 0.25 to 0.75) it runs linearly from +D to -D, which is exactly the distance the group
//   travels in half a cycle (D = legLen * sin A, the stride S = 4 D = 4 legLen sin A), so the planted foot does not
//   slide whatever the knee does; in swing (p 0.75 to 1.25) it follows a cubic Hermite from -D to +D that meets the
//   stance's slope at both ends (no jerk at lift-off or touch-down). The hip angle is then solved so the ankle (the
//   end of a one-link leg) lands on that offset with the knee as bent: the knee bends in swing (B * sin(pi * q^0.75),
//   q the swing's progress: peaking early, straight at touch-down) and flexes a little in stance (F * sin(pi * s)).
//   The foot joint is counter-rotated level. The pelvis `bob` is the exact drop that keeps the lower of the two stance
//   feet on the ground, `lean` the forward pitch. A negative X rotation swings a limb forward, a positive knee X bends
//   the shin back (both rig shapes). Walk A = 0.50, B = 1.00, F = 0.10; run A = 0.68, B = 1.35, F = 0.45 (a clear
//   stride and a heel kicking up behind, which reads from the follow camera behind the figure); a quadruped
//   trots (diagonal pairs) with A = 0.45 (0.70), B = 0.75 (1.25), F = 0.06 (0.20) and no lean.
// - The trunk (the joints below the root that hold every hip) is held at its rest rotation while walking, so a figure
//   that turns its body as it idles (a reindeer looking about) swings its legs along its path, not across it.
// - Each joint's local quaternion is slerped from what the figure set this frame (or, when the figure does not rewrite
//   it, the pose it had before we first wrote it) toward the pure X rotation of the gait by the eased weight.
// Nothing is allocated per frame (module scratch; joint memory is made at the find).

import * as THREE from "three";
import { downLink, figureFrame, findArms, isJoint, limbPairs, type ArmChain, type ArmRig } from "./kgw_harmonica_hold.ts";

export interface LegChain {
  hip: THREE.Object3D;            // swings forward and back (X)
  knee: THREE.Object3D | null;    // bends (X); null for a leg without one (never from the find)
  foot: THREE.Object3D | null;    // kept level (counter-rotated) when the leg has a foot joint
  upper: number; lower: number;   // world lengths at the find (hip to knee, knee to the foot joint or the boot's bottom)
  side: 1 | -1;                   // 1 the figure's left (+x)
}
export type GaitRig =
  | { kind: "biped"; l: LegChain; r: LegChain; arms: ArmRig | null; legLen: number; height: number; trunk: THREE.Object3D[] }
  | { kind: "quad"; fl: LegChain; fr: LegChain; bl: LegChain; br: LegChain; legLen: number; height: number; trunk: THREE.Object3D[] }
  | { kind: "none"; legLen: number; height: number; seated?: true };   // a blob, a robot on a wheel: it bobs; a seated rider (a driver, a gamer in a chair) glides

export interface GaitState {
  phase: number;    // 0..1 through one full cycle (two steps)
  weight: number;   // 0..1, the gait's blend over the figure's own pose (eases in 0.2 s, out 0.25 s)
  speed: number;    // smoothed ground speed (m/s)
  run: number;      // 0..1, walk to run blend
  bob: number;      // this frame's vertical offset for the group (m; <= 0 for legs, a hop >= 0 for "none")
  lean: number;     // this frame's forward pitch for the group (rad, + pitches forward: rotation.x)
}

const WEIGHT_IN = 0.2, WEIGHT_OUT = 0.25, RUN_EASE = 8, SPEED_EASE = 10;
const TAU = Math.PI * 2;

export function newGait(): GaitState {
  return { phase: 0, weight: 0, speed: 0, run: 0, bob: 0, lean: 0 };
}

// ---------------------------------------------------------------------------------------------- finding the legs

const _frame = new THREE.Matrix4(), _a = new THREE.Vector3(), _b = new THREE.Vector3(), _c = new THREE.Vector3();
const _lv = new THREE.Vector3(), _box = new THREE.Box3();

/** A mesh that is really there (not a glow, a streak or a ghost). */
function solid(m: THREE.Mesh): boolean {
  if (m instanceof THREE.InstancedMesh) return false;
  const mt = m.material as THREE.Material | THREE.Material[] | undefined;
  const mat = Array.isArray(mt) ? mt[0] : mt;
  return !mat || !(mat.blending === THREE.AdditiveBlending || (mat.transparent && mat.opacity < 0.6));
}

/** The lowest world y of the visible joints and solid meshes at or under `o`. */
function lowest(o: THREE.Object3D): number {
  if (!o.visible) return Infinity;
  let y = Infinity;
  if (o instanceof THREE.Mesh) {
    if (solid(o)) {
      const g = o.geometry;
      if (!g.boundingBox) g.computeBoundingBox();
      if (g.boundingBox) y = _box.copy(g.boundingBox).applyMatrix4(o.matrixWorld).min.y;
    }
  } else if (isJoint(o)) y = o.getWorldPosition(_lv).y;
  for (const c of o.children) { const v = lowest(c); if (v < y) y = v; }
  return y;
}

interface Built { leg: LegChain; bottom: number }

/** One leg from its hip: the link under it is the knee, the link under that (when there is one) the foot joint. */
function buildLeg(hip: THREE.Object3D, side: 1 | -1): Built | null {
  const knee = downLink(hip);
  if (!knee) return null;
  const foot = downLink(knee);
  hip.getWorldPosition(_a); knee.getWorldPosition(_b);
  const upper = _a.distanceTo(_b);
  const bottom = lowest(foot ?? knee);
  const lower = foot ? _b.distanceTo(foot.getWorldPosition(_c)) : _b.y - bottom;
  if (!(upper > 1e-4) || !(lower > 1e-4)) return null;
  return { leg: { hip, knee, foot, upper, lower, side }, bottom };
}

interface Cand { l: LegChain; r: LegChain; x: number; y: number; z: number }

const within = (o: THREE.Object3D, anc: THREE.Object3D): boolean => {
  for (let n = o.parent; n; n = n.parent) if (n === anc) return true;
  return false;
};

interface JointMem { base: THREE.Quaternion; out: THREE.Quaternion }
const mem = new WeakMap<THREE.Object3D, JointMem>();

function remember(j: THREE.Object3D): JointMem {
  let m = mem.get(j);
  if (!m) { m = { base: j.quaternion.clone(), out: j.quaternion.clone() }; mem.set(j, m); }
  return m;
}

function rememberLeg(leg: LegChain): void {
  remember(leg.hip);
  if (leg.knee) remember(leg.knee);
  if (leg.foot) remember(leg.foot);
}

/** A thigh further than this from straight down (rad, about 52 degrees) in the figure's rest pose: it sits. */
const SEATED = 0.9;

/** Whether both thighs of a pair run forward rather than down in the figure's current pose (it sits; one thigh
 *  forward is a kneel or a lunge, which walks). */
function thighsForward(l: LegChain, r: LegChain, frame: THREE.Matrix4): boolean {
  for (const leg of [l, r]) {
    if (!leg.knee) return false;
    leg.knee.getWorldPosition(_a).applyMatrix4(frame).sub(leg.hip.getWorldPosition(_b).applyMatrix4(frame));
    if (!(_a.lengthSq() > 1e-12) || Math.acos(Math.max(-1, Math.min(1, -_a.y / _a.length()))) <= SEATED) return false;
  }
  return true;
}

/** A biped sitting in its own idle pose (a driver eases into its cart, a gamer into its chair after the find in the
 *  rest pose): call when each walk starts (a figure that only kneels for a moment of its idle walks the next time).
 *  Allocation-free. */
export function sitsNow(root: THREE.Object3D, rig: GaitRig): boolean {
  if (rig.kind !== "biped") return false;
  root.updateMatrixWorld(true);
  return thighsForward(rig.l, rig.r, figureFrame(root, _frame)) && seatUnder(root, rig);
}

const _sb = new THREE.Box3();
/** Something the figure sits on (a chair, a cart's seat): a visible solid mesh outside its body (not under the pelvis,
 *  the nearest joint holding both hips) whose box spans the middle of the hips across the ground and tops out just
 *  under them. A crouch or a kneel has nothing there, so it walks. Called once as a walk starts. */
function seatUnder(root: THREE.Object3D, rig: Extract<GaitRig, { kind: "biped" }>): boolean {
  let body: THREE.Object3D | null = null;
  for (let n = rig.l.hip.parent; n && n !== root && !body; n = n.parent) if (within(rig.r.hip, n)) body = n;
  if (!body) return false;
  const mid = hipMiddle(rig, _lv);
  if (!mid) return false;
  const h = rig.height, lo = mid.y - 0.35 * h, hi = mid.y + 0.05 * h;
  let found = false;
  root.traverse((o) => {
    if (found || !(o instanceof THREE.Mesh) || !o.visible || !solid(o) || o === body || within(o, body!)) return;
    for (let p: THREE.Object3D | null = o; p && p !== root; p = p.parent) if (!p.visible) return;
    if (!o.geometry.boundingBox) o.geometry.computeBoundingBox();
    const bb = o.geometry.boundingBox;
    if (!bb) return;
    _sb.copy(bb).applyMatrix4(o.matrixWorld);
    if (mid.x >= _sb.min.x && mid.x <= _sb.max.x && mid.z >= _sb.min.z && mid.z <= _sb.max.z && _sb.max.y >= lo && _sb.max.y <= hi) found = true;
  });
  return found;
}

/** Each trunk joint's rotation while walking: its rest rotation (at the find), the top one turned square. */
const restQ = new WeakMap<THREE.Object3D, THREE.Quaternion>();

/** The trunk: the figure's own joints between its root and every hip (the pelvis, and for a quadruped built on a
 *  biped rig the spine its forelegs hang from). A figure turns them as it idles (a reindeer looks about, a figure
 *  twists to scan, a badger rears up on its hind legs); the gait holds them at rest so all four feet stay down and
 *  the legs swing along the way it goes. */
function trunkOf(root: THREE.Object3D, hips: THREE.Object3D[], l: THREE.Object3D, r: THREE.Object3D, frame: THREE.Matrix4): THREE.Object3D[] {
  const out: THREE.Object3D[] = [];
  let top: THREE.Object3D | undefined;
  for (const h of hips) {
    for (let n = h.parent; n && n !== root; n = n.parent) {
      if (out.includes(n)) continue;
      out.push(n);
      restQ.set(n, n.quaternion.clone());
      remember(n);
    }
  }
  // the highest of them holding every hip (the body) carries the square turn below
  for (let n = hips[0]!.parent; n && n !== root; n = n.parent) if (hips.every((h) => within(h, n))) top = n;
  // a body built turned on its root (a reindeer posed three-quarters on): the joint under the root turns square, so
  // the hips' left-right line runs across the way the figure goes
  if (top) {
    l.getWorldPosition(_a).applyMatrix4(frame).sub(r.getWorldPosition(_b).applyMatrix4(frame));
    const yaw = Math.atan2(-_a.z, _a.x);
    if (Math.abs(yaw) > 0.03) restQ.get(top)!.premultiply(new THREE.Quaternion().setFromAxisAngle(_c.set(0, 1, 0), -yaw));
  }
  return out;
}

/** Finds the legs and arms by structure (see the header). `height` is the standing height in world units. */
export function findGaitRig(root: THREE.Object3D, height: number): GaitRig {
  const none: GaitRig = { kind: "none", legLen: 0.5 * height, height };
  if (!(height > 0)) return none;
  const frame = figureFrame(root, _frame);
  const floor = lowest(root), near = 0.15 * height;
  if (!Number.isFinite(floor)) return none;
  const cands: Cand[] = [];
  for (const p of limbPairs(root, frame)) {
    const xa = p.a.getWorldPosition(_a).applyMatrix4(frame).x, xb = p.b.getWorldPosition(_b).applyMatrix4(frame).x;
    const l = buildLeg(xa >= xb ? p.a : p.b, 1), r = buildLeg(xa >= xb ? p.b : p.a, -1);
    if (!l || !r || !l.leg.foot !== !r.leg.foot) continue;
    if (Math.max(l.bottom, r.bottom) - floor > near) continue;
    if (Math.min(l.leg.upper + l.leg.lower, r.leg.upper + r.leg.lower) < 0.1 * height) continue;
    const pa = l.leg.hip.getWorldPosition(_a).applyMatrix4(frame), pb = r.leg.hip.getWorldPosition(_b).applyMatrix4(frame);
    cands.push({ l: l.leg, r: r.leg, x: (pa.x + pb.x) / 2, y: (pa.y + pb.y) / 2, z: (pa.z + pb.z) / 2 });
  }
  // a toe or an ankle pair hung under a leg is part of that leg
  const legs = cands.filter((c) => !cands.some((o) => o !== c && (within(c.l.hip, o.l.hip) || within(c.l.hip, o.r.hip))));
  legs.sort((m, n) => m.y - n.y);
  // a figure with a small companion (a handler and the dog at heel, beside it): the legs of the figure itself, the
  // longest, win over the companion's; the companion then stands beside it and is carried (carriedProps)
  const len = (c: Cand): number => Math.min(c.l.upper + c.l.lower, c.r.upper + c.r.lower);
  const tallest = legs.reduce<Cand | undefined>((m, c) => (!m || len(c) > len(m) ? c : m), undefined);
  const low = legs[0];
  const first = tallest && low && len(tallest) >= 1.4 * len(low) && Math.hypot(tallest.x - low.x, tallest.z - low.z) > 0.25 * height ? tallest : low;
  if (!first) return none;
  // a second pair ahead or behind at the same height, about as long: a quadruped (an upright creature's long flippers
  // over its stubby feet are arms, not forelegs)
  const mate = legs.find((c) => c !== first && Math.abs(c.y - first.y) <= 0.15 * height && Math.abs(c.z - first.z) >= 0.1 * height &&
    len(c) <= 1.6 * len(first) && len(first) <= 1.6 * len(c));
  if (mate) {
    const f = first.z >= mate.z ? first : mate, b = f === first ? mate : first;
    // the shortest leg sets the stride, so every foot reaches the stance offset it is given (a longer average left a
    // short front leg straining at full stretch, its foot sliding)
    const legLen = Math.min(f.l.upper + f.l.lower, f.r.upper + f.r.lower, b.l.upper + b.l.lower, b.r.upper + b.r.lower);
    for (const l of [f.l, f.r, b.l, b.r]) rememberLeg(l);
    return { kind: "quad", fl: f.l, fr: f.r, bl: b.l, br: b.r, legLen, height, trunk: trunkOf(root, [f.l.hip, f.r.hip, b.l.hip, b.r.hip], f.l.hip, f.r.hip, frame) };
  }
  // a figure that sits (a driver in its cart, a gamer in a chair): its thighs run forward, not down; swinging them
  // would kick inside its seat, so it rides along without a gait
  if (thighsForward(first.l, first.r, frame)) return { ...none, seated: true };
  const arms = findArms(root, height);
  rememberLeg(first.l); rememberLeg(first.r);
  if (arms) for (const c of [arms.l, arms.r]) { remember(c.sh); remember(c.el); }
  return { kind: "biped", l: first.l, r: first.r, arms, legLen: (first.l.upper + first.l.lower + first.r.upper + first.r.lower) / 2, height, trunk: trunkOf(root, [first.l.hip, first.r.hip], first.l.hip, first.r.hip, frame) };
}

// ------------------------------------------------------------------------------------------------- speeds and step

const walkSpeed = (rig: GaitRig): number => Math.min(1.9, Math.max(0.8, 1.9 * rig.legLen));

/** Walk and run speeds for a rig (m/s), from its leg length: walk = clamp(1.9 * legLen, 0.8, 1.9), run = 2.4 * walk
 *  (P-WORLDS.KG16: was 2.2; clicked walks run). */
export function gaitSpeeds(rig: GaitRig): { walk: number; run: number } {
  const walk = walkSpeed(rig);
  return { walk, run: 2.4 * walk };
}

/** The hip swing amplitude A (rad) at a run blend; the stride is S = 4 * legLen * sin A. */
function swingA(rig: GaitRig, run: number): number {
  return rig.kind === "quad" ? 0.45 + 0.25 * run : 0.5 + 0.18 * run;
}

/** Advance: `dist` is the ground distance the group moved this frame (world m), `moving` whether it is under way,
 *  `run` 0..1; `motion` false (reduced motion) snaps the weight, the run blend and the speed instead of easing. The
 *  phase advances by dist / stride, so the planted foot does not slide. */
export function stepGait(st: GaitState, rig: GaitRig, dist: number, dt: number, moving: boolean, run: number, motion: boolean): void {
  const d = dt > 0 ? dt : 0, goal = moving ? 1 : 0, r = run < 0 ? 0 : run > 1 ? 1 : run, w = st.weight;
  if (motion) {
    st.weight = goal > w ? Math.min(1, w + d / WEIGHT_IN) : goal < w ? Math.max(0, w - d / WEIGHT_OUT) : w;
    st.run += (r - st.run) * Math.min(1, d * RUN_EASE);
    st.speed += ((d > 0 ? dist / d : 0) - st.speed) * Math.min(1, d * SPEED_EASE);
  } else {
    st.weight = goal;
    st.run = r;
    st.speed = d > 0 ? dist / d : 0;
  }
  if (dist > 0) {
    const stride = 4 * rig.legLen * Math.sin(swingA(rig, st.run));
    if (stride > 1e-6) { st.phase += dist / stride; st.phase -= Math.floor(st.phase); }
  }
}

// ------------------------------------------------------------------------------------------------------ the pose

const _g = new THREE.Quaternion();

/** Slerps `j` from the figure's own pose toward the pure X rotation `ang` by `sw`. */
function blend(j: THREE.Object3D, ang: number, sw: number): void {
  const h = ang * 0.5;
  blendTo(j, _g.set(Math.sin(h), 0, 0, Math.cos(h)), sw);
}

/** Slerps `j` from the figure's own pose toward `q` by `sw`. */
function blendTo(j: THREE.Object3D, q: THREE.Quaternion, sw: number): void {
  const m = remember(j);
  if (!j.quaternion.equals(m.out)) m.base.copy(j.quaternion); // the figure wrote it this frame
  j.quaternion.copy(m.base).slerp(q, sw);
  m.out.copy(j.quaternion);
}

/** Puts back the figure's own pose where it does not rewrite the joint every frame (the gait's weight reached 0). */
function release(j: THREE.Object3D | null): void {
  if (!j) return;
  const m = mem.get(j);
  if (m && j.quaternion.equals(m.out) && !m.out.equals(m.base)) { j.quaternion.copy(m.base); m.out.copy(m.base); }
}

function releaseLeg(leg: LegChain): void { release(leg.hip); release(leg.knee); release(leg.foot); }

const wrap = (x: number): number => x - Math.floor(x);

/** One leg at its own phase `pl`: the ankle's forward offset z from the hip, the knee bend k, the hip angle solved so
 *  the ankle lands on z. Returns how far the leg's reach falls short of straight (the pelvis must drop that far for
 *  this foot to touch the ground). */
function driveLeg(leg: LegChain, pl: number, D: number, B: number, F: number, sw: number): number {
  let z: number, k: number;
  if (pl >= 0.25 && pl < 0.75) {
    const s = (pl - 0.25) * 2;
    z = D * (1 - 2 * s);
    k = F * Math.sin(Math.PI * s);
  } else {
    const q = (pl >= 0.75 ? pl - 0.75 : pl + 0.25) * 2;
    z = D * (((-8 * q + 12) * q - 2) * q - 1);
    k = B * Math.sin(Math.PI * Math.pow(q, 0.75));
  }
  const l1 = leg.upper, l2 = leg.lower;
  const c = l1 + l2 * Math.cos(k), sn = l2 * Math.sin(k);
  const ratio = z / Math.sqrt(c * c + sn * sn);
  const th = Math.asin(ratio < -1 ? -1 : ratio > 1 ? 1 : ratio) + Math.atan2(sn, c);
  blend(leg.hip, -th, sw);
  if (leg.knee) blend(leg.knee, k, sw);
  if (leg.foot) blend(leg.foot, th - k, sw);
  return l1 + l2 - (l1 * Math.cos(th) + l2 * Math.cos(th - k));
}

/** An arm opposite its same-side leg (phase `pl`): back when that leg is forward, the elbow bent more as it comes forward. */
function driveArm(arm: ArmChain, pl: number, swing: number, bend: number, sw: number): void {
  const s = Math.sin(TAU * pl);
  blend(arm.sh, swing * s, sw);
  blend(arm.el, -bend * (0.8 + 0.4 * Math.max(0, -s)), sw);
}

/** Write the pose: each joint's local quaternion slerped from what the figure set this frame toward the gait pose by
 *  st.weight (call after the figure's update). Sets st.bob and st.lean for the caller to apply to the group.
 *  Allocation-free. */
export function applyGait(rig: GaitRig, st: GaitState): void {
  const w = st.weight;
  if (!(w > 0)) {
    st.bob = 0; st.lean = 0;
    if (rig.kind !== "none") for (const j of rig.trunk) release(j);
    if (rig.kind === "biped") {
      releaseLeg(rig.l); releaseLeg(rig.r);
      if (rig.arms) { release(rig.arms.l.sh); release(rig.arms.l.el); release(rig.arms.r.sh); release(rig.arms.r.el); }
    } else if (rig.kind === "quad") { releaseLeg(rig.fl); releaseLeg(rig.fr); releaseLeg(rig.bl); releaseLeg(rig.br); }
    return;
  }
  const sw = w * w * (3 - 2 * w), run = st.run, p = st.phase, a = swingA(rig, run);
  if (rig.kind === "none") {
    st.bob = rig.seated ? 0 : 0.06 * rig.height * (1 + 0.5 * run) * Math.abs(Math.sin(TAU * p)) * sw;
    st.lean = 0;
    return;
  }
  for (const j of rig.trunk) { const q = restQ.get(j); if (q) blendTo(j, q, sw); }
  const D = rig.legLen * Math.sin(a), B = rig.kind === "quad" ? 0.75 + 0.5 * run : 1.0 + 0.35 * run;
  const p2 = wrap(p + 0.5);
  if (rig.kind === "quad") {
    const F = 0.06 + 0.14 * run;
    const drop = Math.min(driveLeg(rig.fl, p, D, B, F, sw), driveLeg(rig.br, p, D, B, F, sw), driveLeg(rig.fr, p2, D, B, F, sw), driveLeg(rig.bl, p2, D, B, F, sw));
    st.bob = -drop * sw;
    st.lean = 0;
    return;
  }
  const F = 0.1 + 0.35 * run;
  const drop = Math.min(driveLeg(rig.l, p, D, B, F, sw), driveLeg(rig.r, p2, D, B, F, sw));
  if (rig.arms) {
    const swing = 0.85 * a, bend = 0.35 + 0.55 * run;
    driveArm(rig.arms.l, p, swing, bend, sw);
    driveArm(rig.arms.r, p2, swing, bend, sw);
  }
  st.bob = -drop * sw;
  st.lean = (0.04 + 0.1 * run) * Math.min(1, st.speed / (0.5 * walkSpeed(rig))) * sw;
}

const _fq = new THREE.Quaternion();

/** The end of a leg (its foot) in world space, for the slip measure: the foot joint, else the knee's end (down the
 *  shin by `lower`, where the boot's bottom is). */
export function footPoint(leg: LegChain, out: THREE.Vector3): THREE.Vector3 {
  if (leg.foot) return leg.foot.getWorldPosition(out);
  const j = leg.knee ?? leg.hip;
  j.getWorldPosition(out);
  j.getWorldQuaternion(_fq);
  return out.add(_c.set(0, -leg.lower, 0).applyQuaternion(_fq));
}

const _pb = new THREE.Box3(), _pc = new THREE.Vector3(), _po = new THREE.Vector3();
/** The middle of a rig's hips in world space (null for "none"): where the figure stands, which is not always its
 *  origin (a flight deck crew member stands beside the jet the figure is built around). */
export function hipMiddle(rig: GaitRig, out: THREE.Vector3): THREE.Vector3 | null {
  if (rig.kind === "none") return null;
  const hips = rig.kind === "biped" ? [rig.l.hip, rig.r.hip] : [rig.fl.hip, rig.fr.hip, rig.bl.hip, rig.br.hip];
  out.set(0, 0, 0);
  for (const h of hips) out.add(h.getWorldPosition(_c));
  return out.divideScalar(hips.length);
}

/** What a figure keeps beside it rather than on its body (a chef's stove, a gamer's desk, a bike, a dog on a lead, a
 *  crew member's jet): the branches of its tree that hold none of the rig's joints and stand away from its middle
 *  (their center more than a quarter of its height out, across the ground, from the middle of its hips or shoulders,
 *  not its origin). They would slide along beside a walking figure, so the scene puts them away while it walks.
 *  Nothing under a hip or a shoulder is ever one: that is the limb and what it holds (P-WORLDS.5, ADR-0736).
 *  Allocates (called once per figure). */
export function carriedProps(root: THREE.Object3D, rig: GaitRig, height: number): THREE.Object3D[] {
  // a quadruped's head and tail reach far out from its middle: they are its body, and it carries nothing
  if (rig.kind === "quad") return [];
  const joints: THREE.Object3D[] = [];
  const legs = rig.kind === "biped" ? [rig.l, rig.r] : [];
  for (const g of legs) joints.push(g.hip);
  if (rig.kind === "biped" && rig.arms) joints.push(rig.arms.l.sh, rig.arms.r.sh);
  if (rig.kind === "none") { const arms = findArms(root, height); if (arms) joints.push(arms.l.sh, arms.r.sh); } // a seated rider
  if (!joints.length) return [];
  // the body's path: every object from the root down to a joint; what hangs under a hip or a shoulder is that limb
  // (P-WORLDS.5: a small, wide figure's legs or claws reach out past a quarter of its height and were put away)
  const path = new Set<THREE.Object3D>(), limbs = new Set<THREE.Object3D>(joints);
  for (const j of joints) for (let o: THREE.Object3D | null = j; o && o !== root.parent; o = o.parent) path.add(o);
  root.updateMatrixWorld(true);
  _po.set(0, 0, 0);
  for (const j of joints) _po.add(j.getWorldPosition(_c));
  _po.divideScalar(joints.length);
  const out: THREE.Object3D[] = [];
  const visit = (o: THREE.Object3D): void => {
    for (const c of o.children) {
      if (path.has(c)) { if (!limbs.has(c)) visit(c); continue; }
      // hidden branches count too: a figure may show its prop only from its first update (a crew member's jet);
      // the scene puts away only what is shown, and shows again only what it put away
      _pb.setFromObject(c);
      if (_pb.isEmpty()) continue;
      _pb.getCenter(_pc);
      if (Math.hypot(_pc.x - _po.x, _pc.z - _po.z) > 0.25 * height) out.push(c);
    }
  };
  visit(root);
  return out;
}
