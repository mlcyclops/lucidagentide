// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_harmonica_mesh.ts - P-WORLDS.KG12 (ADR-0717): the campfire harmonica as three.js geometry, and
// where it sits at a figure's mouth.
//
// - `harmonicaGeometry(tier)`: a 10-hole diatonic, HARMONICA_SIZE 10.2 x 2.6 x 2.8 cm, centered on the origin, length
//   along x, the mouthpiece (the holes) facing +z, the top cover up (+y). A pear-wood comb sandwiched by two brass
//   reed plates, its front 1.2 mm proud of the covers, with 10 square holes (dark chambers behind each); two chrome
//   cover plates (an arched profile with a bright bevel band along the front, an open vent along the back, closed
//   ends) each with an engraved band between two engraved lines; the hole numbers 1..10 as tiny embossed
//   seven-segment marks on the top cover above their holes (read from the player's side: hole 1 on the player's
//   left); and a screw head at each end of each cover. One non-indexed BufferGeometry with `position`, `normal` and
//   `color` (vertex colors, flat per triangle; the cover arches are smooth-shaded), no uvs. Two draw groups: group 0
//   the metal (covers, marks, screws, reed plates), group 1 the wooden comb, so the scene can give the metal a
//   MeshStandardMaterial (metalness 0.8, roughness 0.3) and the wood a matte one; a single material also works.
//   Budget: <= HARMONICA_TRI_BUDGET triangles at every tier (the reduced tier drops the marks' sides and half the
//   engraving, the minimal tier the engraving and the screws).
// - `holeX(hole)`: the local x of a hole's center (holes 1..10 from -x to +x, centered on 0).
// - `harmonicaFit(root, height?)`: where the harmonica goes for a figure in its current pose, measured from its
//   visible body meshes (sampled vertices, skinning and morphs applied; instanced meshes and additive or see-through
//   effects such as auras and ground rings left out) in the frame of the root's position and yaw (the root's own
//   scale is included). The mouth is found from below, so tall hair, horns or a hat never move it: the upper body is
//   cut into rows, the neck is the first row (going up) under half the width of the widest row beneath it (the
//   shoulders), and the mouth sits 4.5% of the standing height (`height`, else this pose's) above the neck's
//   narrowest row (a creature with no neck: 12% of the height under its top). At the mouth's height the face's width
//   (its middle 80%) sizes the harmonica (0.8 x it, about 0.55 x the head's width) and the face's front around the
//   middle places it: the comb's front pressed a few millimeters into the lips. The shoulders' height comes along for
//   framing a close-up.

import * as THREE from "three";
import type { PerfTier } from "./perf_tier.ts";

type RGB = readonly [number, number, number];
type V3 = THREE.Vector3;

/** The harmonica's size (m): length along x, height along y, depth along z. */
export const HARMONICA_SIZE = { x: 0.102, y: 0.026, z: 0.028 } as const;
/** The triangle budget at every tier. */
export const HARMONICA_TRI_BUDGET = 1500;

const HOLES = 10;
const HX = HARMONICA_SIZE.x / 2, HZ = HARMONICA_SIZE.z / 2;
const PITCH = 0.0086, HOLE_W = 0.0052, HOLE_H = 0.0052, HOLE_DEPTH = 0.0075;
const COMB_X = 0.0495, COMB_Y = 0.004, COMB_BACK = -0.0125;
const PLATE_X = 0.0505, PLATE_Y = 0.0047, PLATE_Z = 0.0128;
const TOP = 0.0127, RAISE = 0.0003, SHELL = 0.0005, BAND_X = 0.032;

const v = (x: number, y: number, z: number): V3 => new THREE.Vector3(x, y, z);
const clamp = (x: number, a: number, b: number): number => (x < a ? a : x > b ? b : x);

