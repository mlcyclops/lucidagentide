// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_spit.ts - P-WORLDS.KG16 (ADR-0721): the spit roast over the fire pit. Two forked green-wood
// uprights stand just outside the stone ring (a few of the pit's stones piled at their feet), each with two notches and
// whittled pegs the spit rod rests on: the low rest at y 1.14, the raised one at 1.34 (above the flames' glare). The
// iron rod turns with a crank on its +x end, and whatever is on it turns with it.
//
// The food: a kept fish is the detailed fish (kgw_fish_meshes.fishGeometry) sized by fishLengthM, head toward -x,
// belly down, skewered through its middle; game is a dressed roast built here from the weight (the cube root, as an
// animal's length grows): a trussed whole bird (turkey, jungle fowl) breast up with its drumsticks tied, a deer haunch
// with its fat cap, shank and tied rings, a boar rack roast with frenched rib bones and a scored fat cap, a small whole
// rabbit stretched along the rod. No heads, no gore. Everything lies in the food's own frame: the rod is its x axis.
//
// Browning is in the food's material (the kit's toon material, its ink hull kept): the fragment reads the
// COOK_SECTORS doses of SpitView.sectors about the rod's axis (sector k centered at k * 2 pi / COOK_SECTORS from the
// food's +Y toward +Z, interpolated between neighbors), and mixes the raw colors (the species' own, or pink and pale
// for game) to golden brown, deep brown and patchy char; a crisp toon highlight glistens with the sizzle, and the
// faces turned to the coals take their glow. The rod group turns by `angle` about +x (right handed), so a food-frame
// point at angle phi sits at phi + angle in the pit's frame: the sector facing the coals is the one at pi - angle.
//
// Effects (all in one or two draws each, nothing allocated per frame): fat drips (a pooled Points cloud) fall from
// the food into the coals with a small flash; steam and thin smoke rise off the food (GPU-looped puffs, greying as
// it chars); a few sparks; a flare-up is flame tongues licking up the food (kgw_firepit's flame approach).
//
// Built in the fire pit's local frame (the pit's center at the origin, ground at y 0); the scene adds the group to
// the pit's. Budget: rig, food and effects <= SPIT_TRI_BUDGET (ink hulls not counted: they redraw the same geometry).

import * as THREE from "three";
import { mergeVertices } from "three/examples/jsm/utils/BufferGeometryUtils.js";
import { COOK_SECTORS, type GameSpecies, type LarderItem, type SpitView } from "./kgw_camp_types.ts";
import { fishGeometry, fishLengthM } from "./kgw_fish_meshes.ts";
import type { KgwCabinStyle, KgwPart } from "./kgw_parts.ts";
import type { PerfTier } from "./perf_tier.ts";
import type { WorldKit } from "./viz_world_api.ts";

export interface KgwSpitOptions { tier: PerfTier; style: KgwCabinStyle }

export interface KgwSpitProbe {
  /** The id of the food on the spit, else null. */
  food: string | null;
  /** The rod's turn (rad), as last set. */
  angle: number;
  /** 0..1 how dark the worst sector has gone (0 under a dose of 1.3, 1 at 1.9 and up). */
  char: number;
  /** Fat drips falling now. */
  drips: number;
}

export interface KgwSpit extends KgwPart {
  /** Draw this frame's state (null: an empty, still spit). Allocation free unless the food's id changes. */
  set(v: SpitView | null): void;
  /** The food on the spit (its geometry in the food's frame: the rod along x), else null. */
  foodMesh(): THREE.Object3D | null;
  /** Take the food off: its browning stays as it was, its glow and sizzle stop, and it leaves the rig (identity
   *  transform, parentless). The caller owns it from then on and frees it with `userData.dispose()`. The spit stays
   *  empty while set() keeps naming the same food. */
  detachFood(): THREE.Object3D | null;
  probe(): KgwSpitProbe;
}

/** Triangles for the rig, the food and the effects (minimal is the low tier; every other tier uses full). */
export const SPIT_TRI_BUDGET: Readonly<Record<"full" | "minimal", number>> = { full: 6000, minimal: 2500 };
/** The rod's height on its low and raised rests (pit-local). */
export const SPIT_ROD_Y = 1.14;
export const SPIT_ROD_Y_RAISED = 1.34;

const TAU = Math.PI * 2;
const ROD_R = 0.011;
const POST_R = 0.034;
/** The posts stand just behind the rod (-z), which rests on pegs in front of their notches. */
const POST_Z = -(POST_R + ROD_R + 0.008);
const POST_TOP = 1.48;
const COAL_Y = 0.12;
const GRAVITY = 9.8;

interface Wood { bark: number; streak: number; cut: number; stones: readonly number[] }

// Green wood cut for the job, by place; the stones are kgw_firepit's palette, so the rocks at the posts' feet match
// the ring.
const WOOD: Readonly<Record<KgwCabinStyle, Wood>> = {
  ozarks: { bark: 0x55553a, streak: 0x7f8350, cut: 0xd8cc9a, stones: [0x8d877d, 0x7a746b, 0x9c968a, 0x6f6a62] },
  florida: { bark: 0x5f5e3c, streak: 0x8b8b56, cut: 0xdcd0a2, stones: [0xa39478, 0x8f8268, 0xb3a487, 0x7d725d] },
  island: { bark: 0x6d6a44, streak: 0x9b9b63, cut: 0xe0d6aa, stones: [0xd9cfc0, 0xcbbfae, 0xe4dbcd, 0xbfae9e] },
};
const ROD_C = 0x3c3b3b;
const HANDLE_C = 0x6b4a2e;
const TWINE_C = 0xe2d3a6;
const BONE_C = 0xeee4cc;

/** Reference weights (lb) at which a roast is built at scale 1. */
const GAME_LB0: Readonly<Record<GameSpecies, number>> = { turkey: 16, fowl: 3, rabbit: 3, deer: 130, boar: 150 };
const GAME_IDS: readonly string[] = ["deer", "turkey", "rabbit", "boar", "fowl"];
const isGame = (s: string): s is GameSpecies => GAME_IDS.includes(s);

// Build-time scratch.
const _m = new THREE.Matrix4();
const _q = new THREE.Quaternion();
const _e = new THREE.Euler();
const _p = new THREE.Vector3();
const _s = new THREE.Vector3();
const _v = new THREE.Vector3();
const _w = new THREE.Vector3();
const _d = new THREE.Vector3();
const _c = new THREE.Color();
const _c2 = new THREE.Color();
const _box = new THREE.Box3();
const UP = new THREE.Vector3(0, 1, 0);

const clamp = (x: number, lo: number, hi: number): number => (x < lo ? lo : x > hi ? hi : x);
function ss(e0: number, e1: number, x: number): number {
  const t = clamp((x - e0) / (e1 - e0), 0, 1);
  return t * t * (3 - 2 * t);
}
const spow = (a: number, e: number): number => Math.sign(a) * Math.pow(Math.abs(a), e);

/** Mesh resolution per tier. */
interface Res { W: number; H: number; cyl: number; ring: number; tube: number; low: boolean }

function resOf(tier: PerfTier): Res {
  if (tier === "minimal") return { W: 12, H: 8, cyl: 6, ring: 14, tube: 3, low: true };
  if (tier === "reduced") return { W: 16, H: 10, cyl: 8, ring: 18, tube: 4, low: false };
  if (tier === "ultra" || tier === "cinematic") return { W: 26, H: 16, cyl: 12, ring: 28, tube: 5, low: false };
  return { W: 20, H: 13, cyl: 10, ring: 22, tube: 4, low: false };
}

