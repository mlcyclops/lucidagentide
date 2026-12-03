// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_tackle_meshes.ts - P-WORLDS.KG10 (ADR-0715): the tackle's three.js geometry and its UI
// drawings. Every mesh is procedural, merged into one non-indexed BufferGeometry with `position`, `normal` and
// `color` (vertex colors painted per triangle at its centroid, so patterns stay crisp; no uvs, no textures).
//
// - Lures (`lureGeometry`): about 0.08 m long at medium size, the line eye at the origin, the body along +z and the
//   hooks below (-y). Each kind has its own silhouette: the spinner's willow (or, when large, Colorado) blade on a
//   clevis ahead of beads and a small body; the crankbait's fat minnow body with a clear diving lip and two belly
//   hooks; the spoon's curved teardrop on a split ring; the jig's lead head with a painted eye and a flowing skirt;
//   the popper's cupped face and tail feathers; the soft worm's ribbed, wiggling body with its egg band; the fly's
//   thread body, hackle collar, wing and tail; the Leviathan's carved bone body, moonstone bulb on a stalk, eye
//   dots in the glow (accent) color and a barbed hook. Hooks follow `hooks` (single, treble, weedless with a wire
//   guard); `size` scales the whole lure (0.72 / 1 / 1.35). The pattern (stripe, spots, scale, tiger, glitter) is
//   painted from `body` and `accent`; the finish shifts colors only: metal is brighter with a light band along the
//   back, glow is lighter and more saturated. The material is the scene's job.
// - Rods (`rodGeometry`): butt at the origin, tip at (0, lengthM, 0). The reel seat, the reel and the guides sit on
//   the rod's local -z side for every reel type (the fishing view orients -z as it needs; a baitcast "on top" is
//   -z too); crank handles are on +x. A tapered blank (action sets the taper, power the thickness; bamboo shows
//   darker nodes, driftwood is gnarled and lighter), the handle by type (cork rings, a dark foam grip, turned wood,
//   a diamond cord wrap in the `wrap` color), the reel by type, guides on feet spaced closer toward the tip, and a
//   thread wrap in `wrap` at each guide.
// - The rack (`rackGeometry`): a floor-standing wooden rack, origin at the floor center, width along x, front (the
//   loading side) toward +z, RACK_SIZE 1.3 x 1.6 x 0.45 m. The base has RACK_MAX holes in a row; the top bar has a
//   notch above each; turned end posts with finials and a crest board with a carved fish. `rackSlot(i)` is the butt
//   point in hole i; a rod stands there leaning back into its notch: rod.rotation.x = -RACK_LEAN.
// - `lureSvg` / `rodSvg`: side views for the UI built from numbers and fixed strings only (colors formatted from
//   the build's numbers), so they are safe to inline.
//
// Budgets at the full tier: a lure <= 600 triangles, a rod <= 1400, the rack <= 3000. Reduced and minimal tiers use
// fewer segments.
//
// desktop/renderer/kgw_tackle_meshes.ts - P-WORLDS.KG11 (ADR-0716): rods that read from above and the tree caches.
// `rodGeometry(b, tier, { display: true })` is the rack's rod: the blank radius x2.6, the handle and the reel x1.6
// (the reel scaled about its seat), a bright 3 cm band of the wrap color every 0.3 m above the handle, a 4 cm bead in
// the wrap color ending at the tip, and the reel's spool face in the wrap color; each rod reads as a colored stripe
// from the overhead cabin view (<= 1800 triangles). Without the option the rod is exactly the KG10 rod.
// `cacheGeometry(kind, tier)` is the small lit prop the scene hangs at a cache leaf: a weathered tackle box with a
// brass latch and a dangling lure ("lure"), or a strapped rod tube ("rod"); same attribute rules, <= 500 triangles.

import * as THREE from "three";
import type { PerfTier } from "./perf_tier.ts";
import {
  RACK_MAX, ROD_LENGTH_MAX, ROD_LENGTH_MIN,
  type LureBuild, type LureFinish, type LureHooks, type LureKind, type LurePattern, type LureSize,
  type RodAction, type RodBlank, type RodBuild, type RodHandle, type RodPower,
} from "./kgw_tackle.ts";

type RGB = readonly [number, number, number];
type Paint = RGB | ((x: number, y: number, z: number) => RGB);
type Profile = readonly (readonly [number, number])[];
type V3 = THREE.Vector3;

const TAU = Math.PI * 2;
const H = Math.PI / 2;
const X: Readonly<V3> = new THREE.Vector3(1, 0, 0);
const Y: Readonly<V3> = new THREE.Vector3(0, 1, 0);
const Z: Readonly<V3> = new THREE.Vector3(0, 0, 1);
const NEG_Y: Readonly<V3> = new THREE.Vector3(0, -1, 0);

const v = (x: number, y: number, z: number): V3 => new THREE.Vector3(x, y, z);
const clamp = (x: number, a: number, b: number): number => (x < a ? a : x > b ? b : x);

/** A deterministic 0..1 hash of three integers. */
function hash(a: number, b: number, c: number): number {
  let h = Math.imul(a | 0, 0x27d4eb2d) ^ Math.imul(b | 0, 0x165667b1) ^ Math.imul(c | 0, 0x1b873593);
  h = Math.imul(h ^ (h >>> 15), 0x85ebca6b);
  h = Math.imul(h ^ (h >>> 13), 0xc2b2ae35);
  return ((h ^ (h >>> 16)) >>> 0) / 4294967296;
}

// ---- colors ---------------------------------------------------------------------------------------------------

/** A build color as a clean 0xRRGGBB (junk becomes gray). */
function hexOf(n: number): number { return Number.isFinite(n) ? Math.round(n) & 0xffffff : 0x808080; }
/** The working-space color of a hex, as THREE.Color reads it (the same conversion as the other kgw parts). */
function lin(hex: number): RGB { const c = new THREE.Color(hexOf(hex)); return [c.r, c.g, c.b]; }
const WHITE: RGB = [1, 1, 1];
function mix(a: RGB, b: RGB, t: number): RGB { return [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]; }
const lift = (a: RGB, t: number): RGB => mix(a, WHITE, t);
const shade = (a: RGB, k: number): RGB => [a[0] * k, a[1] * k, a[2] * k];

/** The finish shifts a color: metal brighter, glow lighter and more saturated. */
function finishRGB(c: RGB, f: LureFinish): RGB {
  if (f === "metal") return lift(c, 0.22);
  if (f === "glow") {
    const m = (c[0] + c[1] + c[2]) / 3, sat = (x: number): number => clamp(m + (x - m) * 1.5, 0, 1);
    return lift([sat(c[0]), sat(c[1]), sat(c[2])], 0.3);
  }
  return c;
}

const WIRE = lin(0xc5ccd3), HOOK = lin(0x7e868e), CLEAR = lin(0xd6eaf2), PEARL = lin(0xf3efe6), INK = lin(0x1c1a22);
const IRIS = lin(0xf2d64b), BONE = lin(0xe8dcbc), MOON = lin(0xdde8ff), THREAD = lin(0x24211f);
const CORK = lin(0xc9a173), CORK_D = lin(0xa47b4e), FOAM = lin(0x2a2c30), CORD = lin(0x3b2f26), CAP = lin(0x222428);
const SEAT = lin(0x2e3238), SILVER = lin(0xb9c0c7), GUIDE = lin(0x9aa3ab), REEL_D = lin(0x2c3035), REEL_G = lin(0x3a3f46);
const REEL_L = lin(0x6a7078), GOLD = lin(0xc8a24a), RED = lin(0xc0392b), NODE = 0.68;
const WOOD = lin(0x8b5a33), WOOD_D = lin(0x5a3820), WOOD_L = lin(0xc48d58), HOLE = lin(0x1f160f);

// ---- the part kit ----------------------------------------------------------------------------------------------

/** Collects flat triangles (position, normal, color) and builds one non-indexed geometry. */
class Parts {
  private readonly pos: number[] = [];
  private readonly nor: number[] = [];
  private readonly col: number[] = [];

  /** A three.js geometry (indexed or not), painted per triangle at its centroid; the geometry is disposed. */
  add(g: THREE.BufferGeometry, paint: Paint): void {
    const flat = g.index ? g.toNonIndexed() : g;
    const p = flat.getAttribute("position");
    const n = flat.hasAttribute("normal") ? flat.getAttribute("normal") : null;
    for (let i = 0; i + 2 < p.count; i += 3) {
      const c = typeof paint === "function"
        ? paint((p.getX(i) + p.getX(i + 1) + p.getX(i + 2)) / 3, (p.getY(i) + p.getY(i + 1) + p.getY(i + 2)) / 3, (p.getZ(i) + p.getZ(i + 1) + p.getZ(i + 2)) / 3)
        : paint;
      for (let k = i; k < i + 3; k++) {
        this.pos.push(p.getX(k), p.getY(k), p.getZ(k));
        if (n) this.nor.push(n.getX(k), n.getY(k), n.getZ(k));
        else this.nor.push(0, 1, 0);
        this.col.push(c[0], c[1], c[2]);
      }
    }
    if (flat !== g) flat.dispose();
    g.dispose();
  }

  tri(a: V3, b: V3, c: V3, na: V3, nb: V3, nc: V3, paint: Paint): void {
    const k = typeof paint === "function" ? paint((a.x + b.x + c.x) / 3, (a.y + b.y + c.y) / 3, (a.z + b.z + c.z) / 3) : paint;
    this.pos.push(a.x, a.y, a.z, b.x, b.y, b.z, c.x, c.y, c.z);
    this.nor.push(na.x, na.y, na.z, nb.x, nb.y, nb.z, nc.x, nc.y, nc.z);
    for (let i = 0; i < 3; i++) this.col.push(k[0], k[1], k[2]);
  }

  /** A flat triangle, its normal from the winding (counterclockwise faces out). */
  face(a: V3, b: V3, c: V3, paint: Paint): void {
    const n = b.clone().sub(a).cross(c.clone().sub(a));
    if (n.lengthSq() < 1e-24) n.copy(Y);
    n.normalize();
    this.tri(a, b, c, n, n, n, paint);
  }