/** The working-space color of a hex, as THREE.Color reads it (the same conversion as the other kgw parts). */
function lin(hex: number): RGB { const c = new THREE.Color(hex); return [c.r, c.g, c.b]; }
const mix = (a: RGB, b: RGB, t: number): RGB => [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t];

const CHROME = lin(0xc3c8ce), CHROME_HI = lin(0xf4f6f8), CHROME_SOFT = lin(0xdde1e5), LINE = lin(0x30343a);
const BAND_A = lin(0x9aa0a8), BAND_B = lin(0xb8bec6), INNER = lin(0x5c626a), MARK = lin(0xf2f4f7), SCREW = lin(0xa6acb4);
const BRASS = lin(0xc9a24c), WOOD = lin(0x9b6b3c), WOOD_D = lin(0x84572d), WOOD_L = lin(0xb0804c), WALL = lin(0x3b2716);
const HOLE = lin(0x0f0a07);

/** A deterministic 0..1 hash of an integer. */
function hash(a: number): number {
  let h = Math.imul(a | 0, 0x27d4eb2d) ^ 0x165667b1;
  h = Math.imul(h ^ (h >>> 15), 0x85ebca6b);
  h = Math.imul(h ^ (h >>> 13), 0xc2b2ae35);
  return ((h ^ (h >>> 16)) >>> 0) / 4294967296;
}

// ---- the kit ---------------------------------------------------------------------------------------------------

/** Collects flat triangles (position, normal, color) for one non-indexed geometry. */
class Kit {
  readonly pos: number[] = [];
  readonly nor: number[] = [];
  readonly col: number[] = [];

  /** The vertex count so far. */
  count(): number { return this.pos.length / 3; }

  tri(a: V3, b: V3, c: V3, na: V3, nb: V3, nc: V3, k: RGB): void {
    this.pos.push(a.x, a.y, a.z, b.x, b.y, b.z, c.x, c.y, c.z);
    this.nor.push(na.x, na.y, na.z, nb.x, nb.y, nb.z, nc.x, nc.y, nc.z);
    for (let i = 0; i < 3; i++) this.col.push(k[0], k[1], k[2]);
  }

  /** A flat triangle wound to face `out` (its normal from the geometry). */
  face(a: V3, b: V3, c: V3, out: V3, k: RGB): void {
    const n = b.clone().sub(a).cross(c.clone().sub(a));
    if (n.lengthSq() < 1e-30) return;
    if (n.dot(out) < 0) { n.negate(); this.tri(a, c, b, n.normalize(), n, n, k); return; }
    n.normalize();
    this.tri(a, b, c, n, n, n, k);
  }

  /** A planar convex quad a-b-c-d (in outline order) wound to face `out`; flat (normal `out`) unless per-corner
   *  normals are given. */
  quad(a: V3, b: V3, c: V3, d: V3, out: V3, k: RGB, n?: readonly [V3, V3, V3, V3]): void {
    const g = b.clone().sub(a).cross(c.clone().sub(a));
    if (g.lengthSq() < 1e-30) g.copy(c.clone().sub(a).cross(d.clone().sub(a)));
    const f = out.clone().normalize();
    const [na, nb, nc, nd] = n ?? [f, f, f, f];
    if (g.dot(out) >= 0) { this.tri(a, b, c, na, nb, nc, k); this.tri(a, c, d, na, nc, nd, k); }
    else { this.tri(a, d, c, na, nd, nc, k); this.tri(a, c, b, na, nc, nb, k); }
  }

  /** A convex polygon fanned from its centroid, facing `out`. */
  fan(pts: readonly V3[], out: V3, k: RGB): void {
    const c = new THREE.Vector3();
    for (const p of pts) c.add(p);
    c.divideScalar(Math.max(1, pts.length));
    for (let i = 0; i < pts.length; i++) this.face(c, pts[i]!, pts[(i + 1) % pts.length]!, out, k);
  }

