// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_harmonica_hold.ts - P-WORLDS.KG13 (ADR-0717 follow-up): the avatar's hands on the campfire
// harmonica, for any figure, without names or a contract change.
//
// - `findArms(root, height, below?)`: finds the arms by structure alone. Joints are the non-mesh objects (groups,
//   bones). A limb is a pair of sibling joints mirrored across the parent's x (their local x opposite and well apart,
//   their y and z alike) where each has a chain of joint links hanging down (each link's local offset mostly -Y): the
//   arms need two links (elbow, then hand), legs one or more. Heights and lengths are taken in the figure's frame
//   (the root's position and yaw, its scale kept) in its current pose. The arms are the highest pair that is
//   - two links deep, with a reach (upper + fore) of 12% to 70% of `height` (the standing height),
//   - at least 12% of the height apart at the shoulders (hair tails and braids hang close together),
//   - under `below` (the scene passes the mouth's height; default 86% of the height: nothing hung from the head),
//   - above another limb pair by at least 12% of the height (the legs: a quadruped's four legs hang level, so it has
//     no arms here).
//   The left arm is the one on the figure's +x (the figures face +z with +x their left). Null: no arms (a blob, a
//   quadruped, a mascot); the harmonica then floats as before.
// - `solveArm(arm, target, pole, weight?)`: an analytic two-bone IK in world space, written into the joints' local
//   quaternions: the reach clamped to 98% of the arm, the elbow bent toward the pole, each bone turned from its rest
//   axis (the child joint's offset, not a fixed -Y) by the shortest arc, expressed in its parent's frame, blended by
//   `weight` from the pose the figure set this frame. Returns the hand joint's distance to the target.
// - `cupHand(arm, at, weight)`: bends the wrist (from the hand's own rest) up to 0.45 rad toward a point, so the
//   palms close around the harmonica; `weight` 0 puts the hand back.
// - The limb search itself (`isJoint`, `downLink`, `chainOf`, `figureFrame`, `limbPairs`) is exported and shared with
//   the gait (kgw_gait.ts, KG15), which finds the legs among the same mirrored pairs.
// Nothing is allocated per call (module scratch).

import * as THREE from "three";

/** One arm: its shoulder, elbow and hand joints, its bone lengths (world units at the find) and rest axes. */
export interface ArmChain {
  sh: THREE.Object3D;
  el: THREE.Object3D;
  hand: THREE.Object3D;
  upper: number;
  fore: number;
  /** The bones' rest directions in the shoulder's and the elbow's own frames (the child joints' offsets). */
  upperAxis: THREE.Vector3;
  foreAxis: THREE.Vector3;
  /** The figure's side for this arm: 1 its left (+x), -1 its right. */
  side: 1 | -1;
  /** The hand's own rotation (refreshed whenever the figure changes it) and the one cupHand last wrote. */
  handRest: THREE.Quaternion;
  handSet: THREE.Quaternion;
}

export interface ArmRig { l: ArmChain; r: ArmChain }

export const isJoint = (o: THREE.Object3D): boolean => !(o instanceof THREE.Mesh) && !(o instanceof THREE.Line) && !(o instanceof THREE.Points) && !(o instanceof THREE.Sprite);

/** The child joint hanging down from `j` with the longest offset (mostly -Y), or null. Shared with kgw_gait.ts. */
export function downLink(j: THREE.Object3D): THREE.Object3D | null {
  let best: THREE.Object3D | null = null, len = 0;
  for (const c of j.children) {
    if (!isJoint(c)) continue;
    const l = c.position.length();
    if (l > 1e-6 && c.position.y / l < -0.6 && l > len) { best = c; len = l; }
  }
  return best;
}

/** How many joint links hang under `j` (0, 1 or 2) and the first two. */
export function chainOf(j: THREE.Object3D): { el: THREE.Object3D | null; hand: THREE.Object3D | null } {
  const el = downLink(j);
  return { el, hand: el ? downLink(el) : null };
}

/** A mirrored pair of sibling joints that each have a chain hanging down (the arms, the legs, hair tails...): their
 *  mean height, their separation, whether both chains are 2 links deep (else 1) and, for 2 links, the reach, all in
 *  the figure's frame. Shared with kgw_gait.ts. */