function place(g: THREE.BufferGeometry, x: number, y: number, z: number, rx = 0, ry = 0, rz = 0, sx = 1, sy = 1, sz = 1): THREE.BufferGeometry {
  _e.set(rx, ry, rz);
  _q.setFromEuler(_e);
  _m.compose(_p.set(x, y, z), _q, _s.set(sx, sy, sz));
  return g.applyMatrix4(_m);
}

/** A tapered tube from a (radius ra) to b (radius rb). */
function seg(ra: number, rb: number, ax: number, ay: number, az: number, bx: number, by: number, bz: number, radial: number, rows: number, open: boolean): THREE.BufferGeometry {
  _d.set(bx - ax, by - ay, bz - az);
  const len = Math.max(1e-4, _d.length());
  const g = new THREE.CylinderGeometry(rb, ra, len, radial, rows, open);
  g.translate(0, len / 2, 0);
  _q.setFromUnitVectors(UP, _d.normalize());
  _m.compose(_p.set(ax, ay, az), _q, _s.set(1, 1, 1));
  return g.applyMatrix4(_m);
}

/** A closed smooth body from a unit sphere whose poles lie on the x axis: `shape` maps each unit direction (d) to its
 *  point (out). The seams are welded so the normals stay smooth. */
function blob(W: number, H: number, shape: (d: THREE.Vector3, out: THREE.Vector3) => void): THREE.BufferGeometry {
  const s = new THREE.SphereGeometry(1, W, H);
  s.rotateZ(-Math.PI / 2);
  s.deleteAttribute("uv");
  s.deleteAttribute("normal");
  const p = s.getAttribute("position");
  for (let i = 0; i < p.count; i++) {
    _v.set(p.getX(i), p.getY(i), p.getZ(i)).normalize();
    shape(_v, _w);
    p.setXYZ(i, _w.x, _w.y, _w.z);
  }
  const g = mergeVertices(s, 1e-5);
  s.dispose();
  g.computeVertexNormals();
  return g;
}

/** An ellipsoid at (cx, cy, cz), turned by (rx, ry, rz), at `q` times the tier's resolution (small parts go coarser). */
function ell(r: Res, ax: number, ay: number, az: number, cx: number, cy: number, cz: number, rx = 0, ry = 0, rz = 0, q = 1): THREE.BufferGeometry {
  const W = Math.max(8, Math.round(r.W * q)), H = Math.max(5, Math.round(r.H * q));
  return place(blob(W, H, (d, o) => { o.set(d.x * ax, d.y * ay, d.z * az); }), cx, cy, cz, rx, ry, rz);
}

/** A ring of twine around the x axis at x0 (its center lifted to y0), an ellipse of half axes ry, rz, `t` thick. */
function twine(r: Res, x0: number, y0: number, ry: number, rz: number, t: number): THREE.BufferGeometry {
  const avg = (ry + rz) / 2;
  const g = new THREE.TorusGeometry(1, t / 2 / avg, r.tube, r.ring);
  g.rotateY(Math.PI / 2);
  g.scale(avg, ry, rz);
  g.translate(x0, y0, 0);
  return g;
}

type Pick = (x: number, y: number, z: number, ny: number, out: THREE.Color) => void;

/** Give every vertex a color from its place (and its normal's y); the uv goes. */
function tint(g: THREE.BufferGeometry, pick: Pick): THREE.BufferGeometry {
  if (g.getAttribute("uv")) g.deleteAttribute("uv");
  if (!g.getAttribute("normal")) g.computeVertexNormals();
  const p = g.getAttribute("position"), n = g.getAttribute("normal");
  const c = new Float32Array(p.count * 3);
  for (let i = 0; i < p.count; i++) {
    pick(p.getX(i), p.getY(i), p.getZ(i), n.getY(i), _c);
    c[i * 3] = _c.r;
    c[i * 3 + 1] = _c.g;
    c[i * 3 + 2] = _c.b;
  }
  g.setAttribute("color", new THREE.BufferAttribute(c, 3));
  return g;
}

const solid = (g: THREE.BufferGeometry, hex: number): THREE.BufferGeometry => tint(g, (_x, _y, _z, _n, out) => { out.setHex(hex); });

/** One indexed geometry from many (position, normal, color; indexed or not), disposing the parts. */
function merge(list: readonly THREE.BufferGeometry[]): THREE.BufferGeometry {
  let nv = 0, ni = 0;
  for (const g of list) {
    const count = g.getAttribute("position").count;
    nv += count;
    ni += g.getIndex()?.count ?? count;
  }
  const pos = new Float32Array(nv * 3), nor = new Float32Array(nv * 3), col = new Float32Array(nv * 3);
  const idx = new Uint32Array(ni);
  let vo = 0, io = 0;
  for (const g of list) {
    if (!g.getAttribute("normal")) g.computeVertexNormals();
    const p = g.getAttribute("position"), n = g.getAttribute("normal"), c = g.getAttribute("color");
    for (let i = 0; i < p.count; i++) {
      const k = (vo + i) * 3;
      pos[k] = p.getX(i); pos[k + 1] = p.getY(i); pos[k + 2] = p.getZ(i);
      nor[k] = n.getX(i); nor[k + 1] = n.getY(i); nor[k + 2] = n.getZ(i);
      col[k] = c.getX(i); col[k + 1] = c.getY(i); col[k + 2] = c.getZ(i);
    }
    const ix = g.getIndex();
    if (ix) for (let i = 0; i < ix.count; i++) idx[io + i] = ix.getX(i) + vo;
    else for (let i = 0; i < p.count; i++) idx[io + i] = vo + i;
    io += ix ? ix.count : p.count;
    vo += p.count;
    g.dispose();
  }
  const out = new THREE.BufferGeometry();
  out.setAttribute("position", new THREE.BufferAttribute(pos, 3));
  out.setAttribute("normal", new THREE.BufferAttribute(nor, 3));
  out.setAttribute("color", new THREE.BufferAttribute(col, 3));
  out.setIndex(new THREE.BufferAttribute(idx, 1));
  out.computeBoundingSphere();
  return out;
}

// ------------------------------------------------------------------------------------------------ the roasts

/** A trussed whole bird, breast up, the neck end toward -x, the drumsticks crossed and tied at +x. */
function bird(s: number, fowl: boolean, r: Res): THREE.BufferGeometry[] {
  const hx = (fowl ? 0.12 : 0.21) * s, ry = hx * 0.66, rz = hx * 0.72;
  const skin = fowl ? 0xf1d3a2 : 0xf0d3c1;
  const skinT: Pick = (x, y, z, _n, out) => { out.setHex(skin).multiplyScalar(0.95 + 0.07 * Math.sin(x * 97 + y * 61) * Math.sin(z * 83 - x * 29)); };
  const parts: THREE.BufferGeometry[] = [];
  parts.push(tint(blob(r.W, r.H, (d, o) => {
    const top = Math.max(d.y, 0);
    const breast = 1 + 0.24 * top * (1 - d.x * d.x);
    o.set(d.x * hx * (d.x > 0 ? 0.9 : 1), d.y * ry * (d.y > 0 ? breast : 0.84), d.z * rz * (1 - 0.14 * top * top));
  }), skinT));
  parts.push(tint(ell(r, 0.16 * hx, 0.12 * hx, 0.14 * hx, 0.88 * hx, 0.06 * hx, 0, 0, 0, 0, 0.5), skinT)); // the tail nub
  for (const sd of [-1, 1]) {
    parts.push(tint(ell(r, 0.34 * hx, 0.3 * hx, 0.24 * hx, 0.24 * hx, -0.05 * hx, sd * 0.6 * hx, 0, 0, 0, 0.7), skinT)); // thigh
    parts.push(tint(seg(0.2 * hx, 0.09 * hx, 0.36 * hx, 0, sd * 0.64 * hx, 0.98 * hx, 0.3 * hx, sd * 0.21 * hx, r.cyl, 3, true), skinT));
    parts.push(tint(ell(r, 0.1 * hx, 0.1 * hx, 0.1 * hx, 0.98 * hx, 0.3 * hx, sd * 0.21 * hx, 0, 0, 0, 0.5), skinT));
    parts.push(solid(ell(r, 0.075 * hx, 0.07 * hx, 0.075 * hx, 1.06 * hx, 0.32 * hx, sd * 0.19 * hx, 0, 0, 0, 0.5), BONE_C)); // the knuckle
    parts.push(tint(ell(r, 0.4 * hx, 0.11 * hx, 0.15 * hx, -0.3 * hx, 0.12 * hx, sd * 0.74 * hx, 0, sd * 0.18, sd * 0.12, 0.7), skinT)); // a tucked wing
  }
  const t = (fowl ? 0.005 : 0.007) * s;
  parts.push(solid(twine(r, 1.03 * hx, 0.32 * hx, 0.09 * hx, 0.29 * hx, t), TWINE_C)); // the drumsticks tied
  parts.push(solid(twine(r, -0.05 * hx, 0.2 * ry, 1.06 * ry, 0.92 * hx, t), TWINE_C)); // and the body, over the wings
  return parts;
}