  /** An axis-aligned box; `skip` lists faces to leave out ("+x", "-x", "+y", "-y", "+z", "-z"). */
  box(x0: number, x1: number, y0: number, y1: number, z0: number, z1: number, k: RGB, skip: readonly string[] = []): void {
    const has = (f: string): boolean => !skip.includes(f);
    if (has("+x")) this.quad(v(x1, y0, z0), v(x1, y1, z0), v(x1, y1, z1), v(x1, y0, z1), v(1, 0, 0), k);
    if (has("-x")) this.quad(v(x0, y0, z0), v(x0, y1, z0), v(x0, y1, z1), v(x0, y0, z1), v(-1, 0, 0), k);
    if (has("+y")) this.quad(v(x0, y1, z0), v(x1, y1, z0), v(x1, y1, z1), v(x0, y1, z1), v(0, 1, 0), k);
    if (has("-y")) this.quad(v(x0, y0, z0), v(x1, y0, z0), v(x1, y0, z1), v(x0, y0, z1), v(0, -1, 0), k);
    if (has("+z")) this.quad(v(x0, y0, z1), v(x1, y0, z1), v(x1, y1, z1), v(x0, y1, z1), v(0, 0, 1), k);
    if (has("-z")) this.quad(v(x0, y0, z0), v(x1, y0, z0), v(x1, y1, z0), v(x0, y1, z0), v(0, 0, -1), k);
  }
}

// ---- the parts -------------------------------------------------------------------------------------------------

interface Detail { hatch: number; markSides: boolean; screws: boolean }

function detailOf(tier: PerfTier): Detail {
  if (tier === "minimal") return { hatch: 0, markSides: false, screws: false };
  if (tier === "reduced") return { hatch: 8, markSides: false, screws: true };
  return { hatch: 16, markSides: true, screws: true };
}

/** The top cover's outer profile (z, y), front to back: the lip on the reed plate, the bright bevel, the flat top
 *  (the numbers, an engraved line, the engraved band, a second line), the curve down to the open back. */
const PROFILE: readonly (readonly [number, number])[] = [
  [PLATE_Z, PLATE_Y], [PLATE_Z, 0.009], [0.0116, 0.0118], [0.0098, TOP], [0.006, TOP], [0.0054, TOP],
  [-0.0046, TOP], [-0.0052, TOP], [-0.0082, 0.0124], [-0.0118, 0.0108], [-0.0136, 0.0082], [-HZ, 0.0062],
];
type Seg = "plate" | "hi" | "line" | "band" | "soft";
/** The paint of each profile segment (PROFILE.length - 1 of them). */
const SEGS: readonly Seg[] = ["plate", "hi", "plate", "plate", "line", "band", "line", "plate", "soft", "plate", "plate"];
const SEG_RGB: Readonly<Record<Seg, RGB>> = { plate: CHROME, hi: CHROME_HI, line: LINE, band: BAND_A, soft: CHROME_SOFT };
/** The numbers' row on the top cover (z of its middle) and a digit's size (x by z) and stroke. */
const MARK_Z = 0.0078, DIGIT_W = 0.0014, DIGIT_H = 0.0026, STROKE = 0.00035, DIGIT_GAP = 0.0006;

/** One cover plate (sy 1 the top, -1 the bottom, mirrored): the outer arch, the inner face, the back edge, the end
 *  caps; the numbers and screws when asked. */
