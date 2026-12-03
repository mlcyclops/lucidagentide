// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_fish_meshes.ts - P-WORLDS.KG10 (ADR-0715): the detailed fish, as three.js geometry only (no
// materials, no scene). `fishGeometry(id, tier)` gives one merged, non-indexed BufferGeometry with `position`,
// `normal` and `color` (vertex colors, no uvs): the fish is 1.0 long along +z with its head at +z, its back up (+y),
// centered on its bounding box. The caller caches it and scales it by `fishLengthM`.
//
// A fish is lofted from its family's profile: cross sections along the body (superellipse rings, laterally
// compressed per family, the belly fuller where the family has it), its dorsal and ventral outlines as smooth curves
// through key stations. On it: the dorsal fins (a spiny fin with notched membranes between the spines and a soft
// rayed fin where the family has both), the anal fin, the adipose fin (catfish, trout), the pectoral and pelvic pairs,
// a tail shaped by family (forked, lunate, rounded, or a shark's heterocercal tail), eyes (a rim, an iris ring and a
// black pupil, domed), the gill cover line, the mouth line (the bass's jaw past the eye, the tarpon's upturned jaw,
// the bonefish's underslung mouth, the parrotfish's pale beak), the gar's toothy snout, the catfish's whiskers and the
// marlin's bill. Fins are thin membranes with both faces. Colors are painted per vertex on a body fine enough to carry
// them: a back to belly gradient everywhere, then the species' marks (lateral bands, bars, spots with halos, ear
// flaps, scale edges, mottling, lines). Species of one family share the shape and differ by palette and marks.
// Normals are smooth on lofted surfaces (accumulated over each grid) and per surface on fins and spikes.
//
// Monsters (3x the budget): the king gator is a full alligator (a flat armored body with rows of scutes and a double
// tail crest, four sprawled legs with toes, an open jaw with teeth, slit-pupil eyes and nostrils); the Goliath grouper
// is a massive mottled grouper; the tiger shark has bars, five gill slits and a heterocercal tail; the Loch Ness
// Monster is a plesiosaur (a humped mossy body, a long neck, a small head and four flippers). An unknown id is a gray
// perch-shaped fish. Nothing throws.
//
// Budgets: FISH_TRI_BUDGET per tier (minimal is the low tier, every other tier uses the full budget); a build over
// budget is redone at a coarser resolution until it fits. `fishLengthM` uses the cube law (weight grows with the
// cube of the length): each species has its length at 1 lb.

import * as THREE from "three";
import type { PerfTier } from "./perf_tier.ts";

/** Triangles per fish: normal species. A monster may use MONSTER_K times as many. */
export const FISH_TRI_BUDGET: Readonly<Record<"full" | "minimal", number>> = { full: 3200, minimal: 900 };
const MONSTER_K = 3;

type V3 = [number, number, number];
type RGB = [number, number, number];
type Rand = () => number;
/** A body station: t along the body (0 snout, 1 the tail's base), the dorsal and ventral outline y, the half width. */
type Key = readonly [number, number, number, number];

// ---- vectors, colors, randomness