  /**
   * A tube along a polyline: one ring of `radial` vertices per point (radius per point, 0 makes a point), framed
   * by parallel transport so it never twists. `caps`: 1 closes the start, 2 the end, 3 both.
   */
  sweep(pts: readonly V3[], radii: readonly number[], radial: number, paint: Paint, caps = 0): void {
    const n = pts.length;
    if (n < 2) return;
    const rings: V3[][] = [], dirs: V3[][] = [], tans: V3[] = [];
    let prev: V3 | null = null;
    for (let i = 0; i < n; i++) {
      const p = pts[i]!;
      const t = pts[Math.min(n - 1, i + 1)]!.clone().sub(pts[Math.max(0, i - 1)]!);
      if (t.lengthSq() < 1e-18) t.copy(tans[i - 1] ?? Y);
      t.normalize();
      const seed = (): V3 => (Math.abs(t.y) < 0.9 ? Y.clone() : X.clone());
      let nn: V3 = prev ? prev.clone() : seed();
      nn.addScaledVector(t, -nn.dot(t));
      if (nn.lengthSq() < 1e-12) { nn = seed(); nn.addScaledVector(t, -nn.dot(t)); }
      nn.normalize();
      prev = nn;
      const bn = t.clone().cross(nn);
      const r = radii[i] ?? 0;
      const ring: V3[] = [], dr: V3[] = [];
      for (let j = 0; j < radial; j++) {
        const a = (j / radial) * TAU;
        const d = nn.clone().multiplyScalar(Math.cos(a)).addScaledVector(bn, Math.sin(a));
        dr.push(d);
        ring.push(p.clone().addScaledVector(d, r));
      }
      rings.push(ring);
      dirs.push(dr);
      tans.push(t);
    }
    for (let i = 0; i + 1 < n; i++) {
      const r0 = rings[i]!, r1 = rings[i + 1]!, d0 = dirs[i]!, d1 = dirs[i + 1]!;
      for (let j = 0; j < radial; j++) {
        const k = (j + 1) % radial;
        this.tri(r0[j]!, r0[k]!, r1[j]!, d0[j]!, d0[k]!, d1[j]!, paint);
        this.tri(r0[k]!, r1[k]!, r1[j]!, d0[k]!, d1[k]!, d1[j]!, paint);
      }
    }
    if (caps & 1) {
      const c = pts[0]!, r = rings[0]!, nn = tans[0]!.clone().negate();
      for (let j = 0; j < radial; j++) this.tri(c, r[(j + 1) % radial]!, r[j]!, nn, nn, nn, paint);
    }
    if (caps & 2) {
      const c = pts[n - 1]!, r = rings[n - 1]!, nn = tans[n - 1]!;
      for (let j = 0; j < radial; j++) this.tri(c, r[j]!, r[(j + 1) % radial]!, nn, nn, nn, paint);
    }
  }

  /** The vertex count so far, for scaleFrom. */
  mark(): number { return this.pos.length / 3; }

  /** Scales every vertex added since `from` uniformly by k about (cx, cy, cz); normals keep their direction. */
  scaleFrom(from: number, k: number, cx: number, cy: number, cz: number): void {
    for (let i = from * 3; i + 2 < this.pos.length; i += 3) {
      this.pos[i] = cx + (this.pos[i]! - cx) * k;
      this.pos[i + 1] = cy + (this.pos[i + 1]! - cy) * k;
      this.pos[i + 2] = cz + (this.pos[i + 2]! - cz) * k;
    }
  }

  build(scale = 1): THREE.BufferGeometry {
    const p = new Float32Array(this.pos);
    if (scale !== 1) for (let i = 0; i < p.length; i++) p[i] = p[i]! * scale;
    const g = new THREE.BufferGeometry();
    g.setAttribute("position", new THREE.BufferAttribute(p, 3));
    g.setAttribute("normal", new THREE.BufferAttribute(new Float32Array(this.nor), 3));
    g.setAttribute("color", new THREE.BufferAttribute(new Float32Array(this.col), 3));
    g.computeBoundingSphere();
    return g;
  }
}

/** A lathe around +z from (radius, z) pairs. */
function latheZ(prof: Profile, segs: number): THREE.BufferGeometry {
  const g = new THREE.LatheGeometry(prof.map(([r, z]) => new THREE.Vector2(r, z)), segs);
  g.rotateX(H); // the profile's height (y) becomes +z
  return g;
}

/** The profile's radius at z (first segment spanning it). */
function profR(prof: Profile, z: number): number {
  for (let i = 0; i + 1 < prof.length; i++) {
    const a = prof[i]!, b = prof[i + 1]!;
    if (z >= Math.min(a[1], b[1]) && z <= Math.max(a[1], b[1])) return b[1] === a[1] ? a[0] : a[0] + ((b[0] - a[0]) * (z - a[1])) / (b[1] - a[1]);
  }
  return 0;
}

/** A torus ring centered at c with its axis along `axis`. */
function ring(p: Parts, c: V3, axis: Readonly<V3>, r: number, tube: number, seg: number, color: Paint, arc = TAU): void {
  const g = new THREE.TorusGeometry(r, tube, 3, seg, arc);
  g.applyQuaternion(new THREE.Quaternion().setFromUnitVectors(Z, axis.clone().normalize()));
  g.translate(c.x, c.y, c.z);
  p.add(g, color);
}

function box(p: Parts, w: number, h: number, d: number, x: number, y: number, z: number, color: Paint): void {
  p.add(new THREE.BoxGeometry(w, h, d).translate(x, y, z), color);
}

// ---- lures -----------------------------------------------------------------------------------------------------

const SIZE_K: Readonly<Record<LureSize, number>> = { small: 0.72, medium: 1, large: 1.35 };

interface Tint { b: LureBuild; base: RGB; acc: RGB; lo: boolean }

/** The pattern at a body point: u along the body 0..1, a around it 0..1, h height -1 (belly) .. 1 (back). */
function patternAt(p: LurePattern, base: RGB, acc: RGB, u: number, a: number, h: number, salt: number): RGB {
  switch (p) {
    case "stripe": return Math.abs(h) < 0.24 ? acc : base;
    case "spots": return h > -0.45 && hash(Math.floor(u * 7), Math.floor(a * 8), salt) < 0.38 ? acc : base;
    case "scale": return h > -0.4 && (Math.floor(u * 12 + a * 10) + Math.floor(u * 12 - a * 10)) & 1 ? mix(base, acc, 0.45) : base;
    case "tiger": return h > -0.3 && Math.sin(u * TAU * 4.5 + h * 1.2) > 0.3 ? acc : base;
    case "glitter": return hash(Math.floor(u * 40), Math.floor(a * 24), salt) > 0.78 ? lift(mix(base, acc, 0.4), 0.6) : base;
    default: return base;
  }
}

/** Paints a body lying along z (nose z0, tail z1, max radius r, axis at y0 and x0(z)): pattern, pale belly, metal band. */
function bodyPaint(b: LureBuild, base: RGB, acc: RGB, z0: number, z1: number, r: number, y0 = 0, x0: (z: number) => number = () => 0): (x: number, y: number, z: number) => RGB {
  const salt = hexOf(b.body) ^ (hexOf(b.accent) << 3);
  return (x, y, z) => {
    const u = clamp((z - z0) / (z1 - z0), 0, 1), dy = y - y0, dx = x - x0(z);
    const h = clamp(dy / r, -1, 1), a = (Math.atan2(dy, dx) / TAU + 1) % 1;
    let c = patternAt(b.pattern, base, acc, u, a, h, salt);
    if (h < -0.55 && b.pattern !== "stripe") c = lift(c, 0.28);
    if (b.finish === "metal" && h > 0.35 && h < 0.7) c = lift(c, 0.45);
    return c;
  };
}

function lineEye(p: Parts, lo: boolean): void { ring(p, v(0, 0, 0), X, 0.0024, 0.0006, lo ? 5 : 6, WIRE); }

function eyeDisc(p: Parts, at: V3, side: number, r: number, iris: RGB, lo: boolean): void {
  p.add(new THREE.CircleGeometry(r, lo ? 6 : 8).rotateY(side * H).translate(at.x, at.y, at.z), iris);
  p.add(new THREE.CircleGeometry(r * 0.5, 6).rotateY(side * H).translate(at.x + side * 0.0002, at.y, at.z + r * 0.12), INK);
}

/**
 * A hook: eye ring at o, shank along s for `len`, the bend (diameter `gap`) toward bd, then the point back up with
 * its barb. Treble: three bends 120 degrees apart around the shank. Weedless: a wire guard from the eye to past the
 * point. `barbs` adds spikes along the shank (the Leviathan's hook).
 */
function hook(p: Parts, kind: LureHooks, o: V3, s: Readonly<V3>, bd: Readonly<V3>, len: number, gap: number, lo: boolean, eye = true, barbs = 0): void {
  const wr = Math.max(0.00045, len * 0.035), er = Math.max(0.0012, len * 0.1);
  const at = (a: number, c: number, d: Readonly<V3>): V3 => o.clone().addScaledVector(s, a).addScaledVector(d, c);
  if (eye) ring(p, o, s.clone().cross(bd), er, wr, lo ? 5 : 6, HOOK);
  p.sweep([at(eye ? er : 0, 0, bd), at(len, 0, bd)], [wr, wr], 3, HOOK);
  const dirs = kind === "treble" ? [0, 1, 2].map((k) => bd.clone().applyAxisAngle(s, (k * TAU) / 3)) : [bd.clone()];
  const nb = lo ? 3 : kind === "treble" ? 4 : 5;
  for (const d of dirs) {
    const pts: V3[] = [];
    for (let k = 0; k < nb; k++) {
      const f = (Math.PI * k) / (nb - 1);
      pts.push(at(len + (gap / 2) * Math.sin(f), (gap / 2) * (1 - Math.cos(f)), d));
    }
    const tip = at(len * 0.58, gap * 0.92, d);
    pts.push(tip);
    p.sweep(pts, pts.map((_, k) => (k === pts.length - 1 ? 0 : wr)), 3, HOOK);
    const bs = pts[nb - 1]!.clone().lerp(tip, 0.62);
    p.sweep([bs, bs.clone().addScaledVector(s, gap * 0.3).addScaledVector(d, -gap * 0.22)], [wr * 0.8, 0], 3, HOOK);
  }
  if (kind === "weedless") p.sweep([at(er * 1.5, 0, bd), at(len * 0.35, gap * 0.75, bd), at(len * 0.55, gap * 1.15, bd)], [wr * 0.7, wr * 0.7, wr * 0.5], 3, WIRE);
  for (let k = 0; k < barbs; k++) {
    const b0 = at(len * (0.35 + 0.25 * k), 0, bd);
    p.sweep([b0, b0.clone().addScaledVector(s, -gap * 0.3).addScaledVector(bd, -gap * 0.35)], [wr, 0], 3, HOOK);
  }
}

function spinner(p: Parts, { b, base, acc, lo }: Tint): void {
  lineEye(p, lo);
  p.sweep([v(0, 0, 0.0024), v(0, 0, 0.066)], [0.0005, 0.0005], 3, WIRE);
  p.sweep([v(0, 0.0004, 0.0095), v(0.0032, 0.0004, 0.0102), v(0.0034, 0.0004, 0.0128), v(0, 0.0004, 0.0136)], [0.00045, 0.00045, 0.00045, 0.00045], 3, WIRE);
  const colorado = b.size === "large", hw = colorado ? 0.0072 : 0.0045, hl = colorado ? 0.0085 : 0.0115;
  const blade = new THREE.SphereGeometry(1, lo ? 6 : 8, lo ? 4 : 5).scale(hw, 0.0007, hl).translate(0, 0, hl).rotateY(0.3).rotateZ(0.9).translate(0.0034, 0.0004, 0.0112);
  const mid = 0.0112 + hl;
  p.add(blade, (_x, _y, z) => (b.finish === "metal" && Math.abs(z - mid) < hl * 0.3 ? lift(base, 0.45) : base));
  for (let k = 0; k < 3; k++) p.add(new THREE.SphereGeometry(0.0021, lo ? 5 : 6, 4).translate(0, 0, 0.0195 + k * 0.0043), k === 1 ? PEARL : acc);
  const prof: Profile = [[0, 0.031], [0.0025, 0.032], [0.0042, 0.037], [0.0046, 0.044], [0.004, 0.051], [0.0025, 0.057], [0.0012, 0.06], [0, 0.061]];
  p.add(latheZ(prof, lo ? 6 : 8), bodyPaint(b, base, acc, 0.031, 0.061, 0.0046));
  hook(p, b.hooks, v(0, 0, 0.067), Z, NEG_Y, 0.013, 0.0062, lo);
}