/** A deer haunch: a leg roast with its fat cap, the shank and its bone toward +x, tied in three rings. */
function haunch(s: number, r: Res): THREE.BufferGeometry[] {
  const hx = 0.19 * s, ry = 0.13 * s, rz = 0.115 * s, cx = -0.07 * s;
  const kOf = (dx: number): number => 1 - 0.5 * ss(-0.35, 1, dx);
  const parts: THREE.BufferGeometry[] = [];
  parts.push(tint(blob(r.W, r.H, (d, o) => {
    const k = kOf(d.x);
    o.set(cx + d.x * hx, d.y * ry * k * (d.y < 0 ? 0.9 : 1), d.z * rz * k);
  }), (x, y, z, _n, out) => {
    const dx = clamp((x - cx) / hx, -1, 1);
    const yn = y / (ry * kOf(dx));
    const f = ss(0.42, 0.62, yn + 0.1 * Math.sin(x * 60 + z * 40));
    out.setHex(0xb9524c).multiplyScalar(0.93 + 0.08 * Math.sin(x * 130) * Math.sin(z * 110)).lerp(_c2.setHex(0xecdcc8), f);
  }));
  parts.push(tint(seg(0.075 * s, 0.05 * s, cx + 0.72 * hx, 0, 0, 0.24 * s, 0.01 * s, 0, r.cyl, 3, true), (x, _y, z, _n, out) => {
    out.setHex(0xa8483f).multiplyScalar(0.94 + 0.06 * Math.sin(x * 150 + z * 70));
  }));
  parts.push(solid(seg(0.026 * s, 0.024 * s, 0.235 * s, 0.01 * s, 0, 0.29 * s, 0.012 * s, 0, Math.max(6, r.cyl - 2), 1, true), BONE_C));
  parts.push(solid(ell(r, 0.036 * s, 0.03 * s, 0.036 * s, 0.295 * s, 0.012 * s, 0, 0, 0, 0, 0.5), BONE_C));
  const t = 0.007 * s;
  for (const dx of [-0.45, 0, 0.45]) {
    const k = kOf(dx) * Math.sqrt(1 - dx * dx);
    parts.push(solid(twine(r, cx + dx * hx, -0.04 * ry * k, ry * k * 0.97 + t * 0.4, rz * k + t * 0.4, t), TWINE_C));
  }
  return parts;
}

/** A boar rack roast: the loin with a scored fat cap, frenched rib bones rising off its -z edge, tied between ribs. */
function rack(s: number, r: Res): THREE.BufferGeometry[] {
  const hx = 0.2 * s, ry = 0.095 * s, rz = 0.09 * s;
  const meat = 0xd88a80, fat = 0xf0e2d0;
  const parts: THREE.BufferGeometry[] = [];
  parts.push(tint(blob(r.W, r.H, (d, o) => { o.set(spow(d.x, 0.35) * hx, spow(d.y, 0.65) * ry, spow(d.z, 0.65) * rz); }), (x, y, z, _n, out) => {
    const yn = y / ry, zn = z / rz;
    if (Math.abs(x) > 0.93 * hx) { // a cut end: the eye of the loin ringed with fat
      out.setHex(meat).lerp(_c2.setHex(fat), ss(0.62, 0.8, yn * yn + zn * zn));
      return;
    }
    const cap = ss(0.42, 0.68, yn);
    const scored = Math.abs(Math.sin((x + z) * 90)) < 0.14 || Math.abs(Math.sin((x - z) * 90)) < 0.14;
    out.setHex(meat).multiplyScalar(0.95 + 0.05 * Math.sin(x * 140)).lerp(_c2.setHex(fat).multiplyScalar(scored ? 0.84 : 1), cap);
  }));
  const n = r.low ? 4 : 7;
  const br = 0.012 * s, radial = Math.max(5, r.cyl - 4);
  for (let i = 0; i < n; i++) {
    const x = -0.8 * hx + (1.6 * hx * i) / (n - 1);
    parts.push(solid(seg(br, br, x, 0.5 * ry, -0.6 * rz, x, ry + 0.06 * s, -0.95 * rz, radial, 1, true), BONE_C));
    parts.push(solid(seg(br, br * 0.9, x, ry + 0.06 * s, -0.95 * rz, x, ry + 0.12 * s, -1.12 * rz, radial, 1, true), BONE_C));
    parts.push(solid(ell(r, br * 1.2, br * 1.2, br * 1.2, x, ry + 0.12 * s, -1.12 * rz, 0, 0, 0, 0.5), BONE_C));
  }
  const t = 0.006 * s;
  const ties = r.low ? 2 : 3;
  for (let i = 0; i < ties; i++) {
    const x = -0.8 * hx + 1.6 * hx * ((2 * i + 1) / (2 * ties));
    parts.push(solid(twine(r, x, 0, ry * 1.08, rz * 1.08, t), TWINE_C));
  }
  return parts;
}

/** A small whole rabbit roast, dressed (no head), its legs stretched along the rod and tied at both ends. */
function rabbit(s: number, r: Res): THREE.BufferGeometry[] {
  const hx = 0.15 * s, ry = 0.06 * s, rz = 0.07 * s;
  const pinkT: Pick = (x, y, z, _n, out) => {
    out.setHex(0xe7b9ae).lerp(_c2.setHex(0xf2d8cc), ss(0, -0.6, y / ry)).multiplyScalar(0.96 + 0.05 * Math.sin(x * 180) * Math.sin(z * 90));
  };
  const parts: THREE.BufferGeometry[] = [];
  parts.push(tint(blob(r.W, r.H, (d, o) => {
    o.set(d.x * hx, d.y * ry * (d.y > 0 ? 1.1 - 0.15 * d.x * d.x : 0.85), d.z * rz * (1 - 0.1 * d.x));
  }), pinkT));
  for (const sd of [-1, 1]) {
    parts.push(tint(ell(r, 0.075 * s, 0.045 * s, 0.04 * s, 0.1 * s, -0.005 * s, sd * 0.055 * s, 0, 0, 0, 0.5), pinkT));
    parts.push(tint(seg(0.028 * s, 0.014 * s, 0.15 * s, -0.005 * s, sd * 0.06 * s, 0.32 * s, 0, sd * 0.022 * s, Math.max(6, r.cyl - 2), 2, true), pinkT));
    parts.push(tint(ell(r, 0.016 * s, 0.014 * s, 0.014 * s, 0.32 * s, 0, sd * 0.022 * s, 0, 0, 0, 0.5), pinkT));
    parts.push(tint(seg(0.02 * s, 0.011 * s, -0.1 * s, -0.025 * s, sd * 0.05 * s, -0.27 * s, -0.004 * s, sd * 0.02 * s, Math.max(6, r.cyl - 2), 2, true), pinkT));
    parts.push(tint(ell(r, 0.012 * s, 0.011 * s, 0.011 * s, -0.27 * s, -0.004 * s, sd * 0.02 * s, 0, 0, 0, 0.5), pinkT));
  }
  const t = 0.005 * s;
  parts.push(solid(twine(r, 0.3 * s, 0, 0.026 * s, 0.04 * s, t), TWINE_C));
  parts.push(solid(twine(r, -0.25 * s, -0.008 * s, 0.022 * s, 0.034 * s, t), TWINE_C));
  return parts;
}