export interface LimbPair { a: THREE.Object3D; b: THREE.Object3D; y: number; sep: number; links: number; reach: number }

const _p = new THREE.Vector3(), _q = new THREE.Quaternion(), _sc = new THREE.Vector3(), _one = new THREE.Vector3(1, 1, 1);
const _frame = new THREE.Matrix4(), _wa = new THREE.Vector3(), _wb = new THREE.Vector3(), _wc = new THREE.Vector3();

/** The inverse of the figure's frame (the root's world position and yaw, scale kept) written into `out`: a world
 *  point times it is the point in the figure's frame, +z ahead and +x its left. Refreshes the world matrices. */
export function figureFrame(root: THREE.Object3D, out: THREE.Matrix4): THREE.Matrix4 {
  root.updateMatrixWorld(true);
  root.matrixWorld.decompose(_p, _q, _sc);
  return out.compose(_p, _q, _one).invert();
}

/** Every mirrored limb pair under `root` (siblings whose local x are opposite and well apart, their y and z alike, each
 *  with at least one joint link hanging down), measured in the figure's frame (`frame` from `figureFrame`).
 *  Allocates (a find, not a frame). */
export function limbPairs(root: THREE.Object3D, frame: THREE.Matrix4): LimbPair[] {
  const local = (o: THREE.Object3D, out: THREE.Vector3): THREE.Vector3 => o.getWorldPosition(out).applyMatrix4(frame);
  const pairs: LimbPair[] = [];
  root.traverse((parent) => {
    const kids = parent.children.filter(isJoint);
    for (let i = 0; i < kids.length; i++) for (let k = i + 1; k < kids.length; k++) {
      const a = kids[i]!, b = kids[k]!, pa = a.position, pb = b.position;
      const span = Math.abs(pa.x - pb.x);
      if (span < 1e-6 || Math.abs(pa.x + pb.x) > 0.1 * span) continue;
      if (Math.abs(pa.y - pb.y) > 0.1 * span + 1e-6 || Math.abs(pa.z - pb.z) > 0.1 * span + 1e-6) continue;
      const ca = chainOf(a), cb = chainOf(b);
      if (!ca.el || !cb.el) continue;
      const links = ca.hand && cb.hand ? 2 : 1;
      local(a, _wa); local(b, _wb);
      let reach = 0;
      if (links === 2) reach = local(ca.el, _wc).distanceTo(_wa) + local(ca.hand!, _p).distanceTo(_wc);
      pairs.push({ a, b, y: (_wa.y + _wb.y) / 2, sep: _wa.distanceTo(_wb), links, reach });
    }
  });
  return pairs;
}

/** Finds the arms (see the header); null when the figure has none. */
export function findArms(root: THREE.Object3D, height: number, below?: number): ArmRig | null {
  if (!(height > 0)) return null;
  const frame = figureFrame(root, _frame);
  const local = (o: THREE.Object3D, out: THREE.Vector3): THREE.Vector3 => o.getWorldPosition(out).applyMatrix4(frame);
  const pairs = limbPairs(root, frame);
  const under = below ?? 0.86 * height;
  const arms = pairs
    .filter((p) => p.links === 2 && p.sep >= 0.12 * height && p.reach >= 0.12 * height && p.reach <= 0.7 * height && p.y < under)
    .sort((m, n) => n.y - m.y);
  for (const p of arms) {
    const legs = pairs.some((q) => q !== p && q.a !== p.a && q.b !== p.b && q.y < p.y - 0.12 * height);
    if (!legs) continue;
    const xa = local(p.a, _wa).x, xb = local(p.b, _wb).x;
    const l = xa >= xb ? p.a : p.b, r = l === p.a ? p.b : p.a;
    return { l: chain(l, 1), r: chain(r, -1) };
  }
  return null;
}

/** The mouth's height in the figure's frame (its base and yaw, like harmonicaFit's) from its head joint: the joint
 *  over the shoulders' parent that rises (not a shoulder), the widest row of the meshes under it in the head's lower
 *  60% (the face's middle), the chin where the rows narrow under half that width, the mouth a quarter of the way
 *  from the chin to the middle. For figures whose
 *  silhouette hides the neck (a seated figure's waist reads narrower than its legs and arms). Null: no head joint or
 *  nothing under it. Allocates (called every half second at most). */
