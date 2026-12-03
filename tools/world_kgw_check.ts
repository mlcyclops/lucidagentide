// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// tools/world_kgw_check.ts - P-WORLDS.5 (ADR-0736): a headless check that a Lucid Agent World's figures work as
// Knowledge World avatars, run on a world's SOURCE folder while it is written (no signed package, no engine, no
// browser).
//
// The Knowledge World walks the user around as any world's lead, crew, sidekick or helper (kgw_model.avatarRoster,
// built like kgw_view.makeAvatar) and finds the figure's limbs by structure alone: the arms that hold the campfire
// harmonica (kgw_harmonica_hold.ts), the mouth (the face kit's painted mouth, the head joint, a snout or the
// silhouette), the legs that walk (kgw_gait.ts: biped, quadruped or none; seated riders; what a figure keeps beside
// it put away while it walks). This tool bundles the world's src/index.ts like tools/build_world.ts (Bun.build, ESM,
// "three" external, no bare imports), calls its default export with the real host (viz_world_kit.createWorldHost:
// the renderer's own three.js and kit; a recording canvas stands in for the DOM's), validates the definition like
// the renderer (viz_worlds.validateWorld), and for every roster role and a few seeds, appearances and tiers:
//   - at rest (as built): the standing height (harmonicaFit) against kit.FIGURE_HEIGHT with the carried things aside,
//     the lowest solid point against y = 0, the facing (the painted face's look, else the shoes' toes, else a snout),
//     the legs (findGaitRig), what it keeps beside it (carriedProps) and any other leg pair reaching the ground on the
//     body branch (a companion that would slide along);
//   - after a second of its own idle (update): whether it sits in it (sitsNow), the arms and the mouth exactly as the
//     scene finds them at the fire, the hands solved onto the harmonica's ends (the gap, or a hands-free creature),
//     the props put away while the hands hold, and whether something opaque covers the painted face's eyes and mouth
//     from the front (a hat brim pulled down, a mask);
//   - a simulated walk (2 s) and run (1.5 s) on the scene's frame order (move, stepGait, update, the seated-rider
//     decision, props put away, applyGait with its bob and lean): the planted foot's slip (the KG15 bar is 0.25) and
//     how far the lowest point strays from the ground.
// `judge` (pure) turns the measures into PASS / WARN / FAIL findings with a reason a world author can act on. Exit 1
// when anything FAILs.
//
// Usage:
//   bun tools/world_kgw_check.ts --src <world dir> [--src <world dir> ...] [--variants N] [--json]
//   bun tools/world_kgw_check.ts --root <worlds dir> --keys arizona,texas [--json]
//   bun tools/world_kgw_check.ts --root <worlds dir> --states [--json]      (every U.S. state folder under it)

import { existsSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { applyGait, carriedProps, findGaitRig, footPoint, gaitSpeeds, newGait, sitsNow, stepGait, type GaitRig, type LegChain } from "../desktop/renderer/kgw_gait.ts";
import {
  chainOf, cupHand, faceMouth, faceOccluders, figureFrame, findArms, handProps, limbPairs, paintedFace, rigMouthY, snoutMouth, solveArm,
  type ArmChain, type ArmRig,
} from "../desktop/renderer/kgw_harmonica_hold.ts";
import { HARMONICA_SIZE, harmonicaFit, type HarmonicaFit } from "../desktop/renderer/kgw_harmonica_mesh.ts";
import { avatarRoster, DEFAULT_SAVE, HUES } from "../desktop/renderer/kgw_model.ts";
import { CastBook, castGroupOf, nodeSeed, worldSeed } from "../desktop/renderer/viz_cast.ts";
import { lookFor } from "../desktop/renderer/viz_mini_look.ts";
import type { ThreeNs, WorldDefinition, WorldFigure, WorldRole, WorldTier } from "../desktop/renderer/viz_world_api.ts";
import { createWorldHost } from "../desktop/renderer/viz_world_kit.ts";
import { optionDefaults, validateWorld } from "../desktop/renderer/viz_worlds.ts";
import { findBareImports, parseWorldJson } from "./build_world.ts";

const host = createWorldHost();
/** The renderer's own three.js (the host's): the world builds with it and the host's searches test against it. */
const THREE = host.THREE;
type Obj = InstanceType<ThreeNs["Object3D"]>;
type Mesh = InstanceType<ThreeNs["Mesh"]>;
type Vec3 = InstanceType<ThreeNs["Vector3"]>;
type Mat4 = InstanceType<ThreeNs["Matrix4"]>;

/** kit.FIGURE_HEIGHT: the height the host frames hub and agent figures at (feet to head). */
export const FIGURE_HEIGHT = host.kit.FIGURE_HEIGHT;

// ---------------------------------------------------------------------------------------------------- the verdict

export type Status = "PASS" | "WARN" | "FAIL";
export type Check = "build" | "height" | "feet" | "facing" | "face" | "mouth" | "arms" | "legs" | "carried" | "walk";
export interface Finding { status: Status; check: Check; msg: string }
export type MouthSource = "face kit" | "head joint" | "snout" | "silhouette";

/** What the host found in one figure, in its own units (the figure at the origin, yaw 0). */
export interface FigureMeasure {
  role: WorldRole;
  /** Cast as people (WorldDefinition.castRoles), so it is expected to have arms, legs and a face. */
  human: boolean;
  figureHeight: number;
  /** createFigure, update or a search threw: the message. */
  error: string | null;
  /** The first shown object whose world matrix or vertex positions are not finite (at rest, after the idle or after
   *  the walk), or null. */
  nanAt: string | null;
  /** The same in a hidden branch (not drawn now, but drawn the moment the figure shows it), or null. */
  nanHidden: string | null;
  /** The standing height the scene measures (harmonicaFit at rest), and the body's alone (carried things aside). */
  standH: number;
  bodyH: number;
  /** The lowest shown solid point over its idle (y): of each frame's lowest point, the one nearest the ground (a
   *  hop's landing counts). */
  floor: number;
  /** How it faces over its idle (a mean, so a look around does not count): the painted face's look (yaw, 0 = +Z:
   *  the face's place in front of the joint it hangs from), its shoes' toes, a snout ahead, or not measured. */
  facing: { by: "face" | "toes" | "snout" | "none"; yaw: number };
  /** An opaque mesh in front of both the painted face's eyes and its mouth (not one the host puts away), or null. */
  faceCover: string | null;
  /** The mouth the harmonica goes to: where it came from and its height. Null: nothing to measure. */
  mouth: { source: MouthSource; y: number } | null;
  /** The arms found as at the fire (null: none). `shortBy` is the scene's measure (over 0.6 the figure plays
   *  hands-free); `gap` the hands' distance to the harmonica's ends after the solve (0 when hands-free). */
  arms: { reach: number; shortBy: number; gap: number; handProps: number; occluders: number } | null;
  legs: { kind: GaitRig["kind"]; seated: "rest" | "idle" | null; legLen: number; stride: number };
  /** Leg pairs reaching the ground on the body's own branch besides the legs (a companion hung from the body). */
  stray: number;
  /** Branches kept beside it (carriedProps), put away while it walks. */
  carried: number;
  /** The planted foot's travel over the ground covered while walking and running (null: no gait, or a rider). */
  slip: { walk: number; run: number } | null;
  /** While walking (not running), against the idle floor: how far its lowest point stayed above the ground at best
   *  (it never touches down) and dipped below it at worst (a foot through the ground). 0 without a gait. */
  hover: number;
  sink: number;
}

/** The KG15 real-UI bar for the planted foot (desktop/scripts/demo_p_worlds_kg15.mjs MAX_SLIP). */
export const MAX_SLIP = 0.25;

const cm = (x: number): string => `${(x * 100).toFixed(1)} cm`;
const pct = (x: number): string => `${Math.round(x * 100)}%`;
const deg = (r: number): string => `${Math.round((Math.abs(r) * 180) / Math.PI)} deg`;

/** Judges one figure's measures (pure). PASS findings carry the measure for the report. */
export function judge(m: FigureMeasure): Finding[] {
  const out: Finding[] = [];
  const add = (status: Status, check: Check, msg: string): void => { out.push({ status, check, msg }); };
  if (m.error) { add("FAIL", "build", m.error); return out; }
  if (m.nanAt) add("FAIL", "build", `non-finite values (NaN or Infinity) in ${m.nanAt} after build, idle or walk`);
  if (m.nanHidden) add("WARN", "build", `non-finite values (NaN or Infinity) in ${m.nanHidden}, hidden now: it breaks the moment the figure shows it (a pose written from NaN while it is away?)`);
  if (!(m.standH > 0)) { add("FAIL", "height", "nothing visible to measure: the figure draws no solid mesh"); return out; }
  const H = m.standH;
  // a lead or crew figure cast as people is expected to hold, walk and play like one; a helper or sidekick (a child,
  // a pet, a critter) and anything on four legs may play hands-free, glide or hop
  const person = m.human && m.role !== "subagent" && m.legs.kind !== "quad";

  // the size, the body alone (a jet or a stove beside it is carried, not measured)
  const r = m.bodyH / m.figureHeight, sub = m.role === "subagent";
  const [pLo, pHi, wLo, wHi] = sub ? [0.15, 1.6, 0.08, 2.5] : [0.6, 1.6, 0.35, 2.5];
  const size = `${m.bodyH.toFixed(2)} tall (${r.toFixed(2)} x kit.FIGURE_HEIGHT ${m.figureHeight})`;
  if (r >= pLo && r <= pHi) add("PASS", "height", size);
  else add(r >= wLo && r <= wHi ? "WARN" : "FAIL", "height", `${size}: build a ${sub ? "helper" : "lead or crew figure"} ${pLo} to ${pHi} x FIGURE_HEIGHT, feet to head`);

  // the feet on the ground at the group's origin (a small figure gets at least 2 cm)
  const f = m.floor, tol = Math.max(0.05 * H, 0.02);
  if (Math.abs(f) <= tol) add("PASS", "feet", `lowest point at y ${f.toFixed(3)}`);
  else add(Math.abs(f) <= Math.max(0.15 * H, 0.06) ? "WARN" : "FAIL", "feet", f > 0
    ? `the lowest solid point is ${cm(f)} above y = 0: the figure floats over the ground; put its feet (or its seat) at the group's origin`
    : `the lowest solid point is ${cm(-f)} below y = 0: the figure sinks into the ground; put its feet at the group's origin`);

  // facing +Z
  const a = Math.abs(m.facing.yaw);
  if (m.facing.by === "none") add("PASS", "facing", "not measured (no painted face, no toes, no snout)");
  else if (a <= 0.5) add("PASS", "facing", `+Z (by its ${m.facing.by})`);
  else if (a <= 2) add("WARN", "facing", `it faces ${deg(m.facing.yaw)} aside over its idle (by its ${m.facing.by}): build the figure facing +Z (the host turns the group, not the figure)`);
  else add("FAIL", "facing", `it faces -Z over its idle (by its ${m.facing.by}): the figure is built facing away; face +Z with +X its left`);

  if (m.faceCover) add("FAIL", "face", `the painted face is hidden from the front by ${m.faceCover} (its eyes and mouth both behind it): lift the hat brim or mask off the face, or carry the thing under a hand joint so the host puts it away`);

  // the mouth the harmonica and the food go to
  if (m.mouth) {
    const up = m.mouth.y / H;
    if (person && m.mouth.source === "silhouette") add("WARN", "mouth", "no face-kit face and no head joint over the shoulders: the harmonica goes where the silhouette narrows; paint the face with kit.character's face or give the head its own joint");
    else if (up < 0.35 && m.mouth.source !== "snout") add("WARN", "mouth", `the mouth was found at ${pct(up)} of the height (by its ${m.mouth.source}): a waist or a hat brim read as the neck?`);
    else add("PASS", "mouth", `${m.mouth.source} at ${pct(up)} of the height`);
  }

  // the hands on the harmonica
  const arms = m.arms;
  if (!arms) {
    if (person) add("WARN", "arms", "no arms found (two mirrored shoulder, elbow and hand joint chains under the mouth, above the legs): it plays hands-free and swings no arms when it walks");
    else add("PASS", "arms", "none found: plays hands-free");
  } else if (arms.shortBy > 0.6) {
    if (person) add("WARN", "arms", `the arms fall ${pct(arms.shortBy)} of their length short of the harmonica at the mouth: it plays hands-free`);
    else add("PASS", "arms", "too short to reach the mouth: plays hands-free");
  } else if (arms.gap > 0.06 * H && arms.gap > 0.5 * arms.reach) add("WARN", "arms", `the hands stop ${cm(arms.gap)} short of the harmonica's ends, more than half the arm's reach (${cm(arms.reach)})`);
  else add("PASS", "arms", `hands on the harmonica (gap ${cm(arms.gap)}); ${arms.handProps} hand prop(s) and ${arms.occluders} thing(s) before the face put away`);

  // the legs
  const g = m.legs;
  if (g.kind === "none") {
    if (g.seated) add("PASS", "legs", `rides seated (${g.seated === "rest" ? "thighs forward at rest" : "sits in its idle pose, over a seat"}): glides without a gait`);
    else if (person) add("WARN", "legs", "no legs found (two mirrored hip, knee and foot joint chains reaching the ground): it bobs along instead of walking");
    else add("PASS", "legs", "none found: hops along");
  } else if (g.legLen < 0.12 * H) add("WARN", "legs", `${g.kind} legs only ${pct(g.legLen / H)} of the height: a short, quick stride (${cm(g.stride)})`);
  else add("PASS", "legs", `${g.kind}, legs ${pct(g.legLen / H)} of the height, stride ${cm(g.stride)}`);
  if (m.stray > 0) add("WARN", "legs", `${m.stray} more leg pair(s) reach the ground on the figure's own body branch (a companion?): they do not walk and slide along; hang a companion from the group as its own branch beside the body`);

  if (m.carried > 0) add("PASS", "carried", `${m.carried} thing(s) beside it put away while it walks`);

  // the walk
  if (m.slip) {
    const s = Math.max(m.slip.walk, m.slip.run), msg = `slip walk ${m.slip.walk.toFixed(2)}, run ${m.slip.run.toFixed(2)}`;
    if (s >= MAX_SLIP) add("FAIL", "walk", `the planted foot slides (${msg}; the bar is ${MAX_SLIP}): keep each leg one straight hip, knee, foot joint chain along -Y, like the shared biped rig`);
    else if (s >= 0.6 * MAX_SLIP) add("WARN", "walk", `the planted foot creeps (${msg})`);
    else add("PASS", "walk", msg);
  }
  const gtol = Math.max(0.05 * H, 0.02);
  if (m.hover > gtol) add("WARN", "walk", `while walking it never touches the ground (its lowest point stays ${cm(m.hover)} up): the legs' last joint is not at the bottom of the foot?`);
  if (m.sink > gtol) add("WARN", "walk", `while walking a foot goes ${cm(m.sink)} into the ground: a shoe or hoof hangs below the legs' last joint?`);
  return out;
}

const RANK: Readonly<Record<Status, number>> = { PASS: 0, WARN: 1, FAIL: 2 };
/** The worst status of a list (PASS for none). */
export function worst(list: readonly { status: Status }[]): Status {
  let s: Status = "PASS";
  for (const f of list) if (RANK[f.status] > RANK[s]) s = f.status;
  return s;
}

// --------------------------------------------------------------------------------------------------- measuring

/** What the check drives: a WorldFigure, or any group with an update (the tests' synthetic rigs). */
export type CheckFigure = Pick<WorldFigure, "group" | "update"> & Partial<Pick<WorldFigure, "setState" | "setActivity" | "setIntensity">>;

export interface MeasureOptions {
  role: WorldRole;
  human: boolean;
  figureHeight?: number;
  /** Frames a second for the idle and the walk (default 30). */
  fps?: number;
  idleS?: number;
  walkS?: number;
  runS?: number;
}

const _v = new THREE.Vector3(), _w = new THREE.Vector3(), _box = new THREE.Box3();

function shown(o: Obj, root: Obj): boolean {
  for (let n: Obj | null = o; n; n = n.parent) {
    if (!n.visible) return false;
    if (n === root) return true;
  }
  return true;
}

/** A mesh that is really there (not a glow, a ghost, an ink hull or an instanced cloud). */
function solid(o: Obj): o is Mesh {
  if (!(o instanceof THREE.Mesh) || o instanceof THREE.InstancedMesh || o.name === "ink") return false;
  const mt = o.material as InstanceType<ThreeNs["Material"]> | InstanceType<ThreeNs["Material"]>[];
  const mat = Array.isArray(mt) ? mt[0] : mt;
  return !mat || (mat.visible && mat.side !== THREE.BackSide && mat.blending !== THREE.AdditiveBlending && !(mat.transparent && mat.opacity < 0.6));
}

function under(o: Obj, set: ReadonlySet<Obj>): boolean {
  for (let n: Obj | null = o; n; n = n.parent) if (set.has(n)) return true;
  return false;
}

/** The lowest world y of the shown solid meshes (Infinity when nothing is shown). */
function floorOf(root: Obj): number {
  root.updateMatrixWorld(true);
  let y = Infinity;
  root.traverse((o) => {
    if (!solid(o) || !shown(o, root)) return;
    const g = o.geometry;
    if (!g.boundingBox) g.computeBoundingBox();
    if (!g.boundingBox || g.boundingBox.isEmpty()) return;
    _box.copy(g.boundingBox).applyMatrix4(o.matrixWorld);
    if (_box.min.y < y) y = _box.min.y;
  });
  return y;
}

/** Records in `m` the first shown and the first hidden object whose world matrix (and, with `verts`, vertex
 *  positions) holds a NaN or an Infinity. A hidden branch's matrix may be stale garbage the renderer never draws,
 *  so it is told apart. */
function findNaN(root: Obj, verts: boolean, m: FigureMeasure): void {
  root.updateMatrixWorld(true);
  root.traverse((o) => {
    const vis = shown(o, root);
    if (vis ? m.nanAt : m.nanHidden) return;
    let bad = o.matrixWorld.elements.some((e) => !Number.isFinite(e));
    if (!bad && verts && o instanceof THREE.Mesh) {
      const arr = o.geometry.getAttribute("position")?.array as ArrayLike<number> | undefined;
      if (arr) for (let i = 0; i < arr.length && !bad; i++) bad = !Number.isFinite(arr[i]!);
    }
    if (!bad) return;
    if (vis) m.nanAt = label(o, root);
    else m.nanHidden = label(o, root);
  });
}

/** Where the face looks over the figure's ground (a yaw, 0 = +Z): from the joint it hangs from to the middle of
 *  its vertices (the face sits in front of its head), else, for a face built at its joint, the mesh's +Z. */
function faceLook(root: Obj): number | null {
  const face = paintedFace(root);
  if (!face) return null;
  root.updateMatrixWorld(true);
  const pos = face.geometry.getAttribute("position");
  const c = new THREE.Vector3(), p = new THREE.Vector3();
  const step = Math.max(1, Math.floor(pos.count / 400));
  let n = 0;
  for (let i = 0; i < pos.count; i += step) { c.add(face.getVertexPosition(i, p).applyMatrix4(face.matrixWorld)); n++; }
  if (!n) return null;
  c.divideScalar(n).sub(face.parent ? face.parent.getWorldPosition(p) : p.set(0, 0, 0));
  if (Math.hypot(c.x, c.z) < 1e-4) c.setFromMatrixColumn(face.matrixWorld, 2);
  return Math.atan2(c.x, c.z);
}

/** Where a shoe's toes point (0: +Z, PI: -Z) from the meshes under each foot joint against the joint; null when the
 *  legs have no foot joint or the shoes are about even front and back. */
function toeYaw(rig: GaitRig, frame: Mat4, h: number): number | null {
  if (rig.kind !== "biped") return null;
  let sum = 0, n = 0;
  for (const leg of [rig.l, rig.r]) {
    const foot = leg.foot;
    if (!foot) continue;
    const jz = foot.getWorldPosition(_v).applyMatrix4(frame).z;
    let lo = Infinity, hi = -Infinity;
    foot.traverse((o) => {
      if (!solid(o)) return;
      const g = o.geometry;
      if (!g.boundingBox) g.computeBoundingBox();
      if (!g.boundingBox || g.boundingBox.isEmpty()) return;
      _box.copy(g.boundingBox).applyMatrix4(o.matrixWorld).applyMatrix4(frame);
      lo = Math.min(lo, _box.min.z); hi = Math.max(hi, _box.max.z);
    });
    if (!Number.isFinite(lo)) continue;
    sum += hi - jz - (jz - lo);
    n++;
  }
  if (!n || Math.abs(sum / n) < 0.01 * h) return null;
  return sum > 0 ? 0 : Math.PI;
}

/** The face kit's layout (viz_world_api WorldFaceOptions: a canvas 256 by 168, the eyes 46 either side of the middle
 *  at y 72, the mouth at about y 127). */
const FACE_W = 256, FACE_H = 168, EYE_X = 46, EYE_Y = 72, MOUTH_Y = 127;

/** The world point of a texture coordinate on a mesh (the first triangle holding it), or null. */
function uvPoint(mesh: Mesh, u: number, v: number): Vec3 | null {
  const g = mesh.geometry, uv = g.getAttribute("uv"), pos = g.getAttribute("position"), idx = g.index;
  if (!uv || !pos) return null;
  const n = idx ? idx.count : pos.count;
  for (let i = 0; i + 2 < n; i += 3) {
    const a = idx ? idx.getX(i) : i, b = idx ? idx.getX(i + 1) : i + 1, c = idx ? idx.getX(i + 2) : i + 2;
    const ax = uv.getX(a), ay = uv.getY(a), bx = uv.getX(b), by = uv.getY(b), cx = uv.getX(c), cy = uv.getY(c);
    const d = (by - cy) * (ax - cx) + (cx - bx) * (ay - cy);
    if (Math.abs(d) < 1e-12) continue;
    const l1 = ((by - cy) * (u - cx) + (cx - bx) * (v - cy)) / d, l2 = ((cy - ay) * (u - cx) + (ax - cx) * (v - cy)) / d, l3 = 1 - l1 - l2;
    if (l1 < -1e-6 || l2 < -1e-6 || l3 < -1e-6) continue;
    return new THREE.Vector3(
      pos.getX(a) * l1 + pos.getX(b) * l2 + pos.getX(c) * l3,
      pos.getY(a) * l1 + pos.getY(b) * l2 + pos.getY(c) * l3,
      pos.getZ(a) * l1 + pos.getZ(b) * l2 + pos.getZ(c) * l3,
    ).applyMatrix4(mesh.matrixWorld);
  }
  return null;
}

/** A readable name for an object: its name (or type), a mesh's geometry, its nearest named ancestor and its depth. */
function label(o: Obj, root: Obj): string {
  let p: Obj | null = o.parent, depth = 0;
  for (let n: Obj | null = o; n && n !== root; n = n.parent) depth++;
  while (p && p !== root && !p.name) p = p.parent;
  const what = o instanceof THREE.Mesh ? o.geometry.type : o.type;
  return `${o.name ? `"${o.name}"` : `a ${o instanceof THREE.Mesh ? "mesh" : o.type}`} (${what}${p && p !== root ? ` under "${p.name}"` : ""}, depth ${depth})`;
}

/** An opaque mesh straight in front (along the face's look, level) of both painted eyes and the painted mouth, within
 *  a third of the height, that the host does not put away: the face cannot be seen. Null when clear or unpainted. */
function faceCover(root: Obj, h: number, away: ReadonlySet<Obj>): string | null {
  const face = paintedFace(root);
  if (!face) return null;
  root.updateMatrixWorld(true);
  const mat = (Array.isArray(face.material) ? face.material[0] : face.material) as InstanceType<ThreeNs["MeshBasicMaterial"]>;
  const flip = mat.map?.flipY !== false;
  const v = (y: number): number => (flip ? 1 - y / FACE_H : y / FACE_H);
  const pts = [uvPoint(face, 0.5 - EYE_X / FACE_W, v(EYE_Y)), uvPoint(face, 0.5 + EYE_X / FACE_W, v(EYE_Y)), uvPoint(face, 0.5, v(MOUTH_Y))];
  const dir = new THREE.Vector3().setFromMatrixColumn(face.matrixWorld, 2).setY(0);
  if (pts.some((p) => !p) || dir.lengthSq() < 1e-12) return null;
  dir.normalize();
  const self = new Set<Obj>([face]);
  const ray = new THREE.Raycaster();
  ray.near = 0;
  ray.far = 0.35 * h;
  ray.camera = new THREE.PerspectiveCamera(); // sprites (sparkles) refuse a ray without one; they are not solid anyway
  let common: Set<Mesh> | null = null;
  for (const p of pts) {
    ray.set(p!.addScaledVector(dir, 0.003 * h), dir);
    const hit = new Set<Mesh>();
    for (const x of ray.intersectObject(root, true)) {
      const o = x.object;
      if (solid(o) && shown(o, root) && !under(o, self) && !under(o, away) && (!common || common.has(o))) hit.add(o);
    }
    common = hit;
    if (!hit.size) return null;
  }
  const first = common ? [...common][0] : undefined;
  return first ? label(first, root) : null;
}

/** Leg pairs reaching the ground on the body's branch other than the rig's own legs (and their toes). */
function strayLegs(root: Obj, rig: GaitRig, frame: Mat4, floor: number, h: number, carried: ReadonlySet<Obj>): number {
  if (rig.kind !== "biped") return 0;
  const legs = new Set<Obj>([rig.l.hip, rig.r.hip]);
  const end = (j: Obj): Obj => { const c = chainOf(j); return c.hand ?? c.el ?? j; };
  let n = 0;
  for (const p of limbPairs(root, frame)) {
    if (under(p.a, legs) || under(p.b, legs) || under(p.a, carried)) continue;
    const ya = end(p.a).getWorldPosition(_v).applyMatrix4(frame).y, yb = end(p.b).getWorldPosition(_w).applyMatrix4(frame).y;
    if (Math.max(ya, yb) - floor <= 0.15 * h) n++;
  }
  return n;
}

interface HarpFit { f: HarmonicaFit; yaw: number; source: MouthSource }

/** kgw_scene's harpMeasure: the mouth from the painted face (or, for a hands-free creature, its snout), else from the
 *  head joint when the arms were found without the mouth limit, else the silhouette's neck. */
function harpMeasure(root: Obj, standH: number, rig: ArmRig | null, rigMouth: boolean, creature: boolean): HarpFit | null {
  const hStand = standH > 0 ? standH : 1;
  let fromY: number | undefined;
  if (rig) {
    root.updateMatrixWorld(true);
    const base = root.getWorldPosition(_v).y;
    fromY = (rig.l.sh.getWorldPosition(_w).y + rig.r.sh.getWorldPosition(_v).y) / 2 - base - 0.06 * hStand;
  }
  const kit = faceMouth(root), snout = !kit && creature ? snoutMouth(root, 0.35 * hStand) : null, painted = kit ?? snout;
  const fromHead = !painted && rig && rigMouth ? rigMouthY(root, rig, hStand) : null;
  let f = harmonicaFit(root, standH > 0 ? standH : undefined, rig ? [rig.l.el, rig.r.el] : [], fromY, painted?.y ?? fromHead ?? undefined);
  if (!f) return null;
  if (painted) {
    const out = 0.01 * f.scale;
    f = { ...f, x: painted.x + Math.sin(painted.yaw) * out, z: painted.z + Math.cos(painted.yaw) * out };
  }
  return { f, yaw: painted?.yaw ?? 0, source: kit ? "face kit" : snout ? "snout" : fromHead !== null ? "head joint" : "silhouette" };
}

/** kgw_scene's stepHands at full grip, the figure at the origin facing +Z: the harmonica's ends, the scene's
 *  hands-free test (`shortBy` over 0.6) and, when the arms reach, the solve's gap. The arms' pose is put back. */
function handsOn(rig: ArmRig, fit: HarpFit): { shortBy: number; gap: number } {
  const m = new THREE.Object3D();
  m.position.set(fit.f.x, fit.f.mouthY, fit.f.z);
  m.rotation.set(0, Math.PI + fit.yaw, 0, "YXZ");
  const len = HARMONICA_SIZE.x * fit.f.scale, hh = HARMONICA_SIZE.y * fit.f.scale;
  const ax = new THREE.Vector3(1, 0, 0).applyQuaternion(m.quaternion), az = new THREE.Vector3(0, 0, 1).applyQuaternion(m.quaternion);
  const hA = m.position.clone().addScaledVector(ax, 0.42 * len).addScaledVector(az, 0.25 * hh), hB = m.position.clone().addScaledVector(ax, -0.42 * len).addScaledVector(az, 0.25 * hh);
  hA.y -= 0.25 * hh; hB.y -= 0.25 * hh;
  const shL = rig.l.sh.getWorldPosition(new THREE.Vector3()), shR = rig.r.sh.getWorldPosition(new THREE.Vector3());
  const swap = shL.distanceTo(hA) + shR.distanceTo(hB) > shL.distanceTo(hB) + shR.distanceTo(hA);
  const tl = swap ? hB : hA, tr = swap ? hA : hB;
  const reachL = rig.l.upper + rig.l.fore, reachR = rig.r.upper + rig.r.fore;
  const shortBy = Math.max((shL.distanceTo(tl) - reachL) / reachL, (shR.distanceTo(tr) - reachR) / reachR);
  if (shortBy > 0.6) return { shortBy, gap: 0 };
  const joints = [rig.l.sh, rig.l.el, rig.l.hand, rig.r.sh, rig.r.el, rig.r.hand], saved = joints.map((j) => j.quaternion.clone());
  const hold = (arm: ArmChain, target: Vec3, sh: Vec3): number => {
    const pole = sh.clone().add(new THREE.Vector3(arm.side * 0.7 * arm.upper, -arm.upper, -0.2 * arm.upper));
    const gap = solveArm(arm, target, pole, 1);
    cupHand(arm, m.position, 1);
    return gap;
  };
  const gap = Math.max(hold(rig.l, tl, shL), hold(rig.r, tr, shR));
  joints.forEach((j, i) => j.quaternion.copy(saved[i]!));
  return { shortBy, gap };
}

/** Builds nothing: measures a built figure the way the Knowledge World uses it (see the header). The figure is left
 *  posed by its own update at the origin; the caller disposes it. */
export function measureFigure(fig: CheckFigure, o: MeasureOptions): FigureMeasure {
  const fps = o.fps ?? 30, dt = 1 / fps, H0 = o.figureHeight ?? FIGURE_HEIGHT;
  const m: FigureMeasure = {
    role: o.role, human: o.human, figureHeight: H0, error: null, nanAt: null, nanHidden: null, standH: 0, bodyH: 0, floor: 0,
    facing: { by: "none", yaw: 0 }, faceCover: null, mouth: null, arms: null,
    legs: { kind: "none", seated: null, legLen: 0, stride: 0 }, stray: 0, carried: 0, slip: null, hover: 0, sink: 0,
  };
  const root = fig.group;
  let stage = "measuring it at rest";
  let t = 0;
  try {
    // kgw_scene setAvatar: the idle pose asked for, its standing height, legs and carried things in the rest pose
    fig.setState?.("idle");
    fig.setActivity?.("scan");
    fig.setIntensity?.(0.25);
    root.position.set(0, 0, 0);
    root.rotation.set(0, 0, 0);
    findNaN(root, true, m);
    m.standH = harmonicaFit(root)?.height ?? 0;
    if (!(m.standH > 0)) return m;
    const h = m.standH;
    root.updateMatrixWorld(true);
    const rig = findGaitRig(root, h);
    const carried = carriedProps(root, rig, h), carriedSet = new Set<Obj>(carried);
    m.carried = carried.length;
    m.bodyH = harmonicaFit(root, undefined, carried)?.height ?? h;
    const restFloor = floorOf(root);
    const frame = figureFrame(root, new THREE.Matrix4());
    m.stray = strayLegs(root, rig, frame, Number.isFinite(restFloor) ? restFloor : 0, h, carriedSet);
    const legLen = rig.kind === "none" ? 0 : rig.legLen;
    m.legs = {
      kind: rig.kind, seated: rig.kind === "none" && rig.seated ? "rest" : null, legLen,
      stride: rig.kind === "none" ? 0 : 4 * legLen * Math.sin(rig.kind === "quad" ? 0.45 : 0.5),
    };

    // its own idle for a second: the floor (each frame's lowest point, the one nearest the ground) and the face's
    // look (a mean over the frames, so a look around does not count) are what the scene shows
    stage = "running its idle (update)";
    let floor = Infinity, lookS = 0, lookC = 0, looks = 0;
    for (let i = 0; i < Math.round((o.idleS ?? 1) * fps); i++) {
      t += dt;
      fig.update(t, dt, true);
      const y = floorOf(root);
      if (Number.isFinite(y) && Math.abs(y) < Math.abs(floor)) floor = y;
      const yaw = faceLook(root);
      if (yaw !== null) { lookS += Math.sin(yaw); lookC += Math.cos(yaw); looks++; }
    }
    stage = "measuring it after its idle";
    m.floor = Number.isFinite(floor) ? floor : Number.isFinite(restFloor) ? restFloor : 0;
    const look = looks ? Math.atan2(lookS, lookC) : faceLook(root);
    const toes = look === null ? toeYaw(rig, figureFrame(root, frame), h) : null;
    m.facing = look !== null ? { by: "face", yaw: look } : toes !== null ? { by: "toes", yaw: toes } : snoutMouth(root, 0.35 * h) ? { by: "snout", yaw: 0 } : { by: "none", yaw: 0 };
    findNaN(root, false, m);
    if (rig.kind === "biped" && sitsNow(root, rig)) m.legs = { ...m.legs, seated: "idle" };

    // kgw_scene harmonica(): harpMeasure, then acquireArms (under the mouth, else anywhere with the mouth from the
    // head joint), the hands' props, the measure again with the arms (or as a hands-free creature)
    const first = harpMeasure(root, h, null, false, false);
    let arms = findArms(root, h, first?.f.mouthY);
    let rigMouth = false;
    if (!arms) { arms = findArms(root, h); rigMouth = !!arms; }
    const fit = arms ? harpMeasure(root, h, arms, rigMouth, false) : harpMeasure(root, h, null, false, true);
    const away = new Set<Obj>();
    if (fit) m.mouth = { source: fit.source, y: fit.f.mouthY };
    if (arms) {
      const hp = [...handProps(arms.l), ...handProps(arms.r)];
      const occ = fit ? faceOccluders(root, arms, { x: fit.f.x, y: fit.f.mouthY, z: fit.f.z }, fit.f.faceW) : [];
      for (const x of [...hp, ...occ]) away.add(x);
      const hands = fit ? handsOn(arms, fit) : { shortBy: Infinity, gap: 0 };
      m.arms = { reach: (arms.l.upper + arms.l.fore + arms.r.upper + arms.r.fore) / 2, shortBy: hands.shortBy, gap: hands.gap, handProps: hp.length, occluders: occ.length };
    }
    m.faceCover = faceCover(root, h, away);

    // the walk and the run, on the scene's frame order
    stage = "walking it";
    if (rig.kind !== "none" || !rig.seated) {
      let gr: GaitRig = rig, props: Obj[] = carried, foot = -1, fx = 0, fz = 0, z = 0;
      const st = newGait(), sp = gaitSpeeds(rig), stowed: Obj[] = [];
      const acc = { walk: { foot: 0, ground: 0 }, run: { foot: 0, ground: 0 } };
      let rider = false, low = Infinity;
      for (const [run, secs] of [[0, o.walkS ?? 2], [1, o.runS ?? 1.5]] as const) {
        const speed = run ? sp.run : sp.walk, a = run ? acc.run : acc.walk;
        for (let i = 0, n = Math.round(secs * fps); i < n; i++) {
          t += dt;
          const dist = speed * dt;
          z += dist;
          root.position.set(0, 0, z);
          root.rotation.set(0, 0, 0);
          stepGait(st, gr, dist, dt, true, run, true);
          fig.update(t, dt, true);
          if (foot === -1 && gr.kind === "biped" && st.weight < 0.25 && sitsNow(root, gr)) {
            applyGait(gr, { ...st, weight: 0 });
            gr = { kind: "none", legLen: gr.legLen, height: gr.height, seated: true };
            props = [];
            rider = true;
            continue;
          }
          for (const p of props) if (p.visible) { p.visible = false; if (!stowed.includes(p)) stowed.push(p); }
          applyGait(gr, st);
          root.position.y += st.bob;
          root.rotation.order = "YXZ";
          root.rotation.x = st.lean;
          if (gr.kind === "none" || st.weight < 0.9) { foot = -1; continue; }
          const settled = i * dt >= 0.6;
          // the planted foot of the first leg pair (a biped's legs, a quadruped's front legs), as the scene's slip
          const f = st.phase >= 0.25 && st.phase < 0.75 ? 0 : 1;
          const leg: LegChain = gr.kind === "biped" ? (f ? gr.r : gr.l) : (f ? gr.fr : gr.fl);
          footPoint(leg, _v);
          if (f === foot && settled) { a.foot += Math.hypot(_v.x - fx, _v.z - fz); a.ground += dist; }
          foot = f; fx = _v.x; fz = _v.z;
          // the lowest point while walking (a run leaves the ground by design), with what is put away hidden
          if (settled && !run) { const y = floorOf(root); if (Number.isFinite(y) && y < low) low = y; }
        }
      }
      if (Number.isFinite(low)) { m.hover = Math.max(0, low - m.floor); m.sink = Math.max(0, m.floor - low); }
      for (const p of stowed) p.visible = true;
      if (rider) m.legs = { ...m.legs, seated: m.legs.seated ?? "idle" };
      else if (gr.kind !== "none") m.slip = { walk: acc.walk.ground > 0 ? acc.walk.foot / acc.walk.ground : 0, run: acc.run.ground > 0 ? acc.run.foot / acc.run.ground : 0 };
      root.position.set(0, 0, 0);
      root.rotation.set(0, 0, 0);
    }
    findNaN(root, false, m);
  } catch (e) {
    m.error = `${stage}: ${(e as Error)?.message ?? String(e)}`;
  }
  return m;
}

// ----------------------------------------------------------------------------------------------- the canvas shim

/** A 2D context that accepts every call and counts the draws: the kit paints faces, emblems and patterns into
 *  canvases, and the host's face search reads only the canvas's size. */
function stubCanvas(width: number, height: number): Record<string, unknown> {
  const canvas: Record<string, unknown> = {
    width: Math.max(1, Math.round(width) || 300), height: Math.max(1, Math.round(height) || 150), style: {}, draws: 0,
    toDataURL: () => "data:,", addEventListener() { /* no events headless */ }, removeEventListener() { /* no events headless */ },
  };
  const image = (w: unknown, hgt: unknown): { width: number; height: number; data: Uint8ClampedArray } => {
    const a = Math.max(1, Math.floor(Number(w) || 1)), b = Math.max(1, Math.floor(Number(hgt) || 1));
    return { width: a, height: b, data: new Uint8ClampedArray(a * b * 4) };
  };
  const gradient = (): { addColorStop(): void } => ({ addColorStop() { /* recorded nowhere */ } });
  const state: Record<string | symbol, unknown> = {
    canvas, fillStyle: "#000000", strokeStyle: "#000000", lineWidth: 1, lineCap: "butt", lineJoin: "miter", miterLimit: 10,
    globalAlpha: 1, globalCompositeOperation: "source-over", font: "10px sans-serif", textAlign: "start", textBaseline: "alphabetic",
    shadowBlur: 0, shadowColor: "rgba(0, 0, 0, 0)", shadowOffsetX: 0, shadowOffsetY: 0, imageSmoothingEnabled: true, filter: "none",
    lineDashOffset: 0, direction: "inherit", letterSpacing: "0px",
  };
  const fixed: Record<string, (...a: unknown[]) => unknown> = {
    measureText: (text) => {
      const px = /(\d+(?:\.\d+)?)px/.exec(String(state.font)), s = px ? Number(px[1]) : 10, w = String(text).length * s * 0.55;
      return { width: w, actualBoundingBoxAscent: 0.8 * s, actualBoundingBoxDescent: 0.2 * s, actualBoundingBoxLeft: 0, actualBoundingBoxRight: w, fontBoundingBoxAscent: 0.8 * s, fontBoundingBoxDescent: 0.2 * s };
    },
    getImageData: (_x, _y, w, hgt) => image(w, hgt),
    createImageData: (w, hgt) => (w && typeof w === "object" && "width" in w && "height" in w ? image(w.width, w.height) : image(w, hgt)),
    createLinearGradient: gradient, createRadialGradient: gradient, createConicGradient: gradient,
    createPattern: () => ({ setTransform() { /* headless */ } }),
    getTransform: () => ({ a: 1, b: 0, c: 0, d: 1, e: 0, f: 0 }),
    getLineDash: () => [], isPointInPath: () => false, isPointInStroke: () => false,
  };
  const ctx = new Proxy(state, {
    get(target, key) {
      if (typeof key === "string" && key in fixed) return fixed[key];
      if (key in target) return target[key];
      return () => { canvas.draws = (canvas.draws as number) + 1; };
    },
    set(target, key, value) { target[key] = value; return true; },
  });
  canvas.getContext = (kind: unknown) => (kind === "2d" ? ctx : null);
  return canvas;
}

/** Installs the headless canvas (document.createElement("canvas"), OffscreenCanvas) when there is no DOM. Tool only. */
export function installCanvasShim(): void {
  const g = globalThis as Record<string, unknown>;
  if (g.document === undefined) {
    const element = (): Record<string, unknown> => ({ style: {}, setAttribute() { /* headless */ }, appendChild() { /* headless */ }, addEventListener() { /* headless */ } });
    g.document = {
      createElement: (tag: string) => (String(tag).toLowerCase() === "canvas" ? stubCanvas(300, 150) : element()),
      createElementNS: (_ns: string, tag: string) => (String(tag).toLowerCase() === "canvas" ? stubCanvas(300, 150) : element()),
    };
  }
  if (g.OffscreenCanvas === undefined) g.OffscreenCanvas = function OffscreenCanvas(w: number, hgt: number) { return stubCanvas(w, hgt); };
}

// ------------------------------------------------------------------------------------------------ the worlds

/** Bundles a world's src/index.ts like tools/build_world.ts (ESM, browser, "three" external, no bare imports; not
 *  minified, so a stack names the author's code), imports it, calls its default export with the real host and
 *  validates the definition like the renderer does. */
export async function loadWorld(dir: string): Promise<WorldDefinition> {
  const ws = parseWorldJson(JSON.parse(readFileSync(join(dir, "world.json"), "utf8")));
  const entry = join(dir, "src", "index.ts");
  if (!existsSync(entry)) throw new Error(`${entry} is missing`);
  const out = await Bun.build({ entrypoints: [entry], format: "esm", target: "browser", minify: false, splitting: false, external: ["three", "three/*"] });
  if (!out.success) throw new Error(`bundle failed: ${out.logs.map((l) => String(l)).join("; ")}`);
  if (out.outputs.length !== 1) throw new Error(`the bundle must be one file; it emitted ${out.outputs.length}`);
  const js = await out.outputs[0]!.text();
  const bare = findBareImports(js);
  if (bare.length) throw new Error(`the bundle imports ${bare.join(", ")}; a world must not import "three" or any package at runtime (use host.THREE and host.kit)`);
  // A private directory (mkdtemp: unique, owner-only), never a guessable name in the shared temp dir.
  const tmp = mkdtempSync(join(tmpdir(), "lucid-kgw-check-"));
  const file = join(tmp, `${basename(dir)}.mjs`);
  writeFileSync(file, js, { flag: "wx", mode: 0o600 });
  let mod: Record<string, unknown>;
  // the world under check is chosen at run time (its freshly bundled source), so it cannot be a static import
  try { mod = await import(pathToFileURL(file).href); } finally { rmSync(tmp, { recursive: true, force: true }); }
  const define = mod.default;
  if (typeof define !== "function") throw new Error("src/index.ts has no default export defineWorld(host)");
  const def: unknown = define(host);
  const v = validateWorld(def, { id: ws.id, version: ws.version, name: ws.name, module: "world.js", apiVersion: ws.apiVersion, installedAt: "" });
  if (!v.ok) throw new Error(`the host rejects the world: ${v.error}`);
  return v.def;
}

/** One figure the check builds: the node id it is cast for (variant 0 is the Knowledge World avatar's own,
 *  kgw_view.AV_ID), its seed, tier and persona color. */
export interface Variant { nodeId: string; seed: number; tier: WorldTier; hue: string }

const TIERS: readonly WorldTier[] = ["full", "full", "reduced", "minimal"];
export function variantsFor(n: number): Variant[] {
  return Array.from({ length: Math.max(1, n) }, (_, i) => {
    const nodeId = i === 0 ? "kgw-avatar" : `kgw-check-${i}`;
    return { nodeId, seed: worldSeed(nodeSeed(nodeId)), tier: TIERS[i % TIERS.length]!, hue: i === 0 ? DEFAULT_SAVE.hue : HUES[i % HUES.length]!.value };
  });
}

export interface VariantResult { variant: number; nodeId: string; tier: WorldTier; appearance: string; status: Status; findings: Finding[]; measure: FigureMeasure; ms: number }
export interface RoleResult { world: string; avatar: string; name: string; role: WorldRole; parentRole: WorldRole | null; human: boolean; status: Status; variants: VariantResult[] }
export interface WorldResult { key: string; dir: string; ms: number; error: string | null; roles: RoleResult[] }

/** Checks every avatar the Knowledge World offers for a world (kgw_model.avatarRoster), each in `variants` builds. */
export function checkWorld(def: WorldDefinition, variants: readonly Variant[]): RoleResult[] {
  const roles: RoleResult[] = [];
  const options = optionDefaults(def.options);
  for (const a of avatarRoster([{ key: def.id, label: def.label }])) {
    if (!a.world) continue;
    const group = castGroupOf(def.castRoles, a.role), human = group === "human";
    const out: VariantResult[] = [];
    variants.forEach((v, i) => {
      const started = performance.now();
      const appearance = new CastBook().appearanceFor(v.nodeId, group);
      const detail = v.tier === "minimal" ? "minimal" : v.tier === "reduced" ? "reduced" : "full";
      let fig: WorldFigure | null = null, measure: FigureMeasure;
      try {
        fig = def.createFigure({
          role: a.role, parentRole: a.parentRole, look: lookFor(v.hue), detail, tier: v.tier, flat: false, seed: v.seed, brand: null, options,
          ...(appearance ? { appearance } : {}),
        });
        measure = measureFigure(fig, { role: a.role, human });
      } catch (e) {
        measure = { ...measureFigure({ group: new THREE.Group(), update() { /* nothing built */ } }, { role: a.role, human }), error: `createFigure threw: ${(e as Error)?.message ?? String(e)}` };
      }
      try { fig?.dispose(); } catch (e) { measure.error ??= `dispose threw: ${(e as Error)?.message ?? String(e)}`; }
      const findings = judge(measure);
      const look = appearance ? `${appearance.presentation} b${appearance.body} skin${appearance.skinIndex} ${appearance.hair}` : "creature";
      out.push({ variant: i, nodeId: v.nodeId, tier: v.tier, appearance: look, status: worst(findings), findings, measure, ms: Math.round(performance.now() - started) });
    });
    roles.push({ world: def.id, avatar: a.id, name: a.label.slice(def.label.length).trim(), role: a.role, parentRole: a.parentRole, human, status: worst(out), variants: out });
  }
  return roles;
}

// --------------------------------------------------------------------------------------------------- the report

const fix2 = (x: number): string => x.toFixed(2);

/** One table row per avatar: its status, legs, arms, mouth, height (x FIGURE_HEIGHT, the range over the variants),
 *  the worst slip, and how many findings need a look. Pure. */
export function tableRows(results: readonly WorldResult[]): string[][] {
  const rows: string[][] = [["World", "Avatar", "Status", "Legs", "Arms", "Mouth", "Height", "Slip", "Facing"]];
  for (const w of results) {
    if (w.error) { rows.push([w.key, "(world)", "FAIL", "", "", "", "", "", ""]); continue; }
    for (const r of w.roles) {
      const ms = r.variants.map((v) => v.measure).filter((m) => !m.error && m.standH > 0);
      const m = ms[0];
      const legs = m ? (m.legs.seated ? "seated" : m.legs.kind) : "-";
      const arms = m ? (!m.arms ? "none" : m.arms.shortBy > 0.6 ? "hands-free" : "hands") : "-";
      const hs = ms.map((x) => x.bodyH / x.figureHeight);
      const height = hs.length ? (Math.min(...hs) === Math.max(...hs) ? fix2(hs[0]!) : `${fix2(Math.min(...hs))}-${fix2(Math.max(...hs))}`) : "-";
      const slips = ms.flatMap((x) => (x.slip ? [Math.max(x.slip.walk, x.slip.run)] : []));
      rows.push([w.key, r.name, r.status, legs, arms, m?.mouth?.source ?? "-", height, slips.length ? fix2(Math.max(...slips)) : "-", m ? m.facing.by : "-"]);
    }
  }
  return rows;
}

/** A plain text table (columns padded to their widest cell). Pure. */
export function formatTable(rows: readonly string[][]): string {
  const widths = rows[0]!.map((_, c) => Math.max(...rows.map((r) => (r[c] ?? "").length)));
  const line = (r: readonly string[]): string => r.map((cell, c) => cell.padEnd(widths[c]!)).join("  ").trimEnd();
  return [line(rows[0]!), widths.map((w) => "-".repeat(w)).join("  "), ...rows.slice(1).map(line)].join("\n");
}

/** The reasons under the table: per avatar, each WARN or FAIL message once, with the variants it showed in. Pure. */
export function reasonLines(results: readonly WorldResult[]): string[] {
  const out: string[] = [];
  for (const w of results) {
    if (w.error) { out.push(`FAIL ${w.key}: ${w.error}`); continue; }
    for (const r of w.roles) {
      const seen = new Map<string, { status: Status; vs: number[] }>();
      for (const v of r.variants) for (const f of v.findings) {
        if (f.status === "PASS") continue;
        const k = `${f.check}: ${f.msg}`, s = seen.get(k);
        if (s) s.vs.push(v.variant); else seen.set(k, { status: f.status, vs: [v.variant] });
      }
      for (const [k, s] of seen) out.push(`${s.status} ${w.key} ${r.name} [v${s.vs.join(",v")}] ${k}`);
    }
  }
  return out;
}

// --------------------------------------------------------------------------------------------------------- CLI

/** The fifty states as add-on folder keys. */
export const US_STATES: readonly string[] = [
  "alabama", "alaska", "arizona", "arkansas", "california", "colorado", "connecticut", "delaware", "florida", "georgia",
  "hawaii", "idaho", "illinois", "indiana", "iowa", "kansas", "kentucky", "louisiana", "maine", "maryland",
  "massachusetts", "michigan", "minnesota", "mississippi", "missouri", "montana", "nebraska", "nevada", "new-hampshire", "new-jersey",
  "new-mexico", "new-york", "north-carolina", "north-dakota", "ohio", "oklahoma", "oregon", "pennsylvania", "rhode-island", "south-carolina",
  "south-dakota", "tennessee", "texas", "utah", "vermont", "virginia", "washington", "west-virginia", "wisconsin", "wyoming",
];

export interface CheckArgs { src: string[]; root: string | null; keys: string[]; states: boolean; json: boolean; variants: number; help: boolean }

/** Pure argument parser. Unknown flags throw. */
export function parseCheckArgs(argv: readonly string[]): CheckArgs {
  const a: CheckArgs = { src: [], root: null, keys: [], states: false, json: false, variants: 4, help: false };
  for (let i = 0; i < argv.length; i++) {
    const k = argv[i]!;
    const val = (): string => {
      const v = argv[++i];
      if (v === undefined || v.startsWith("--")) throw new Error(`${k} needs a value`);
      return v;
    };
    if (k === "--src") a.src.push(val());
    else if (k === "--root") a.root = val();
    else if (k === "--keys") a.keys.push(...val().split(",").map((s) => s.trim()).filter(Boolean));
    else if (k === "--states") a.states = true;
    else if (k === "--json") a.json = true;
    else if (k === "--variants") {
      const n = Number(val());
      if (!Number.isInteger(n) || n < 1 || n > 16) throw new Error("--variants must be 1 to 16");
      a.variants = n;
    } else if (k === "--help" || k === "-h") a.help = true;
    else throw new Error(`unknown argument ${k}`);
  }
  if ((a.keys.length || a.states) && !a.root) throw new Error("--keys and --states need --root <worlds dir>");
  return a;
}

/** The world folders the arguments name, in order, without repeats. `list` returns a root's child folder names. */
export function resolveSources(a: CheckArgs, list: (dir: string) => string[]): string[] {
  const out: string[] = a.src.map((s) => resolve(s));
  if (a.root) {
    const root = resolve(a.root);
    for (const k of a.keys) out.push(join(root, k));
    if (a.states) for (const k of list(root).filter((d) => US_STATES.includes(d)).sort()) out.push(join(root, k));
  }
  return [...new Set(out)];
}

const USAGE = `world_kgw_check - do a world's figures work as Knowledge World avatars? (P-WORLDS.5, ADR-0736)

  bun tools/world_kgw_check.ts --src <world dir> [--src <world dir> ...] [--variants N] [--json]
  bun tools/world_kgw_check.ts --root <worlds dir> --keys arizona,texas [--json]
  bun tools/world_kgw_check.ts --root <worlds dir> --states [--json]

A world dir holds world.json and src/index.ts (default export defineWorld(host)). No package, engine or browser:
the source is bundled in memory and built with the real host kit. Every Knowledge World avatar of the world (lead,
crew, sidekick, helper) is built N times (default 4: the avatar's own seed, then other seeds, appearances and tiers)
and judged: height, feet at y = 0, facing +Z, a visible painted face, the mouth, the arms on the harmonica, the legs,
what it keeps beside it, and the planted foot's slip over a 2 s walk and a 1.5 s run. Exit 1 when anything FAILs.
See docs/WORLDS.md, "Knowledge World avatars".`;

async function main(): Promise<void> {
  const a = parseCheckArgs(process.argv.slice(2));
  const dirs = resolveSources(a, (d) => readdirSync(d, { withFileTypes: true }).filter((e) => e.isDirectory()).map((e) => e.name));
  if (a.help || !dirs.length) { console.log(USAGE); return; }
  installCanvasShim();
  const variants = variantsFor(a.variants);
  const results: WorldResult[] = [];
  const started = performance.now();
  for (const dir of dirs) {
    const t0 = performance.now();
    let res: WorldResult;
    try {
      const def = await loadWorld(dir);
      res = { key: def.id, dir, ms: 0, error: null, roles: checkWorld(def, variants) };
    } catch (e) {
      res = { key: basename(dir), dir, ms: 0, error: (e as Error)?.message ?? String(e), roles: [] };
    }
    res.ms = Math.round(performance.now() - t0);
    results.push(res);
    if (!a.json) console.error(`checked ${res.key} in ${(res.ms / 1000).toFixed(1)} s`);
  }
  const all = results.flatMap((w) => (w.error ? [{ status: "FAIL" as Status }] : w.roles));
  const count = (s: Status): number => all.filter((r) => r.status === s).length;
  const summary = { worlds: results.length, avatars: all.length, pass: count("PASS"), warn: count("WARN"), fail: count("FAIL"), seconds: Math.round(performance.now() - started) / 1000 };
  if (a.json) console.log(JSON.stringify({ summary, worlds: results }, null, 2));
  else {
    console.log(formatTable(tableRows(results)));
    const reasons = reasonLines(results);
    if (reasons.length) console.log(`\n${reasons.join("\n")}`);
    console.log(`\n${summary.worlds} world(s), ${summary.avatars} avatar(s): ${summary.pass} PASS, ${summary.warn} WARN, ${summary.fail} FAIL in ${summary.seconds} s (${variants.length} build(s) each)`);
  }
  if (summary.fail) process.exitCode = 1;
}

if (import.meta.main) {
  main().catch((e: unknown) => { console.error(`world_kgw_check: ${(e as Error).message}`); process.exitCode = 1; });
}