function crankbait(p: Parts, { b, base, acc, lo }: Tint): void {
  const y0 = 0.0035;
  const prof: Profile = [[0, 0.008], [0.005, 0.0088], [0.0085, 0.012], [0.0108, 0.019], [0.0112, 0.028], [0.0102, 0.04], [0.008, 0.052], [0.0055, 0.062], [0.003, 0.07], [0, 0.074]];
  const bp = bodyPaint(b, base, acc, 0.008, 0.074, 0.0112, y0);
  p.add(latheZ(prof, lo ? 7 : 10).scale(0.72, 1, 1).translate(0, y0, 0), (x, y, z) => (z < 0.021 && y - y0 < -0.004 ? acc : bp(x, y, z)));
  p.add(new THREE.CylinderGeometry(1, 1, 1, lo ? 6 : 8, 1, false).scale(0.0065, 0.0007, 0.0095).rotateX(-0.7).translate(0, 0.001, 0.0075), lift(CLEAR, 0.1));
  for (const sx of [-1, 1]) eyeDisc(p, v(sx * 0.0069, y0 + 0.003, 0.016), sx, 0.0022, IRIS, lo);
  lineEye(p, lo);
  for (const z of [0.026, 0.053]) hook(p, b.hooks, v(0, y0 - profR(prof, z) - 0.0004, z), NEG_Y, Z, 0.011, 0.0055, lo);
}

function spoon(p: Parts, { b, base, acc, lo }: Tint): void {
  ring(p, v(0, 0, 0.003), X, 0.003, 0.0005, lo ? 5 : 7, WIRE);
  const nu = lo ? 7 : 12, nv = lo ? 3 : 4, th = 0.0007;
  const at = (u: number, s: number): V3 => {
    const w = 0.0115 * Math.sqrt(Math.max(0, Math.sin(Math.PI * Math.pow(u, 1.6))));
    return v(s * w, 0.0035 * (1 - s * s) * (w / 0.0115) + 0.0022 * Math.sin(Math.PI * u), 0.005 + u * 0.072);
  };
  const grid: V3[][] = [];
  for (let i = 0; i <= nu; i++) {
    const row: V3[] = [];
    for (let j = 0; j <= nv; j++) row.push(at(i / nu, -1 + (2 * j) / nv));
    grid.push(row);
  }
  const salt = hexOf(b.body);
  const back = shade(lift(base, 0.15), 0.9);
  const down = (q: V3): V3 => q.clone().setY(q.y - th);
  for (let i = 0; i < nu; i++) {
    for (let j = 0; j < nv; j++) {
      const a = grid[i]![j]!, bb = grid[i]![j + 1]!, c = grid[i + 1]![j]!, d = grid[i + 1]![j + 1]!;
      const u = (i + 0.5) / nu, s = -1 + (2 * (j + 0.5)) / nv;
      let top = patternAt(b.pattern, base, acc, u, (s + 1) / 2, b.pattern === "stripe" ? s : 0.5, salt);
      if (b.finish === "metal" && s > 0.1 && s < 0.6) top = lift(top, 0.45);
      p.face(a, c, bb, top);
      p.face(bb, c, d, top);
      p.face(down(a), down(bb), down(c), back);
      p.face(down(bb), down(d), down(c), back);
    }
  }
  hook(p, b.hooks, v(0, 0.0008, 0.0785), Z, NEG_Y, 0.014, 0.0065, lo);
}

function jig(p: Parts, { b, base, acc, lo }: Tint): void {
  const hy = -0.0072, hz = 0.007;
  p.add(new THREE.SphereGeometry(0.0075, lo ? 8 : 10, lo ? 6 : 8).scale(0.85, 0.95, 1.1).translate(0, hy, hz), bodyPaint(b, base, acc, hz - 0.00825, hz + 0.00825, 0.0071, hy));
  lineEye(p, lo);
  for (const sx of [-1, 1]) eyeDisc(p, v(sx * 0.0061, hy + 0.0018, hz - 0.0025), sx, 0.0024, IRIS, lo);
  p.add(new THREE.CylinderGeometry(0.0034, 0.003, 0.004, lo ? 6 : 8, 1, true).rotateX(H).translate(0, hy, 0.0158), acc);
  const n = lo ? 8 : 14;
  for (let k = 0; k < n; k++) {
    const th = (k / n) * TAU + 0.2, cs = Math.cos(th), sn = Math.sin(th), len = 1 + 0.18 * (hash(k, 3, 9) - 0.5);
    const col = k % 3 === 2 ? acc : b.pattern === "glitter" && k % 3 === 1 ? lift(base, 0.5) : base;
    p.sweep([
      v(cs * 0.003, hy + sn * 0.003, 0.017),
      v(cs * 0.0058, hy + sn * 0.0055 - 0.0012, 0.017 + 0.016 * len),
      v(cs * 0.0078 + 0.0012 * Math.sin(k * 1.7), hy + sn * 0.0068 - 0.0035, 0.017 + 0.034 * len),
    ], [0.0009, 0.0007, 0.0002], 3, col);
  }
  hook(p, b.hooks, v(0, hy, hz), Z, NEG_Y, 0.04, 0.0095, lo, false);
}

function popper(p: Parts, { b, base, acc, lo }: Tint): void {
  const prof: Profile = [[0, 0.0088], [0.0045, 0.0068], [0.0086, 0.0042], [0.0096, 0.0078], [0.0092, 0.022], [0.008, 0.038], [0.006, 0.052], [0.0042, 0.062], [0, 0.066]];
  const bp = bodyPaint(b, base, acc, 0.004, 0.066, 0.0096);
  p.add(latheZ(prof, lo ? 7 : 9), (x, y, z) => (z < 0.0086 && x * x + y * y < 0.0082 * 0.0082 ? acc : bp(x, y, z)));
  lineEye(p, lo);
  p.sweep([v(0, 0, 0.0024), v(0, 0, 0.0088)], [0.0005, 0.0005], 3, WIRE);
  for (const sx of [-1, 1]) eyeDisc(p, v(sx * 0.0089, 0.0035, 0.013), sx, 0.0022, IRIS, lo);
  const n = lo ? 3 : 5;
  for (let k = 0; k < n; k++) {
    const a = (k / n) * TAU + 0.3, cs = Math.cos(a), sn = Math.sin(a);
    p.sweep([v(cs * 0.0015, sn * 0.0015, 0.064), v(cs * 0.0045, sn * 0.0045, 0.075), v(cs * 0.0065, sn * 0.0065, 0.089)], [0.0007, 0.0017, 0], 3, k % 2 ? PEARL : acc);
  }
  hook(p, b.hooks, v(0, -profR(prof, 0.03) - 0.0005, 0.03), NEG_Y, Z, 0.011, 0.0055, lo);
  hook(p, b.hooks, v(0, 0, 0.0675), Z, NEG_Y, 0.012, 0.006, lo);
}

function softWorm(p: Parts, { b, base, acc, lo }: Tint): void {
  const y0 = 0.0012, n = lo ? 14 : 26, R = 0.0036, z0 = 0.003, zl = 0.085;
  const wig = (u: number): number => 0.006 * u * Math.sin(Math.PI * 1.6 * u);
  const uOf = (z: number): number => clamp((z - z0) / zl, 0, 1);
  const band = (u: number): boolean => u > 0.2 && u < 0.3;
  const pts: V3[] = [], radii: number[] = [];
  for (let i = 0; i < n; i++) {
    const u = i / (n - 1);
    let r = R * Math.min(1, Math.sqrt(u / 0.07 + 0.08));
    if (u > 0.6) r *= 1 - (0.8 * (u - 0.6)) / 0.4;
    if (band(u)) r *= 1.12;
    else if (i % 2 === 1) r *= 0.86;
    pts.push(v(wig(u), y0, z0 + u * zl));
    radii.push(r);
  }
  const bp = bodyPaint(b, base, acc, z0, z0 + zl, R, y0, (z) => wig(uOf(z)));
  const bandC = mix(acc, base, 0.3);
  p.sweep(pts, radii, lo ? 5 : 7, (x, y, z) => (band(uOf(z)) ? bandC : bp(x, y, z)), 3);
  hook(p, b.hooks, v(0, 0, 0), Z, NEG_Y, 0.024, 0.0085, lo);
}

function fly(p: Parts, { b, base, acc, lo }: Tint): void {
  hook(p, b.hooks, v(0, 0, 0), Z, NEG_Y, 0.042, 0.0105, lo);
  const bp = bodyPaint(b, base, acc, 0.0045, 0.038, 0.0034);
  const tinsel = lift(acc, 0.3);
  p.add(latheZ([[0, 0.0045], [0.0021, 0.005], [0.0029, 0.01], [0.0034, 0.02], [0.003, 0.03], [0.0018, 0.037], [0, 0.038]], lo ? 6 : 8),
    (x, y, z) => (((z - 0.0045) / 0.0335) * 7 % 1 < 0.2 ? tinsel : bp(x, y, z)));
  p.add(new THREE.SphereGeometry(0.0026, lo ? 5 : 6, 4).translate(0, 0, 0.0042), THREAD);
  const n = lo ? 8 : 12, hackle = mix(acc, base, 0.35);
  for (let k = 0; k < n; k++) {
    const a = (k / n) * TAU, cs = Math.cos(a), sn = Math.sin(a);
    p.sweep([v(cs * 0.0022, sn * 0.0022, 0.0062), v(cs * 0.0095, sn * 0.0095, 0.0105)], [0.00038, 0], 3, k % 2 ? acc : hackle);
  }
  p.add(new THREE.SphereGeometry(1, lo ? 6 : 8, lo ? 4 : 5).scale(0.0011, 0.0042, 0.0135).rotateX(-0.32).translate(0, 0.0058, 0.0215), lift(mix(base, acc, 0.25), 0.3));
  for (const dx of [-0.0018, 0, 0.0018]) p.sweep([v(0, 0.0004, 0.036), v(dx, 0.0018, 0.051)], [0.0005, 0], 3, acc);
}