function cover(k: Kit, sy: 1 | -1, d: Detail): void {
  const P = PROFILE.map(([z, y]) => [z, y * sy] as const);
  const n = P.length;
  // each segment's outward normal: away from a point inside the arch
  const segN: V3[] = [];
  for (let i = 0; i + 1 < n; i++) {
    const [z0, y0] = P[i]!, [z1, y1] = P[i + 1]!;
    const len = Math.hypot(z1 - z0, y1 - y0) || 1;
    const nn = v(0, -(z1 - z0) / len, (y1 - y0) / len);
    if (nn.y * ((y0 + y1) / 2 - 0.006 * sy) + nn.z * ((z0 + z1) / 2) < 0) nn.negate();
    segN.push(nn);
  }
  const ptN = P.map((_, i) => {
    const s = v(0, 0, 0);
    if (i > 0) s.add(segN[i - 1]!);
    if (i < n - 1) s.add(segN[i]!);
    return s.normalize();
  });
  const at = (x: number, i: number): V3 => v(x, P[i]![1], P[i]![0]);
  // the outer arch; the band segment is cut along x into the engraving between plain ends
  for (let i = 0; i + 1 < n; i++) {
    const seg = SEGS[i] ?? "plate";
    const cuts: { x0: number; x1: number; k: RGB }[] = [];
    if (seg === "band") {
      cuts.push({ x0: -HX, x1: -BAND_X, k: CHROME });
      const m = Math.max(1, d.hatch);
      for (let j = 0; j < m; j++) {
        const tone = d.hatch > 0 ? 0.5 + 0.5 * Math.sin(j * 2.4 + 0.7) : 0.35;
        cuts.push({ x0: -BAND_X + (2 * BAND_X * j) / m, x1: -BAND_X + (2 * BAND_X * (j + 1)) / m, k: mix(BAND_A, BAND_B, tone) });
      }
      cuts.push({ x0: BAND_X, x1: HX, k: CHROME });
    } else cuts.push({ x0: -HX, x1: HX, k: SEG_RGB[seg] });
    const na = ptN[i]!, nb = ptN[i + 1]!;
    for (const c of cuts) k.quad(at(c.x0, i), at(c.x1, i), at(c.x1, i + 1), at(c.x0, i + 1), segN[i]!, c.k, [na, na, nb, nb]);
  }
  // the inner face, a shell's thickness in (seen through the open back)
  const inner = (x: number, i: number): V3 => at(x, i).addScaledVector(ptN[i]!, -SHELL);
  for (let i = 0; i + 1 < n; i++) {
    const na = ptN[i]!.clone().negate(), nb = ptN[i + 1]!.clone().negate();
    k.quad(inner(-HX, i), inner(HX, i), inner(HX, i + 1), inner(-HX, i + 1), segN[i]!.clone().negate(), INNER, [na, na, nb, nb]);
  }
  // the back edge
  const last = n - 1;
  const tip = at(0, last).sub(at(0, last - 1)).normalize();
  k.quad(at(-HX, last), at(HX, last), inner(HX, last), inner(-HX, last), tip, CHROME);
  // the closed ends, down to the reed plate
  for (const sx of [-1, 1] as const) {
    const pts = P.map(([z, y]) => v(sx * HX, y, z));
    pts.push(v(sx * HX, sy * PLATE_Y, -HZ));
    k.fan(pts, v(sx, 0, 0), CHROME);
  }
  if (d.screws) for (const sx of [-1, 1] as const) screw(k, sx * 0.0465, sy, 0.0005);
  if (sy === 1) for (let h = 1; h <= HOLES; h++) holeNumber(k, h, d.markSides);
}

/** A low domed screw head on a cover's flat top. */
function screw(k: Kit, x: number, sy: 1 | -1, z: number): void {
  const R = 0.0016, N = 8;
  const apex = v(x, sy * (TOP + RAISE), z), up = v(0, sy, 0);
  for (let j = 0; j < N; j++) {
    const a0 = (j / N) * Math.PI * 2, a1 = ((j + 1) / N) * Math.PI * 2;
    k.face(apex, v(x + Math.cos(a0) * R, sy * TOP, z + Math.sin(a0) * R), v(x + Math.cos(a1) * R, sy * TOP, z + Math.sin(a1) * R), up, j === 0 || j === 4 ? LINE : SCREW);
  }
}