const add = (a: V3, b: V3): V3 => [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
const sub = (a: V3, b: V3): V3 => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
const mul = (a: V3, k: number): V3 => [a[0] * k, a[1] * k, a[2] * k];
const madd = (a: V3, b: V3, k: number): V3 => [a[0] + b[0] * k, a[1] + b[1] * k, a[2] + b[2] * k];
const lerp3 = (a: V3, b: V3, k: number): V3 => [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k, a[2] + (b[2] - a[2]) * k];
const dot = (a: V3, b: V3): number => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const cross = (a: V3, b: V3): V3 => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
function unit(a: V3, fb: V3 = [0, 1, 0]): V3 {
  const l = Math.hypot(a[0], a[1], a[2]);
  return l > 1e-12 ? [a[0] / l, a[1] / l, a[2] / l] : [fb[0], fb[1], fb[2]];
}
const lerp = (a: number, b: number, k: number): number => a + (b - a) * k;
const clamp = (x: number, lo: number, hi: number): number => (x < lo ? lo : x > hi ? hi : x);
/** Smoothstep; e0 > e1 runs it backward. */
function smooth(e0: number, e1: number, x: number): number {
  const u = clamp((x - e0) / (e1 - e0), 0, 1);
  return u * u * (3 - 2 * u);
}
const spow = (a: number, e: number): number => Math.sign(a) * Math.pow(Math.abs(a), e);
const frac = (x: number): number => x - Math.floor(x);
const range = <T>(n: number, f: (i: number) => T): T[] => Array.from({ length: n }, (_, i) => f(i));
const even = (x: number, min: number): number => Math.max(min, 2 * Math.round(x / 2));

function rgb(hex: number): RGB {
  const c = new THREE.Color(hex);
  return [c.r, c.g, c.b];
}
function mixC(a: RGB, b: RGB, k: number): RGB {
  const u = clamp(k, 0, 1);
  return [a[0] + (b[0] - a[0]) * u, a[1] + (b[1] - a[1]) * u, a[2] + (b[2] - a[2]) * u];
}
const shade = (a: RGB, k: number): RGB => [a[0] * k, a[1] * k, a[2] * k];

/** A seeded 0..1 stream (mulberry32). */
function stream(seed: number): Rand {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}
function fnv(s: string): number {
  let h = 0x811c9dc5;
  for (let i = 0; i < s.length; i++) {
    h ^= s.charCodeAt(i);
    h = Math.imul(h, 0x01000193);
  }
  return h >>> 0;
}

const X: V3 = [1, 0, 0];
const Y: V3 = [0, 1, 0];
const SIDES = [1, -1] as const;
/** Pure black is used only by pupils (the tests find the eyes by it). */
const PUPIL: RGB = [0, 0, 0];
/** The snout's z before normalizing: the body runs from Z0 (t 0) to Z0 - 1 (t 1). */
const Z0 = 0.5;

// ---- the triangle sink

interface Acc { p: number[]; n: number[]; c: number[] }

function tri(o: Acc, a: V3, b: V3, c: V3, na: V3, nb: V3, nc: V3, ca: RGB, cb: RGB, cc: RGB): void {
  o.p.push(a[0], a[1], a[2], b[0], b[1], b[2], c[0], c[1], c[2]);
  o.n.push(na[0], na[1], na[2], nb[0], nb[1], nb[2], nc[0], nc[1], nc[2]);
  o.c.push(ca[0], ca[1], ca[2], cb[0], cb[1], cb[2], cc[0], cc[1], cc[2]);
}

/** A triangle wound to face `out` (its normals are the caller's, already facing out). */
function triOut(o: Acc, a: V3, b: V3, c: V3, na: V3, nb: V3, nc: V3, ca: RGB, cb: RGB, cc: RGB, out: V3): void {
  if (dot(cross(sub(b, a), sub(c, a)), out) < 0) tri(o, a, c, b, na, nc, nb, ca, cc, cb);
  else tri(o, a, b, c, na, nb, nc, ca, cb, cc);
}

/** A flat-shaded triangle facing away from `from`. */
function facet(o: Acc, a: V3, b: V3, c: V3, from: V3, col: RGB): void {
  const out = sub(mul(add(add(a, b), c), 1 / 3), from);
  const n = cross(sub(b, a), sub(c, a));
  const flip = dot(n, out) < 0;
  const u = unit(flip ? mul(n, -1) : n, unit(out));
  if (flip) tri(o, a, c, b, u, u, u, col, col, col);
  else tri(o, a, b, c, u, u, u, col, col, col);
}

/** Smooth normals of a grid (rows along, columns across; `wrap` closes the columns into rings). */
function gridNormals(P: readonly V3[][], wrap: boolean): V3[][] {
  const R = P.length, S = P[0]!.length, cols = wrap ? S : S - 1;
  const N: V3[][] = P.map((row) => row.map((): V3 => [0, 0, 0]));
  const put = (i: number, j: number, n: V3): void => {
    const t = N[i]![j]!;
    t[0] += n[0]; t[1] += n[1]; t[2] += n[2];
  };
  for (let i = 0; i < R - 1; i++) {
    for (let j = 0; j < cols; j++) {
      const j2 = (j + 1) % S;
      const a = P[i]![j]!, b = P[i]![j2]!, c = P[i + 1]![j]!, d = P[i + 1]![j2]!;
      const n1 = cross(sub(c, a), sub(b, a));
      put(i, j, n1); put(i + 1, j, n1); put(i, j2, n1);
      const n2 = cross(sub(c, b), sub(d, b));
      put(i, j2, n2); put(i + 1, j, n2); put(i + 1, j2, n2);
    }
  }
  return N.map((row) => row.map((n) => unit(n)));
}

/** Emit a grid as triangles; `flip` reverses the winding and the normals. */
function emitGrid(o: Acc, P: readonly V3[][], N: readonly V3[][], C: readonly RGB[][], wrap: boolean, flip: boolean): void {
  const R = P.length, S = P[0]!.length, cols = wrap ? S : S - 1;
  const neg = (n: V3): V3 => (flip ? [-n[0], -n[1], -n[2]] : n);
  for (let i = 0; i < R - 1; i++) {
    for (let j = 0; j < cols; j++) {
      const j2 = (j + 1) % S;
      const a = P[i]![j]!, b = P[i]![j2]!, c = P[i + 1]![j]!, d = P[i + 1]![j2]!;
      const na = neg(N[i]![j]!), nb = neg(N[i]![j2]!), nc = neg(N[i + 1]![j]!), nd = neg(N[i + 1]![j2]!);
      const ca = C[i]![j]!, cb = C[i]![j2]!, cc = C[i + 1]![j]!, cd = C[i + 1]![j2]!;
      if (flip) {
        tri(o, a, b, c, na, nb, nc, ca, cb, cc);
        tri(o, b, d, c, nb, nd, nc, cb, cd, cc);
      } else {
        tri(o, a, c, b, na, nc, nb, ca, cc, cb);
        tri(o, b, c, d, nb, nc, nd, cb, cc, cd);
      }
    }
  }
}

/** A closed surface grid, turned so its normals point away from each row's center. Returns the outward normals. */
function sheet(o: Acc, P: readonly V3[][], C: readonly RGB[][], wrap: boolean, centers: readonly V3[]): V3[][] {
  const N = gridNormals(P, wrap);
  let s = 0;
  P.forEach((row, i) => row.forEach((p, j) => { s += dot(N[i]![j]!, sub(p, centers[i]!)); }));
  const flip = s < 0;
  emitGrid(o, P, N, C, wrap, flip);
  return flip ? N.map((row) => row.map((n): V3 => [-n[0], -n[1], -n[2]])) : N;
}

/** A thin two-faced membrane (a fin): both faces, `thick` apart. */
function membrane(o: Acc, P: readonly V3[][], C: readonly RGB[][], thick: number): void {
  const N = gridNormals(P, false);
  const off = (k: number): V3[][] => P.map((row, i) => row.map((p, j) => madd(p, N[i]![j]!, k)));
  emitGrid(o, off(thick / 2), N, C, false, false);
  emitGrid(o, off(-thick / 2), N, C, false, true);
}

// ---- lofting

/** A cross section: center, lateral axis u, up axis v, radii, superellipse exponents (top, bottom), `lowW` widens the
 *  lower half (a fuller belly), `hump` lifts the top (the plesiosaur's back). */
interface Ring { c: V3; u: V3; v: V3; rx: number; ry: number; eTop: number; eBot: number; lowW: number; hump: number }
interface Cap { dir: V3; push: number }
type Tint = (i: number, yr: number, side: number) => RGB;

/** The point at angle th (0 the top, increasing toward +u). */
function ringPt(r: Ring, th: number): V3 {
  const s = Math.sin(th), k = Math.cos(th);
  const e = k >= 0 ? r.eTop : r.eBot;
  const x = r.rx * spow(s, e) * (1 - r.lowW * k);
  const y = r.ry * spow(k, e) + (k > 0 ? r.hump * k * k : 0);
  return [r.c[0] + r.u[0] * x + r.v[0] * y, r.c[1] + r.u[1] * x + r.v[1] * y, r.c[2] + r.u[2] * x + r.v[2] * y];
}

/** The angle on the +u side whose height is yr (-1 bottom .. 1 top) of the ring's half height. */
function thetaFor(r: Ring, yr: number): number {
  const y = clamp(yr, -1, 1);
  return Math.acos(clamp(spow(y, 1 / (y >= 0 ? r.eTop : r.eBot)), -1, 1));
}

/** A lofted closed surface through the rings, with optional fan caps at the first and last ring. `xf` moves the points
 *  (the gator's opened jaw) before the normals are taken. The tint gets the ring index, the relative height and side. */
function loft(o: Acc, rings: readonly Ring[], S: number, tint: Tint, front: Cap | null, back: Cap | null, xf?: (p: V3) => V3): void {
  const map = (p: V3): V3 => (xf ? xf(p) : p);
  const P: V3[][] = [], C: RGB[][] = [], ctr: V3[] = [];
  rings.forEach((r, i) => {
    const row: V3[] = [], cr: RGB[] = [];
    for (let j = 0; j < S; j++) {
      const th = (j / S) * Math.PI * 2;
      const k = Math.cos(th);
      row.push(map(ringPt(r, th)));
      cr.push(tint(i, spow(k, k >= 0 ? r.eTop : r.eBot), Math.sin(th) >= 0 ? 1 : -1));
    }
    P.push(row);
    C.push(cr);
    ctr.push(map(r.c));
  });
  const N = sheet(o, P, C, true, ctr);
  const ends: [Cap | null, number][] = [[front, 0], [back, rings.length - 1]];
  for (const [cap, i] of ends) {
    if (!cap) continue;
    const r = rings[i]!, row = P[i]!, nr = N[i]!, cr = C[i]!, mid = ctr[i]!;
    const tip = map(madd(r.c, cap.dir, cap.push));
    const out = unit(sub(map(madd(r.c, cap.dir, 0.01)), mid), cap.dir);
    const avg = cr.reduce<RGB>((s, c) => [s[0] + c[0] / S, s[1] + c[1] / S, s[2] + c[2] / S], [0, 0, 0]);
    for (let j = 0; j < S; j++) {
      const j2 = (j + 1) % S;
      triOut(o, tip, row[j]!, row[j2]!, out, nr[j]!, nr[j2]!, avg, cr[j]!, cr[j2]!, out);
    }
  }
}

/** A round tube along a path (parallel-transported frames), capped at its end; `flat` squashes it across. */
function tube(o: Acc, path: readonly V3[], rad: readonly number[], sides: number, tint: Tint, flat = 1): void {
  const rings: Ring[] = [];
  let u: V3 | null = null;
  for (let i = 0; i < path.length; i++) {
    const T = unit(sub(path[Math.min(path.length - 1, i + 1)]!, path[Math.max(0, i - 1)]!), [0, 0, 1]);
    u = u ? unit(sub(u, mul(T, dot(u, T))), X) : unit(cross(Math.abs(T[1]) > 0.9 ? [0, 0, 1] : Y, T), X);
    rings.push({ c: path[i]!, u, v: cross(T, u), rx: rad[i]!, ry: rad[i]! * flat, eTop: 1, eBot: 1, lowW: 0, hump: 0 });
  }
  const n = path.length;
  const end = unit(sub(path[n - 1]!, path[n - 2]!), [0, 0, 1]);
  loft(o, rings, sides, tint, null, { dir: end, push: rad[n - 1]! * 0.8 });
}

/** Hermite interpolation of one key column at t (tangents from the neighbors). */
function curve(keys: readonly Key[], col: 1 | 2 | 3, t: number): number {
  const n = keys.length;
  const tAt = (i: number): number => keys[i]![0];
  const vAt = (i: number): number => keys[i]![col];
  if (t <= tAt(0)) return vAt(0);
  if (t >= tAt(n - 1)) return vAt(n - 1);
  let i = 0;
  while (i < n - 2 && t > tAt(i + 1)) i++;
  const slope = (a: number, b: number): number => (vAt(b) - vAt(a)) / (tAt(b) - tAt(a));
  const m0 = i > 0 ? slope(i - 1, i + 1) : slope(i, i + 1);
  const m1 = i + 2 < n ? slope(i, i + 2) : slope(i, i + 1);
  const h = tAt(i + 1) - tAt(i), u = (t - tAt(i)) / h, u2 = u * u, u3 = u2 * u;
  return (2 * u3 - 3 * u2 + 1) * vAt(i) + (u3 - 2 * u2 + u) * h * m0 + (-2 * u3 + 3 * u2) * vAt(i + 1) + (u3 - u2) * h * m1;
}

/** The ring of a keyed body at t, placed at z. `e` = [top exponent, bottom exponent, lowW]. */
function keyRing(keys: readonly Key[], t: number, z: number, e: readonly [number, number, number], wk = 1, dk = 1, y0 = 0): Ring {
  const top = curve(keys, 1, t) * dk, bot = curve(keys, 2, t) * dk;
  return {
    c: [0, y0 + (top + bot) / 2, z], u: X, v: Y,
    rx: Math.max(0.0015, curve(keys, 3, t) * wk), ry: Math.max(0.0015, (top - bot) / 2),
    eTop: e[0], eBot: e[1], lowW: e[2], hump: 0,
  };
}

/** A point on a keyed body and its outward normal. */
function surfAt(ringAt: (t: number) => Ring, t: number, th: number): { p: V3; n: V3 } {
  const r = ringAt(t), p = ringPt(r, th);
  const dTh = sub(ringPt(r, th + 0.02), ringPt(r, th - 0.02));
  const dT = sub(ringPt(ringAt(t + 0.005), th), ringPt(ringAt(t - 0.005), th));
  const radial = sub(p, r.c);
  const n = unit(cross(dTh, dT), unit(radial));
  return { p, n: dot(n, radial) < 0 ? mul(n, -1) : n };
}

/** A strip lying on a surface (the gill line, the mouth, gill slits). */
function strip(o: Acc, pts: readonly { p: V3; n: V3 }[], w: number, col: RGB, lift: number): void {
  const L: V3[] = [], R: V3[] = [];
  pts.forEach((q, i) => {
    const prev = pts[Math.max(0, i - 1)]!.p, next = pts[Math.min(pts.length - 1, i + 1)]!.p;
    const side = unit(cross(q.n, sub(next, prev)), X);
    const base = madd(q.p, q.n, lift);
    L.push(madd(base, side, w / 2));
    R.push(madd(base, side, -w / 2));
  });
  for (let i = 0; i < pts.length - 1; i++) {
    const n0 = pts[i]!.n, n1 = pts[i + 1]!.n;
    triOut(o, L[i]!, R[i]!, L[i + 1]!, n0, n0, n1, col, col, col, n0);
    triOut(o, R[i]!, R[i + 1]!, L[i + 1]!, n0, n1, n1, col, col, col, n0);
  }
}

/** A three-sided spike (a tooth) from base along dir; `xf` moves it with the jaw. */
function spike(o: Acc, base: V3, dir: V3, w: number, l: number, col: RGB, xf?: (p: V3) => V3): void {
  const map = (p: V3): V3 => (xf ? xf(p) : p);
  const d = unit(dir), a = unit(cross(Math.abs(d[1]) > 0.9 ? [0, 0, 1] : Y, d), X), b = cross(d, a);
  const cs = [0, 1, 2].map((k) => {
    const ang = (k * Math.PI * 2) / 3;
    return map(madd(madd(base, a, Math.cos(ang) * w), b, Math.sin(ang) * w));
  });
  const tip = map(madd(base, d, l)), from = map(madd(base, d, l * 0.25));
  for (let k = 0; k < 3; k++) facet(o, tip, cs[k]!, cs[(k + 1) % 3]!, from, col);
}

/** A keeled four-sided scute (the gator's armor). */
function scute(o: Acc, base: V3, w: number, lz: number, h: number, col: RGB): void {
  const cs: V3[] = [add(base, [w, 0, 0]), add(base, [0, 0, lz]), add(base, [-w, 0, 0]), add(base, [0, 0, -lz])];
  const apex = add(base, [0, h, -lz * 0.25]), from = add(base, [0, h * 0.25, 0]);
  for (let k = 0; k < 4; k++) facet(o, apex, cs[k]!, cs[(k + 1) % 4]!, from, col);
}

/** A domed eye at `at` facing `nIn`: a dark rim, the iris ring and the pupil (round, or a vertical slit). */
function eye(o: Acc, at: V3, nIn: V3, r: number, iris: RGB, pupil: RGB, segs: number, low: boolean, slit: boolean): void {
  const n = unit(nIn);
  const a = unit(cross(Math.abs(n[1]) > 0.9 ? [0, 0, 1] : Y, n), X), b = cross(n, a);
  const rad = low ? [1, 0.62, 0.46] : [1, 0.8, 0.56, 0.46];
  const lift = low ? [-0.1, 0.2, 0.26] : [-0.1, 0.14, 0.22, 0.26];
  const cols: RGB[] = low ? [shade(iris, 0.45), iris, pupil] : [shade(iris, 0.45), iris, mixC(iris, [1, 1, 1], 0.18), pupil];
  const P: V3[][] = [], C: RGB[][] = [], ctr: V3[] = [];
  const behind = madd(at, n, -r * 3);
  rad.forEach((rr, m) => {
    const sq = slit && m === rad.length - 1 ? 0.3 : 1;
    const row: V3[] = [], cr: RGB[] = [];
    for (let j = 0; j < segs; j++) {
      const ang = (j / segs) * Math.PI * 2;
      row.push(madd(madd(madd(at, a, Math.cos(ang) * rr * r * sq), b, Math.sin(ang) * rr * r), n, lift[m]! * r));
      cr.push(cols[m]!);
    }
    P.push(row);
    C.push(cr);
    ctr.push(behind);
  });
  const N = sheet(o, P, C, true, ctr);
  const tip = madd(at, n, r * 0.3), last = P[P.length - 1]!, nl = N[N.length - 1]!;
  for (let j = 0; j < segs; j++) {
    const j2 = (j + 1) % segs;
    triOut(o, tip, last[j]!, last[j2]!, n, nl[j]!, nl[j2]!, pupil, pupil, pupil, n);
  }
}

/** The back to belly gradient (countershading). */
function counter(back: RGB, flank: RGB, belly: RGB, yr: number): RGB {
  return mixC(mixC(belly, flank, smooth(-0.78, -0.05, yr)), back, smooth(0.12, 0.85, yr));
}

// ---- species tables

type FishFam = "bass" | "sunfish" | "crappie" | "catfish" | "gar" | "trout" | "walleye" | "snapper" | "parrotfish" | "grouper"
  | "mahi" | "bonefish" | "tarpon" | "marlin" | "shark";
type Fam = FishFam | "gator" | "nessie";
type TailKind = "forked" | "lunate" | "rounded" | "hetero";

/** A median fin from t0 to t1: heights sampled evenly along it, swept back by `sweep` x height; `spines` notches the
 *  membrane between spine tips; `trail` stretches the last ray back (the tarpon's filament). */
interface FinM { t0: number; t1: number; h: readonly number[]; sweep: number; spines?: number; notch?: number; trail?: number }
interface Pect { t: number; len: number; th: number; out: number; base: number; down: number }
interface Family {
  keys: readonly Key[];
  /** [top exponent, bottom exponent, lowW] */
  e: readonly [number, number, number];
  tail: TailKind; tailLen: number; tailSpan: number; fork: number;
  dorsal: readonly FinM[]; anal: FinM | null; adipose: FinM | null;
  pect: Pect; pelv: { t: number; len: number } | null;
  /** y: the eye's height as a fraction of the half height; r: radius (body length 1). */
  eye: { t: number; y: number; r: number };
  gill: number;
  /** The mouth line from the snout (y0) back to t (y1), heights as fractions of the half height. */
  mouth: { t: number; y0: number; y1: number };
  snout: "plain" | "gar" | "barbels" | "bill" | "shark";
}

const fin = (t0: number, t1: number, h: readonly number[], sweep: number, x: { spines?: number; notch?: number; trail?: number } = {}): FinM =>
  ({ t0, t1, h, sweep, ...x });
const pec = (t: number, len: number, th: number, out = 0.45, base = 0.02, down = 0): Pect => ({ t, len, th, out, base, down });

const FAMILIES: Readonly<Record<FishFam, Family>> = {
  bass: {
    keys: [[0, 0.012, -0.03, 0.012], [0.05, 0.05, -0.065, 0.04], [0.15, 0.1, -0.1, 0.062], [0.3, 0.135, -0.125, 0.074],
      [0.48, 0.13, -0.12, 0.07], [0.66, 0.095, -0.088, 0.052], [0.84, 0.058, -0.052, 0.03], [1, 0.045, -0.04, 0.016]],
    e: [1.05, 0.95, 0.08], tail: "forked", tailLen: 0.24, tailSpan: 0.13, fork: 0.86,
    dorsal: [fin(0.3, 0.55, [0.06, 0.1, 0.085, 0.05, 0.035], 0.35, { spines: 9, notch: 0.35 }), fin(0.56, 0.8, [0.055, 0.095, 0.09, 0.06, 0.02], 0.3)],
    anal: fin(0.66, 0.82, [0.04, 0.08, 0.06, 0.02], 0.35), adipose: null,
    pect: pec(0.27, 0.14, 2.0), pelv: { t: 0.3, len: 0.11 },
    eye: { t: 0.1, y: 0.38, r: 0.03 }, gill: 0.24, mouth: { t: 0.17, y0: -0.15, y1: -0.28 }, snout: "plain",
  },
  sunfish: {
    keys: [[0, 0.01, -0.02, 0.008], [0.04, 0.07, -0.07, 0.03], [0.14, 0.17, -0.16, 0.048], [0.32, 0.24, -0.22, 0.058],
      [0.5, 0.22, -0.2, 0.054], [0.7, 0.14, -0.13, 0.038], [0.87, 0.07, -0.065, 0.022], [1, 0.055, -0.05, 0.012]],
    e: [1.2, 1.15, 0], tail: "forked", tailLen: 0.25, tailSpan: 0.15, fork: 0.78,
    dorsal: [fin(0.28, 0.58, [0.04, 0.07, 0.07, 0.065], 0.3, { spines: 10, notch: 0.25 }), fin(0.58, 0.85, [0.08, 0.11, 0.09, 0.03], 0.35)],
    anal: fin(0.56, 0.86, [0.05, 0.1, 0.09, 0.03], 0.35), adipose: null,
    pect: pec(0.25, 0.2, 1.75), pelv: { t: 0.28, len: 0.12 },
    eye: { t: 0.11, y: 0.3, r: 0.035 }, gill: 0.22, mouth: { t: 0.045, y0: 0, y1: -0.05 }, snout: "plain",
  },
  crappie: {
    keys: [[0, 0.015, -0.03, 0.008], [0.06, 0.05, -0.08, 0.03], [0.16, 0.12, -0.15, 0.045], [0.34, 0.2, -0.2, 0.052],
      [0.52, 0.19, -0.18, 0.05], [0.72, 0.12, -0.11, 0.035], [0.88, 0.065, -0.06, 0.02], [1, 0.05, -0.045, 0.012]],
    e: [1.2, 1.1, 0], tail: "forked", tailLen: 0.25, tailSpan: 0.15, fork: 0.75,
    dorsal: [fin(0.45, 0.62, [0.06, 0.1, 0.1], 0.3, { spines: 7, notch: 0.2 }), fin(0.62, 0.85, [0.11, 0.12, 0.08, 0.03], 0.35)],
    anal: fin(0.45, 0.85, [0.04, 0.1, 0.11, 0.08, 0.03], 0.35), adipose: null,
    pect: pec(0.27, 0.15, 1.9), pelv: { t: 0.3, len: 0.12 },
    eye: { t: 0.11, y: 0.25, r: 0.04 }, gill: 0.25, mouth: { t: 0.14, y0: 0.05, y1: -0.2 }, snout: "plain",
  },
  catfish: {
    keys: [[0, 0.03, -0.035, 0.045], [0.06, 0.06, -0.06, 0.08], [0.18, 0.09, -0.085, 0.095], [0.32, 0.105, -0.095, 0.085],
      [0.5, 0.095, -0.08, 0.06], [0.7, 0.07, -0.06, 0.04], [0.87, 0.045, -0.04, 0.024], [1, 0.036, -0.032, 0.014]],
    e: [0.95, 0.7, 0.1], tail: "rounded", tailLen: 0.2, tailSpan: 0.1, fork: 1,
    dorsal: [fin(0.3, 0.4, [0.12, 0.1, 0.05], 0.45)],
    anal: fin(0.6, 0.88, [0.06, 0.055, 0.04, 0.03], 0.3), adipose: fin(0.72, 0.8, [0.025, 0.03, 0.01], 0.3),
    pect: pec(0.2, 0.14, 2.1), pelv: { t: 0.5, len: 0.1 },
    eye: { t: 0.09, y: 0.3, r: 0.018 }, gill: 0.2, mouth: { t: 0.05, y0: -0.25, y1: -0.4 }, snout: "barbels",
  },
  gar: {
    keys: [[0, 0.006, -0.006, 0.008], [0.04, 0.01, -0.01, 0.012], [0.17, 0.016, -0.016, 0.018], [0.24, 0.045, -0.04, 0.04],
      [0.3, 0.06, -0.055, 0.05], [0.5, 0.065, -0.06, 0.052], [0.7, 0.055, -0.05, 0.042], [0.85, 0.04, -0.035, 0.028], [1, 0.03, -0.026, 0.016]],
    e: [1, 1, 0], tail: "rounded", tailLen: 0.13, tailSpan: 0.07, fork: 1,
    dorsal: [fin(0.78, 0.88, [0.05, 0.06, 0.03], 0.4)],
    anal: fin(0.76, 0.87, [0.05, 0.06, 0.03], 0.4), adipose: null,
    pect: pec(0.27, 0.08, 2.0), pelv: { t: 0.55, len: 0.07 },
    eye: { t: 0.21, y: 0.3, r: 0.017 }, gill: 0.27, mouth: { t: 0.2, y0: 0, y1: -0.1 }, snout: "gar",
  },
  trout: {
    keys: [[0, 0.01, -0.02, 0.012], [0.05, 0.045, -0.05, 0.035], [0.16, 0.09, -0.085, 0.055], [0.33, 0.115, -0.11, 0.064],
      [0.5, 0.11, -0.1, 0.06], [0.7, 0.075, -0.07, 0.042], [0.86, 0.045, -0.042, 0.024], [1, 0.04, -0.036, 0.014]],
    e: [1.05, 1, 0], tail: "forked", tailLen: 0.2, tailSpan: 0.12, fork: 0.88,
    dorsal: [fin(0.38, 0.52, [0.08, 0.085, 0.05, 0.02], 0.35)],
    anal: fin(0.7, 0.8, [0.07, 0.06, 0.02], 0.35), adipose: fin(0.8, 0.86, [0.025, 0.028, 0.012], 0.3),
    pect: pec(0.22, 0.12, 2.05), pelv: { t: 0.52, len: 0.09 },
    eye: { t: 0.1, y: 0.3, r: 0.025 }, gill: 0.21, mouth: { t: 0.12, y0: -0.1, y1: -0.25 }, snout: "plain",
  },
  walleye: {
    keys: [[0, 0.01, -0.02, 0.012], [0.06, 0.04, -0.05, 0.032], [0.18, 0.08, -0.08, 0.05], [0.35, 0.1, -0.095, 0.058],
      [0.52, 0.095, -0.09, 0.054], [0.7, 0.07, -0.065, 0.04], [0.86, 0.045, -0.042, 0.024], [1, 0.038, -0.034, 0.014]],
    e: [1.05, 1, 0.04], tail: "forked", tailLen: 0.2, tailSpan: 0.12, fork: 0.8,
    dorsal: [fin(0.3, 0.55, [0.05, 0.08, 0.075, 0.05], 0.3, { spines: 13, notch: 0.3 }), fin(0.58, 0.76, [0.07, 0.075, 0.05, 0.02], 0.3)],
    anal: fin(0.68, 0.8, [0.06, 0.065, 0.03], 0.35), adipose: null,
    pect: pec(0.24, 0.11, 2.0), pelv: { t: 0.3, len: 0.1 },
    eye: { t: 0.1, y: 0.35, r: 0.032 }, gill: 0.23, mouth: { t: 0.13, y0: -0.1, y1: -0.2 }, snout: "plain",
  },
  snapper: {
    keys: [[0, 0.01, -0.025, 0.01], [0.06, 0.07, -0.06, 0.035], [0.18, 0.15, -0.12, 0.06], [0.35, 0.18, -0.15, 0.068],
      [0.52, 0.16, -0.14, 0.062], [0.7, 0.11, -0.095, 0.045], [0.86, 0.06, -0.055, 0.025], [1, 0.045, -0.04, 0.014]],
    e: [1.15, 1.05, 0], tail: "forked", tailLen: 0.27, tailSpan: 0.17, fork: 0.55,
    dorsal: [fin(0.25, 0.58, [0.05, 0.08, 0.07, 0.06], 0.3, { spines: 10, notch: 0.25 }), fin(0.58, 0.8, [0.065, 0.075, 0.06, 0.02], 0.3)],
    anal: fin(0.65, 0.82, [0.05, 0.08, 0.06, 0.02], 0.35), adipose: null,
    pect: pec(0.26, 0.2, 1.85), pelv: { t: 0.3, len: 0.12 },
    eye: { t: 0.12, y: 0.45, r: 0.03 }, gill: 0.25, mouth: { t: 0.11, y0: -0.2, y1: -0.3 }, snout: "plain",
  },
  parrotfish: {
    keys: [[0, 0.02, -0.03, 0.02], [0.05, 0.075, -0.07, 0.05], [0.16, 0.14, -0.12, 0.07], [0.35, 0.17, -0.15, 0.075],
      [0.55, 0.15, -0.135, 0.068], [0.72, 0.1, -0.09, 0.05], [0.87, 0.06, -0.055, 0.03], [1, 0.05, -0.045, 0.016]],
    e: [1.05, 1, 0], tail: "forked", tailLen: 0.22, tailSpan: 0.15, fork: 0.85,
    dorsal: [fin(0.22, 0.55, [0.05, 0.055, 0.055], 0.25, { spines: 9, notch: 0.1 }), fin(0.55, 0.83, [0.055, 0.06, 0.05, 0.02], 0.3)],
    anal: fin(0.62, 0.84, [0.05, 0.055, 0.045, 0.02], 0.3), adipose: null,
    pect: pec(0.24, 0.14, 1.95), pelv: { t: 0.33, len: 0.09 },
    eye: { t: 0.11, y: 0.42, r: 0.026 }, gill: 0.23, mouth: { t: 0.035, y0: -0.1, y1: -0.15 }, snout: "plain",
  },
  grouper: {
    keys: [[0, 0.015, -0.045, 0.02], [0.06, 0.06, -0.09, 0.06], [0.18, 0.12, -0.14, 0.095], [0.35, 0.155, -0.15, 0.1],
      [0.52, 0.145, -0.135, 0.09], [0.7, 0.105, -0.095, 0.066], [0.86, 0.065, -0.06, 0.038], [1, 0.05, -0.046, 0.02]],
    e: [1, 0.95, 0.05], tail: "rounded", tailLen: 0.2, tailSpan: 0.13, fork: 1,
    dorsal: [fin(0.28, 0.6, [0.045, 0.06, 0.055, 0.05], 0.3, { spines: 11, notch: 0.25 }), fin(0.6, 0.82, [0.06, 0.075, 0.06, 0.02], 0.3)],
    anal: fin(0.66, 0.82, [0.05, 0.075, 0.05, 0.02], 0.3), adipose: null,
    pect: pec(0.27, 0.15, 1.95, 0.4, 0.03), pelv: { t: 0.3, len: 0.12 },
    eye: { t: 0.11, y: 0.5, r: 0.024 }, gill: 0.28, mouth: { t: 0.18, y0: -0.3, y1: -0.3 }, snout: "plain",
  },
  mahi: {
    keys: [[0, 0.03, -0.03, 0.018], [0.03, 0.12, -0.06, 0.035], [0.1, 0.16, -0.1, 0.05], [0.25, 0.16, -0.13, 0.055],
      [0.45, 0.13, -0.11, 0.048], [0.65, 0.09, -0.08, 0.036], [0.85, 0.05, -0.045, 0.022], [1, 0.035, -0.03, 0.012]],
    e: [1.2, 1.1, 0], tail: "forked", tailLen: 0.25, tailSpan: 0.17, fork: 0.4,
    dorsal: [fin(0.03, 0.9, [0.06, 0.07, 0.065, 0.055, 0.045, 0.035, 0.02], 0.2)],
    anal: fin(0.5, 0.9, [0.05, 0.045, 0.035, 0.02], 0.25), adipose: null,
    pect: pec(0.22, 0.12, 2.0), pelv: { t: 0.25, len: 0.08 },
    eye: { t: 0.07, y: -0.2, r: 0.024 }, gill: 0.2, mouth: { t: 0.06, y0: -0.45, y1: -0.6 }, snout: "plain",
  },
  bonefish: {
    keys: [[0, 0.015, 0, 0.01], [0.05, 0.04, -0.035, 0.03], [0.16, 0.08, -0.08, 0.05], [0.35, 0.1, -0.1, 0.058],
      [0.52, 0.095, -0.09, 0.054], [0.72, 0.065, -0.06, 0.038], [0.87, 0.04, -0.038, 0.022], [1, 0.033, -0.03, 0.013]],
    e: [1.05, 1, 0], tail: "forked", tailLen: 0.26, tailSpan: 0.15, fork: 0.35,
    dorsal: [fin(0.38, 0.5, [0.1, 0.09, 0.04, 0.015], 0.35)],
    anal: fin(0.8, 0.87, [0.04, 0.035, 0.015], 0.3), adipose: null,
    pect: pec(0.2, 0.1, 2.2), pelv: { t: 0.48, len: 0.08 },
    eye: { t: 0.09, y: 0.25, r: 0.026 }, gill: 0.2, mouth: { t: 0.07, y0: -0.6, y1: -0.7 }, snout: "plain",
  },
  tarpon: {
    keys: [[0, 0.03, -0.01, 0.012], [0.05, 0.06, -0.05, 0.035], [0.16, 0.1, -0.1, 0.05], [0.35, 0.13, -0.125, 0.058],
      [0.52, 0.12, -0.115, 0.054], [0.72, 0.08, -0.075, 0.038], [0.87, 0.045, -0.042, 0.02], [1, 0.036, -0.032, 0.012]],
    e: [1.1, 1.05, 0], tail: "forked", tailLen: 0.3, tailSpan: 0.2, fork: 0.3,
    dorsal: [fin(0.45, 0.58, [0.1, 0.08, 0.05, 0.03], 0.3, { trail: 0.12 })],
    anal: fin(0.72, 0.85, [0.08, 0.06, 0.03], 0.3), adipose: null,
    pect: pec(0.2, 0.13, 2.3), pelv: { t: 0.45, len: 0.1 },
    eye: { t: 0.09, y: 0.35, r: 0.03 }, gill: 0.22, mouth: { t: 0.13, y0: 0.4, y1: -0.1 }, snout: "plain",
  },
  marlin: {
    keys: [[0, 0.02, -0.02, 0.016], [0.06, 0.06, -0.055, 0.04], [0.18, 0.12, -0.1, 0.065], [0.35, 0.14, -0.12, 0.07],
      [0.55, 0.12, -0.1, 0.06], [0.75, 0.075, -0.065, 0.04], [0.9, 0.04, -0.035, 0.022], [1, 0.025, -0.022, 0.016]],
    e: [1.05, 1, 0], tail: "lunate", tailLen: 0.28, tailSpan: 0.25, fork: 0.25,
    dorsal: [fin(0.12, 0.55, [0.18, 0.22, 0.2, 0.16, 0.1, 0.05], 0.25), fin(0.86, 0.9, [0.03, 0.02], 0.3)],
    anal: fin(0.6, 0.72, [0.08, 0.05, 0.02], 0.35), adipose: null,
    pect: pec(0.2, 0.22, 2.0, 0.5, 0.02, 0.1), pelv: { t: 0.22, len: 0.14 },
    eye: { t: 0.07, y: 0.2, r: 0.022 }, gill: 0.16, mouth: { t: 0.08, y0: -0.2, y1: -0.3 }, snout: "bill",
  },
  shark: {
    keys: [[0, 0.008, -0.02, 0.03], [0.03, 0.04, -0.035, 0.065], [0.1, 0.075, -0.06, 0.085], [0.25, 0.105, -0.085, 0.095],
      [0.42, 0.11, -0.09, 0.09], [0.6, 0.085, -0.07, 0.07], [0.8, 0.05, -0.04, 0.04], [1, 0.025, -0.02, 0.018]],
    e: [1, 0.85, 0], tail: "hetero", tailLen: 0.32, tailSpan: 0.22, fork: 0,
    dorsal: [fin(0.36, 0.5, [0.17, 0.13, 0.06, 0.012], 0.65), fin(0.76, 0.81, [0.045, 0.03, 0.01], 0.5)],
    anal: fin(0.78, 0.83, [0.04, 0.025, 0.008], 0.5), adipose: null,
    pect: pec(0.24, 0.26, 2.2, 0.75, 0.05, 0.25), pelv: { t: 0.62, len: 0.08 },
    eye: { t: 0.07, y: 0.25, r: 0.013 }, gill: 0.15, mouth: { t: 0.085, y0: 0, y1: 0 }, snout: "shark",
  },
};

/** Vertex-color marks, painted on the body after the back to belly gradient (t along the body, y as relative height). */
type Mark =
  | { m: "band"; c: number; y: number; w: number; t0: number; t1: number; jag: number; k: number }
  | { m: "bars"; c: number; n: number; t0: number; t1: number; y0: number; y1: number; w: number; k: number; wob?: number }
  | { m: "spots"; c: number; n: number; r: number; t0: number; t1: number; y0: number; y1: number; halo?: number }
  | { m: "patch"; c: number; t: number; y: number; rt: number; ry: number; k: number; rim?: number }
  | { m: "scales"; c: number; n: number; k: number }
  | { m: "mottle"; c: number; c2: number; f: number; k: number; y0: number }
  | { m: "lines"; c: number; ys: readonly number[]; w: number; t0: number; t1: number; k: number; dash?: number }
  | { m: "snout"; c: number; t1: number; y1: number };

interface Look {
  fam: Fam;
  back: number; flank: number; belly: number; fin: number; finEdge: number; iris: number;
  marks: readonly Mark[];
  /** Meters long at 1 lb (the cube law scales it). */
  len1: number;
  monster?: true;
  eyeK?: number; widthK?: number; depthK?: number;
  finSpots?: number; tailTip?: number; dorsalSpot?: { fin: number; c: number };
}

const LOOK_TABLE: Readonly<Record<string, Look>> = {
  "largemouth-bass": {
    fam: "bass", back: 0x3b5626, flank: 0x86964f, belly: 0xe6e2c2, fin: 0x6d7a48, finEdge: 0x4f5a34, iris: 0xc89a3a, len1: 0.3,
    marks: [{ m: "band", c: 0x26341a, y: 0.02, w: 0.2, t0: 0.12, t1: 1.08, jag: 0.12, k: 0.85 }],
  },
  "smallmouth-bass": {
    fam: "bass", back: 0x574426, flank: 0x9b7e4c, belly: 0xe2d6b4, fin: 0x86683e, finEdge: 0x5e4828, iris: 0xc8401c, len1: 0.3,
    marks: [
      { m: "bars", c: 0x4a3618, n: 8, t0: 0.26, t1: 0.96, y0: -0.45, y1: 0.9, w: 0.1, k: 0.75, wob: 0.06 },
      { m: "lines", c: 0x4a3618, ys: [0.35, 0], w: 0.12, t0: 0.08, t1: 0.24, k: 0.7 },
    ],
  },
  "old-moss": {
    fam: "bass", back: 0x2b4519, flank: 0x5f7442, belly: 0xd2ccaa, fin: 0x4f6033, finEdge: 0x34421f, iris: 0xd0a03c, len1: 0.3,
    depthK: 1.08, widthK: 1.1,
    marks: [
      { m: "band", c: 0x223016, y: 0, w: 0.18, t0: 0.12, t1: 1.08, jag: 0.12, k: 0.55 },
      { m: "mottle", c: 0x76973a, c2: 0x1c2c10, f: 14, k: 0.75, y0: 0.25 },
    ],
  },
  "bluegill": {
    fam: "sunfish", back: 0x2c4656, flank: 0x6c8a8e, belly: 0xe8a24c, fin: 0x55687a, finEdge: 0x3e4c5a, iris: 0x8a6a3c, len1: 0.24,
    dorsalSpot: { fin: 1, c: 0x1a1e26 },
    marks: [
      { m: "bars", c: 0x2c3c4c, n: 6, t0: 0.25, t1: 0.92, y0: -0.4, y1: 0.95, w: 0.12, k: 0.55 },
      { m: "patch", c: 0x10161e, t: 0.245, y: 0.22, rt: 0.035, ry: 0.16, k: 1 },
    ],
  },
  "redear-sunfish": {
    fam: "sunfish", back: 0x485a36, flank: 0x9c9a5e, belly: 0xeccf8a, fin: 0x7a7a4c, finEdge: 0x585a36, iris: 0xc09a40, len1: 0.25,
    marks: [
      { m: "spots", c: 0x5a5a36, n: 26, r: 0.02, t0: 0.2, t1: 0.9, y0: -0.4, y1: 0.8 },
      { m: "patch", c: 0x14181a, t: 0.235, y: 0.2, rt: 0.03, ry: 0.15, k: 1, rim: 0xd8401c },
    ],
  },
  "goggle-eye": {
    fam: "sunfish", back: 0x383a22, flank: 0x786e42, belly: 0xc8c096, fin: 0x5e5634, finEdge: 0x3e3a22, iris: 0xd8201a, len1: 0.25,
    eyeK: 1.35,
    marks: [
      { m: "lines", c: 0x2c2a18, ys: [0.55, 0.3, 0.05, -0.2, -0.45], w: 0.11, t0: 0.22, t1: 0.95, k: 0.75, dash: 90 },
      { m: "mottle", c: 0x8a8050, c2: 0x2e2c1a, f: 10, k: 0.4, y0: -0.3 },
    ],
  },
  "black-crappie": {
    fam: "crappie", back: 0x384036, flank: 0xb6baa4, belly: 0xe8eadc, fin: 0x9a9e8a, finEdge: 0x3a4036, iris: 0xc8c8b4, len1: 0.28,
    finSpots: 0x2a3028,
    marks: [{ m: "spots", c: 0x283028, n: 70, r: 0.03, t0: 0.08, t1: 0.98, y0: -0.5, y1: 1 }],
  },
  "channel-catfish": {
    fam: "catfish", back: 0x454c56, flank: 0x8a9099, belly: 0xeeeeea, fin: 0x5a606a, finEdge: 0x3e444c, iris: 0xb29250, len1: 0.36,
    marks: [{ m: "spots", c: 0x2c3036, n: 22, r: 0.016, t0: 0.25, t1: 0.9, y0: -0.2, y1: 0.6 }],
  },
  "florida-gar": {
    fam: "gar", back: 0x353620, flank: 0x777247, belly: 0xd8d0ae, fin: 0x6a6440, finEdge: 0x3e3a22, iris: 0xc8a03c, len1: 0.48,
    finSpots: 0x2a2818,
    marks: [{ m: "spots", c: 0x2a2a18, n: 90, r: 0.018, t0: 0.02, t1: 1, y0: -0.6, y1: 1 }],
  },
  "rainbow-trout": {
    fam: "trout", back: 0x48664f, flank: 0xbec7c0, belly: 0xf2f2ec, fin: 0xa09a8a, finEdge: 0x7a7468, iris: 0xd8d8cc, len1: 0.33,
    finSpots: 0x1c1e1a,
    marks: [
      { m: "band", c: 0xdc6a86, y: -0.02, w: 0.24, t0: 0.05, t1: 1.08, jag: 0.03, k: 0.85 },
      { m: "patch", c: 0xd87a8e, t: 0.13, y: -0.05, rt: 0.06, ry: 0.4, k: 0.75 },
      { m: "spots", c: 0x1c1e1a, n: 60, r: 0.016, t0: 0.08, t1: 1, y0: 0, y1: 1 },
    ],
  },
  "brown-trout": {
    fam: "trout", back: 0x55432a, flank: 0xb48e48, belly: 0xeedaa8, fin: 0x9a7a4a, finEdge: 0x6a5232, iris: 0xd0a040, len1: 0.33,
    finSpots: 0x2a2018,
    marks: [
      { m: "spots", c: 0x1e1812, n: 45, r: 0.02, t0: 0.08, t1: 0.9, y0: 0.05, y1: 0.95 },
      { m: "spots", c: 0xc8341e, n: 22, r: 0.02, t0: 0.15, t1: 0.9, y0: -0.45, y1: 0.15, halo: 0xe8dcc0 },
    ],
  },
  "spring-ghost": {
    fam: "trout", back: 0xbcd0dc, flank: 0xe8f0f4, belly: 0xfafcff, fin: 0xdce8ef, finEdge: 0xc4d6e2, iris: 0xeef4fa, len1: 0.33,
    marks: [
      { m: "band", c: 0xf2d8e2, y: -0.02, w: 0.22, t0: 0.05, t1: 1.08, jag: 0.03, k: 0.7 },
      { m: "spots", c: 0xa8bccc, n: 30, r: 0.014, t0: 0.1, t1: 1, y0: 0.1, y1: 1 },
    ],
  },
  "walleye": {
    fam: "walleye", back: 0x47451f, flank: 0xb8963a, belly: 0xf0ead4, fin: 0x9a8448, finEdge: 0x6a5a2c, iris: 0xdadccc, len1: 0.36,
    eyeK: 1.1, tailTip: 0xf4f4ee, dorsalSpot: { fin: 0, c: 0x1e1c12 },
    marks: [
      { m: "bars", c: 0x3a3818, n: 5, t0: 0.25, t1: 0.95, y0: 0.2, y1: 1.05, w: 0.14, k: 0.6, wob: 0.05 },
      { m: "mottle", c: 0xcca848, c2: 0x5a5226, f: 16, k: 0.35, y0: -0.3 },
    ],
  },
  "red-snapper": {
    fam: "snapper", back: 0xa62a24, flank: 0xd85846, belly: 0xf2c4b4, fin: 0xd04a3a, finEdge: 0x9a2a22, iris: 0xc8201c, len1: 0.3,
    marks: [{ m: "lines", c: 0xb83a30, ys: [0.5, 0.25], w: 0.08, t0: 0.15, t1: 0.9, k: 0.35 }],
  },
  "parrotfish": {
    fam: "parrotfish", back: 0x228474, flank: 0x3eae9c, belly: 0x8ed8c4, fin: 0x34a08e, finEdge: 0xe47ea2, iris: 0xe0c03c, len1: 0.29,
    marks: [
      { m: "scales", c: 0xe47ea2, n: 16, k: 0.6 },
      { m: "lines", c: 0xe8909a, ys: [0.35, -0.25], w: 0.12, t0: 0, t1: 0.16, k: 0.85 },
      { m: "snout", c: 0xd6ece2, t1: 0.035, y1: 1.1 },
    ],
  },
  "grouper": {
    fam: "grouper", back: 0x473b2e, flank: 0x786852, belly: 0xb8ac94, fin: 0x5e5040, finEdge: 0x3a3026, iris: 0xa48040, len1: 0.28,
    marks: [{ m: "mottle", c: 0x9a8a70, c2: 0x2e261c, f: 13, k: 0.8, y0: -0.6 }],
  },
  "goliath-grouper": {
    fam: "grouper", back: 0x38382a, flank: 0x686246, belly: 0xa8a080, fin: 0x4a4836, finEdge: 0x2e2c22, iris: 0x8a7038, len1: 0.28,
    monster: true, widthK: 1.25, depthK: 1.06, eyeK: 0.65, finSpots: 0x22221a,
    marks: [
      { m: "mottle", c: 0x8a8462, c2: 0x26261c, f: 9, k: 0.85, y0: -0.7 },
      { m: "bars", c: 0x2c2c20, n: 5, t0: 0.2, t1: 0.95, y0: -0.3, y1: 1, w: 0.12, k: 0.4, wob: 0.15 },
      { m: "spots", c: 0x22221a, n: 40, r: 0.012, t0: 0, t1: 0.3, y0: -0.6, y1: 1 },
    ],
  },
  "mahi-mahi": {
    fam: "mahi", back: 0x1a6886, flank: 0x46a85e, belly: 0xece47e, fin: 0x1e4c86, finEdge: 0x163a6a, iris: 0x3a3a2e, len1: 0.4,
    marks: [
      { m: "band", c: 0xe0c03a, y: -0.45, w: 0.3, t0: 0.05, t1: 1.08, jag: 0.05, k: 0.55 },
      { m: "spots", c: 0x2a5aa8, n: 40, r: 0.016, t0: 0.08, t1: 0.95, y0: -0.6, y1: 0.7 },
    ],
  },
  "bonefish": {
    fam: "bonefish", back: 0x667680, flank: 0xc6ced6, belly: 0xf4f6f8, fin: 0xaab4bc, finEdge: 0x8a949c, iris: 0xd4dce2, len1: 0.35,
    marks: [{ m: "lines", c: 0x8c98a2, ys: [0.75, 0.55, 0.35, 0.15], w: 0.07, t0: 0.15, t1: 1, k: 0.45 }],
  },
  "tarpon": {
    fam: "tarpon", back: 0x385868, flank: 0xd0d8e0, belly: 0xf4f6f8, fin: 0x8a9aa6, finEdge: 0x5a6a78, iris: 0xd8dce0, len1: 0.38,
    marks: [
      { m: "scales", c: 0x9aa8b6, n: 11, k: 0.65 },
      { m: "snout", c: 0xc8bc94, t1: 0.12, y1: -0.25 },
    ],
  },
  "moon-marlin": {
    fam: "marlin", back: 0x5e80cc, flank: 0xc4d6f0, belly: 0xf4f8ff, fin: 0x5674bc, finEdge: 0x3e58a0, iris: 0x2a3448, len1: 0.48,
    marks: [{ m: "bars", c: 0xa2baf2, n: 12, t0: 0.15, t1: 0.9, y0: -0.35, y1: 0.75, w: 0.1, k: 0.7 }],
  },
  "tiger-shark": {
    fam: "shark", back: 0x5a5f56, flank: 0x7c7f6e, belly: 0xeeeee4, fin: 0x575c53, finEdge: 0x464a42, iris: 0x5a6a48, len1: 0.42,
    monster: true,
    marks: [
      { m: "bars", c: 0x34372e, n: 11, t0: 0.18, t1: 1, y0: -0.15, y1: 1.05, w: 0.1, k: 0.8, wob: 0.12 },
      { m: "spots", c: 0x34372e, n: 30, r: 0.016, t0: 0.02, t1: 0.25, y0: -0.1, y1: 1 },
    ],
  },
  "king-gator": {
    fam: "gator", back: 0x2c3522, flank: 0x4a5232, belly: 0xd8d0a4, fin: 0x2c3522, finEdge: 0x2c3522, iris: 0xc8c040, len1: 0.43,
    monster: true, marks: [],
  },
  "loch-ness": {
    fam: "nessie", back: 0x34502a, flank: 0x56743a, belly: 0xb4b48a, fin: 0x4a6634, finEdge: 0x2e4420, iris: 0xd8a020, len1: 0.5,
    monster: true, marks: [],
  },
};
/** A Map, so ids like "constructor" never reach Object.prototype. */
const LOOKS = new Map<string, Look>(Object.entries(LOOK_TABLE));

/** An unknown id: a gray perch-shaped fish. */
const GENERIC: Look = {
  fam: "bass", back: 0x5a5e64, flank: 0x9a9ea4, belly: 0xd8dadc, fin: 0x7a7e84, finEdge: 0x5a5e64, iris: 0xb8bcc0, len1: 0.3, marks: [],
};

const lookOf = (id: string): Look => LOOKS.get(id) ?? GENERIC;

// ---- marks

interface Q { t: number; yr: number; side: number; ry: number }
type Paint = (c: RGB, q: Q) => RGB;

function compileMark(m: Mark, rnd: Rand): Paint {
  const mc = rgb(m.c);
  switch (m.m) {
    case "band":
      return (c, q) => {
        const ctr = m.y + m.jag * (0.6 * Math.sin(q.t * 31 + 1.3) + 0.4 * Math.sin(q.t * 67 + 0.4));
        const a = (1 - smooth(m.w * 0.5, m.w, Math.abs(q.yr - ctr))) * smooth(m.t0, m.t0 + 0.06, q.t) * (1 - smooth(m.t1 - 0.06, m.t1, q.t));
        return mixC(c, mc, a * m.k);
      };
    case "bars":
      return (c, q) => {
        if (q.t < m.t0 || q.t > m.t1) return c;
        const ph = ((q.t - m.t0) / (m.t1 - m.t0)) * m.n + (m.wob ?? 0) * Math.sin(q.yr * 5 + q.t * 9);
        const a = (1 - smooth(m.w, m.w + 0.14, Math.abs(frac(ph) - 0.5)))
          * smooth(m.y0 - 0.12, m.y0 + 0.12, q.yr) * (1 - smooth(m.y1 - 0.12, m.y1 + 0.12, q.yr));
        return mixC(c, mc, a * m.k);
      };
    case "spots": {
      const list = range(m.n, () => ({
        t: lerp(m.t0, m.t1, rnd()), y: lerp(m.y0, m.y1, rnd()), r: m.r * (0.7 + 0.6 * rnd()), side: rnd() < 0.5 ? -1 : 1,
      }));
      const halo = m.halo === undefined ? null : rgb(m.halo);
      return (c, q) => {
        let a = 0, h = 0;
        for (const s of list) {
          if (s.side !== q.side) continue;
          const d = Math.hypot(q.t - s.t, (q.yr - s.y) * q.ry);
          if (d > s.r * 1.9) continue;
          a = Math.max(a, 1 - smooth(s.r * 0.45, s.r, d));
          if (halo) h = Math.max(h, smooth(s.r * 0.8, s.r * 1.2, d) * (1 - smooth(s.r * 1.3, s.r * 1.9, d)));
        }
        return mixC(halo ? mixC(c, halo, h * 0.8) : c, mc, a);
      };
    }
    case "patch": {
      const rim = m.rim === undefined ? null : rgb(m.rim);
      return (c, q) => {
        const d = Math.hypot((q.t - m.t) / m.rt, (q.yr - m.y) / m.ry);
        const out = mixC(c, mc, (1 - smooth(0.55, 1, d)) * m.k);
        return rim && q.t > m.t ? mixC(out, rim, smooth(0.45, 0.75, d) * (1 - smooth(0.9, 1.2, d))) : out;
      };
    }
    case "scales":
      return (c, q) => {
        if (Math.abs(q.yr) > 0.92) return c;
        const a = q.t * m.n, b = q.yr * q.ry * m.n * 1.7;
        const f1 = frac(a + b), f2 = frac(a - b);
        const line = Math.min(f1, 1 - f1, f2, 1 - f2);
        return mixC(c, mc, (1 - smooth(0.04, 0.17, line)) * m.k);
      };
    case "mottle": {
      const c2 = rgb(m.c2), sd = rnd() * 6.28;
      return (c, q) => {
        const f = m.f;
        const v = Math.sin(q.t * f * 1.7 + q.yr * 5.3 + sd) * Math.sin(q.t * f * 0.93 - q.yr * 7.1 + sd * 2)
          + 0.5 * Math.sin(q.t * f * 3.1 + q.yr * 11 + q.side * 1.7 + sd);
        const w = smooth(m.y0 - 0.2, m.y0 + 0.2, q.yr) * m.k;
        return mixC(mixC(c, mc, smooth(0.25, 0.8, v) * w), c2, smooth(0.3, 0.85, -v) * w);
      };
    }
    case "lines":
      return (c, q) => {
        if (q.t < m.t0 || q.t > m.t1) return c;
        let a = 0;
        for (const y of m.ys) a = Math.max(a, 1 - smooth(m.w * 0.5, m.w, Math.abs(q.yr - y)));
        if (m.dash) a *= smooth(-0.2, 0.5, Math.sin(q.t * m.dash));
        return mixC(c, mc, a * m.k);
      };
    case "snout":
      return (c, q) => (q.yr < m.y1 ? mixC(c, mc, 1 - smooth(m.t1 * 0.7, m.t1, q.t)) : c);
  }
}

// ---- resolution

interface Res { S: number; R: number; finK: number; rows: number; tail: number; eye: number; tube: number; teeth: number; low: boolean }

/** Ring segments S and body rings R; q < 1 coarsens a build that came out over budget. */
function makeRes(low: boolean, monster: boolean, q: number): Res {
  const m = monster ? 1.5 : 1;
  if (low) return { S: even(10 * m * q, 6), R: Math.max(8, Math.round(18 * m * q)), finK: 0.5, rows: 1, tail: 6, eye: 6, tube: 3, teeth: 0.5, low: true };
  const fine = q > 0.75;
  return {
    S: even(24 * m * q, 8), R: Math.max(12, Math.round(40 * m * q)), finK: fine ? 1 : 0.7, rows: fine ? 2 : 1,
    tail: fine ? 12 : 8, eye: fine ? 10 : 8, tube: 4, teeth: 1, low: false,
  };
}

// ---- fins

interface FinPaint { base: RGB; edge: RGB; spots: RGB | null; endSpot: RGB | null; tip: RGB | null }

/** Linear sample of evenly spaced values at u (0..1). */
function sample(a: readonly number[], u: number): number {
  if (a.length < 2) return a[0] ?? 0;
  const x = clamp(u, 0, 1) * (a.length - 1), i = Math.min(a.length - 2, Math.floor(x));
  return lerp(a[i]!, a[i + 1]!, x - i);
}

function finRows(rows: number): { P: V3[][]; C: RGB[][] } {
  return { P: range(rows + 1, () => []), C: range(rows + 1, () => []) };
}

/** A dorsal (dir 1) or anal (dir -1) fin on the midline. */
function medianFin(o: Acc, ringAt: (t: number) => Ring, f: FinM, dir: 1 | -1, r: Res, fp: FinPaint, rnd: Rand, thick = 0.004): void {
  const spines = f.spines ? Math.max(3, Math.round(f.spines * r.finK)) : 0;
  const n = spines ? spines * 2 : clamp(Math.round((f.t1 - f.t0) * 45 * r.finK), 2, 20);
  const { P, C } = finRows(r.rows);
  for (let i = 0; i <= n; i++) {
    const u = i / n, ring = ringAt(lerp(f.t0, f.t1, u));
    const base: V3 = [0, ring.c[1] + dir * ring.ry * 0.88, ring.c[2]];
    const h = sample(f.h, u) * (spines && i % 2 === 1 ? 1 - (f.notch ?? 0.3) : 1);
    const edge: V3 = [0, base[1] + dir * h, base[2] - h * f.sweep - (i === n ? f.trail ?? 0 : 0)];
    for (let k = 0; k <= r.rows; k++) {
      const w = k / r.rows;
      P[k]!.push(lerp3(base, edge, w));
      let c = mixC(fp.base, fp.edge, w);
      if (w > 0 && i % 2 === (spines ? 0 : 1)) c = shade(c, 0.82);
      if (fp.endSpot && u > 0.72 && w < 0.9) c = mixC(c, fp.endSpot, 0.85);
      if (fp.spots && w > 0 && rnd() < 0.32) c = mixC(c, fp.spots, 0.8);
      C[k]!.push(c);
    }
  }
  membrane(o, P, C, thick);
}

/** The tail, fanned from the peduncle; its outline by family. */
function tailFin(o: Acc, F: Family, ring1: Ring, r: Res, fp: FinPaint, rnd: Rand): void {
  const n = r.tail, { P, C } = finRows(r.rows);
  const zb = ring1.c[2] + 0.02, yc = ring1.c[1], len = F.tailLen, span = F.tailSpan;
  for (let i = 0; i <= n; i++) {
    const s = -1 + (2 * i) / n, a = Math.abs(s);
    let L = len, ye = yc + span * s;
    if (F.tail === "forked") L = len * (F.fork + (1 - F.fork) * Math.pow(a, 1.3));
    else if (F.tail === "lunate") L = len * (F.fork + (1 - F.fork) * Math.pow(a, 0.7));
    else if (F.tail === "rounded") L = len * (0.5 + 0.5 * Math.sqrt(Math.max(0, 1 - s * s * 0.85)));
    else if (s >= 0) L = len * (0.3 + 0.9 * s);
    else { L = len * (0.3 + 0.4 * a); ye = yc - span * 0.45 * a; }
    const base: V3 = [0, yc + ring1.ry * 0.85 * s, zb], edge: V3 = [0, ye, ring1.c[2] - L];
    for (let k = 0; k <= r.rows; k++) {
      const w = k / r.rows;
      P[k]!.push(lerp3(base, edge, w));
      let c = mixC(fp.base, fp.edge, w);
      if (w > 0 && i % 2 === 1) c = shade(c, 0.85);
      if (fp.tip && s < -0.55 && w >= 0.5) c = mixC(c, fp.tip, 0.9);
      if (fp.spots && w > 0 && rnd() < 0.32) c = mixC(c, fp.spots, 0.8);
      C[k]!.push(c);
    }
  }
  membrane(o, P, C, 0.004);
}

/** The pectoral and pelvic pairs. */
function pairedFins(o: Acc, ringAt: (t: number) => Ring, F: Family, r: Res, fp: FinPaint): void {
  const pc = F.pect, pv = F.pelv;
  const ray = (c: RGB, i: number, w: number): RGB => (w > 0 && i % 2 === 1 ? shade(c, 0.85) : c);
  for (const side of SIDES) {
    const n = r.low ? 3 : 6, { P, C } = finRows(r.rows);
    const A = surfAt(ringAt, pc.t, side * (pc.th - 0.2)), B = surfAt(ringAt, pc.t + pc.base, side * (pc.th + 0.2));
    const nm = unit(add(A.n, B.n));
    for (let i = 0; i <= n; i++) {
      const u = i / n, base = madd(lerp3(A.p, B.p, u), nm, -0.002);
      const L = pc.len * (0.62 + 0.38 * Math.sin(Math.PI * u));
      const edge = madd(base, unit([side * pc.out, 0.22 - 0.5 * u - pc.down, -1]), L);
      for (let k = 0; k <= r.rows; k++) {
        const w = k / r.rows;
        P[k]!.push(madd(lerp3(base, edge, w), X, side * 0.12 * L * Math.sin(Math.PI * w)));
        C[k]!.push(ray(mixC(fp.base, fp.edge, w), i, w));
      }
    }
    membrane(o, P, C, 0.004);
    if (!pv) continue;
    const m = r.low ? 2 : 4, fr = finRows(r.rows);
    const A2 = surfAt(ringAt, pv.t, side * (Math.PI - 0.45)), B2 = surfAt(ringAt, pv.t + 0.05, side * (Math.PI - 0.35));
    const n2 = unit(add(A2.n, B2.n));
    for (let i = 0; i <= m; i++) {
      const u = i / m, base = madd(lerp3(A2.p, B2.p, u), n2, -0.002);
      const edge = madd(base, unit([side * 0.3, -0.75, -0.6]), pv.len * (1 - 0.6 * u));
      for (let k = 0; k <= r.rows; k++) {
        const w = k / r.rows;
        fr.P[k]!.push(lerp3(base, edge, w));
        fr.C[k]!.push(ray(mixC(fp.base, fp.edge, w), i, w));
      }
    }
    membrane(o, fr.P, fr.C, 0.004);
  }
}

// ---- builders

const DARK_LINE = rgb(0x161616);
const MOUTH = rgb(0x2a1c1c);
const TOOTH = rgb(0xefe7ca);

function buildFish(o: Acc, L: Look, F: Family, r: Res, rnd: Rand): void {
  const wk = L.widthK ?? 1, dk = L.depthK ?? 1;
  const ringAt = (t: number): Ring => keyRing(F.keys, t, Z0 - t, F.e, wk, dk);
  const back = rgb(L.back), flank = rgb(L.flank), belly = rgb(L.belly);
  const marks = L.marks.map((m) => compileMark(m, rnd));
  const skin = (t: number, yr: number, side: number, ry: number): RGB => {
    let c = counter(back, flank, belly, yr);
    const q: Q = { t, yr, side, ry };
    for (const m of marks) c = m(c, q);
    return c;
  };

  // the body, its rings denser toward the head
  const ts = range(r.R, (i) => Math.pow(i / (r.R - 1), 1.12));
  const rings = ts.map(ringAt);
  loft(o, rings, r.S, (i, yr, side) => skin(ts[i]!, yr, side, rings[i]!.ry), { dir: [0, 0, 1], push: 0.008 }, { dir: [0, 0, -1], push: 0 });

  // fins
  const finBase = rgb(L.fin), finEdge = rgb(L.finEdge), finSpots = L.finSpots === undefined ? null : rgb(L.finSpots);
  const fp = (spots: boolean, endSpot: RGB | null = null, tip: RGB | null = null): FinPaint =>
    ({ base: finBase, edge: finEdge, spots: spots ? finSpots : null, endSpot, tip });
  const ds = L.dorsalSpot;
  F.dorsal.forEach((f, i) => medianFin(o, ringAt, f, 1, r, fp(true, ds && ds.fin === i ? rgb(ds.c) : null), rnd));
  if (F.anal) medianFin(o, ringAt, F.anal, -1, r, fp(true), rnd);
  if (F.adipose) medianFin(o, ringAt, F.adipose, 1, r, fp(true), rnd, 0.009);
  pairedFins(o, ringAt, F, r, fp(false));
  tailFin(o, F, ringAt(1), r, fp(true, null, L.tailTip === undefined ? null : rgb(L.tailTip)), rnd);

  // eyes
  const eyeTh = thetaFor(ringAt(F.eye.t), F.eye.y), iris = rgb(L.iris);
  for (const side of SIDES) {
    const f = surfAt(ringAt, F.eye.t, side * eyeTh);
    eye(o, f.p, f.n, F.eye.r * (L.eyeK ?? 1), iris, PUPIL, r.eye, r.low, false);
  }

  // the gill cover line (a shark's five slits), then the mouth
  const line = mixC(back, DARK_LINE, 0.55);
  const at = (t: number, yr: number, side: number): { p: V3; n: V3 } => surfAt(ringAt, t, side * thetaFor(ringAt(t), yr));
  if (F.snout === "shark") {
    for (let g = 0; g < 5; g++) {
      for (const side of SIDES) strip(o, [0.35, 0, -0.45].map((y) => at(F.gill + g * 0.022 + 0.006 * y, y, side)), 0.0045, line, 0.0008);
    }
    const nm = r.low ? 4 : 8;
    strip(o, range(nm + 1, (k) => {
      const ph = -0.9 + (1.8 * k) / nm;
      return surfAt(ringAt, F.mouth.t + 0.035 * ph * ph, Math.PI + ph);
    }), 0.007, MOUTH, 0.001);
  } else {
    const ng = r.low ? 4 : 9, nm = r.low ? 2 : 5;
    for (const side of SIDES) {
      strip(o, range(ng + 1, (k) => {
        const yr = 0.82 - (1.64 * k) / ng;
        return at(F.gill + 0.03 * (1 - yr * yr), yr, side);
      }), 0.005, line, 0.001);
      strip(o, range(nm + 1, (k) => {
        const u = k / nm;
        return at(lerp(0.006, F.mouth.t, u), lerp(F.mouth.y0, F.mouth.y1, u), side);
      }), 0.0055, MOUTH, 0.001);
    }
  }

  // snouts
  if (F.snout === "gar") {
    const nT = Math.max(3, Math.round(8 * r.teeth));
    for (const side of SIDES) {
      for (let i = 0; i < nT; i++) {
        const t = lerp(0.03, 0.17, (i + 0.5) / nT);
        const f = at(t, lerp(F.mouth.y0, F.mouth.y1, t / F.mouth.t), side);
        spike(o, madd(f.p, f.n, -0.001), add(mul(f.n, 0.5), [0, i % 2 ? -1 : 1, 0]), 0.0022, 0.009, TOOTH);
      }
    }
  } else if (F.snout === "barbels") {
    const bc = rgb(0x2e3238), tipC = rgb(0x6a6e74);
    // t, yr, direction (x mirrored), length, radius: maxillary, nasal, outer chin, inner chin
    const all: readonly (readonly [number, number, V3, number, number])[] = [
      [0.03, -0.2, [0.85, 0, -0.5], 0.3, 0.0065],
      [0.035, 0.45, [0.35, 0.75, 0.25], 0.055, 0.0035],
      [0.05, -0.85, [0.35, -0.75, -0.35], 0.09, 0.0032],
      [0.055, -0.97, [0.12, -0.8, -0.3], 0.07, 0.003],
    ];
    const list = r.low ? [all[0]!, all[2]!] : all;
    const nb = r.low ? 3 : 5;
    for (const [t, yr, d, len, rad] of list) {
      for (const side of SIDES) {
        const f = at(t, yr, side), dir = unit([side * d[0], d[1], d[2]]);
        const path = range(nb, (k) => {
          const u = k / (nb - 1);
          return add(madd(f.p, dir, len * u), [0, -len * 0.35 * u * u, 0]);
        });
        tube(o, path, range(nb, (k) => rad * (1 - (0.75 * k) / (nb - 1))), r.low ? 3 : 4, (i) => mixC(bc, tipC, i / (nb - 1)));
      }
    }
  } else if (F.snout === "bill") {
    const r0 = ringAt(0), yb = r0.c[1] + r0.ry * 0.25, nb = r.low ? 4 : 9, bill = 0.34;
    const path = range(nb, (k): V3 => [0, yb + (0.006 * k) / (nb - 1), Z0 - 0.05 + ((bill + 0.05) * k) / (nb - 1)]);
    const rad = range(nb, (k) => 0.0022 + 0.014 * Math.pow(1 - k / (nb - 1), 0.9));
    const top = shade(back, 0.8);
    tube(o, path, rad, r.low ? 5 : 8, (_i, yr) => mixC(top, flank, smooth(0.4, -0.6, yr)), 0.8);
  }
}

// The gator (gator local: +z forward, y 0 its axis, the feet near y -0.08).
// Body stations: t 0 (z 0.40, inside the head) to t 1 (the tail tip, z -0.50).
const GATOR_BODY: readonly Key[] = [
  [0, 0.034, -0.03, 0.048], [0.07, 0.04, -0.04, 0.056], [0.17, 0.05, -0.052, 0.075], [0.3, 0.056, -0.056, 0.088],
  [0.42, 0.054, -0.052, 0.082], [0.5, 0.048, -0.045, 0.062], [0.58, 0.044, -0.036, 0.044], [0.74, 0.034, -0.022, 0.028],
  [0.88, 0.022, -0.012, 0.014], [1, 0.01, -0.004, 0.003],
];
// The skull and upper jaw: z 0.30 + 0.225 t, the skull bump behind the eyes, the broad U snout.
const GATOR_HEAD: readonly Key[] = [
  [0, 0.036, -0.012, 0.046], [0.22, 0.042, -0.008, 0.05], [0.38, 0.034, -0.006, 0.044], [0.6, 0.022, -0.004, 0.036],
  [0.85, 0.018, -0.003, 0.031], [0.96, 0.016, -0.002, 0.026], [1, 0.01, 0, 0.016],
];
// The lower jaw before it opens: z 0.31 + 0.205 t, hung 0.012 under the axis.
const GATOR_JAW: readonly Key[] = [
  [0, 0.006, -0.03, 0.045], [0.25, 0.004, -0.024, 0.045], [0.6, 0.002, -0.016, 0.036], [0.9, 0.002, -0.012, 0.029], [1, 0, -0.006, 0.02],
];

function buildGator(o: Acc, L: Look, r: Res, rnd: Rand): void {
  const back = rgb(L.back), flank = rgb(L.flank), belly = rgb(L.belly), iris = rgb(L.iris);
  const band = rgb(0x59603a), scuteC = rgb(0x20271a), mouth = rgb(0xc4867a), palate = rgb(0xdcae9c), claw = rgb(0x2b2a1f);
  const skin = (yr: number): RGB => counter(back, flank, belly, yr);
  const mot = compileMark({ m: "mottle", c: 0x5a6238, c2: 0x1a2012, f: 22, k: 0.45, y0: -0.4 }, rnd);

  // body and tail, with faint lighter crossbands on the tail
  const bodyAt = (t: number): Ring => keyRing(GATOR_BODY, t, 0.4 - 0.9 * t, [0.85, 0.6, 0]);
  const ts = range(r.R, (i) => i / (r.R - 1)), rings = ts.map(bodyAt);
  loft(o, rings, r.S, (i, yr, side) => {
    const t = ts[i]!;
    let c = mot(skin(yr), { t, yr, side, ry: rings[i]!.ry });
    if (t > 0.56) {
      const f = frac(((t - 0.56) / 0.44) * 7);
      c = mixC(c, band, (1 - smooth(0.12, 0.26, Math.abs(f - 0.5))) * smooth(-0.3, 0.3, yr) * 0.6);
    }
    return c;
  }, { dir: [0, 0, 1], push: 0.012 }, { dir: [0, 0, -1], push: 0.004 });

  // the head and the open lower jaw
  const HS = even(r.S * 0.8, 8), HR = Math.max(5, Math.round(r.R * 0.24));
  const headAt = (t: number): Ring => keyRing(GATOR_HEAD, t, 0.3 + 0.225 * t, [0.8, 0.5, 0]);
  const hr = range(HR, (i) => headAt(i / (HR - 1)));
  loft(o, hr, HS, (i, yr) => (yr < -0.45 && hr[i]!.c[2] > 0.335 ? palate : skin(clamp(yr * 0.8 + 0.25, -1, 1))), { dir: [0, 0, 1], push: 0.006 }, null);
  const hy = -0.014, hz = 0.33, ca = Math.cos(0.45), sa = Math.sin(0.45);
  const open = (p: V3): V3 => {
    const dy = p[1] - hy, dz = p[2] - hz;
    return [p[0], hy + dy * ca - dz * sa, hz + dy * sa + dz * ca];
  };
  const jawAt = (t: number): Ring => keyRing(GATOR_JAW, t, 0.31 + 0.205 * t, [0.6, 0.7, 0], 1, 1, -0.012);
  const jr = range(HR, (i) => jawAt(i / (HR - 1)));
  loft(o, jr, HS, (_i, yr) => (yr > 0.35 ? mouth : skin(yr * 0.8 - 0.3)), { dir: [0, 0, 1], push: 0.005 }, null, open);

  // teeth along both jaws
  const nT = Math.max(4, Math.round(10 * r.teeth));
  for (const side of SIDES) {
    for (let i = 0; i < nT; i++) {
      const u = i / (nT - 1);
      spike(o, ringPt(headAt(lerp(0.3, 0.95, u)), side * 2.25), [side * 0.15, -1, 0.05], 0.0035, i % 3 === 0 ? 0.014 : 0.009, TOOTH);
      spike(o, ringPt(jawAt(lerp(0.25, 0.92, u)), side * 0.85), [side * 0.15, 1, 0], 0.003, i % 3 === 1 ? 0.012 : 0.008, TOOTH, open);
    }
  }

  // slit-pupil eyes on the skull bumps, nostrils on the snout
  for (const side of SIDES) {
    const f = surfAt(headAt, 0.23, side * 0.55);
    eye(o, f.p, unit(add(f.n, [0, 0.4, 0.15])), 0.011, iris, PUPIL, r.eye, r.low, true);
    const nf = surfAt(headAt, 0.93, side * 0.4);
    eye(o, nf.p, nf.n, 0.005, rgb(0x2a3020), rgb(0x10120c), 6, true, false);
  }

  // armor: rows of scutes on the back, a double crest down the tail that merges into one
  const rowsX = r.low ? [-0.03, -0.01, 0.01, 0.03] : [-0.044, -0.027, -0.01, 0.01, 0.027, 0.044];
  const nS = r.low ? 6 : 13;
  for (let i = 0; i < nS; i++) {
    const ring = bodyAt(lerp(0.06, 0.55, i / (nS - 1)));
    for (const x of rowsX) {
      if (Math.abs(x) > ring.rx * 0.85) continue;
      const p = ringPt(ring, Math.asin(clamp(spow(x / ring.rx, 1 / ring.eTop), -1, 1)));
      scute(o, add(p, [0, -0.001, 0]), 0.0055, 0.009, Math.abs(x) < 0.02 ? 0.009 : 0.006, scuteC);
    }
  }
  const nC = r.low ? 8 : 16;
  for (let i = 0; i < nC; i++) {
    const u = i / (nC - 1), ring = bodyAt(lerp(0.58, 0.97, u)), top = ringPt(ring, 0), h = lerp(0.016, 0.006, u);
    if (u < 0.55) {
      for (const s of SIDES) scute(o, [s * Math.min(0.011, ring.rx * 0.5), top[1] - 0.002, top[2]], 0.004, 0.009, h, scuteC);
    } else scute(o, [0, top[1] - 0.001, top[2]], 0.004, 0.009, h, scuteC);
  }

  // four sprawled legs, flat feet, clawed toes
  const legs: readonly { hip: V3; knee: V3; foot: V3; r: readonly [number, number, number]; toes: number }[] = [
    { hip: [0.045, -0.02, 0.27], knee: [0.1, -0.032, 0.285], foot: [0.115, -0.074, 0.3], r: [0.02, 0.014, 0.01], toes: 5 },
    { hip: [0.05, -0.02, -0.03], knee: [0.11, -0.03, -0.05], foot: [0.125, -0.074, -0.03], r: [0.026, 0.018, 0.012], toes: 4 },
  ];
  const limb = (_i: number, yr: number): RGB => skin(yr * 0.7);
  for (const leg of legs) {
    for (const side of SIDES) {
      const m = (p: V3): V3 => [p[0] * side, p[1], p[2]];
      const path = [leg.hip, lerp3(leg.hip, leg.knee, 0.5), leg.knee, lerp3(leg.knee, leg.foot, 0.5), leg.foot].map(m);
      const [r0, r1, r2] = leg.r;
      tube(o, path, [r0, lerp(r0, r1, 0.5), r1, lerp(r1, r2, 0.5), r2], r.tube + 2, limb);
      const f0 = m([leg.foot[0], -0.078, leg.foot[2] - 0.012]), f1 = m([leg.foot[0] + 0.006, -0.08, leg.foot[2] + 0.02]);
      tube(o, [f0, lerp3(f0, f1, 0.5), f1], [0.012, 0.016, 0.014], r.tube + 2, limb, 0.4);
      const nToe = r.low ? 3 : leg.toes;
      for (let k = 0; k < nToe; k++) {
        const u = k / (nToe - 1), a = lerp(-0.5, 0.8, u);
        const d = unit([side * Math.sin(a), -0.15, Math.cos(a)]);
        const b = madd(f1, X, side * (u - 0.5) * 0.02);
        tube(o, [b, madd(b, d, 0.016), add(madd(b, d, 0.028), [0, -0.003, 0])], [0.004, 0.003, 0.0012], 3, (i) => (i === 2 ? claw : skin(0)));
      }
    }
  }
}

// The plesiosaur's center line (tail tip to snout): y, z, half width, half height.
const NESSIE: readonly (readonly [number, number, number, number])[] = [
  [-0.035, -0.5, 0.004, 0.004], [-0.025, -0.42, 0.016, 0.014], [-0.01, -0.32, 0.038, 0.032], [0.01, -0.2, 0.08, 0.062],
  [0.025, -0.08, 0.11, 0.08], [0.03, 0.04, 0.108, 0.078], [0.04, 0.13, 0.075, 0.062], [0.07, 0.2, 0.046, 0.045],
  [0.13, 0.25, 0.036, 0.036], [0.2, 0.285, 0.031, 0.031], [0.27, 0.32, 0.028, 0.028], [0.325, 0.365, 0.026, 0.025],
  [0.355, 0.41, 0.025, 0.024], [0.365, 0.445, 0.029, 0.025], [0.364, 0.475, 0.024, 0.02], [0.36, 0.5, 0.013, 0.011],
];

function catmull(a: number, b: number, c: number, d: number, u: number): number {
  const u2 = u * u, u3 = u2 * u;
  return 0.5 * (2 * b + (c - a) * u + (2 * a - 5 * b + 4 * c - d) * u2 + (3 * b - a - 3 * c + d) * u3);
}

function pathAt(P: readonly (readonly number[])[], s: number, k: number): number {
  const n = P.length, i = Math.min(n - 2, Math.floor(s)), u = s - i;
  const g = (j: number): number => P[clamp(j, 0, n - 1)]![k]!;
  return catmull(g(i - 1), g(i), g(i + 1), g(i + 2), u);
}

/** A paddle flipper: span rows out from the root, the chord narrowing to a rounded tip. */
function flipper(o: Acc, root: V3, side: number, len: number, chord: number, sweep: number, drop: number, r: Res, c0: RGB, c1: RGB): void {
  const ns = r.low ? 3 : 6, nc = r.low ? 2 : 5;
  const P: V3[][] = [], C: RGB[][] = [];
  for (let a = 0; a <= ns; a++) {
    const v = a / ns;
    const ctr: V3 = [root[0] + side * len * v, root[1] - drop * v * v, root[2] - sweep * v * v];
    const ch = chord * (1 - 0.82 * Math.pow(v, 1.7)) + 0.004;
    P.push(range(nc + 1, (b): V3 => [ctr[0], ctr[1], ctr[2] + (b / nc - 0.4) * ch]));
    C.push(range(nc + 1, () => mixC(c0, c1, v * 0.8)));
  }
  membrane(o, P, C, 0.01);
}

function buildNessie(o: Acc, L: Look, r: Res, rnd: Rand): void {
  const back = rgb(L.back), flank = rgb(L.flank), belly = rgb(L.belly), iris = rgb(L.iris);
  const mot = compileMark({ m: "mottle", c: 0x78964a, c2: 0x22331a, f: 16, k: 0.6, y0: -0.2 }, rnd);
  const R = Math.round(r.R * 1.3), n = NESSIE.length;
  const cs = range(R, (i): V3 => {
    const s = ((n - 1) * i) / (R - 1);
    return [0, pathAt(NESSIE, s, 0), pathAt(NESSIE, s, 1)];
  });
  const rings: Ring[] = cs.map((c, i) => {
    const s = ((n - 1) * i) / (R - 1);
    const T = unit(sub(cs[Math.min(R - 1, i + 1)]!, cs[Math.max(0, i - 1)]!), [0, 0, 1]);
    const hu = (c[2] + 0.22) / 0.34;
    const hump = hu > 0 && hu < 1 ? 0.032 * Math.pow(Math.abs(Math.sin(3 * Math.PI * hu)), 1.5) : 0;
    return {
      c, u: X, v: unit(cross(T, X)), rx: Math.max(0.003, pathAt(NESSIE, s, 2)), ry: Math.max(0.003, pathAt(NESSIE, s, 3)),
      eTop: 1, eBot: 0.9, lowW: 0, hump,
    };
  });
  const tailDir = unit(sub(cs[0]!, cs[1]!)), noseDir = unit(sub(cs[R - 1]!, cs[R - 2]!));
  loft(o, rings, r.S, (i, yr, side) => mot(counter(back, flank, belly, yr), { t: i / (R - 1), yr, side, ry: rings[i]!.ry }),
    { dir: tailDir, push: 0.003 }, { dir: noseDir, push: 0.006 });

  // the small head: eyes and a mouth line
  let hi = R - 1;
  for (let i = 0; i < R; i++) if (Math.abs(cs[i]![2] - 0.462) < Math.abs(cs[hi]![2] - 0.462)) hi = i;
  const head = rings[hi]!;
  const mouthRings = rings.filter((g) => g.c[2] > 0.452 && g.c[2] < 0.506);
  for (const side of SIDES) {
    const p = ringPt(head, side * 1.0);
    eye(o, p, unit(sub(p, head.c)), 0.0075, iris, PUPIL, r.eye, r.low, false);
    if (mouthRings.length >= 2) {
      strip(o, mouthRings.map((g) => {
        const q = ringPt(g, side * thetaFor(g, -0.3));
        return { p: q, n: unit(sub(q, g.c)) };
      }), 0.0032, MOUTH, 0.0006);
    }
  }

  // four flippers
  const fc = mixC(flank, back, 0.4), fe = shade(back, 0.8);
  for (const side of SIDES) {
    flipper(o, [side * 0.055, -0.015, 0.07], side, 0.2, 0.075, 0.09, 0.05, r, fc, fe);
    flipper(o, [side * 0.05, -0.005, -0.16], side, 0.16, 0.065, 0.08, 0.04, r, fc, fe);
  }
}

function build(look: Look, r: Res, seed: number): Acc {
  const o: Acc = { p: [], n: [], c: [] };
  const rnd = stream(seed);
  if (look.fam === "gator") buildGator(o, look, r, rnd);
  else if (look.fam === "nessie") buildNessie(o, look, r, rnd);
  else buildFish(o, look, FAMILIES[look.fam], r, rnd);
  return o;
}

/** Scale to length 1.0 along z, center on the bounding box, pack into a BufferGeometry. */
function finish(o: Acc): THREE.BufferGeometry {
  const p = o.p;
  let x0 = Infinity, y0 = Infinity, z0 = Infinity, x1 = -Infinity, y1 = -Infinity, z1 = -Infinity;
  for (let i = 0; i < p.length; i += 3) {
    const x = p[i]!, y = p[i + 1]!, z = p[i + 2]!;
    if (x < x0) x0 = x;
    if (x > x1) x1 = x;
    if (y < y0) y0 = y;
    if (y > y1) y1 = y;
    if (z < z0) z0 = z;
    if (z > z1) z1 = z;
  }
  const k = 1 / Math.max(1e-6, z1 - z0), cx = (x0 + x1) / 2, cy = (y0 + y1) / 2, cz = (z0 + z1) / 2;
  const pos = new Float32Array(p.length);
  for (let i = 0; i < p.length; i += 3) {
    pos[i] = (p[i]! - cx) * k;
    pos[i + 1] = (p[i + 1]! - cy) * k;
    pos[i + 2] = (p[i + 2]! - cz) * k;
  }
  const col = new Float32Array(o.c.length);
  for (let i = 0; i < o.c.length; i++) col[i] = clamp(o.c[i]!, 0, 1);
  const g = new THREE.BufferGeometry();
  g.setAttribute("position", new THREE.BufferAttribute(pos, 3));
  g.setAttribute("normal", new THREE.BufferAttribute(new Float32Array(o.n), 3));
  g.setAttribute("color", new THREE.BufferAttribute(col, 3));
  g.computeBoundingSphere();
  return g;
}

/** The species' mesh at a tier (see the header). Never throws: an unknown id is a gray perch. */
export function fishGeometry(speciesId: string, tier: PerfTier): THREE.BufferGeometry {
  const look = lookOf(speciesId);
  const low = tier === "minimal";
  const budget = FISH_TRI_BUDGET[low ? "minimal" : "full"] * (look.monster ? MONSTER_K : 1);
  const qs = tier === "reduced" ? [0.8, 0.65, 0.5, 0.4, 0.3] : [1, 0.85, 0.7, 0.55, 0.42, 0.3];
  const seed = fnv(speciesId);
  let o = build(look, makeRes(low, look.monster === true, qs[0]!), seed);
  for (let i = 1; i < qs.length && o.p.length / 9 > budget; i++) o = build(look, makeRes(low, look.monster === true, qs[i]!), seed);
  return finish(o);
}

/** The fish's length in meters at `lb` pounds (the cube law from its length at 1 lb). Finite for any input. */
export function fishLengthM(speciesId: string, lb: number): number {
  const w = Number.isFinite(lb) ? clamp(lb, 0.05, 10000) : 1;
  return lookOf(speciesId).len1 * Math.cbrt(w);
}