function leviathan(p: Parts, { b, base, acc, lo }: Tint): void {
  const prof: Profile = [[0, 0.006], [0.004, 0.007], [0.0075, 0.011], [0.0085, 0.016], [0.0072, 0.019], [0.0092, 0.024], [0.0078, 0.029], [0.0094, 0.034], [0.0076, 0.04], [0.0085, 0.046], [0.006, 0.056], [0.004, 0.064], [0.0016, 0.072], [0, 0.074]];
  const bone = mix(BONE, base, 0.25), glow = lift(acc, 0.3), carved = shade(bone, 0.72);
  const bp = bodyPaint(b, bone, mix(bone, acc, 0.5), 0.006, 0.074, 0.0094);
  p.add(latheZ(prof, lo ? 7 : 10), (x, y, z) => ([0.019, 0.029, 0.04].some((g) => Math.abs(z - g) < 0.0022) ? carved : bp(x, y, z)));
  lineEye(p, lo);
  p.sweep([v(0, 0, 0.0024), v(0, 0, 0.0065)], [0.0005, 0.0005], 3, WIRE);
  p.sweep([v(0, 0.0068, 0.013), v(0, 0.0125, 0.0105), v(0, 0.0165, 0.005), v(0, 0.0165, -0.0005)], [0.0011, 0.0009, 0.0007, 0.0006], 3, shade(bone, 0.8));
  const moon = lift(mix(MOON, acc, 0.3), 0.15), core = lift(moon, 0.4);
  p.add(new THREE.SphereGeometry(0.0036, lo ? 6 : 8, lo ? 4 : 5).translate(0, 0.0158, -0.0038), (_x, y) => (y > 0.0162 ? core : moon));
  for (const sx of [-1, 1]) {
    for (let k = 0; k < 3; k++) {
      const z = 0.0125 + k * 0.0038, y = 0.0028 - k * 0.0004, r = profR(prof, z);
      const x = Math.sqrt(Math.max(0, r * r - y * y)) + 0.0002;
      p.add(new THREE.CircleGeometry(0.00105, lo ? 5 : 6).rotateY(sx * H).translate(sx * x, y, z), glow);
    }
  }
  hook(p, b.hooks, v(0, 0, 0.075), Z, NEG_Y, 0.02, 0.0095, lo, true, 2);
}

const LURE_BUILD: Readonly<Record<LureKind, (p: Parts, t: Tint) => void>> = {
  spinner, crankbait, spoon, jig, popper, "soft-worm": softWorm, fly, leviathan,
};

/** A lure, about 0.08 m long at medium size along +z, line eye at the origin, hooks below. */
export function lureGeometry(b: LureBuild, tier: PerfTier): THREE.BufferGeometry {
  const lo = tier === "minimal" || tier === "reduced";
  const p = new Parts();
  (LURE_BUILD[b.kind] ?? spinner)(p, { b, base: finishRGB(lin(b.body), b.finish), acc: finishRGB(lin(b.accent), b.finish), lo });
  return p.build(SIZE_K[b.size] ?? 1);
}

// ---- rods ------------------------------------------------------------------------------------------------------

const BLANK_R: Readonly<Record<RodBlank, number>> = { bamboo: 0.0085, fiberglass: 0.0075, graphite: 0.0063, carbon: 0.0058, driftwood: 0.0098 };
const POWER_K: Readonly<Record<RodPower, number>> = { light: 0.85, medium: 1, heavy: 1.15, "x-heavy": 1.35 };
/** The taper exponent: fast keeps the butt stiff and thins near the tip. */
const ACTION_K: Readonly<Record<RodAction, number>> = { slow: 1, moderate: 1.5, fast: 2.3 };
const HANDLE_R: Readonly<Record<RodHandle, { mid: number; end: number }>> = {
  cork: { mid: 0.0145, end: 0.0118 }, foam: { mid: 0.0165, end: 0.0125 }, wood: { mid: 0.0155, end: 0.012 }, wrap: { mid: 0.0128, end: 0.0118 },
};
const SEAT_R = 0.0105;
const CAP_Y = 0.006;

interface Grip { y0: number; y1: number; n: number }
interface RodLayout {
  L: number; hL: number; fly: boolean; seat0: number; seat1: number; reelY: number;
  rb: number; rt: number; k: number; grips: Grip[]; guides: { y: number; f: number }[];
}

function rodLen(b: RodBuild): number { return clamp(Number.isFinite(b.lengthM) ? b.lengthM : 2.4, ROD_LENGTH_MIN, ROD_LENGTH_MAX); }

/** Where everything goes along the rod (shared by the mesh and the drawing). */
function rodLayout(b: RodBuild, row: number, guides: number): RodLayout {
  const L = rodLen(b), hL = 0.22 + 0.06 * L, fly = b.reel === "fly";
  const seat0 = fly ? 0.012 : hL * 0.6, seat1 = fly ? 0.1 : hL * 0.78;
  const grip = (y0: number, y1: number): Grip => ({ y0, y1, n: Math.max(2, Math.round((y1 - y0) / row)) });
  const out: { y: number; f: number }[] = [];
  for (let i = 0; i < guides; i++) {
    const f = 1 - Math.pow(1 - (i + 1) / (guides + 0.6), 1.5);
    out.push({ y: hL + (L - hL) * f, f });
  }
  return {
    L, hL, fly, seat0, seat1, reelY: fly ? 0.056 : (seat0 + seat1) / 2,
    rb: (BLANK_R[b.blank] ?? 0.0063) * (POWER_K[b.power] ?? 1),
    rt: b.blank === "driftwood" ? 0.0022 : b.blank === "bamboo" ? 0.0018 : 0.0013,
    k: ACTION_K[b.action] ?? 1.5,
    grips: fly ? [grip(seat1, hL)] : [grip(CAP_Y, seat0), grip(seat1, hL)],
    guides: out,
  };
}

/** The reel, centered on the seat at height ys, hanging toward -z; crank on +x. `face` recolors the spool face. */
function reel(p: Parts, b: RodBuild, ys: number, lo: boolean, wrapC: RGB, face: RGB | null): void {
  const S = -1; // the reel side: local -z
  switch (b.reel) {
    case "spinning": {
      box(p, 0.008, 0.026, 0.05, 0, ys, S * (SEAT_R + 0.022), REEL_G);
      const cz = S * 0.07;
      p.add(new THREE.SphereGeometry(0.019, lo ? 6 : 8, lo ? 5 : 6).scale(0.85, 1, 1).translate(0, ys, cz), REEL_G);
      p.add(new THREE.CylinderGeometry(0.016, 0.013, 0.012, lo ? 8 : 10, 1, true).translate(0, ys + 0.022, cz), REEL_G);
      p.add(new THREE.CylinderGeometry(0.0175, 0.0165, 0.018, lo ? 8 : 12, 1, false).translate(0, ys + 0.037, cz), face ?? GOLD);
      p.add(new THREE.TorusGeometry(0.02, 0.0011, 3, lo ? 6 : 10, Math.PI).rotateX(H).translate(0, ys + 0.032, cz), SILVER);
      p.sweep([v(0.016, ys, cz), v(0.042, ys - 0.012, cz)], [0.0015, 0.0015], 3, SILVER);
      p.add(new THREE.CylinderGeometry(0.0045, 0.0045, 0.012, 6).rotateZ(H).translate(0.048, ys - 0.012, cz), REEL_D);
      return;
    }
    case "baitcast": {
      const cz = S * (SEAT_R + 0.016);
      box(p, 0.008, 0.03, 0.006, 0, ys, S * (SEAT_R + 0.003), REEL_D);
      p.add(new THREE.SphereGeometry(0.022, lo ? 8 : 10, lo ? 5 : 6).scale(1.15, 0.95, 0.55).translate(0, ys, cz), REEL_D);
      for (const sx of [-1, 1]) p.add(new THREE.CylinderGeometry(0.0185, 0.0185, 0.008, lo ? 8 : 10, 1, false).rotateZ(H).translate(sx * 0.024, ys, cz), face ?? shade(wrapC, 0.9));
      p.add(new THREE.CylinderGeometry(0.0085, 0.0085, 0.003, 5, 1, false).rotateZ(H).translate(0.0295, ys, cz), SILVER);
      box(p, 0.004, 0.05, 0.006, 0.033, ys, cz, SILVER);
      for (const sy of [-1, 1]) p.add(new THREE.CylinderGeometry(0.0055, 0.0055, 0.009, 6, 1, false).rotateZ(H).translate(0.0395, ys + sy * 0.023, cz), REEL_D);
      return;
    }
    case "fly": {
      box(p, 0.008, 0.05, 0.014, 0, ys, S * (SEAT_R + 0.006), REEL_D);
      const cz = S * (SEAT_R + 0.012 + 0.04);
      p.add(new THREE.CylinderGeometry(0.04, 0.04, 0.016, lo ? 10 : 16, 1, false).rotateZ(H).translate(0, ys, cz), REEL_D);
      p.add(new THREE.TorusGeometry(0.035, 0.0022, 3, lo ? 8 : 12).rotateY(H).translate(0.0085, ys, cz), face ?? SILVER);
      p.add(new THREE.CircleGeometry(0.009, 8).rotateY(H).translate(0.0086, ys, cz), face ?? SILVER);
      p.add(new THREE.CylinderGeometry(0.004, 0.004, 0.016, 6).rotateZ(H).translate(0.016, ys + 0.024, cz), REEL_L);
      return;
    }
    case "big-game": {
      box(p, 0.014, 0.06, 0.016, 0, ys, S * (SEAT_R + 0.007), REEL_D);
      const cz = S * (SEAT_R + 0.014 + 0.04);
      p.add(new THREE.CylinderGeometry(0.038, 0.038, 0.07, lo ? 10 : 14, 1, true).rotateZ(H).translate(0, ys, cz), face ?? GOLD);
      for (const sx of [-1, 1]) p.add(new THREE.CylinderGeometry(0.045, 0.045, 0.01, lo ? 10 : 14, 1, false).rotateZ(H).translate(sx * 0.04, ys, cz), REEL_D);
      box(p, 0.006, 0.05, 0.008, 0.048, ys + 0.012, cz + S * 0.012, RED);
      p.add(new THREE.SphereGeometry(0.0065, 6, 4).translate(0.048, ys + 0.038, cz + S * 0.012), RED);
      box(p, 0.005, 0.045, 0.006, 0.051, ys - 0.012, cz, SILVER);
      p.add(new THREE.CylinderGeometry(0.0075, 0.0075, 0.024, 8).rotateZ(H).translate(0.064, ys - 0.032, cz), REEL_D);
      return;
    }
    default: { // spincast: a closed cone on a stem
      box(p, 0.01, 0.026, 0.018, 0, ys, S * (SEAT_R + 0.008), REEL_D);
      const cz = S * 0.05;
      p.add(new THREE.CylinderGeometry(0.021, 0.021, 0.034, lo ? 8 : 10, 1, false).translate(0, ys - 0.004, cz), REEL_D);
      p.add(new THREE.CylinderGeometry(0.007, 0.021, 0.028, lo ? 8 : 10, 1, false).translate(0, ys + 0.027, cz), face ?? SILVER);
      p.add(new THREE.SphereGeometry(0.0075, 6, 4).translate(0, ys - 0.023, cz + S * 0.006), REEL_L);
      p.sweep([v(0.021, ys - 0.004, cz), v(0.038, ys - 0.012, cz)], [0.0015, 0.0015], 3, SILVER);
      p.add(new THREE.CylinderGeometry(0.0045, 0.0045, 0.012, 6).rotateZ(H).translate(0.044, ys - 0.012, cz), REEL_D);
    }
  }
}

/**
 * A rod: butt at the origin, tip at (0, lengthM, 0). The reel seat, the reel and the guides sit on the rod's local
 * -z side whatever the reel type (the fishing view turns -z as it needs); crank handles point to +x.
 * `display` (the rack, KG11): the blank x2.6, the handle and reel x1.6, wrap-color bands, a tip bead and the spool
 * face in the wrap color, so the rod reads from the overhead cabin view. Without it the rod is the KG10 rod.
 */