function gameGeometry(species: GameSpecies, lb: number, r: Res): THREE.BufferGeometry {
  const w = Number.isFinite(lb) && lb > 0 ? lb : GAME_LB0[species];
  const s = clamp(Math.cbrt(w / GAME_LB0[species]), 0.7, 1.4);
  const parts = species === "turkey" || species === "fowl" ? bird(s, species === "fowl", r)
    : species === "deer" ? haunch(s, r) : species === "boar" ? rack(s, r) : rabbit(s, r);
  return merge(parts);
}

/** The fish on the rod: head toward -x, back up, the rod through its middle. */
function fishOnRod(species: string, lb: number, tier: PerfTier): THREE.BufferGeometry {
  const g = fishGeometry(species, tier);
  const L = clamp(fishLengthM(species, lb), 0.14, 1.4);
  _e.set(0, -Math.PI / 2, 0); // +z (the head) turns to -x
  _q.setFromEuler(_e);
  _m.compose(_p.set(0, 0.02 * L, 0), _q, _s.set(L, L, L));
  return g.applyMatrix4(_m);
}

// ------------------------------------------------------------------------------------------------ shaders

const ROAST_VERT_PARS = "varying vec3 vKgwP;\nvarying float vKgwDown;";
const ROAST_VERT = /* glsl */ `#include <begin_vertex>
vKgwP = position;
vKgwDown = max(-normalize(mat3(modelMatrix) * objectNormal).y, 0.0);`;

const ROAST_FRAG_PARS = /* glsl */ `
uniform float uKgwSec[${COOK_SECTORS}];
uniform float uKgwSheen;
uniform float uKgwGlow;
uniform vec3 uKgwGlowC;
varying vec3 vKgwP;
varying float vKgwDown;
float kgwH3(vec3 p) { p = fract(p * vec3(0.1031, 0.1030, 0.0973)); p += dot(p, p.yxz + 33.33); return fract((p.x + p.y) * p.z); }
float kgwN3(vec3 p) {
  vec3 i = floor(p), f = fract(p);
  f = f * f * (3.0 - 2.0 * f);
  return mix(
    mix(mix(kgwH3(i), kgwH3(i + vec3(1.0, 0.0, 0.0)), f.x), mix(kgwH3(i + vec3(0.0, 1.0, 0.0)), kgwH3(i + vec3(1.0, 1.0, 0.0)), f.x), f.y),
    mix(mix(kgwH3(i + vec3(0.0, 0.0, 1.0)), kgwH3(i + vec3(1.0, 0.0, 1.0)), f.x), mix(kgwH3(i + vec3(0.0, 1.0, 1.0)), kgwH3(i + vec3(1.0, 1.0, 1.0)), f.x), f.y),
    f.z);
}`;

// The dose about the rod's axis (0 at the food's +Y, toward +Z), interpolated between sector centers, roughened a
// little once it browns; raw -> golden brown -> deep brown -> patchy char, the raw marks showing through faintly.
const ROAST_COLOR = /* glsl */ `#include <color_fragment>
{
  const float kgwN = ${COOK_SECTORS}.0;
  float kgwS = mod(atan(vKgwP.z, vKgwP.y) * (kgwN / 6.2831853), kgwN);
  float kgwD = 0.0;
  for (int k = 0; k < ${COOK_SECTORS}; k++) {
    float dd = abs(kgwS - float(k));
    dd = min(dd, kgwN - dd);
    kgwD += uKgwSec[k] * max(0.0, 1.0 - dd);
  }
  float kgwNz = kgwN3(vKgwP * 38.0);
  kgwD *= 1.0 + (kgwNz - 0.5) * 0.4 * smoothstep(0.3, 1.0, kgwD);
  vec3 kgwRaw = diffuseColor.rgb;
  float kgwLum = clamp(dot(kgwRaw, vec3(0.3, 0.59, 0.11)) * 1.6, 0.0, 1.0);
  vec3 kgwC = mix(kgwRaw, vec3(0.5, 0.25, 0.07) * (0.75 + 0.5 * kgwLum), smoothstep(0.15, 1.0, kgwD));
  kgwC = mix(kgwC, vec3(0.17, 0.07, 0.02) * (0.8 + 0.4 * kgwNz), smoothstep(1.0, 1.6, kgwD));
  kgwC = mix(kgwC, vec3(0.014, 0.01, 0.009) * (0.6 + 0.8 * kgwNz), smoothstep(1.5, 2.2, kgwD));
  diffuseColor.rgb = kgwC;
}`;

const ROAST_GLOW = /* glsl */ `#include <emissivemap_fragment>
totalEmissiveRadiance += uKgwGlowC * uKgwGlow * (0.2 + 0.8 * vKgwDown) * diffuseColor.rgb;`;

// A crisp toon glint (the key light's half vector, stepped), and a warm one from the coals below.
const ROAST_SHEEN = /* glsl */ `{
  // the fire pit's light sits a hand's width under the food (inverse-square, so hundreds of times its strength at the
  // cabin): lit warm, but never brighter than its own color (plus its glow), so the browning always reads
  outgoingLight = min(outgoingLight, diffuseColor.rgb * 0.95 + totalEmissiveRadiance + 0.02);
  vec3 kgwV = normalize(vViewPosition);
  vec3 kgwNn = normalize(normal);
#if NUM_DIR_LIGHTS > 0
  vec3 kgwL = directionalLights[0].direction;
#else
  vec3 kgwL = normalize(vec3(0.3, 0.8, 0.5));
#endif
  float kgwSp = max(dot(kgwNn, normalize(kgwL + kgwV)), 0.0);
  vec3 kgwF = normalize((viewMatrix * vec4(0.0, -1.0, 0.0, 0.0)).xyz);
  float kgwSf = max(dot(kgwNn, normalize(kgwF + kgwV)), 0.0);
  outgoingLight += vec3(1.0, 0.95, 0.85) * smoothstep(0.93, 0.96, kgwSp) * uKgwSheen * 0.6;
  outgoingLight += uKgwGlowC * smoothstep(0.9, 0.94, kgwSf) * uKgwSheen * uKgwGlow * 0.7;
}
#include <opaque_fragment>`;

// Drips (kind 0: a fat bead) and flashes on the coals (kind 1), CPU-placed.
const DRIP_VERT = /* glsl */ `
attribute float aT;
attribute float aKind;
uniform float uSize;
varying float vT;
varying float vKind;
void main() {
  vT = aT;
  vKind = aKind;
  vec4 mv = modelViewMatrix * vec4(position, 1.0);
  gl_Position = projectionMatrix * mv;
  float s = aKind > 0.5 ? uSize * (2.5 + 3.5 * aT) : uSize;
  gl_PointSize = aT < 0.0 ? 0.0 : s / max(-mv.z, 0.1);
}
`;