/** Seven segments (a top, b top right, c bottom right, d bottom, e bottom left, f top left, g middle) per digit. */
const DIGITS: readonly string[] = ["abcdef", "bc", "abged", "abgcd", "fgbc", "afgcd", "afgecd", "abc", "abcdefg", "abcdfg"];

/** A hole's number, embossed on the top cover just behind the front bevel, read from the player's side (the digit's
 *  up toward -z, its right toward +x). */
function holeNumber(k: Kit, hole: number, sides: boolean): void {
  const text = String(hole);
  const total = text.length * DIGIT_W + (text.length - 1) * DIGIT_GAP;
  const W = DIGIT_W, H = DIGIT_H, S = STROKE;
  for (let c = 0; c < text.length; c++) {
    const segs = DIGITS[Number(text[c])] ?? "";
    const cx = holeX(hole) - total / 2 + c * (W + DIGIT_GAP) + W / 2;
    // each segment as a rectangle in the digit's (u right, v up) space
    const rect: Readonly<Record<string, readonly [number, number, number, number]>> = {
      a: [-W / 2, W / 2, H / 2 - S, H / 2], g: [-W / 2, W / 2, -S / 2, S / 2], d: [-W / 2, W / 2, -H / 2, -H / 2 + S],
      b: [W / 2 - S, W / 2, 0, H / 2], c: [W / 2 - S, W / 2, -H / 2, 0], f: [-W / 2, -W / 2 + S, 0, H / 2], e: [-W / 2, -W / 2 + S, -H / 2, 0],
    };
    for (const s of segs) {
      const r = rect[s];
      if (!r) continue;
      const [u0, u1, v0, v1] = r;
      k.box(cx + u0, cx + u1, TOP, TOP + RAISE, MARK_Z - v1, MARK_Z - v0, MARK, sides ? ["-y"] : ["-y", "+x", "-x", "+z", "-z"]);
    }
  }
}

/** The two brass reed plates between the comb and the covers (their edges show along the front and the ends). */
function reedPlates(k: Kit): void {
  k.box(-PLATE_X, PLATE_X, COMB_Y, PLATE_Y, -PLATE_Z, PLATE_Z, BRASS, ["-y"]);
  k.box(-PLATE_X, PLATE_X, -PLATE_Y, -COMB_Y, -PLATE_Z, PLATE_Z, BRASS, ["+y"]);
}

/** The wooden comb: the front with its 10 square holes and their chambers, the ledge proud of the plates, the back
 *  and the ends (its top and bottom lie under the reed plates). */
function comb(k: Kit): void {
  const hw = HOLE_W / 2, hh = HOLE_H / 2, zF = HZ, zB = HZ - HOLE_DEPTH;
  const fwd = v(0, 0, 1);
  const front = (x0: number, x1: number, y0: number, y1: number, c: RGB): void => k.quad(v(x0, y0, zF), v(x1, y0, zF), v(x1, y1, zF), v(x0, y1, zF), fwd, c);
  front(-COMB_X, COMB_X, hh, COMB_Y, WOOD);
  front(-COMB_X, COMB_X, -COMB_Y, -hh, WOOD);
  // the tines between the holes, each a slightly different piece of the grain
  let x = -COMB_X;
  for (let h = 1; h <= HOLES + 1; h++) {
    const x1 = h <= HOLES ? holeX(h) - hw : COMB_X;
    front(x, x1, -hh, hh, mix(WOOD_D, WOOD_L, hash(h)));
    x = h <= HOLES ? holeX(h) + hw : x;
  }
  // the chambers
  for (let h = 1; h <= HOLES; h++) {
    const cx = holeX(h), x0 = cx - hw, x1 = cx + hw;
    k.quad(v(x0, hh, zB), v(x1, hh, zB), v(x1, hh, zF), v(x0, hh, zF), v(0, -1, 0), WALL);
    k.quad(v(x0, -hh, zB), v(x1, -hh, zB), v(x1, -hh, zF), v(x0, -hh, zF), v(0, 1, 0), WALL);
    k.quad(v(x0, -hh, zB), v(x0, hh, zB), v(x0, hh, zF), v(x0, -hh, zF), v(1, 0, 0), WALL);
    k.quad(v(x1, -hh, zB), v(x1, hh, zB), v(x1, hh, zF), v(x1, -hh, zF), v(-1, 0, 0), WALL);
    k.quad(v(x0, -hh, zB), v(x1, -hh, zB), v(x1, hh, zB), v(x0, hh, zB), fwd, HOLE);
  }
  // the ledge of comb proud of the plates, the back and the ends
  k.quad(v(-COMB_X, COMB_Y, PLATE_Z), v(COMB_X, COMB_Y, PLATE_Z), v(COMB_X, COMB_Y, zF), v(-COMB_X, COMB_Y, zF), v(0, 1, 0), WOOD_L);
  k.quad(v(-COMB_X, -COMB_Y, PLATE_Z), v(COMB_X, -COMB_Y, PLATE_Z), v(COMB_X, -COMB_Y, zF), v(-COMB_X, -COMB_Y, zF), v(0, -1, 0), WOOD_D);
  k.box(-COMB_X, COMB_X, -COMB_Y, COMB_Y, COMB_BACK, zF, WOOD_D, ["+y", "-y", "+z"]);
}