export function rigMouthY(root: THREE.Object3D, rig: ArmRig, height: number): number | null {
  const head = headJoint(rig);
  if (!head || !(height > 0)) return null;
  root.updateMatrixWorld(true);
  root.matrixWorld.decompose(_p, _q, _sc);
  _frame.compose(_p, _q, _one).invert();
  const neckY = head.getWorldPosition(_wb).applyMatrix4(_frame).y;
  const ys: number[] = [], xs: number[] = [];
  head.traverse((o) => {
    if (!(o instanceof THREE.Mesh) || o instanceof THREE.InstancedMesh || !o.visible) return;
    const m = o.material as THREE.Material | THREE.Material[];
    const mat = Array.isArray(m) ? m[0] : m;
    if (mat && (mat.blending === THREE.AdditiveBlending || (mat.transparent && mat.opacity < 0.6))) return;
    const pos = o.geometry.getAttribute("position");
    if (!pos) return;
    const step = Math.max(1, Math.floor(pos.count / 1500));
    for (let i = 0; i < pos.count; i += step) {
      o.getVertexPosition(i, _wc).applyMatrix4(o.matrixWorld).applyMatrix4(_frame);
      ys.push(_wc.y); xs.push(_wc.x);
    }
  });
  if (ys.length < 8) return null;
  let top = -Infinity;
  for (const y of ys) if (y > top) top = y;
  // rows from just under the neck joint through the lower 60% of the head (a hat's brim, hair spikes and ears up top
  // are often wider than the face): the face's middle is the widest, its chin the lowest row half that wide
  const lo = neckY - 0.05 * height, hi = neckY + 0.6 * (top - neckY);
  const ROWS = 32, dy = (hi - lo) / ROWS;
  if (!(dy > 0)) return null;
  const w = new Array<number>(ROWS).fill(0);
  for (let r = 0; r < ROWS; r++) {
    const a = lo + r * dy, b = a + dy;
    let mn = Infinity, mx = -Infinity;
    for (let i = 0; i < ys.length; i++) if (ys[i]! >= a && ys[i]! < b) { if (xs[i]! < mn) mn = xs[i]!; if (xs[i]! > mx) mx = xs[i]!; }
    w[r] = mx > mn ? mx - mn : 0;
  }
  let mid = 0;
  for (let r = 1; r < ROWS; r++) if (w[r]! > w[mid]!) mid = r;
  // (rows between a mesh's rings of vertices are empty: walk past them)
  let chin = mid;
  for (let r = mid - 1; r >= 0; r--) {
    if (w[r] === 0) continue;
    if (w[r]! < 0.5 * w[mid]!) break;
    chin = r;
  }
  const midY = lo + (mid + 0.5) * dy, chinY = lo + chin * dy;
  // a figure's mouth sits a quarter of the way from its chin to the face's middle
  return chinY + 0.25 * (midY - chinY);
}

/** The head joint: over the shoulders' parent, the joint that rises (not a shoulder); null when there is none. */
export function headJoint(rig: ArmRig): THREE.Object3D | null {
  const parent = rig.l.sh.parent;
  if (!parent) return null;
  let head: THREE.Object3D | null = null;
  for (const c of parent.children) {
    if (c === rig.l.sh || c === rig.r.sh || !isJoint(c)) continue;
    const l = c.position.length();
    if (l > 1e-6 && c.position.y / l > 0.6 && (!head || c.position.y > head.position.y)) head = c;
  }
  return head;
}

const _ob = new THREE.Box3(), _oc = new THREE.Vector3();
/** What would stand between the close-up and the mouth (a map or a placard held up to the chest, not carried by the
 *  hands): the figure's visible meshes, outside its head and its arms, centered within the face's width across, at
 *  the mouth's height, and at or ahead of the face's front. `at` is the mouth (x, y, z its front) in the figure's
 *  frame, `faceW` the face's width. Allocates (called every half second at most). */