export function rodGeometry(b: RodBuild, tier: PerfTier, o?: { display?: boolean }): THREE.BufferGeometry {
  const minimal = tier === "minimal", lo = minimal || tier === "reduced";
  const radial = minimal ? 5 : 6, hseg = lo ? 6 : 8;
  const lay = rodLayout(b, lo ? 0.06 : 0.035, minimal ? 4 : 4 + Math.round(rodLen(b)));
  const display = o?.display === true;
  const bk = display ? 2.6 : 1, hk = display ? 1.6 : 1;
  const { L, hL, k } = lay;
  const rb = lay.rb * bk, rt = lay.rt * bk;
  const p = new Parts();
  const wrapC = lin(b.wrap), bc = lin(b.color);
  const S = -1;

  // The blank.
  const y0 = hL - 0.012;
  const tOf = (y: number): number => clamp((y - y0) / (L - y0), 0, 1);
  const bamboo = b.blank === "bamboo", drift = b.blank === "driftwood";
  const radius = (y: number): number => rt + (rb - rt) * (1 - Math.pow(tOf(y), k));
  const axis = (y: number): [number, number] => {
    if (!drift) return [0, 0];
    const f = 1 - tOf(y);
    return [f * (0.006 * Math.sin(y * 7.1 + 1.3) + 0.0025 * Math.sin(y * 17.3)), f * (0.005 * Math.sin(y * 5.3 + 0.4) + 0.002 * Math.sin(y * 13.7 + 2))];
  };
  const ys: number[] = [], nodes: number[] = [];
  if (bamboo) {
    ys.push(y0);
    for (let y = y0 + 0.4; y < L - 0.15; y += 0.4) { nodes.push(y); ys.push(y - 0.008, y, y + 0.008); }
    ys.push(L);
  } else {
    const n = minimal ? 7 : lo ? 11 : drift ? 20 : 16;
    for (let i = 0; i < n; i++) ys.push(y0 + ((L - y0) * i) / (n - 1));
  }
  const pts = ys.map((y) => { const [ax, az] = axis(y); return v(ax, y, az); });
  const radii = ys.map((y) => {
    let r = radius(y);
    if (bamboo && nodes.some((n) => Math.abs(y - n) < 1e-6)) r *= 1.15;
    if (drift) r *= 1 + 0.15 * Math.sin(y * 23 + 0.7) * (1 - 0.5 * tOf(y));
    return r;
  });
  const weathered = lift(bc, 0.35);
  const blankPaint: Paint = bamboo
    ? (_x, y) => (nodes.some((n) => Math.abs(y - n) < 0.0085) ? shade(bc, NODE) : shade(bc, 0.95 + 0.08 * hash(Math.floor(y * 40), 1, 7)))
    : drift
      ? (x, y, z) => shade(weathered, 0.85 + 0.2 * hash(Math.floor(y * 30), Math.floor(Math.atan2(z, x) * 3), 5))
      : bc;
  p.sweep(pts, radii, radial, blankPaint, 2);

  // The handle: a lathe from the butt cap through the grips and the seat to the winding check.
  const hr = HANDLE_R[b.handle] ?? HANDLE_R.cork;
  const prof: [number, number][] = [[0, 0]];
  const gripPts = (g: Grip): void => {
    for (let i = 0; i <= g.n; i++) {
      const t = i / g.n;
      let r = hr.end + (hr.mid - hr.end) * Math.sin(Math.PI * t);
      if (b.handle === "wood" && i > 0 && i < g.n && i % 3 === 0) r *= 0.9;
      prof.push([r * hk, g.y0 + (g.y1 - g.y0) * t]);
    }
  };
  const seatR = SEAT_R * hk;
  if (lay.fly) {
    prof.push([seatR * 1.15, 0], [seatR * 1.15, 0.012], [seatR, 0.014], [seatR, lay.seat1 - 0.002]);
    lay.grips.forEach(gripPts);
  } else {
    prof.push([hr.end * 0.92 * hk, 0]);
    lay.grips.forEach((g, i) => {
      if (i === 1) prof.push([seatR, lay.seat0 + 0.002], [seatR, lay.seat1 - 0.002]);
      gripPts(g);
    });
  }
  prof.push([rb * 1.25, hL]);
  const capTop = lay.fly ? 0.013 : CAP_Y;
  p.add(new THREE.LatheGeometry(prof.map(([r, y]) => new THREE.Vector2(r, y)), hseg), (x, y, z) => {
    if (y < capTop) return lay.fly ? SILVER : CAP;
    if (y > lay.seat0 && y < lay.seat1) return SEAT;
    const g = lay.grips.find((q) => y >= q.y0 && y <= q.y1);
    if (!g) return SEAT;
    const i = Math.min(g.n - 1, Math.floor(((y - g.y0) / (g.y1 - g.y0)) * g.n));
    switch (b.handle) {
      case "foam": return i % 2 ? shade(FOAM, 0.85) : FOAM;
      case "wood": return i % 3 === 2 ? WOOD_D : shade(WOOD, 0.9 + 0.15 * hash(i, Math.floor(Math.atan2(z, x) * 2), 3));
      case "wrap": return (i + Math.floor((Math.atan2(z, x) / TAU + 0.5) * 8)) & 1 ? wrapC : CORD;
      default: return i % 2 ? CORK_D : CORK;
    }
  });
  for (const y of lay.fly ? [0.015, 0.097] : [lay.seat0 + 0.006, lay.seat1 - 0.006]) {
    p.add(new THREE.CylinderGeometry(seatR * 1.12, seatR * 1.12, 0.012, hseg, 1, true).translate(0, y, 0), SILVER);
  }

  const reelFrom = p.mark();
  reel(p, b, lay.reelY, lo, wrapC, display ? wrapC : null);
  if (display) p.scaleFrom(reelFrom, hk, 0, lay.reelY, 0);

  // Guides on feet with thread wraps, then the tip top.
  const gseg = lo ? 5 : 6;
  for (const g of lay.guides) {
    const [ax, az] = axis(g.y), r = radius(g.y), rr = 0.0025 + 0.0085 * Math.pow(1 - g.f, 1.2);
    ring(p, v(ax, g.y, az + S * (r + 0.003 + rr)), Y, rr, 0.0007, gseg, GUIDE);
    p.sweep([v(ax, g.y, az + S * r * 0.8), v(ax, g.y, az + S * (r + 0.0032))], [0.0007, 0.0006], 3, GUIDE);
    p.add(new THREE.CylinderGeometry(r * 1.3, r * 1.3, 0.016, gseg, 1, true).translate(ax, g.y, az), wrapC);
  }
  ring(p, v(0, L - 0.0025, S * (rt + 0.0022)), Y, 0.0022, 0.0006, gseg, GUIDE);
  p.add(new THREE.CylinderGeometry(rt * 1.5, rt * 1.5, 0.012, gseg, 1, true).translate(0, L - 0.012, 0), wrapC);
  if (display) {
    // A bright 3 cm band every 0.3 m above the handle, and a 4 cm bead that ends exactly at the tip.
    const band = lift(wrapC, 0.12);
    for (let y = hL + 0.3; y < L - 0.08; y += 0.3) {
      const [ax, az] = axis(y), r = radius(y) * 1.15;
      p.add(new THREE.CylinderGeometry(r, r, 0.03, radial + 2, 1, true).translate(ax, y, az), band);
    }
    p.add(new THREE.SphereGeometry(0.02, lo ? 6 : 8, lo ? 4 : 6).translate(0, L - 0.02, 0), band);
  }
  return p.build();
}

// ---- the rack --------------------------------------------------------------------------------------------------

export const RACK_SIZE: { readonly w: number; readonly h: number; readonly d: number } = { w: 1.3, h: 1.6, d: 0.45 };
const SLOT_SPAN = 1.1, SLOT_Y = 0.07, SLOT_Z = 0.08, BAR_Y = 1.3, BAR_Z = -0.15, NOTCH_Z = -0.095;
/** How far a racked rod leans back into its notch (radians): rod.rotation.x = -RACK_LEAN with its butt at rackSlot(i). */
export const RACK_LEAN = Math.atan2(SLOT_Z - NOTCH_Z, BAR_Y - SLOT_Y);

/** The rack-local butt point of slot i (clamped to 0..RACK_MAX-1): in its base hole, a row along x. */
export function rackSlot(i: number): { x: number; y: number; z: number } {
  const n = RACK_MAX, k = Number.isFinite(i) ? clamp(Math.round(i), 0, n - 1) : 0;
  return { x: n > 1 ? -SLOT_SPAN / 2 + (SLOT_SPAN * k) / (n - 1) : 0, y: SLOT_Y, z: SLOT_Z };
}

/** The floor-standing rod rack, origin at the floor center, front toward +z. */
export function rackGeometry(tier: PerfTier): THREE.BufferGeometry {
  const minimal = tier === "minimal", lo = minimal || tier === "reduced";
  const p = new Parts();
  const grain = (c: RGB, salt: number) => (x: number, y: number, z: number): RGB => shade(c, 0.88 + 0.16 * hash(Math.floor(x * 50), Math.floor(y * 50), Math.floor(z * 50) + salt));
  for (const sx of [-1, 1]) box(p, 0.1, 0.03, 0.45, sx * 0.6, 0.015, 0, grain(WOOD_D, 1));
  box(p, 1.22, 0.06, 0.27, 0, 0.06, 0.075, grain(WOOD, 2));
  box(p, 1.2, 0.04, 0.04, 0, 0.05, BAR_Z, grain(WOOD_D, 3));
  box(p, 1.2, 0.045, 0.03, 0, 0.55, BAR_Z, grain(WOOD, 4));
  box(p, 1.2, 0.06, 0.07, 0, BAR_Y, BAR_Z, grain(WOOD, 5));
  const step = RACK_MAX > 1 ? SLOT_SPAN / (RACK_MAX - 1) : SLOT_SPAN;
  for (let k = 0; k <= RACK_MAX; k++) box(p, step * 0.55, 0.06, 0.04, -SLOT_SPAN / 2 - step / 2 + k * step, BAR_Y, NOTCH_Z, grain(WOOD_L, 6));
  const post: Profile = [[0, 0.03], [0.042, 0.03], [0.042, 0.085], [0.032, 0.1], [0.027, 0.18], [0.034, 0.21], [0.027, 0.24], [0.024, 0.62], [0.031, 0.66], [0.024, 0.7], [0.024, 1.2], [0.033, 1.24], [0.028, 1.34], [0.035, 1.38], [0.022, 1.47], [0, 1.49]];
  const beads = [0.21, 0.66, 1.24, 1.38], postGrain = grain(WOOD, 7);
  for (const sx of [-1, 1]) {
    const lathe = new THREE.LatheGeometry(post.map(([r, y]) => new THREE.Vector2(r, y)), lo ? 6 : 10).translate(sx * 0.6, 0, BAR_Z);
    p.add(lathe, (x, y, z) => (beads.some((b) => Math.abs(y - b) < 0.02) ? WOOD_D : postGrain(x, y, z)));
    p.add(new THREE.SphereGeometry(0.045, lo ? 6 : 10, lo ? 5 : 8).translate(sx * 0.6, 1.535, BAR_Z), grain(WOOD_L, 8));
  }
  for (let i = 0; i < RACK_MAX; i++) {
    const s = rackSlot(i);
    p.add(new THREE.CircleGeometry(0.021, lo ? 6 : 10).rotateX(-H).translate(s.x, 0.0905, s.z), HOLE);
    if (!minimal) p.add(new THREE.TorusGeometry(0.0235, 0.0035, 3, lo ? 6 : 10).rotateX(H).translate(s.x, 0.0905, s.z), WOOD_D);
  }
  box(p, 0.86, 0.12, 0.022, 0, 1.395, -0.165, grain(WOOD, 9));
  const fish = new THREE.Shape();
  fish.moveTo(-0.14, 0);
  fish.quadraticCurveTo(-0.05, 0.055, 0.07, 0.012);
  fish.lineTo(0.13, 0.045);
  fish.lineTo(0.115, 0);
  fish.lineTo(0.13, -0.045);
  fish.lineTo(0.07, -0.012);
  fish.quadraticCurveTo(-0.05, -0.055, -0.14, 0);
  p.add(new THREE.ExtrudeGeometry(fish, { depth: 0.008, bevelEnabled: false, curveSegments: lo ? 3 : 5 }).translate(0, 1.395, -0.154), WOOD_L);
  return p.build();
}