// ---- the exports -----------------------------------------------------------------------------------------------

/** The local x of a hole's center: holes 1..10 from -x to +x, centered on 0 (out-of-range holes clamp). */
export function holeX(hole: number): number {
  const h = Number.isFinite(hole) ? clamp(hole, 1, HOLES) : (HOLES + 1) / 2;
  return (h - (HOLES + 1) / 2) * PITCH;
}

/** The harmonica at a tier (see the header): group 0 the metal, group 1 the wooden comb. */
export function harmonicaGeometry(tier: PerfTier): THREE.BufferGeometry {
  const d = detailOf(tier);
  const k = new Kit();
  cover(k, 1, d);
  cover(k, -1, d);
  reedPlates(k);
  const metal = k.count();
  comb(k);
  const g = new THREE.BufferGeometry();
  g.setAttribute("position", new THREE.Float32BufferAttribute(k.pos, 3));
  g.setAttribute("normal", new THREE.Float32BufferAttribute(k.nor, 3));
  g.setAttribute("color", new THREE.Float32BufferAttribute(k.col, 3));
  g.addGroup(0, metal, 0);
  g.addGroup(metal, k.count() - metal, 1);
  g.computeBoundingBox();
  g.computeBoundingSphere();
  return g;
}

/** Where the harmonica sits for a figure, in the frame of its root's position and yaw (x left, y up, z forward). */
export interface HarmonicaFit {
  /** The figure's height: the standing height given, else this pose's (top to the lower of its feet and the root). */
  height: number;
  /** The top of the figure in this pose (hair and horns included). */
  top: number;
  /** The mouth's height (see the header). */
  mouthY: number;
  /** The harmonica's center across (x) and in front (z), at mouthY: its comb's front at the lips. */
  x: number;
  z: number;
  /** The harmonica's scale for this face (1: the real 10.2 cm). */
  scale: number;
  /** The face's width at the mouth (its middle 80%). */
  faceW: number;
  /** KG13: the farthest forward (z) the figure reaches from a little under the mouth up (a snout, antlers, a brim). */
  reach: number;
  /** The shoulders' height: the widest part under the neck. */
  shoulderY: number;
}

const FIT_SAMPLES = 3000;
/** The rows the upper body is cut into to find the neck. */
const FIT_ROWS = 64;
/** The neck: a row narrower than this share of the widest row under it. */
const NECK_NARROW = 0.5;
/** The mouth above the neck's narrowest row, as a share of the standing height (about 4 to 8 cm on a person). */
const MOUTH_UP = 0.045;
/** Without a neck (a blob of a creature): the mouth this share of the height under the top. */
const MOUTH_DROP = 0.12;
/** The harmonica's length over the face's width at the mouth (about 0.55 x the head's width). */
const HARP_OF_FACE = 0.8;