export function faceOccluders(root: THREE.Object3D, rig: ArmRig, at: { x: number; y: number; z: number }, faceW: number): THREE.Mesh[] {
  const head = headJoint(rig);
  const arm = new Set<THREE.Object3D>([rig.l.sh, rig.l.el, rig.l.hand, rig.r.sh, rig.r.el, rig.r.hand]);
  root.updateMatrixWorld(true);
  root.matrixWorld.decompose(_p, _q, _sc);
  _frame.compose(_p, _q, _one).invert();
  const out: THREE.Mesh[] = [];
  const visit = (o: THREE.Object3D): void => {
    if (!o.visible || o === head || o === rig.l.hand || o === rig.r.hand) return; // the head; the hands' own (handProps)
    if (o instanceof THREE.Mesh && !(o.parent && arm.has(o.parent))) {
      _ob.setFromObject(o).applyMatrix4(_frame);
      _ob.getCenter(_oc);
      if (Math.abs(_oc.x - at.x) <= 0.8 * faceW && _ob.min.y <= at.y + 0.6 * faceW && _ob.max.y >= at.y - 0.6 * faceW && _oc.z >= at.z - 0.1 * faceW) {
        out.push(o);
        return;
      }
    }
    for (const c of o.children) visit(c);
  };
  for (const c of root.children) visit(c);
  return out;
}

const _bs = new THREE.Sphere();
/** What the hand carries (a clipboard, a bat, a staff): everything under the hand joint but the hand itself, which
 *  is its direct meshes no bigger than a hand (a bounding radius up to 0.6 of the forearm). Put away while the hands
 *  hold the harmonica, so nothing covers the face. Allocates (called once per arm). */
export function handProps(arm: ArmChain): THREE.Object3D[] {
  const out: THREE.Object3D[] = [];
  arm.hand.updateMatrixWorld(true);
  for (const c of arm.hand.children) {
    if (c instanceof THREE.Mesh) {
      const g = c.geometry;
      if (!g.boundingSphere) g.computeBoundingSphere();
      _bs.copy(g.boundingSphere!).applyMatrix4(c.matrixWorld);
      if (_bs.radius > 0.6 * arm.fore) out.push(c);
    } else out.push(c);
  }
  return out;
}

/** A four-legged creature's mouth (no arms, no painted face; its head held out ahead of its body): the tip of what
 *  reaches farthest forward in the figure's upper half, the mouth at the lower quarter of that tip's height, in the
 *  figure's frame. Null when nothing up there reaches past `ahead` (an upright figure; the silhouette serves). */
export function snoutMouth(root: THREE.Object3D, ahead: number): { x: number; y: number; z: number; yaw: number } | null {
  root.updateMatrixWorld(true);
  root.matrixWorld.decompose(_p, _q, _sc);
  _frame.compose(_p, _q, _one).invert();
  const xs: number[] = [], ys: number[] = [], zs: number[] = [];
  root.traverse((o) => {
    if (!(o instanceof THREE.Mesh) || o instanceof THREE.InstancedMesh || !o.visible) return;
    const m = (Array.isArray(o.material) ? o.material[0] : o.material) as THREE.Material | undefined;
    if (m && (m.blending === THREE.AdditiveBlending || (m.transparent && m.opacity < 0.6))) return;
    const pos = o.geometry.getAttribute("position");
    if (!pos) return;
    const step = Math.max(1, Math.floor(pos.count / 1500));
    for (let i = 0; i < pos.count; i += step) {
      o.getVertexPosition(i, _wc).applyMatrix4(o.matrixWorld).applyMatrix4(_frame);
      xs.push(_wc.x); ys.push(_wc.y); zs.push(_wc.z);
    }
  });
  if (ys.length < 8) return null;
  let lo = Infinity, hi = -Infinity;
  for (const y of ys) { if (y < lo) lo = y; if (y > hi) hi = y; }
  const mid = lo + 0.5 * (hi - lo);
  let tip = -Infinity;
  for (let i = 0; i < ys.length; i++) if (ys[i]! >= mid && zs[i]! > tip) tip = zs[i]!;
  if (!(tip > ahead)) return null;
  const band = 0.08 * (hi - lo);
  let x = 0, n = 0, yLo = Infinity, yHi = -Infinity;
  for (let i = 0; i < ys.length; i++) {
    if (ys[i]! < mid || zs[i]! < tip - band) continue;
    x += xs[i]!; n++;
    if (ys[i]! < yLo) yLo = ys[i]!;
    if (ys[i]! > yHi) yHi = ys[i]!;
  }
  return n ? { x: x / n, y: yLo + 0.25 * (yHi - yLo), z: tip, yaw: 0 } : null;
}