// ---- tree caches (KG11) ----------------------------------------------------------------------------------------

const BOX = lin(0x3f7a4e), BOX_D = lin(0x2d5a39), WEATHER = lin(0xb9c4a8), BRASS = lin(0xd6a446), BRASS_D = lin(0x9a7430);
const TUBE = lin(0x2f4f5a), STRAP = lin(0x8b6a42), LURE_RED = lin(0xd8452f), LURE_YEL = lin(0xf2d14a);

/**
 * A tackle cache for the tree leaves, origin at the bottom center, y up. "lure": a weathered tackle box about 0.28 m
 * wide (x) and 0.15 m deep, front toward +z, with a brass latch, a carry handle and a lure hanging off the latch.
 * "rod": a slim rod tube about 0.6 m long along x with end caps, two strap rings and a strap arching over it.
 */
export function cacheGeometry(kind: "lure" | "rod", tier: PerfTier): THREE.BufferGeometry {
  const lo = tier === "minimal" || tier === "reduced";
  const p = new Parts();
  const worn = (c: RGB, salt: number) => (x: number, y: number, z: number): RGB => {
    const blotch = hash(Math.floor(x * 60), Math.floor(y * 60), Math.floor(z * 60) + salt) > 0.82;
    return shade(blotch ? mix(c, WEATHER, 0.35) : c, 0.82 + 0.18 * hash(Math.floor(x * 25), Math.floor(z * 25), salt + 1));
  };
  if (kind === "rod") {
    const cy = 0.038, seg = lo ? 8 : 12;
    p.add(new THREE.CylinderGeometry(0.032, 0.032, 0.52, seg, 1, true).rotateZ(H).translate(0, cy, 0), worn(TUBE, 1));
    p.add(new THREE.CylinderGeometry(0.0325, 0.0325, 0.08, seg, 1, true).rotateZ(H).translate(0, cy, 0), RED);
    for (const sx of [-1, 1]) {
      p.add(new THREE.CylinderGeometry(0.036, 0.036, 0.04, seg, 1, false).rotateZ(H).translate(sx * 0.28, cy, 0), CAP);
      ring(p, v(sx * 0.2, cy, 0), X, 0.034, 0.004, seg, STRAP);
    }
    const arc: V3[] = [], n = lo ? 4 : 6;
    for (let i = 0; i <= n; i++) arc.push(v(-0.2 + (0.4 * i) / n, cy + 0.034 + 0.05 * Math.sin((Math.PI * i) / n), 0));
    p.sweep(arc, arc.map(() => 0.005), 4, STRAP);
    return p.build();
  }
  const W = 0.28, D = 0.15, HB = 0.1, HL = 0.035;
  box(p, W, HB, D, 0, HB / 2, 0, worn(BOX, 2));
  box(p, W + 0.008, HL, D + 0.008, 0, HB + HL / 2, 0, worn(BOX_D, 3));
  box(p, W + 0.01, 0.008, D + 0.01, 0, HB, 0, worn(BOX_D, 4));
  for (const sx of [-1, 1]) for (const sz of [-1, 1]) box(p, 0.022, 0.022, 0.022, (sx * W) / 2, 0.011, (sz * D) / 2, worn(BRASS_D, 5));
  box(p, 0.04, 0.03, 0.008, 0, HB + 0.002, D / 2 + 0.006, BRASS);
  box(p, 0.016, 0.012, 0.006, 0, HB - 0.012, D / 2 + 0.011, BRASS_D);
  box(p, W * 0.8, 0.01, 0.01, 0, HB, -D / 2 - 0.004, BRASS_D);
  p.add(new THREE.TorusGeometry(0.05, 0.007, lo ? 3 : 4, lo ? 6 : 8, Math.PI).translate(0, HB + HL, 0), FOAM);
  for (const sx of [-1, 1]) box(p, 0.016, 0.008, 0.022, sx * 0.05, HB + HL + 0.004, 0, BRASS_D);
  // The lure dangling from the latch's clasp: a short line, a fat little crankbait body hanging nose up, a hook.
  const lx = 0.004, lz = D / 2 + 0.02, top = HB - 0.037;
  p.sweep([v(0, HB - 0.018, D / 2 + 0.014), v(lx, top, lz)], [0.0007, 0.0007], 3, WIRE);
  const lure = latheZ([[0, 0], [0.005, 0.003], [0.0075, 0.011], [0.0068, 0.024], [0.0035, 0.036], [0, 0.04]], lo ? 6 : 8)
    .scale(0.75, 0.75, 1).rotateX(H).translate(lx, top, lz); // +z becomes -y: the nose up, the tail down
  p.add(lure, (_x, y) => (y > top - 0.012 ? LURE_RED : LURE_YEL));
  hook(p, "single", v(lx, top - 0.04, lz), NEG_Y, Z, 0.014, 0.007, lo);
  return p.build();
}

// ---- SVG drawings ----------------------------------------------------------------------------------------------

const f1 = (x: number): string => String(Math.round(x * 10) / 10);
const hexStr = (n: number): string => `#${hexOf(n).toString(16).padStart(6, "0")}`;
/** Mix two hex colors in sRGB (for the drawings). */
function mixHex(a: number, b: number, t: number): number {
  const ca = hexOf(a), cb = hexOf(b);
  const ch = (s: number): number => Math.round(((ca >> s) & 255) + ((((cb >> s) & 255) - ((ca >> s) & 255)) * t)) << s;
  return ch(16) | ch(8) | ch(0);
}
const OUT = "#1d2328", HOOK_S = "#7d858d", WIRE_S = "#9aa3ab", PEARL_S = "#f3efe6", IRIS_S = "#f2d64b", INK_S = "#1c1a22";
const SPOTS: readonly (readonly [number, number])[] = [[-0.55, -0.35], [-0.2, -0.5], [0.15, -0.3], [0.5, -0.15], [-0.35, 0.1], [0.05, 0.2], [0.4, 0.3], [-0.7, 0], [0.7, 0.1]];
const GLINTS: readonly (readonly [number, number])[] = [[-0.7, -0.1], [-0.5, 0.3], [-0.35, -0.45], [-0.15, 0.1], [0, -0.3], [0.1, 0.45], [0.25, -0.05], [0.4, 0.3], [0.5, -0.4], [0.65, 0.05], [-0.25, 0.5], [0.3, -0.6]];

function eyeRing(x: number, y: number): string { return `<circle cx="${f1(x)}" cy="${f1(y)}" r="2.4" fill="none" stroke="${WIRE_S}" stroke-width="1.2"/>`; }
function eyeDot(x: number, y: number, r: number): string { return `<circle cx="${f1(x)}" cy="${f1(y)}" r="${f1(r)}" fill="${IRIS_S}" stroke="${OUT}" stroke-width=".5"/><circle cx="${f1(x + r * 0.15)}" cy="${f1(y)}" r="${f1(r * 0.5)}" fill="${INK_S}"/>`; }

/** The pattern drawn inside an ellipse-shaped body region. */
function patternSvg(p: LurePattern, cx: number, cy: number, rx: number, ry: number, acc: string): string {
  const inE = (x: number, y: number, k: number): boolean => ((x - cx) / rx) ** 2 + ((y - cy) / ry) ** 2 < k * k;
  switch (p) {
    case "stripe": return `<rect x="${f1(cx - rx * 0.8)}" y="${f1(cy - ry * 0.16)}" width="${f1(rx * 1.6)}" height="${f1(ry * 0.32)}" rx="${f1(ry * 0.16)}" fill="${acc}"/>`;
    case "spots": return SPOTS.filter(([u, w]) => inE(cx + u * rx, cy + w * ry, 0.85))
      .map(([u, w]) => `<circle cx="${f1(cx + u * rx)}" cy="${f1(cy + w * ry)}" r="${f1(Math.max(1.1, ry * 0.2))}" fill="${acc}"/>`).join("");
    case "scale": {
      let d = "";
      for (let y = cy - ry; y <= cy + ry * 0.4; y += 3.5) for (let x = cx - rx; x <= cx + rx; x += 4.5) if (inE(x + 2, y + 1, 0.8)) d += `M${f1(x)} ${f1(y)}q2 2.4 4 0`;
      return d ? `<path d="${d}" fill="none" stroke="${acc}" stroke-width=".8" opacity=".85"/>` : "";
    }
    case "tiger": {
      let s = "";
      for (let k = 0; k < 5; k++) {
        const x = cx - rx * 0.6 + k * rx * 0.3, w = Math.max(1.2, rx * 0.09);
        const top = cy - ry * Math.sqrt(Math.max(0, 1 - ((x - cx) / rx) ** 2)) * 0.85, bot = cy + ry * 0.25;
        s += `<path d="M${f1(x)} ${f1(top)}L${f1(x + w)} ${f1(top)}L${f1(x + w - 1.5)} ${f1(bot)}L${f1(x - 1.5)} ${f1(bot)}Z" fill="${acc}"/>`;
      }
      return s;
    }
    case "glitter": return GLINTS.filter(([u, w]) => inE(cx + u * rx, cy + w * ry, 0.85))
      .map(([u, w], i) => `<circle cx="${f1(cx + u * rx)}" cy="${f1(cy + w * ry)}" r=".8" fill="${i % 3 === 2 ? acc : "#fff"}"/>`).join("");
    default: return "";
  }
}

/** An ellipse body with its glow halo, pattern, belly and metal highlight. */
function bodySvg(b: LureBuild, cx: number, cy: number, rx: number, ry: number, shape?: string): string {
  const body = hexStr(b.body), acc = hexStr(b.accent);
  const halo = b.finish === "glow" ? `<ellipse cx="${f1(cx)}" cy="${f1(cy)}" rx="${f1(rx + 5)}" ry="${f1(ry + 5)}" fill="${acc}" opacity=".3"/>` : "";
  const fill = shape ?? `<ellipse cx="${f1(cx)}" cy="${f1(cy)}" rx="${f1(rx)}" ry="${f1(ry)}" fill="${body}" stroke="${OUT}" stroke-width=".8"/>`;
  const belly = `<ellipse cx="${f1(cx)}" cy="${f1(cy + ry * 0.5)}" rx="${f1(rx * 0.75)}" ry="${f1(ry * 0.3)}" fill="#fff" opacity=".22"/>`;
  const metal = b.finish === "metal" ? `<ellipse cx="${f1(cx)}" cy="${f1(cy - ry * 0.45)}" rx="${f1(rx * 0.75)}" ry="${f1(Math.max(0.8, ry * 0.18))}" fill="#fff" opacity=".55"/>` : "";
  return halo + fill + patternSvg(b.pattern, cx, cy, rx, ry, acc) + belly + metal;
}