/** The value at fraction `t` (0..1) of a list, sorted in place. */
function quantile(v: number[], t: number): number {
  v.sort((a, b) => a - b);
  return v[Math.round(clamp(t, 0, 1) * (v.length - 1))] ?? 0;
}

/** True when every material of a mesh is an effect (hidden, additive or see-through without depth): not the body. */
function isFx(mat: THREE.Material | THREE.Material[]): boolean {
  const list = Array.isArray(mat) ? mat : [mat];
  return list.length > 0 && list.every((m) => !m.visible || (m.transparent && (m.blending === THREE.AdditiveBlending || !m.depthWrite || m.opacity < 0.05)));
}

/** Measures a figure in its current pose (see the header); null when it has nothing visible to measure. `skip`:
 *  subtrees left out (P-WORLDS.KG13: the forearms while the hands hold the harmonica, so the hands at the mouth never
 *  widen the face they are fitted to). */
export function harmonicaFit(root: THREE.Object3D, height?: number, skip: readonly THREE.Object3D[] = [], fromY?: number, mouthAt?: number): HarmonicaFit | null {
  root.updateMatrixWorld(true);
  const p = new THREE.Vector3(), q = new THREE.Quaternion(), s = new THREE.Vector3();
  root.matrixWorld.decompose(p, q, s);
  const inv = new THREE.Matrix4().compose(p, q, new THREE.Vector3(1, 1, 1)).invert();
  const pts: number[] = [];
  const w = new THREE.Vector3();
  const visit = (o: THREE.Object3D): void => {
    if (!o.visible || skip.includes(o)) return;
    for (const c of o.children) visit(c);
    if (!(o instanceof THREE.Mesh) || o instanceof THREE.InstancedMesh || o instanceof THREE.BatchedMesh || isFx(o.material)) return;
    const pos = o.geometry.getAttribute("position");
    if (!pos || pos.count === 0) return;
    const step = Math.max(1, Math.floor(pos.count / FIT_SAMPLES));
    for (let i = 0; i < pos.count; i += step) {
      o.getVertexPosition(i, w).applyMatrix4(o.matrixWorld).applyMatrix4(inv);
      if (Number.isFinite(w.x) && Number.isFinite(w.y) && Number.isFinite(w.z)) pts.push(w.x, w.y, w.z);
    }
  };
  visit(root);
  if (pts.length === 0) return null;
  let lo = Infinity, top = -Infinity;
  for (let i = 1; i < pts.length; i += 3) { const y = pts[i]!; if (y < lo) lo = y; if (y > top) top = y; }
  const span = top - lo;
  const h = height !== undefined && Number.isFinite(height) && height > 0.05 ? height : top - Math.min(lo, 0);
  if (!(h > 0.05) || !(span > 0.02)) return null;
  // the upper 85% of the figure in rows (row 0 lowest), each row's width over its middle 80% (a stray spike or a
  // hand out to one side does not widen it)
  const y0 = lo + 0.15 * span, dy = (top - y0) / FIT_ROWS;
  const rows: number[][] = Array.from({ length: FIT_ROWS }, () => []);
  for (let i = 0; i + 2 < pts.length; i += 3) {
    const y = pts[i + 1]!;
    if (y >= y0) rows[Math.min(FIT_ROWS - 1, Math.floor((y - y0) / dy))]!.push(pts[i]!);
  }
  const width = rows.map((r) => (r.length < 3 ? Number.NaN : quantile(r, 0.9) - quantile(r, 0.1)));
  // the neck: scanning up, the first row much narrower than the widest under it, then on up while it narrows (the
  // hair, horns or a hat above the head never come into it)
  // (KG13: when the shoulders are known from the figure's joints, the scan starts at them: a seated figure's waist,
  // narrower than its crossed legs and its arms, is not a neck)
  let widest = 0, neck = -1;
  const from = fromY !== undefined && Number.isFinite(fromY) ? fromY : -Infinity;
  for (let i = 0; i < FIT_ROWS && neck < 0; i++) {
    const w = width[i]!;
    if (!(w >= 0) || y0 + (i + 1) * dy < from) continue;
    if (w > widest) { widest = w; continue; }
    if (w >= NECK_NARROW * widest) continue;
    neck = i;
    for (let j = i + 1; j < FIT_ROWS; j++) {
      const n = width[j]!;
      if (!(n >= 0)) continue;
      if (n > width[neck]!) break;
      neck = j;
    }
    // a neck has a head on it: a blob's narrowing crown is not one
    const nw = width[neck]!;
    if (!width.some((w, j) => j > neck && w >= 1.25 * nw)) neck = FIT_ROWS;
  }
  if (neck >= FIT_ROWS) neck = -1;
  const rowY = (i: number): number => y0 + (i + 0.5) * dy;
  let mouthY: number, shoulderY: number;
  if (neck >= 0) {
    mouthY = Math.min(top - 0.02 * h, rowY(neck) + MOUTH_UP * h);
    let s = neck;
    for (let i = neck - 1; i >= 0; i--) if (width[i]! >= 0.85 * widest) { s = i; break; }
    shoulderY = rowY(s);
  } else {
    mouthY = top - MOUTH_DROP * h;
    shoulderY = mouthY - 0.1 * h;
  }
  // (KG13: the mouth is at least a short neck above known shoulders)
  if (from > -Infinity) mouthY = Math.max(mouthY, Math.min(top - 0.02 * h, from + 0.12 * h));
  // (KG13: a mouth found from the figure's head joint, kgw_harmonica_hold.rigMouthY, wins)
  if (mouthAt !== undefined && Number.isFinite(mouthAt)) mouthY = Math.min(top - 0.02 * h, mouthAt);
  // the face at the mouth: its width and middle, and its front just around the middle (the lips, a mask, a muzzle)
  const band = Math.max(0.012 * h, dy);
  const xs: number[] = [];
  for (let i = 0; i + 2 < pts.length; i += 3) if (Math.abs(pts[i + 1]! - mouthY) <= band) xs.push(pts[i]!);
  if (xs.length < 3) for (let i = 0; i + 2 < pts.length; i += 3) xs.push(pts[i]!);
  const xa = quantile(xs, 0.1), xb = quantile(xs, 0.9);
  const cx = (xa + xb) / 2, faceW = clamp(xb - xa, 0.03 * h, 0.4 * h);
  const zs: number[] = [];
  for (let i = 0; i + 2 < pts.length; i += 3) {
    if (Math.abs(pts[i + 1]! - mouthY) <= band && Math.abs(pts[i]! - cx) <= 0.25 * faceW) zs.push(pts[i + 2]!);
  }
  if (zs.length === 0) for (let i = 2; i < pts.length; i += 3) zs.push(pts[i]!);
  const front = quantile(zs, 0.9);
  const scale = clamp((HARP_OF_FACE * faceW) / HARMONICA_SIZE.x, 0.3, 3);
  // (KG13) how far the figure reaches forward around the head's height (a snout, antlers, a hat brim): the close-up
  // camera stays in front of it
  let reach = -Infinity;
  for (let i = 0; i + 2 < pts.length; i += 3) if (pts[i + 1]! > mouthY - 0.15 * h && pts[i + 2]! > reach) reach = pts[i + 2]!;
  // the comb's front (the holes, 1.4 cm ahead of the center at scale 1) pressed a few millimeters into the lips
  return { height: h, top, mouthY, x: cx, z: front + 0.01 * scale, scale, faceW, shoulderY, reach };
}