const DRIP_FRAG = /* glsl */ `
varying float vT;
varying float vKind;
void main() {
  if (vT < 0.0) discard;
  vec2 d = gl_PointCoord - 0.5;
  float r = dot(d, d) * 4.0;
  if (r > 1.0) discard;
  float g = 1.0 - r;
  vec3 c = vKind > 0.5 ? vec3(1.0, 0.6, 0.18) * g * vT * 2.2 : vec3(1.0, 0.8, 0.38) * g * 1.2;
  gl_FragColor = vec4(c, 1.0);
}
`;

// Steam and thin smoke off the food: each puff loops on its own clock, rising and spreading.
const STEAM_VERT = /* glsl */ `
attribute vec3 aPuff;
uniform float uTime;
uniform float uSize;
uniform float uY;
uniform float uSpan;
uniform float uR;
varying float vLife;
void main() {
  float life = fract(uTime * aPuff.y + aPuff.x);
  vec3 p;
  p.x = position.x * uSpan + aPuff.z * life * 0.25 + sin(uTime * 0.9 + aPuff.x * 17.0) * 0.05 * life;
  p.y = uY + uR * 0.6 + life * (0.6 + aPuff.y * 1.5);
  p.z = position.z * uR + cos(uTime * 0.7 + aPuff.x * 11.0) * 0.06 * life;
  vec4 mv = modelViewMatrix * vec4(p, 1.0);
  gl_Position = projectionMatrix * mv;
  gl_PointSize = uSize * (0.3 + life * 1.1) / max(-mv.z, 0.1);
  vLife = life;
}
`;

const STEAM_FRAG = /* glsl */ `
uniform float uAmt;
uniform float uSmoke;
varying float vLife;
void main() {
  vec2 d = gl_PointCoord - 0.5;
  float r = dot(d, d) * 4.0;
  if (r > 1.0) discard;
  float a = (1.0 - r) * (1.0 - r) * smoothstep(0.0, 0.12, vLife) * (1.0 - vLife) * uAmt;
  vec3 c = mix(vec3(0.92, 0.92, 0.94), vec3(0.3, 0.29, 0.3), uSmoke * smoothstep(0.0, 0.6, vLife));
  gl_FragColor = vec4(c, a * 0.42);
}
`;

// Sparks off the coals under the food: only seeds under the amount show.
const SPARK_VERT = /* glsl */ `
attribute vec3 aSpark;
uniform float uTime;
uniform float uAmt;
uniform float uSize;
uniform float uSpan;
uniform float uTop;
varying float vLife;
void main() {
  float life = fract(uTime * aSpark.y + aSpark.x);
  float on = step(aSpark.x, uAmt);
  float ph = aSpark.x * 40.0;
  vec3 p = vec3(position.x * uSpan, 0.25 + life * (uTop + 0.35), position.z);
  p.x += sin(uTime * 2.7 + ph) * 0.08 * life + aSpark.z * life * 0.3;
  p.z += cos(uTime * 2.1 + ph * 1.3) * 0.08 * life;
  vec4 mv = modelViewMatrix * vec4(p, 1.0);
  gl_Position = projectionMatrix * mv;
  gl_PointSize = uSize * (1.0 - life * 0.6) * on / max(-mv.z, 0.1);
  vLife = life;
}
`;

const SPARK_FRAG = /* glsl */ `
varying float vLife;
void main() {
  vec2 d = gl_PointCoord - 0.5;
  float r = dot(d, d) * 4.0;
  if (r > 1.0) discard;
  float g = (1.0 - r) * (1.0 - vLife);
  vec3 col = mix(vec3(1.0, 0.85, 0.45), vec3(1.0, 0.3, 0.05), vLife);
  gl_FragColor = vec4(col * g * 2.2, 1.0);
}
`;

// The flare-up: kgw_firepit's flame tongues (camera-facing about the up axis, a torn teardrop scrolling upward),
// spread under the food and reaching up past it.
const FLARE_VERT = /* glsl */ `
attribute vec3 aCenter;
attribute vec2 aSeed;
uniform float uTime;
uniform float uFlare;
uniform float uSpan;
uniform float uReach;
varying vec2 vUv;
varying float vSeed;
varying float vFl;
void main() {
  vUv = uv;
  vSeed = aSeed.x;
  float ph = aSeed.x * 6.2831;
  float fl = 1.0 + 0.2 * sin(uTime * 11.0 + ph) + 0.12 * sin(uTime * 23.0 + ph * 1.7);
  vFl = fl;
  float hk = uReach * (0.45 + 0.55 * uFlare) * fl;
  float wk = aSeed.y * (0.7 + 0.3 * uFlare);
  vec4 mv = modelViewMatrix * vec4(aCenter.x * uSpan, aCenter.y, aCenter.z, 1.0);
  vec3 up = (modelViewMatrix * vec4(0.0, 1.0, 0.0, 0.0)).xyz;
  float ul = length(up);
  up = ul > 1e-5 ? up / ul : vec3(0.0, 1.0, 0.0);
  vec3 right = cross(up, vec3(0.0, 0.0, 1.0));
  float rl = length(right);
  right = rl > 0.05 ? right / rl : vec3(1.0, 0.0, 0.0);
  float sway = sin(uTime * 4.3 + ph) * 0.06 * uv.y * uv.y;
  mv.xyz += right * (position.x * wk + sway) + up * (position.y * hk);
  gl_Position = projectionMatrix * mv;
}
`;

const FLARE_FRAG = /* glsl */ `
uniform float uTime;
uniform float uGain;
varying vec2 vUv;
varying float vSeed;
varying float vFl;
float kgwH21(vec2 p) { p = fract(p * vec2(123.34, 456.21)); p += dot(p, p + 45.32); return fract(p.x * p.y); }
float kgwVn(vec2 p) {
  vec2 i = floor(p), f = fract(p);
  f = f * f * (3.0 - 2.0 * f);
  return mix(mix(kgwH21(i), kgwH21(i + vec2(1.0, 0.0)), f.x), mix(kgwH21(i + vec2(0.0, 1.0)), kgwH21(i + vec2(1.0, 1.0)), f.x), f.y);
}
void main() {
  float y = vUv.y;
  float n = kgwVn(vec2(vUv.x * 3.0 + vSeed * 17.0, y * 3.0 - uTime * 3.2)) * 0.65
          + kgwVn(vec2(vUv.x * 7.0 - vSeed * 5.0, y * 6.0 - uTime * 5.1)) * 0.35;
  float x = (vUv.x - 0.5) * 2.0 + (n - 0.5) * 0.8 * y;
  float w = pow(max(1.0 - y, 0.0), 0.8) * smoothstep(0.0, 0.12, y) + 0.05 * (1.0 - y);
  float body = 1.0 - smoothstep(w * 0.4, w, abs(x));
  body *= 1.0 - smoothstep(0.35, 0.95, y + (n - 0.5) * 0.45);
  float core = (1.0 - smoothstep(0.0, w * 0.5, abs(x))) * (1.0 - smoothstep(0.05, 0.55, y));
  vec3 col = mix(vec3(0.85, 0.16, 0.02), vec3(1.0, 0.55, 0.1), smoothstep(0.0, 0.6, body));
  col = mix(col, vec3(1.0, 0.9, 0.62), core);
  float a = body * uGain * vFl;
  if (a < 0.003) discard;
  gl_FragColor = vec4(col * a, 1.0);
}
`;