/** The Agent Worlds' painted face (their shared face kit: a canvas 256 by 168, the mouth painted about 76% of the
 *  way down it): the mouth's height and front in the figure's frame, from the face mesh's own texture coordinates.
 *  Null when the figure has no such face (the mini Lucid, a creature); the caller falls back to measuring. */
export function faceMouth(root: THREE.Object3D): { x: number; y: number; z: number; yaw: number } | null {
  const f = paintedFace(root);
  if (!f) return null;
  root.updateMatrixWorld(true);
  root.matrixWorld.decompose(_p, _q, _sc);
  _frame.compose(_p, _q, _one).invert();
  const uv = f.geometry.getAttribute("uv"), pos = f.geometry.getAttribute("position");
  const flip = (f.material as THREE.MeshBasicMaterial).map?.flipY !== false;
  const want = flip ? 1 - FACE_MOUTH_V : FACE_MOUTH_V;
  let x = 0, y = 0, z = 0, n = 0;
  for (let i = 0; i < pos.count; i++) {
    if (Math.abs(uv.getY(i) - want) > 0.08 || Math.abs(uv.getX(i) - 0.5) > 0.18) continue;
    f.getVertexPosition(i, _wc).applyMatrix4(f.matrixWorld).applyMatrix4(_frame);
    x += _wc.x; y += _wc.y; z += _wc.z; n++;
  }
  if (!n) return null;
  // where the face looks (the face mesh's +z, the way every figure faces), as a turn about the figure's up (its own
  // surface normals were tried: some kits wind them inward)
  _wc.setFromMatrixColumn(f.matrixWorld, 2).transformDirection(_frame);
  return { x: x / n, y: y / n, z: z / n, yaw: Math.atan2(_wc.x, _wc.z) };
}
/** The world face kit's canvas (256 by 168) and its mouth line (about 127 px down). */
const FACE_ASPECT = 256 / 168, FACE_MOUTH_V = 127 / 168;

/** The mesh painted with the worlds' face kit (a visible mesh with texture coordinates whose map is a canvas of the
 *  kit's 256 by 168 aspect; the most detailed of them), or null. Shared with tools/world_kgw_check.ts (P-WORLDS.5). */
export function paintedFace(root: THREE.Object3D): THREE.Mesh | null {
  let face: THREE.Mesh | null = null;
  root.traverse((o) => {
    if (!(o instanceof THREE.Mesh) || !o.visible || !o.geometry.getAttribute("uv")) return;
    const m = (Array.isArray(o.material) ? o.material[0] : o.material) as THREE.MeshBasicMaterial | undefined;
    const img = m?.map?.image as { width?: number; height?: number } | undefined;
    if (!img?.width || !img.height) return;
    const aspect = img.width / img.height;
    if (aspect < FACE_ASPECT - 0.06 || aspect > FACE_ASPECT + 0.06) return;
    if (!face || o.geometry.getAttribute("position").count > face.geometry.getAttribute("position").count) face = o;
  });
  return face;
}

function chain(sh: THREE.Object3D, side: 1 | -1): ArmChain {
  const { el, hand } = chainOf(sh);
  const e = el!, h = hand!;
  sh.getWorldPosition(_wa); e.getWorldPosition(_wb); h.getWorldPosition(_wc);
  return {
    sh, el: e, hand: h, upper: _wa.distanceTo(_wb), fore: _wb.distanceTo(_wc),
    upperAxis: e.position.clone().normalize(), foreAxis: h.position.clone().normalize(),
    side, handRest: h.quaternion.clone(), handSet: h.quaternion.clone(),
  };
}