/** A hook: "down" hangs below its eye with the bend toward +x; "back" trails to +x with the bend below. */
function hookSvg(kind: LureHooks, x: number, y: number, dir: "down" | "back", h: number, g: number): string {
  const r = f1(g / 2);
  let d: string, eye: string;
  if (dir === "down") {
    const by = y + h, py = by - Math.max(2.5, h * 0.45);
    d = `M${f1(x)} ${f1(y)}V${f1(by)}A${r} ${r} 0 0 0 ${f1(x + g)} ${f1(by)}V${f1(py)}l-1.5 2.2`;
    if (kind === "treble") d += `M${f1(x)} ${f1(by)}A${r} ${r} 0 0 1 ${f1(x - g)} ${f1(by)}V${f1(py)}l1.5 2.2`;
    if (kind === "weedless") d += `M${f1(x + 0.6)} ${f1(y + 1.2)}Q${f1(x + g * 1.4)} ${f1(y + h * 0.4)} ${f1(x + g + 0.9)} ${f1(py - 1)}`;
    eye = `<circle cx="${f1(x)}" cy="${f1(y - 1.6)}" r="1.6" fill="none" stroke="${HOOK_S}" stroke-width="1"/>`;
  } else {
    const bx = x + h, px = x + h * 0.55;
    d = `M${f1(x)} ${f1(y)}H${f1(bx)}A${r} ${r} 0 0 1 ${f1(bx)} ${f1(y + g)}H${f1(px)}l2.2 -1.5`;
    if (kind === "treble") d += `M${f1(bx)} ${f1(y)}A${r} ${r} 0 0 0 ${f1(bx)} ${f1(y - g)}H${f1(px)}l2.2 1.5`;
    if (kind === "weedless") d += `M${f1(x + 1.5)} ${f1(y + 0.5)}Q${f1(x + h * 0.3)} ${f1(y + g * 1.3)} ${f1(px - 1)} ${f1(y + g + 0.8)}`;
    eye = `<circle cx="${f1(x - 1.6)}" cy="${f1(y)}" r="1.6" fill="none" stroke="${HOOK_S}" stroke-width="1"/>`;
  }
  return `<path d="${d}" fill="none" stroke="${HOOK_S}" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/>${eye}`;
}

function lureParts(b: LureBuild): string {
  const body = hexStr(b.body), acc = hexStr(b.accent);
  switch (b.kind) {
    case "crankbait":
      return `<path d="M26 28L7 40Q9 44 14 42L31 31Z" fill="#dcebf2" opacity=".8" stroke="#9fb4bf" stroke-width=".8"/>${eyeRing(13, 37)}`
        + hookSvg(b.hooks, 48, 34, "down", 6, 6) + hookSvg(b.hooks, 78, 33, "down", 6, 6)
        + bodySvg(b, 62, 22, 40, 12) + `<ellipse cx="34" cy="29" rx="7" ry="3.5" fill="${acc}"/>` + eyeDot(34, 19, 4);
    case "spoon": {
      const d = "M14 24C18 16 58 10 92 13C112 15 112 33 92 35C58 38 18 32 14 24Z";
      return eyeRing(10, 24) + hookSvg(b.hooks, 106, 24, "back", 10, 6)
        + bodySvg(b, 66, 24, 36, 9, `<path d="${d}" fill="${body}" stroke="${OUT}" stroke-width=".8"/>`);
    }
    case "jig": {
      let skirt = "";
      for (let k = 0; k < 9; k++) {
        const dy = (k - 4) * 2.4;
        skirt += `<path d="M30 26Q58 ${f1(26 + dy * 0.6)} 86 ${f1(26 + dy * 1.4 + (k % 2 ? 2 : -1))}" fill="none" stroke="${k % 3 === 2 ? acc : body}" stroke-width="2.6" stroke-linecap="round"/>`;
      }
      return hookSvg(b.hooks, 24, 26, "back", 62, 8) + skirt + eyeRing(20, 13)
        + bodySvg(b, 20, 26, 10.5, 10.5, `<circle cx="20" cy="26" r="10.5" fill="${body}" stroke="${OUT}" stroke-width=".8"/>`)
        + `<rect x="29" y="21" width="4" height="10" rx="1" fill="${acc}"/>` + eyeDot(23, 23, 3.4);
    }
    case "popper": {
      let tail = "";
      for (let k = 0; k < 5; k++) tail += `<ellipse cx="102" cy="${f1(24 + (k - 2) * 3.2)}" rx="11" ry="2" transform="rotate(${(k - 2) * 9} 92 24)" fill="${k % 2 ? PEARL_S : acc}"/>`;
      const d = "M14 13Q20 24 14 35L22 35.5C48 37 76 31 92 27L92 21C76 17 48 11 22 12.5Z";
      return eyeRing(8, 24) + `<path d="M10.4 24H15" stroke="${WIRE_S}" stroke-width="1"/>` + tail
        + hookSvg(b.hooks, 52, 36, "down", 5, 5) + hookSvg(b.hooks, 92, 24, "back", 10, 5)
        + bodySvg(b, 54, 24, 34, 9, `<path d="${d}" fill="${body}" stroke="${OUT}" stroke-width=".8"/>`)
        + `<path d="M14 13Q20 24 14 35Q11 24 14 13Z" fill="${acc}"/>` + eyeDot(26, 20, 3.5);
    }
    case "soft-worm": return wormSvg(b);
    case "fly": {
      let hackle = "";
      for (let k = 0; k < 9; k++) {
        const a = ((-150 + k * 37.5) * Math.PI) / 180;
        hackle += `M16 26l${f1(Math.cos(a) * 8)} ${f1(Math.sin(a) * 8)}`;
      }
      let ribs = "";
      for (const x of [20, 27, 34, 41, 48]) ribs += `M${x} 23v6`;
      const wing = hexStr(mixHex(b.body, 0xffffff, 0.45));
      return hookSvg(b.hooks, 10, 26, "back", 50, 9)
        + `<path d="M58 25L74 22M58 25.5L75 25M58 26L73 28" stroke="${acc}" stroke-width="1.2" stroke-linecap="round"/>`
        + `<path d="M18 23C30 10 52 8 62 12C50 16 32 20 18 23Z" fill="${wing}" stroke="${OUT}" stroke-width=".6"/>`
        + bodySvg(b, 36, 26, 21, 3.5, `<path d="M14 26C16 22 50 22 58 25.5C50 29 16 30 14 26Z" fill="${body}" stroke="${OUT}" stroke-width=".6"/>`)
        + `<path d="${ribs}" stroke="${acc}" stroke-width="1.1"/><path d="${hackle}" stroke="${acc}" stroke-width="1" stroke-linecap="round"/>`
        + `<circle cx="13" cy="26" r="2.6" fill="#24211f"/>`;
    }
    case "leviathan": {
      let grooves = "";
      for (const x of [46, 60, 74]) grooves += `M${x} 16q3 10 0 20`;
      return eyeRing(8, 26) + `<path d="M10.4 26H18" stroke="${WIRE_S}" stroke-width="1"/>`
        + `<ellipse cx="62" cy="26" rx="46" ry="15" fill="${acc}" opacity=".28"/>`
        + hookSvg(b.hooks, 106, 26, "back", 10, 8) + `<path d="M108 26l2 -3M111 26l2 -3" stroke="${HOOK_S}" stroke-width="1.1"/>`
        + `<ellipse cx="62" cy="26" rx="44" ry="11" fill="#e8dcbc" stroke="${OUT}" stroke-width=".8"/>`
        + `<ellipse cx="62" cy="26" rx="44" ry="11" fill="${body}" opacity=".3"/>`
        + patternSvg(b.pattern, 62, 26, 44, 11, acc)
        + `<path d="${grooves}" fill="none" stroke="#a8987a" stroke-width="1.2"/>`
        + `<path d="M30 17Q28 6 16 6" fill="none" stroke="#cbbd9c" stroke-width="1.6"/>`
        + `<circle cx="14" cy="7" r="6.5" fill="${acc}" opacity=".35"/><circle cx="14" cy="7" r="4" fill="#dde8ff" stroke="#b9c8e8" stroke-width=".6"/><circle cx="13" cy="6" r="1.5" fill="#fff"/>`
        + `<circle cx="30" cy="23" r="1.5" fill="${acc}"/><circle cx="35" cy="22" r="1.5" fill="${acc}"/><circle cx="40" cy="21.5" r="1.5" fill="${acc}"/>`;
    }
    default: { // spinner
      const colorado = b.size === "large", brx = colorado ? 10 : 14, bry = colorado ? 7.5 : 5;
      const bladeHi = b.finish === "metal" ? `<ellipse cx="34" cy="13.5" rx="${f1(brx * 0.6)}" ry="${f1(bry * 0.3)}" transform="rotate(-14 36 15)" fill="#fff" opacity=".55"/>` : "";
      return eyeRing(8, 24) + `<path d="M10.4 24H94M22 24q2 -4 5 -3" fill="none" stroke="${WIRE_S}" stroke-width="1.1"/>`
        + hookSvg(b.hooks, 95, 24, "back", 14, 6)
        + `<ellipse cx="36" cy="15" rx="${brx}" ry="${bry}" transform="rotate(-14 36 15)" fill="${body}" stroke="${OUT}" stroke-width=".8"/>` + bladeHi
        + `<circle cx="52" cy="24" r="2.6" fill="${acc}"/><circle cx="57" cy="24" r="2.6" fill="${PEARL_S}"/><circle cx="62" cy="24" r="2.6" fill="${acc}"/>`
        + bodySvg(b, 76, 24, 11, 5.5);
    }
  }
}