// ------------------------------------------------------------------------------------------------ the spit

interface RoastU { uKgwSec: { value: Float32Array }; uKgwSheen: { value: number }; uKgwGlow: { value: number }; uKgwGlowC: { value: THREE.Color } }

interface Food { id: string; mesh: THREE.Mesh; U: RoastU; span: number; rad: number }

export function createSpit(kit: WorldKit, o: KgwSpitOptions): KgwSpit {
  const minimal = o.tier === "minimal";
  const lo = minimal || o.tier === "reduced";
  const r = resOf(o.tier);
  const wood = WOOD[o.style];
  const island = o.style === "island";
  // kgw_firepit's ring: radius 0.72 (0.8 of coral rock on the island); the posts stand just outside its stones.
  const postX = island ? 1.04 : 0.95;
  const brnd = kit.random(island ? 0x5b1701 : o.style === "florida" ? 0x5b1702 : 0x5b1703);
  const drnd = kit.random(0xd21b5);

  const group = new THREE.Group();
  group.name = "kgw-spit";
  const geos: THREE.BufferGeometry[] = [];
  const mats: THREE.Material[] = [];

  const toonMat = (): THREE.MeshToonMaterial => {
    const m = kit.toon({ color: 0xffffff }, false);
    m.vertexColors = true;
    mats.push(m);
    return m;
  };

  // ── the uprights, their notches and pegs, and stones at their feet ──
  {
    const parts: THREE.BufferGeometry[] = [];
    const barkT = (cx: number, cz: number): Pick => (x, y, z, ny, out) => {
      if (Math.abs(ny) > 0.85 && y > 0.5) { out.setHex(wood.cut); return; } // the cut tops
      const a = Math.atan2(z - cz, x - cx);
      const st = ss(0.55, 0.9, Math.sin(a * 3 + y * 17 + Math.sin(y * 5) * 2) * 0.5 + 0.5);
      out.setHex(wood.bark).lerp(_c2.setHex(wood.streak), st * 0.8);
    };
    for (const sx of [-1, 1]) {
      const x = sx * postX;
      parts.push(tint(seg(POST_R, POST_R * 0.82, x, -0.04, POST_Z, x, POST_TOP, POST_Z, r.cyl, lo ? 2 : 4, false), barkT(x, POST_Z)));
      // the fork: one tine on up, one leaning out
      const fy = POST_TOP - 0.07;
      parts.push(tint(seg(0.021, 0.014, x, fy, POST_Z, x + sx * 0.1, POST_TOP + 0.09, POST_Z - 0.01, Math.max(5, r.cyl - 3), 1, false), barkT(x, POST_Z)));
      parts.push(tint(seg(0.02, 0.013, x, fy + 0.02, POST_Z, x - sx * 0.05, POST_TOP + 0.07, POST_Z + 0.01, Math.max(5, r.cyl - 3), 1, false), barkT(x, POST_Z)));
      for (const h of [SPIT_ROD_Y, SPIT_ROD_Y_RAISED]) {
        // the notch: a pale cut chip on the post's face, the peg the rod lies on just under it
        parts.push(solid(place(new THREE.BoxGeometry(0.05, 0.03, 0.012), x, h + 0.004, POST_Z + POST_R * 0.78, 0.12, 0, sx * 0.1), wood.cut));
        const py = h - ROD_R - 0.01;
        parts.push(solid(seg(0.009, 0.008, x, py, POST_Z, x, py + 0.004, 0.04, Math.max(5, r.cyl - 4), 1, false), wood.streak));
      }
      const nStones = minimal ? 2 : 3;
      for (let i = 0; i < nStones; i++) {
        const a = (i / nStones) * TAU + brnd() * 0.8 + (sx > 0 ? 0.3 : 1.9);
        const rr = 0.045 + 0.025 * brnd();
        const g = new THREE.DodecahedronGeometry(rr, 0);
        g.deleteAttribute("normal");
        g.deleteAttribute("uv");
        place(g, x + Math.cos(a) * 0.075, rr * 0.3, POST_Z + Math.sin(a) * 0.075, 0, brnd() * TAU, 0, 1.2, 0.65, 1);
        g.computeVertexNormals();
        const hex = wood.stones[Math.floor(brnd() * wood.stones.length)] ?? wood.stones[0] ?? 0x888888;
        parts.push(solid(g, hex));
      }
    }
    const g = merge(parts);
    geos.push(g);
    const mesh = new THREE.Mesh(g, toonMat());
    mesh.name = "kgw-spit-uprights";
    mesh.matrixAutoUpdate = false;
    kit.outline(mesh, 0.006);
    group.add(mesh);
  }

  // ── the turning part: the rod, its stop knob and the crank (rod-local: the rod is the x axis) ──
  const turn = new THREE.Group();
  turn.name = "kgw-spit-turn";
  turn.position.y = SPIT_ROD_Y;
  group.add(turn);
  {
    const parts: THREE.BufferGeometry[] = [];
    const x0 = -postX - 0.08, x1 = postX + 0.1;
    parts.push(solid(seg(ROD_R, ROD_R, x0, 0, 0, x1, 0, 0, Math.max(6, r.cyl - 2), 1, false), ROD_C));
    parts.push(solid(ell(r, 0.018, 0.018, 0.018, x0, 0, 0, 0, 0, 0, 0.5), ROD_C));
    parts.push(solid(seg(0.008, 0.008, x1 - 0.004, 0, 0, x1 - 0.004, 0.12, 0, 6, 1, false), ROD_C)); // the crank arm
    parts.push(solid(seg(0.014, 0.014, x1 - 0.01, 0.12, 0, x1 + 0.08, 0.12, 0, Math.max(6, r.cyl - 2), 1, false), HANDLE_C)); // the handle
    const g = merge(parts);
    geos.push(g);
    const mesh = new THREE.Mesh(g, toonMat());
    mesh.name = "kgw-spit-rod";
    mesh.matrixAutoUpdate = false;
    kit.outline(mesh, 0.004);
    turn.add(mesh);
  }

  // ── fat drips and their flashes on the coals ──
  const ND = minimal ? 6 : lo ? 10 : 14;
  const dX = new Float32Array(ND), dY = new Float32Array(ND), dZ = new Float32Array(ND), dV = new Float32Array(ND);
  const dOn = new Uint8Array(ND);
  const fT = new Float32Array(ND);
  const dripPos = new Float32Array(ND * 2 * 3), dripT = new Float32Array(ND * 2).fill(-1), dripKind = new Float32Array(ND * 2);
  for (let i = ND; i < ND * 2; i++) dripKind[i] = 1;
  const dripGeo = new THREE.BufferGeometry();
  const dripPosA = new THREE.BufferAttribute(dripPos, 3).setUsage(THREE.DynamicDrawUsage);
  const dripTA = new THREE.BufferAttribute(dripT, 1).setUsage(THREE.DynamicDrawUsage);
  dripGeo.setAttribute("position", dripPosA);
  dripGeo.setAttribute("aT", dripTA);
  dripGeo.setAttribute("aKind", new THREE.BufferAttribute(dripKind, 1));
  geos.push(dripGeo);
  const dripU = { uSize: { value: 14 } };
  const dripMat = new THREE.ShaderMaterial({
    uniforms: dripU, vertexShader: DRIP_VERT, fragmentShader: DRIP_FRAG,
    transparent: true, depthWrite: false, blending: THREE.AdditiveBlending,
  });
  mats.push(dripMat);
  const drips = new THREE.Points(dripGeo, dripMat);
  drips.name = "kgw-spit-drips";
  drips.frustumCulled = false;
  drips.matrixAutoUpdate = false;
  drips.renderOrder = 4;
  drips.visible = false;
  group.add(drips);

  // ── steam and smoke ──
  const steamU = { uTime: { value: 0 }, uSize: { value: 110 }, uY: { value: SPIT_ROD_Y }, uSpan: { value: 0.2 }, uR: { value: 0.08 }, uAmt: { value: 0 }, uSmoke: { value: 0 } };
  const steam = (() => {
    const n = minimal ? 5 : lo ? 8 : 12;
    const pos = new Float32Array(n * 3), pf = new Float32Array(n * 3);
    for (let i = 0; i < n; i++) {
      pos[i * 3] = brnd() * 1.6 - 0.8; pos[i * 3 + 1] = 0; pos[i * 3 + 2] = brnd() - 0.5;
      pf[i * 3] = (i + brnd() * 0.5) / n;
      pf[i * 3 + 1] = 0.35 + 0.25 * brnd();
      pf[i * 3 + 2] = (brnd() - 0.3) * 0.8;
    }
    const g = new THREE.BufferGeometry();
    g.setAttribute("position", new THREE.BufferAttribute(pos, 3));
    g.setAttribute("aPuff", new THREE.BufferAttribute(pf, 3));
    geos.push(g);
    const m = new THREE.ShaderMaterial({ uniforms: steamU, vertexShader: STEAM_VERT, fragmentShader: STEAM_FRAG, transparent: true, depthWrite: false });
    mats.push(m);
    const pts = new THREE.Points(g, m);
    pts.name = "kgw-spit-steam";
    pts.frustumCulled = false;
    pts.matrixAutoUpdate = false;
    pts.renderOrder = 5;
    pts.visible = false;
    group.add(pts);
    return pts;
  })();

  // ── sparks ──
  const sparkU = { uTime: { value: 0 }, uAmt: { value: 0 }, uSize: { value: 26 }, uSpan: { value: 0.2 }, uTop: { value: SPIT_ROD_Y } };
  const sparks = (() => {
    const n = minimal ? 4 : lo ? 7 : 10;
    const pos = new Float32Array(n * 3), sp = new Float32Array(n * 3);
    for (let i = 0; i < n; i++) {
      pos[i * 3] = brnd() * 1.6 - 0.8; pos[i * 3 + 1] = 0; pos[i * 3 + 2] = (brnd() - 0.5) * 0.25;
      sp[i * 3] = (i + 0.5) / n;
      sp[i * 3 + 1] = 0.5 + 0.4 * brnd();
      sp[i * 3 + 2] = (brnd() - 0.5) * 0.6;
    }
    const g = new THREE.BufferGeometry();
    g.setAttribute("position", new THREE.BufferAttribute(pos, 3));
    g.setAttribute("aSpark", new THREE.BufferAttribute(sp, 3));
    geos.push(g);
    const m = new THREE.ShaderMaterial({
      uniforms: sparkU, vertexShader: SPARK_VERT, fragmentShader: SPARK_FRAG,
      transparent: true, depthWrite: false, blending: THREE.AdditiveBlending,
    });
    mats.push(m);
    const pts = new THREE.Points(g, m);
    pts.name = "kgw-spit-sparks";
    pts.frustumCulled = false;
    pts.matrixAutoUpdate = false;
    pts.renderOrder = 4;
    pts.visible = false;
    group.add(pts);
    return pts;
  })();

  // ── the flare-up ──
  const flareU = { uTime: { value: 0 }, uFlare: { value: 0 }, uSpan: { value: 0.2 }, uReach: { value: 0.8 }, uGain: { value: 0 } };
  const flareMesh = (() => {
    const tongues = minimal ? [[-0.35, 0.2], [0.4, 0.18]] : [[-0.6, 0.18], [-0.15, 0.24], [0.25, 0.22], [0.65, 0.16]];
    const n = tongues.length;
    const pos = new Float32Array(n * 12), uv = new Float32Array(n * 8), cen = new Float32Array(n * 12), seed = new Float32Array(n * 8);
    const idx: number[] = [];
    for (let i = 0; i < n; i++) {
      const tg = tongues[i]!;
      const sd = brnd();
      for (let c = 0; c < 4; c++) {
        const sx = c & 1 ? 0.5 : -0.5, sy = c & 2 ? 1 : 0, v = i * 4 + c;
        pos[v * 3] = sx; pos[v * 3 + 1] = sy; pos[v * 3 + 2] = 0;
        uv[v * 2] = sx + 0.5; uv[v * 2 + 1] = sy;
        cen[v * 3] = tg[0]!; cen[v * 3 + 1] = 0.3; cen[v * 3 + 2] = (i % 2 ? 0.04 : -0.04);
        seed[v * 2] = sd; seed[v * 2 + 1] = tg[1]!;
      }
      const b = i * 4;
      idx.push(b, b + 1, b + 2, b + 2, b + 1, b + 3);
    }
    const g = new THREE.BufferGeometry();
    g.setAttribute("position", new THREE.BufferAttribute(pos, 3));
    g.setAttribute("uv", new THREE.BufferAttribute(uv, 2));
    g.setAttribute("aCenter", new THREE.BufferAttribute(cen, 3));
    g.setAttribute("aSeed", new THREE.BufferAttribute(seed, 2));
    g.setIndex(idx);
    geos.push(g);
    const m = new THREE.ShaderMaterial({
      uniforms: flareU, vertexShader: FLARE_VERT, fragmentShader: FLARE_FRAG,
      transparent: true, depthWrite: false, blending: THREE.AdditiveBlending, side: THREE.DoubleSide,
    });
    mats.push(m);
    const mesh = new THREE.Mesh(g, m);
    mesh.name = "kgw-spit-flare";
    mesh.frustumCulled = false;
    mesh.matrixAutoUpdate = false;
    mesh.renderOrder = 3;
    mesh.visible = false;
    group.add(mesh);
    return mesh;
  })();

  // ── the food ──
  const glowC = new THREE.Color(1.0, 0.36, 0.08);
  let food: Food | null = null;
  let detachedId: string | null = null;

  const makeFood = (item: LarderItem): Food => {
    const geo = item.kind === "fish"
      ? fishOnRod(item.species, item.lb, o.tier)
      : gameGeometry(isGame(item.species) ? item.species : "deer", item.lb, r);
    geo.computeBoundingBox();
    const bb = geo.boundingBox ?? _box.makeEmpty();
    const span = Math.max(0.05, Math.abs(bb.min.x), Math.abs(bb.max.x));
    const rad = Math.max(0.02, Math.abs(bb.min.y), Math.abs(bb.max.y), Math.abs(bb.min.z), Math.abs(bb.max.z));
    const m = kit.toon({ color: 0xffffff }, false);
    m.vertexColors = true;
    const U: RoastU = { uKgwSec: { value: new Float32Array(COOK_SECTORS) }, uKgwSheen: { value: 0 }, uKgwGlow: { value: 0 }, uKgwGlowC: { value: glowC } };
    const base = m.onBeforeCompile;
    m.onBeforeCompile = (sh, rd) => {
      base.call(m, sh, rd); // the kit's rim first
      Object.assign(sh.uniforms, U);
      sh.vertexShader = sh.vertexShader
        .replace("#include <common>", `#include <common>\n${ROAST_VERT_PARS}`)
        .replace("#include <begin_vertex>", ROAST_VERT);
      sh.fragmentShader = sh.fragmentShader
        .replace("#include <common>", `#include <common>\n${ROAST_FRAG_PARS}`)
        .replace("#include <color_fragment>", ROAST_COLOR)
        .replace("#include <emissivemap_fragment>", ROAST_GLOW)
        .replace("#include <opaque_fragment>", ROAST_SHEEN);
    };
    m.customProgramCacheKey = () => "kgw-spit-roast";
    const mesh = new THREE.Mesh(geo, m);
    mesh.name = `kgw-spit-food:${item.kind}:${item.species}`;
    kit.outline(mesh, rad < 0.07 ? 0.003 : rad < 0.14 ? 0.005 : 0.007);
    mesh.userData.dispose = (): void => { geo.dispose(); m.dispose(); };
    return { id: item.id, mesh, U, span, rad };
  };

  const dropFood = (): void => {
    const f = food;
    if (!f) return;
    food = null;
    turn.remove(f.mesh);
    (f.mesh.userData.dispose as () => void)();
  };

  // ── state ──
  let disposed = false;
  let angle = 0;
  let raised = false;
  let rodY = SPIT_ROD_Y;
  let lit = false;
  let sizzleT = 0, flareT = 0;
  let sizzle = 0, flare = 0;
  let charLvl = 0;
  let time = 0;
  let dripAcc = 0;
  let dripping = 0;

  const clearDrips = (): void => {
    for (let i = 0; i < ND; i++) { dOn[i] = 0; fT[i] = 0; dripT[i] = -1; dripT[ND + i] = -1; }
    dripTA.needsUpdate = true;
    dripping = 0;
    drips.visible = false;
  };

  const stepDrips = (k: number, f: Food | null): void => {
    if (f && sizzle > 0.02) {
      dripAcc += k * sizzle * (lit ? 1 : 0.3) * (minimal ? 3 : 6) + k * flare * 4;
      while (dripAcc >= 1) {
        dripAcc -= 1;
        let slot = -1;
        for (let i = 0; i < ND; i++) if (!dOn[i] && fT[i]! <= 0) { slot = i; break; }
        if (slot < 0) { dripAcc = 0; break; }
        dOn[slot] = 1;
        dX[slot] = (drnd() * 2 - 1) * f.span * 0.7;
        dY[slot] = rodY - f.rad * 0.7;
        dZ[slot] = (drnd() - 0.5) * f.rad * 0.4;
        dV[slot] = 0.15 + 0.2 * drnd();
      }
    } else dripAcc = 0;
    let on = 0, shown = 0;
    for (let i = 0; i < ND; i++) {
      if (dOn[i]) {
        dV[i] = dV[i]! + GRAVITY * k;
        dY[i] = dY[i]! - dV[i]! * k;
        if (dY[i]! <= COAL_Y) {
          dOn[i] = 0;
          fT[i] = lit ? 1 : 0;
        }
      } else if (fT[i]! > 0) fT[i] = Math.max(0, fT[i]! - k / 0.22);
      const p = i * 3, q = (ND + i) * 3;
      dripPos[p] = dX[i]!; dripPos[p + 1] = dY[i]!; dripPos[p + 2] = dZ[i]!;
      dripT[i] = dOn[i] ? 1 : -1;
      dripPos[q] = dX[i]!; dripPos[q + 1] = COAL_Y + 0.02; dripPos[q + 2] = dZ[i]!;
      dripT[ND + i] = fT[i]! > 0 ? fT[i]! : -1;
      if (dOn[i]) on++;
      if (dOn[i] || fT[i]! > 0) shown++;
    }
    dripping = on;
    dripPosA.needsUpdate = true;
    dripTA.needsUpdate = true;
    drips.visible = shown > 0;
  };

  return {
    group,
    set(v: SpitView | null): void {
      if (disposed) return;
      const item = v ? v.food : null;
      lit = v ? v.lit : false;
      if (v) {
        angle = Number.isFinite(v.angle) ? v.angle : 0;
        turn.rotation.x = angle;
        raised = v.raised;
      }
      if (!v || !item || item.id === detachedId) {
        if (!item) detachedId = null;
        dropFood();
        sizzleT = 0;
        flareT = 0;
        charLvl = 0;
        return;
      }
      if (!food || food.id !== item.id) {
        dropFood();
        food = makeFood(item);
        detachedId = null;
        turn.add(food.mesh);
      }
      const sec = food.U.uKgwSec.value;
      let worst = 0;
      for (let k = 0; k < COOK_SECTORS; k++) {
        const d = v.sectors[k] ?? 0;
        const dose = Number.isFinite(d) ? Math.max(0, d) : 0;
        sec[k] = dose;
        if (dose > worst) worst = dose;
      }
      charLvl = ss(1.3, 1.9, worst);
      sizzleT = clamp(Number.isFinite(v.sizzle) ? v.sizzle : 0, 0, 1);
      flareT = clamp(Number.isFinite(v.flare) ? v.flare : 0, 0, 1);
    },
    foodMesh(): THREE.Object3D | null {
      return food ? food.mesh : null;
    },
    detachFood(): THREE.Object3D | null {
      const f = food;
      if (!f || disposed) return null;
      food = null;
      detachedId = f.id;
      turn.remove(f.mesh);
      f.U.uKgwGlow.value = 0;
      f.U.uKgwSheen.value = 0.25 + 0.35 * sizzle;
      sizzleT = 0;
      flareT = 0;
      return f.mesh;
    },
    update(t: number, dt: number, motion: boolean): void {
      if (disposed) return;
      const k = clamp(Number.isFinite(dt) ? dt : 0, 0, 0.1);
      const target = raised ? SPIT_ROD_Y_RAISED : SPIT_ROD_Y;
      rodY = motion ? rodY + (target - rodY) * (1 - Math.exp(-k * 7)) : target;
      turn.position.y = rodY;
      const f = food;
      sizzle = motion ? sizzle + ((f ? sizzleT : 0) - sizzle) * (1 - Math.exp(-k * 4)) : (f ? sizzleT : 0);
      flare = motion ? flare + ((f && lit ? flareT : 0) - flare) * (1 - Math.exp(-k * 10)) : (f && lit ? flareT : 0);
      if (motion) time = t;

      if (f) {
        f.U.uKgwSheen.value = 0.12 + 0.88 * sizzle;
        f.U.uKgwGlow.value = lit ? (0.35 + 0.65 * flare) * (raised ? 0.7 : 1) : 0;
      }
      const span = f ? f.span : 0.2, rad = f ? f.rad : 0.05;

      if (motion) stepDrips(k, f);
      else if (dripping > 0 || drips.visible) clearDrips();

      steamU.uTime.value = time;
      steamU.uY.value = rodY;
      steamU.uSpan.value = span * 0.8;
      steamU.uR.value = rad;
      steamU.uAmt.value = sizzle;
      steamU.uSmoke.value = Math.min(1, charLvl + flare * 0.6);
      steam.visible = motion && f !== null && sizzle > 0.01;

      sparkU.uTime.value = time;
      sparkU.uAmt.value = lit ? flare * 0.9 + sizzle * 0.25 : 0;
      sparkU.uSpan.value = span * 0.8;
      sparkU.uTop.value = rodY;
      sparks.visible = motion && lit && sparkU.uAmt.value > 0.02;

      flareU.uTime.value = time;
      flareU.uFlare.value = flare;
      flareU.uSpan.value = span;
      flareU.uReach.value = Math.max(0.3, rodY + rad * 0.7 - 0.3);
      flareU.uGain.value = 1.6 * flare;
      flareMesh.visible = flare > 0.01;
    },
    probe(): KgwSpitProbe {
      return { food: food ? food.id : null, angle, char: food ? charLvl : 0, drips: dripping };
    },
    dispose(): void {
      if (disposed) return;
      dropFood();
      disposed = true;
      group.removeFromParent();
      for (const g of geos) g.dispose();
      for (const m of mats) m.dispose();
    },
  };
}