const _s = new THREE.Vector3(), _d = new THREE.Vector3(), _n = new THREE.Vector3(), _e = new THREE.Vector3();
const _h = new THREE.Vector3(), _j = new THREE.Vector3(), _dir = new THREE.Vector3(), _pq = new THREE.Quaternion();
const _aim = new THREE.Quaternion();

/** Turns `joint` so its rest bone axis points at the world point `at`, blended by `w` from its current rotation. */
function aim(joint: THREE.Object3D, axis: THREE.Vector3, at: THREE.Vector3, w: number): void {
  const parent = joint.parent;
  if (!parent) return;
  joint.getWorldPosition(_j);
  _dir.subVectors(at, _j);
  if (_dir.lengthSq() < 1e-14) return;
  _dir.normalize().applyQuaternion(parent.getWorldQuaternion(_pq).invert());
  _aim.setFromUnitVectors(axis, _dir);
  joint.quaternion.slerp(_aim, w);
  joint.updateMatrixWorld(true);
}

/** Two-bone IK toward `target` with the elbow toward `pole` (world points); returns the hand's distance to it. */
export function solveArm(arm: ArmChain, target: THREE.Vector3, pole: THREE.Vector3, weight = 1): number {
  const w = Math.min(1, Math.max(0, Number.isFinite(weight) ? weight : 0));
  const L1 = arm.upper, L2 = arm.fore;
  arm.sh.updateWorldMatrix(true, true);
  arm.sh.getWorldPosition(_s);
  _d.subVectors(target, _s);
  let dist = _d.length();
  if (dist < 1e-9) { _d.set(0, -1, 0); dist = 0; } else _d.divideScalar(dist);
  dist = Math.min(0.98 * (L1 + L2), Math.max(Math.abs(L1 - L2) + 1e-4, dist));
  // the bend's plane: the pole's side of the shoulder-to-target line
  _n.subVectors(pole, _s).addScaledVector(_d, -_n.dot(_d));
  if (_n.lengthSq() < 1e-12) _n.set(0, -1, 0).addScaledVector(_d, _d.y);
  if (_n.lengthSq() < 1e-12) _n.set(1, 0, 0).addScaledVector(_d, -_d.x);
  _n.normalize();
  const cosA = Math.min(1, Math.max(-1, (L1 * L1 + dist * dist - L2 * L2) / (2 * L1 * dist)));
  const sinA = Math.sqrt(1 - cosA * cosA);
  _e.copy(_s).addScaledVector(_d, L1 * cosA).addScaledVector(_n, L1 * sinA);
  _h.copy(_s).addScaledVector(_d, dist);
  aim(arm.sh, arm.upperAxis, _e, w);
  aim(arm.el, arm.foreAxis, _h, w);
  return arm.hand.getWorldPosition(_j).distanceTo(target);
}

const _fa = new THREE.Vector3(), _fb = new THREE.Vector3(), _ax = new THREE.Quaternion(), _axis = new THREE.Vector3();

/** Bends the wrist toward `at` (world) by up to 0.45 rad x `weight`, from the hand's own rest. */
export function cupHand(arm: ArmChain, at: THREE.Vector3, weight: number): void {
  const hand = arm.hand, w = Math.min(1, Math.max(0, Number.isFinite(weight) ? weight : 0));
  if (!hand.quaternion.equals(arm.handSet)) arm.handRest.copy(hand.quaternion); // the figure set it: its new rest
  hand.quaternion.copy(arm.handRest);
  hand.updateMatrixWorld(true);
  if (w > 0) {
    arm.el.getWorldPosition(_fa);
    hand.getWorldPosition(_fb);
    _fa.subVectors(_fb, _fa).normalize(); // along the forearm
    _fb.subVectors(at, _fb).normalize(); // toward the point
    _axis.crossVectors(_fa, _fb);
    if (_axis.lengthSq() > 1e-10) {
      const angle = Math.min(0.45, _fa.angleTo(_fb)) * w;
      _axis.normalize().applyQuaternion(arm.el.getWorldQuaternion(_pq).invert());
      hand.quaternion.premultiply(_ax.setFromAxisAngle(_axis, angle));
      hand.updateMatrixWorld(true);
    }
  }
  arm.handSet.copy(hand.quaternion);
}