function wormSvg(b: LureBuild): string {
  const body = hexStr(b.body), acc = hexStr(b.accent);
  const c: { x: number; y: number; r: number; band: boolean }[] = [];
  for (let i = 0; i <= 24; i++) {
    const t = i / 24, band = t > 0.2 && t < 0.3;
    let r = 4.2 * Math.min(1, Math.sqrt(t / 0.07 + 0.08));
    if (t > 0.6) r *= 1 - (0.75 * (t - 0.6)) / 0.4;
    r *= band ? 1.12 : i % 2 ? 0.9 : 1;
    c.push({ x: 13 + i * 4, y: 22 + 7 * t * Math.sin(Math.PI * 1.6 * t), r, band });
  }
  const line = c.map((q, i) => `${i ? "L" : "M"}${f1(q.x)} ${f1(q.y)}`).join("");
  let s = hookSvg(b.hooks, 10, 24, "back", 26, 8);
  if (b.finish === "glow") s += `<path d="${line}" fill="none" stroke="${acc}" stroke-width="13" stroke-linecap="round" opacity=".3"/>`;
  s += c.map((q) => `<circle cx="${f1(q.x)}" cy="${f1(q.y)}" r="${f1(q.r)}" fill="${q.band ? acc : body}" stroke="${OUT}" stroke-width=".6" stroke-opacity=".35"/>`).join("");
  c.forEach((q, i) => {
    if (q.band) return;
    switch (b.pattern) {
      case "spots": if (hash(i, 5, 1) < 0.4) s += `<circle cx="${f1(q.x)}" cy="${f1(q.y - q.r * 0.3)}" r="${f1(q.r * 0.35)}" fill="${acc}"/>`; break;
      case "tiger": if (i % 3 === 0) s += `<rect x="${f1(q.x - 0.8)}" y="${f1(q.y - q.r * 0.9)}" width="1.6" height="${f1(q.r)}" fill="${acc}"/>`; break;
      case "scale": s += `<path d="M${f1(q.x - 1.5)} ${f1(q.y - q.r * 0.3)}q1.5 1.8 3 0" fill="none" stroke="${acc}" stroke-width=".7"/>`; break;
      case "glitter": if (hash(i, 7, 2) < 0.5) s += `<circle cx="${f1(q.x + 0.8)}" cy="${f1(q.y - q.r * 0.4)}" r=".7" fill="#fff"/>`; break;
      default: break;
    }
  });
  if (b.pattern === "stripe") s += `<path d="${line}" fill="none" stroke="${acc}" stroke-width="1.3" stroke-linecap="round"/>`;
  if (b.finish === "metal") s += `<path d="${c.map((q, i) => `${i ? "L" : "M"}${f1(q.x)} ${f1(q.y - q.r * 0.55)}`).join("")}" fill="none" stroke="#fff" stroke-width="1.1" opacity=".45"/>`;
  return s;
}

/** A side view of the lure for the UI: viewBox 0 0 120 48, line eye at the left, the body to the right. */
export function lureSvg(b: LureBuild): string {
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 120 48" width="120" height="48" aria-hidden="true" focusable="false">${lureParts(b)}</svg>`;
}

const GRIP_S: Readonly<Record<RodHandle, { fill: string; line: string; hh: number }>> = {
  cork: { fill: "#c9a173", line: "#9c7448", hh: 3.6 }, foam: { fill: "#2a2c30", line: "#3b3e44", hh: 4 },
  wood: { fill: "#8b5a33", line: "#5a3820", hh: 3.8 }, wrap: { fill: "#3b2f26", line: "", hh: 3.2 },
};

/** A horizontal drawing of the rod for the UI: viewBox 0 0 240 40, butt at the left, length to scale. */
export function rodSvg(b: RodBuild): string {
  const lay = rodLayout(b, 0.035, 4 + Math.round(rodLen(b)));
  const { L, hL } = lay;
  const kx = 226 / ROD_LENGTH_MAX, x0 = 6, y = 20, px = (m: number): number => x0 + m * kx, xT = px(L);
  const color = hexStr(b.color), wrap = hexStr(b.wrap);
  // Below the rod in the drawing for spinning and fly reels, above it for the casting reels.
  const sd = b.reel === "spinning" || b.reel === "fly" ? 1 : -1;
  const th0 = 1.7 * (POWER_K[b.power] ?? 1), thT = 0.45;
  const thick = (m: number): number => thT + (th0 - thT) * (1 - Math.pow(clamp((m - hL) / (L - hL), 0, 1), lay.k));
  const N = 16, top: string[] = [], bot: string[] = [];
  for (let i = 0; i <= N; i++) {
    const m = hL - 0.01 + ((L - hL + 0.01) * i) / N, x = px(m), t = i / N;
    const jy = b.blank === "driftwood" ? 1.2 * Math.sin(i * 1.9) * (1 - t) : 0, w = thick(m) * (b.blank === "driftwood" ? 1 + 0.2 * Math.sin(i * 2.7) : 1);
    top.push(`${f1(x)} ${f1(y + jy - w)}`);
    bot.unshift(`${f1(x)} ${f1(y + jy + w)}`);
  }
  let s = `<path d="M${top.join("L")}L${bot.join("L")}Z" fill="${b.blank === "driftwood" ? hexStr(mixHex(b.color, 0xd9cdb8, 0.45)) : color}" stroke="${color}" stroke-width=".4"/>`;
  if (b.blank === "bamboo") {
    let d = "";
    for (let m = hL + 0.4; m < L - 0.15; m += 0.4) d += `M${f1(px(m))} ${f1(y - thick(m) - 0.6)}v${f1(thick(m) * 2 + 1.2)}`;
    if (d) s += `<path d="${d}" stroke="#5a4a2a" stroke-width="1" opacity=".7"/>`;
  }
  let rings = "";
  for (const g of lay.guides) {
    const x = px(g.y), w = thick(g.y), rr = 0.9 + 2 * (1 - g.f), cy = y + sd * (w + 1.2 + rr);
    s += `<rect x="${f1(x - 1.6)}" y="${f1(y - w - 0.4)}" width="3.2" height="${f1(w * 2 + 0.8)}" fill="${wrap}"/>`;
    rings += `<path d="M${f1(x)} ${f1(y + sd * w)}V${f1(cy - sd * rr)}" stroke="#b9c0c7" stroke-width=".7"/><circle cx="${f1(x)}" cy="${f1(cy)}" r="${f1(rr)}" fill="none" stroke="#b9c0c7" stroke-width=".8"/>`;
  }
  rings += `<circle cx="${f1(xT)}" cy="${f1(y + sd * 1.2)}" r=".9" fill="none" stroke="#b9c0c7" stroke-width=".7"/>`;
  const gs = GRIP_S[b.handle] ?? GRIP_S.cork;
  for (const g of lay.grips) {
    const xa = px(g.y0), xb = px(g.y1), hh = gs.hh;
    s += `<rect x="${f1(xa)}" y="${f1(y - hh)}" width="${f1(xb - xa)}" height="${f1(hh * 2)}" rx="2" fill="${gs.fill}"/>`;
    let d = "";
    if (b.handle === "wrap") for (let x = xa + 1; x < xb - 2; x += 3) d += `M${f1(x)} ${f1(y - hh)}l2.6 ${f1(hh * 2)}`;
    else for (let i = 1; i < g.n; i++) if (b.handle !== "wood" || i % 3 === 0) d += `M${f1(xa + ((xb - xa) * i) / g.n)} ${f1(y - hh)}v${f1(hh * 2)}`;
    if (d) s += `<path d="${d}" stroke="${b.handle === "wrap" ? wrap : gs.line}" stroke-width="${b.handle === "wrap" ? 1.2 : 0.8}"/>`;
  }
  const sa = px(lay.seat0), sb = px(lay.seat1);
  s += `<rect x="${f1(sa)}" y="${f1(y - 2.7)}" width="${f1(sb - sa)}" height="5.4" fill="#2e3238"/>`;
  s += `<rect x="${f1(sa)}" y="${f1(y - 3)}" width="2" height="6" fill="#b9c0c7"/><rect x="${f1(sb - 2)}" y="${f1(y - 3)}" width="2" height="6" fill="#b9c0c7"/>`;
  s += `<rect x="${f1(x0 - 1.5)}" y="${f1(y - 3.4)}" width="2.5" height="6.8" rx="1" fill="#222428"/>`;
  s += reelSvg(b, px(lay.reelY), y, wrap);
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 240 40" width="240" height="40" aria-hidden="true" focusable="false">${s}${rings}</svg>`;
}

function reelSvg(b: RodBuild, xs: number, y: number, wrap: string): string {
  const X0 = (d: number): string => f1(xs + d), Y0 = (d: number): string => f1(y + d);
  switch (b.reel) {
    case "spinning":
      return `<rect x="${X0(-1.2)}" y="${Y0(3)}" width="2.4" height="6" fill="#3a3f46"/><ellipse cx="${X0(0)}" cy="${Y0(13)}" rx="6" ry="4.5" fill="#3a3f46" stroke="${OUT}" stroke-width=".5"/>`
        + `<rect x="${X0(5)}" y="${Y0(9)}" width="6" height="8" rx="1" fill="#c8a24a"/><path d="M${X0(5)} ${Y0(8)}Q${X0(16)} ${Y0(13)} ${X0(5)} ${Y0(18)}" fill="none" stroke="#b9c0c7" stroke-width=".9"/>`
        + `<path d="M${X0(-2)} ${Y0(13)}l-6 4" stroke="#b9c0c7" stroke-width="1"/><circle cx="${X0(-8.5)}" cy="${Y0(17.3)}" r="1.5" fill="#2c3035"/>`;
    case "baitcast":
      return `<rect x="${X0(-8)}" y="${Y0(-10)}" width="16" height="7" rx="3.5" fill="#2a2e33" stroke="${OUT}" stroke-width=".5"/><circle cx="${X0(0)}" cy="${Y0(-6.5)}" r="3.2" fill="${wrap}"/>`
        + `<path d="M${X0(2)} ${Y0(-6.5)}l7 -3" stroke="#b9c0c7" stroke-width="1"/><circle cx="${X0(9.5)}" cy="${Y0(-9.7)}" r="1.6" fill="#2c3035"/>`;
    case "fly":
      return `<rect x="${X0(-4)}" y="${Y0(2.5)}" width="8" height="1.6" fill="#2c3035"/><circle cx="${X0(0)}" cy="${Y0(11)}" r="8.5" fill="#2b2b2b" stroke="#b9c0c7" stroke-width="1"/>`
        + `<circle cx="${X0(0)}" cy="${Y0(11)}" r="2" fill="#b9c0c7"/><circle cx="${X0(4)}" cy="${Y0(7)}" r="1.3" fill="#6a7078"/>`;
    case "big-game":
      return `<rect x="${X0(-1.5)}" y="${Y0(-5)}" width="3" height="3" fill="#2c3035"/><rect x="${X0(-9)}" y="${Y0(-17)}" width="18" height="13" rx="3" fill="#c9a13e" stroke="${OUT}" stroke-width=".5"/>`
        + `<ellipse cx="${X0(0)}" cy="${Y0(-10.5)}" rx="5" ry="5.5" fill="#2c3035"/><path d="M${X0(-1)} ${Y0(-10)}L${X0(6)} ${Y0(-16)}" stroke="#c0392b" stroke-width="2" stroke-linecap="round"/>`
        + `<circle cx="${X0(6)}" cy="${Y0(-16)}" r="1.8" fill="#c0392b"/><circle cx="${X0(-6)}" cy="${Y0(-5.5)}" r="1.6" fill="#2c3035"/>`;
    default: // spincast
      return `<rect x="${X0(-1.5)}" y="${Y0(-7)}" width="3" height="4" fill="#2c3035"/><path d="M${X0(-7)} ${Y0(-14)}L${X0(3)} ${Y0(-14)}L${X0(3)} ${Y0(-6)}L${X0(-7)} ${Y0(-6)}Z" fill="#2c3035" stroke="${OUT}" stroke-width=".5"/>`
        + `<path d="M${X0(3)} ${Y0(-14)}L${X0(11)} ${Y0(-11.5)}L${X0(11)} ${Y0(-8.5)}L${X0(3)} ${Y0(-6)}Z" fill="#c3c9cf" stroke="${OUT}" stroke-width=".5"/>`;
  }
}
