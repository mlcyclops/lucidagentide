// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_firepit.ts - P-WORLDS.KG7 (ADR-0713): the fire pit in the Knowledge World's yard. A ring of
// stones (the island: a sand pit ringed with coral rock) around an ash bed and a teepee of logs, three log benches (the
// island: driftwood) to sit on, and a fire that lights with a flare and dies down to glowing embers, then dark.
//
// Built at the origin (the integrator places the group); y 0 is the ground. Everything static is one vertex-colored,
// merged MeshStandardMaterial mesh whose shader adds the fire's warmth itself: the coals under the logs glow with the
// embers, and every face turned toward the flames picks up a fake firelight that falls off with distance. On the
// minimal tier that fake light is the only light (no PointLight); on the others a flickering PointLight does the real
// work and the fake one only lifts it a little. The flames are camera-facing (around the up axis) additive tongues
// drawn in the shader, one draw; a soft additive halo breathes over them; sparks rise as GPU-driven Points (their
// count falls as the fire dies); smoke curls up on the higher tiers and billows when the fire is put out.
//
// Sound: a crackle loop synthesized with WebAudio on its own AudioContext (a low roar and a hiss from one looped noise
// buffer, and random pops scheduled ahead of the audio clock), whose level follows the fire. light(true) starts it,
// it stops on its own once the embers go dark, and dispose() closes it.
//
// The halo shader follows kgw_cabin.ts (after gremlin-church src/fx/Flames.js HALO_VERT/HALO_FRAG, Copyright (c) 2026
// Token Gremlin, MIT).

import * as THREE from "three";
import { hash01 } from "./kgw_model.ts";
import type { KgwBox } from "./kgw_parts.ts";
import type { PerfTier } from "./perf_tier.ts";

export type KgwFireStyle = "florida" | "ozarks" | "island";

export interface KgwFirePitOptions { tier: PerfTier; style: KgwFireStyle }

export interface KgwFirePitProbe { lit: boolean; heat: number; ember: number; crackle: boolean; light: number }

export interface KgwFirePit {
  /** The fire pit, built at the origin (y 0 is the ground); the integrator places it in the yard. */
  readonly group: THREE.Group;
  /** Group-local points to sit at (the top of a bench seat). A sitter faces the fire: yaw = atan2(-x, -z). */
  readonly seats: THREE.Vector3[];
  /** Group-local footprints: the stone ring and each bench. */
  readonly colliders: KgwBox[];
  /** The ring's outer radius (group-local), for an interaction prompt. */
  readonly radius: number;
  readonly lit: boolean;
  /** Light it (a short flare, the crackle starts) or put it out (the flames sink to glowing embers, then dark). */
  light(on: boolean): void;
  update(t: number, dt: number, motion: boolean): void;
  /** The crackle loop (light(true) starts it; it stops by itself once the embers are dark). */
  startCrackle(): void;
  stopCrackle(): void;
  /** Scale the crackle (0..1), for example by the avatar's distance from the fire. */
  setCrackleVolume(v: number): void;
  probe(): KgwFirePitProbe;
  dispose(): void;
}

interface Palette { stones: readonly number[]; bark: number; cut: number; plank: number; ash: number; ground: number; groundA: number }

const PALETTES: Readonly<Record<KgwFireStyle, Palette>> = {
  // limestone and chert from the hollow, oak benches on a trampled dirt clearing
  ozarks: { stones: [0x8d877d, 0x7a746b, 0x9c968a, 0x6f6a62, 0x8a7f6e], bark: 0x4e3524, cut: 0xb48c5e, plank: 0xa37c52, ash: 0x2a2623, ground: 0x3b2c20, groundA: 0.9 },
  // tan coquina rock, gray cypress benches on sandy dirt
  florida: { stones: [0xa39478, 0x8f8268, 0xb3a487, 0x7d725d, 0x9a8b70], bark: 0x5f5244, cut: 0xc4a27a, plank: 0xb08f68, ash: 0x2c2824, ground: 0x4a3b28, groundA: 0.85 },
  // pale coral rock, silver driftwood, a dug sand pit
  island: { stones: [0xd9cfc0, 0xcbbfae, 0xe4dbcd, 0xbfae9e, 0xd8c3b4], bark: 0x9d968c, cut: 0xb9b2a6, plank: 0xb9b2a6, ash: 0x3a332c, ground: 0xb59f78, groundA: 0.55 },
};

const LOG_BARK = 0x3b2a1e;
const LOG_CHAR = 0x17120e;
const TAU = Math.PI * 2;
const FIRE_Y = 0.75; // the light's height
const LIGHT_I = 9;
const LIGHT_RANGE = 10;
const EMBER_S = 26; // seconds for the embers to go dark once the flames are out
const BENCH_R = 2.1; // bench (or driftwood) centers from the fire
const SEAT_Y = 0.48;
const DRIFT_SEAT_Y = 0.34;

// Build-time scratch.
const _m = new THREE.Matrix4();
const _q = new THREE.Quaternion();
const _e = new THREE.Euler();
const _p = new THREE.Vector3();
const _s = new THREE.Vector3();
const _c = new THREE.Color();
const _c2 = new THREE.Color();
const UP = new THREE.Vector3(0, 1, 0);

/** Smooth 1D value noise in -1..1 (the flicker). */
function noise1(x: number): number {
  const i = Math.floor(x), f = x - i;
  const a = lattice(i), b = lattice(i + 1), u = f * f * (3 - 2 * f);
  return (a + (b - a) * u) * 2 - 1;
}

/** noise1's lattice value at an integer, 0..1. */
function lattice(n: number): number {
  const s = Math.sin(n * 127.1 + 311.7) * 43758.5453;
  return s - Math.floor(s);
}

function place(g: THREE.BufferGeometry, x: number, y: number, z: number, rx = 0, ry = 0, rz = 0, sx = 1, sy = 1, sz = 1): THREE.BufferGeometry {
  _e.set(rx, ry, rz);
  _q.setFromEuler(_e);
  _m.compose(_p.set(x, y, z), _q, _s.set(sx, sy, sz));
  return g.applyMatrix4(_m);
}

/** Give every vertex a color (the uv goes: the merged mesh carries position, normal and color only). */
function tint(g: THREE.BufferGeometry, pick: (i: number, out: THREE.Color) => void): THREE.BufferGeometry {
  if (g.getAttribute("uv")) g.deleteAttribute("uv");
  const n = g.getAttribute("position").count;
  const c = new Float32Array(n * 3);
  for (let i = 0; i < n; i++) {
    pick(i, _c);
    c[i * 3] = _c.r;
    c[i * 3 + 1] = _c.g;
    c[i * 3 + 2] = _c.b;
  }
  g.setAttribute("color", new THREE.BufferAttribute(c, 3));
  return g;
}

/** One geometry from many (position, normal, color; indexed or not), disposing the parts. */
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

// The fire's warmth on the lit materials (object space, the fire at the origin): the coals under the logs glow with
// the embers, and faces turned toward the flames pick up a fake firelight that falls off with distance.
const WARM_VERT_PARS = "varying vec3 vKgwP;\nvarying vec3 vKgwN;";
const WARM_FRAG_PARS = "uniform float uKgwHeat;\nuniform float uKgwEmber;\nuniform float uKgwFake;\nuniform vec3 uKgwFireC;\nvarying vec3 vKgwP;\nvarying vec3 vKgwN;";
const WARM_FRAG = /* glsl */ `
#include <emissivemap_fragment>
{
  vec3 kgwTo = vec3(0.0, 0.45, 0.0) - vKgwP;
  float kgwD2 = max(dot(kgwTo, kgwTo), 1e-4);
  float kgwFace = max(dot(normalize(vKgwN), kgwTo * inversesqrt(kgwD2)), 0.0);
  float kgwLit = kgwFace * 1.4 / (1.0 + kgwD2 * 1.6);
  float kgwR2 = dot(vKgwP.xz, vKgwP.xz);
  float kgwCoal = exp(-kgwR2 * 10.0) * (1.0 - smoothstep(0.03, 0.42, vKgwP.y));
  totalEmissiveRadiance += uKgwFireC * (uKgwFake * uKgwHeat * kgwLit * 2.0 * diffuseColor.rgb + uKgwEmber * kgwCoal * 1.6);
}
`;

// The flame tongues: quads standing on their base, turned to the camera around the up axis, each with its own height
// flicker and a sway that grows up the tongue; the shape is a teardrop torn by two octaves of noise scrolling upward,
// white-gold at the core, orange through the body, red at the torn edges, a touch of blue at the base.
const FLAME_VERT = /* glsl */ `
attribute vec3 aCenter;
attribute vec2 aSeed;
uniform float uTime;
uniform float uHeat;
uniform float uFlare;
varying vec2 vUv;
varying float vSeed;
varying float vFl;
void main() {
  vUv = uv;
  vSeed = aSeed.x;
  float ph = aSeed.x * 6.2831;
  float fl = 1.0 + 0.16 * sin(uTime * 9.0 + ph) + 0.09 * sin(uTime * 21.0 + ph * 1.7);
  vFl = fl;
  float hk = (0.3 + 0.7 * uHeat) * (1.0 + 0.7 * uFlare) * fl;
  float wk = (0.55 + 0.45 * uHeat) * (1.0 + 0.25 * uFlare);
  vec4 mv = modelViewMatrix * vec4(aCenter, 1.0);
  vec3 up = (modelViewMatrix * vec4(0.0, 1.0, 0.0, 0.0)).xyz;
  float ul = length(up);
  up = ul > 1e-5 ? up / ul : vec3(0.0, 1.0, 0.0);
  vec3 right = cross(up, vec3(0.0, 0.0, 1.0));
  float rl = length(right);
  right = rl > 0.05 ? right / rl : vec3(1.0, 0.0, 0.0);
  float sway = sin(uTime * 3.1 + ph) * 0.07 * uv.y * uv.y;
  mv.xyz += right * (position.x * wk + sway) + up * (position.y * hk);
  gl_Position = projectionMatrix * mv;
}
`;

const NOISE2_GLSL = /* glsl */ `
float kgwH21(vec2 p) { p = fract(p * vec2(123.34, 456.21)); p += dot(p, p + 45.32); return fract(p.x * p.y); }
float kgwVn(vec2 p) {
  vec2 i = floor(p), f = fract(p);
  f = f * f * (3.0 - 2.0 * f);
  return mix(mix(kgwH21(i), kgwH21(i + vec2(1.0, 0.0)), f.x), mix(kgwH21(i + vec2(0.0, 1.0)), kgwH21(i + vec2(1.0, 1.0)), f.x), f.y);
}
`;

const FLAME_FRAG = /* glsl */ `
uniform float uTime;
uniform float uGain;
varying vec2 vUv;
varying float vSeed;
varying float vFl;
${NOISE2_GLSL}
void main() {
  float y = vUv.y;
  float n = kgwVn(vec2(vUv.x * 3.0 + vSeed * 17.0, y * 3.0 - uTime * 2.6)) * 0.65
          + kgwVn(vec2(vUv.x * 7.0 - vSeed * 5.0, y * 6.0 - uTime * 4.3)) * 0.35;
  float x = (vUv.x - 0.5) * 2.0 + (n - 0.5) * 0.75 * y;
  float w = pow(max(1.0 - y, 0.0), 0.8) * smoothstep(0.0, 0.12, y) + 0.05 * (1.0 - y);
  float body = 1.0 - smoothstep(w * 0.4, w, abs(x));
  body *= 1.0 - smoothstep(0.35, 0.95, y + (n - 0.5) * 0.45);
  float core = (1.0 - smoothstep(0.0, w * 0.5, abs(x))) * (1.0 - smoothstep(0.05, 0.55, y));
  vec3 col = mix(vec3(0.85, 0.16, 0.02), vec3(1.0, 0.55, 0.1), smoothstep(0.0, 0.6, body));
  col = mix(col, vec3(1.0, 0.9, 0.62), core);
  col = mix(col, vec3(0.35, 0.45, 1.0), (1.0 - smoothstep(0.0, 0.08, y)) * 0.35);
  float a = body * uGain * vFl;
  if (a < 0.003) discard;
  gl_FragColor = vec4(col * a, 1.0);
}
`;

const HALO_VERT = /* glsl */ `
uniform vec3 uCenter;
uniform float uScale;
varying vec2 vUv;
void main() {
  vUv = uv;
  vec4 mv = modelViewMatrix * vec4(uCenter, 1.0);
  mv.xy += position.xy * uScale;
  gl_Position = projectionMatrix * mv;
}
`;

const HALO_FRAG = /* glsl */ `
uniform float uI;
uniform vec3 uC;
varying vec2 vUv;
void main() {
  float d = length(vUv - 0.5) * 2.0;
  float g = exp(-d * d * 4.0) * (1.0 - smoothstep(0.75, 1.0, d));
  gl_FragColor = vec4(uC * g * uI, 1.0);
}
`;

// The coal bed: char with glowing cracks that breathe.
const EMBER_VERT = /* glsl */ `
varying vec3 vP;
void main() {
  vP = position;
  gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0);
}
`;

const EMBER_FRAG = /* glsl */ `
uniform float uTime;
uniform float uEmber;
uniform float uHeat;
varying vec3 vP;
${NOISE2_GLSL}
void main() {
  float c = kgwVn(vP.xz * 11.0) * 0.6 + kgwVn(vP.xz * 23.0 + 3.1) * 0.4;
  float crack = smoothstep(0.5, 0.85, c);
  float pulse = 0.8 + 0.2 * sin(uTime * 1.7 + c * 12.0);
  vec3 glow = mix(vec3(0.9, 0.16, 0.02), vec3(1.0, 0.55, 0.12), crack);
  float g = uEmber * (0.2 + 0.8 * crack) * pulse * (0.6 + 0.4 * uHeat);
  gl_FragColor = vec4(vec3(0.045, 0.038, 0.034) + glow * g * 1.4, 1.0);
}
`;

// Sparks: each loops on its own clock (seed, speed, drift), rising, wandering, shrinking, cooling from gold to red.
// Only seeds under the fire's heat show, so a dying fire throws fewer.
const SPARK_VERT = /* glsl */ `
attribute vec3 aSpark;
uniform float uTime;
uniform float uHeat;
uniform float uFlare;
uniform float uSize;
varying float vLife;
void main() {
  float life = fract(uTime * aSpark.y + aSpark.x);
  float on = step(aSpark.x, uHeat * 0.85 + uFlare);
  vec3 p = position;
  p.y += 0.25 + life * (1.4 + 1.2 * aSpark.y + 1.5 * uFlare);
  float ph = aSpark.x * 40.0;
  p.x += sin(uTime * 2.3 + ph) * 0.12 * life + aSpark.z * life * 0.5;
  p.z += cos(uTime * 1.9 + ph * 1.3) * 0.12 * life;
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

const SMOKE_VERT = /* glsl */ `
attribute vec3 aPuff;
uniform float uTime;
uniform float uSize;
varying float vLife;
void main() {
  float life = fract(uTime * aPuff.y + aPuff.x);
  vec3 p = position;
  p.y += 0.6 + life * 2.6;
  p.x += aPuff.z * life * 0.6 + sin(uTime * 0.7 + aPuff.x * 20.0) * 0.15 * life;
  p.z += cos(uTime * 0.5 + aPuff.x * 13.0) * 0.15 * life;
  vec4 mv = modelViewMatrix * vec4(p, 1.0);
  gl_Position = projectionMatrix * mv;
  gl_PointSize = uSize * (0.4 + life * 1.2) / max(-mv.z, 0.1);
  vLife = life;
}
`;

const SMOKE_FRAG = /* glsl */ `
uniform float uSmoke;
uniform float uWarm;
varying float vLife;
void main() {
  vec2 d = gl_PointCoord - 0.5;
  float r = dot(d, d) * 4.0;
  if (r > 1.0) discard;
  float a = (1.0 - r) * (1.0 - r) * smoothstep(0.0, 0.15, vLife) * (1.0 - vLife) * uSmoke;
  vec3 c = mix(vec3(0.16, 0.16, 0.18), vec3(0.55, 0.28, 0.12), uWarm * (1.0 - vLife));
  gl_FragColor = vec4(c, a * 0.35);
}
`;

export function createFirePit(o: KgwFirePitOptions): KgwFirePit {
  const minimal = o.tier === "minimal";
  const lo = minimal || o.tier === "reduced";
  const hi = o.tier === "ultra" || o.tier === "cinematic";
  const island = o.style === "island";
  const P = PALETTES[o.style];
  const SEG = lo ? 7 : hi ? 14 : 10;
  const rnd = (key: string, salt: number): number => hash01(`firepit:${o.style}:${key}`, salt);
  const shadeOf = (hex: number, key: string, jit: number, out: THREE.Color): THREE.Color => out.setHex(hex).multiplyScalar(1 + jit * (rnd(key, 3) * 2 - 1));
  const solid = (g: THREE.BufferGeometry, hex: number, key: string, jit = 0.08): THREE.BufferGeometry => {
    shadeOf(hex, key, jit, _c2);
    return tint(g, (_, out) => out.copy(_c2));
  };

  const group = new THREE.Group();
  group.name = "kgw-firepit";
  const geos: THREE.BufferGeometry[] = [];
  const mats: THREE.Material[] = [];
  const parts: THREE.BufferGeometry[] = [];

  // ── the warm material (the fire's light on everything static) ──
  const U = {
    uKgwHeat: { value: 0 },
    uKgwEmber: { value: 0 },
    uKgwFake: { value: minimal ? 1 : 0.3 },
    uKgwFireC: { value: new THREE.Color(1.0, 0.45, 0.14) },
  };
  const warm = (m: THREE.MeshStandardMaterial): THREE.MeshStandardMaterial => {
    m.onBeforeCompile = (shader) => {
      Object.assign(shader.uniforms, U);
      shader.vertexShader = shader.vertexShader
        .replace("#include <common>", `#include <common>\n${WARM_VERT_PARS}`)
        .replace("#include <begin_vertex>", "#include <begin_vertex>\nvKgwP = position;\nvKgwN = objectNormal;");
      shader.fragmentShader = shader.fragmentShader
        .replace("#include <common>", `#include <common>\n${WARM_FRAG_PARS}`)
        .replace("#include <emissivemap_fragment>", WARM_FRAG);
    };
    m.customProgramCacheKey = () => "kgw-firepit-warm";
    mats.push(m);
    return m;
  };

  // ── the stone ring ──
  const R = island ? 0.8 : 0.72;
  /** A faceted rock: a dodecahedron with its corners pushed in and out (the same corner always moves the same way, so
   *  the faces stay closed), stretched, its underside flattened to sit. */
  const rock = (r: number, sx: number, sy: number, sz: number, key: string, detail: number): THREE.BufferGeometry => {
    const g = new THREE.DodecahedronGeometry(r, detail);
    g.deleteAttribute("normal");
    g.deleteAttribute("uv");
    const p = g.getAttribute("position");
    for (let i = 0; i < p.count; i++) {
      const x = p.getX(i), y = p.getY(i), z = p.getZ(i);
      const k = 0.8 + 0.35 * rnd(`${key}:${Math.round(x * 997)},${Math.round(y * 997)},${Math.round(z * 997)}`, 7);
      let ny = y * sy * k;
      if (ny < 0) ny *= 0.45;
      p.setXYZ(i, x * sx * k, ny, z * sz * k);
    }
    g.computeVertexNormals();
    return g;
  };
  const ringStone = (a: number, r: number, y: number, key: string, ringR: number): void => {
    const sy = island ? 0.72 : 0.78;
    const g = rock(r, island ? 1.1 : 1.25, sy, island ? 1.0 : 0.95, key, island && !lo ? 1 : 0);
    const base = P.stones[Math.floor(rnd(key, 4) * P.stones.length)] ?? P.stones[0] ?? 0x888888;
    shadeOf(base, key, 0.1, _c2);
    if (island) {
      // coral: pale and porous, freckled with darker pits
      const pos = g.getAttribute("position");
      tint(g, (i, out) => {
        const h = rnd(`${key}:p${Math.round(pos.getX(i) * 331)},${Math.round(pos.getY(i) * 331)},${Math.round(pos.getZ(i) * 331)}`, 9);
        out.copy(_c2).multiplyScalar(h < 0.22 ? 0.72 : 0.95 + 0.1 * h);
      });
    } else tint(g, (_, out) => out.copy(_c2));
    place(g, Math.cos(a) * ringR, y + r * sy * 0.35, Math.sin(a) * ringR, (rnd(key, 5) - 0.5) * 0.3, -a - Math.PI / 2, (rnd(key, 6) - 0.5) * 0.25);
    parts.push(g);
  };
  const NS = minimal ? 10 : island ? 11 : 13;
  for (let i = 0; i < NS; i++) {
    const key = `s${i}`;
    ringStone((i / NS) * TAU + (rnd(key, 1) - 0.5) * 0.18, 0.16 + 0.06 * rnd(key, 2), 0, key, R);
  }
  if (!minimal && !island) { // a second course over every other joint
    for (let i = 0; i < NS; i += 2) {
      const key = `t${i}`;
      ringStone(((i + 0.5) / NS) * TAU, 0.11 + 0.04 * rnd(key, 2), 0.13, key, R + 0.02);
    }
  }

  // the ash bed inside the ring
  parts.push(solid(place(new THREE.CircleGeometry(R - 0.1, SEG * 2), 0, 0.015, 0, -Math.PI / 2), P.ash, "ash", 0));

  // ── the fire's logs: a teepee and two crossed at its foot ──
  const NL = minimal ? 4 : 6;
  const dir = new THREE.Vector3();
  for (let i = 0; i < NL; i++) {
    const key = `l${i}`;
    const a = (i / NL) * TAU + 0.3 + (rnd(key, 1) - 0.5) * 0.3;
    const rb = 0.33 + 0.04 * rnd(key, 2);
    const bx = Math.cos(a) * rb, bz = Math.sin(a) * rb;
    const tx = Math.cos(a + 0.4) * 0.05, ty = 0.5 + 0.08 * rnd(key, 3), tz = Math.sin(a + 0.4) * 0.05;
    dir.set(tx - bx, ty - 0.02, tz - bz);
    const len = dir.length();
    const g = new THREE.CylinderGeometry(0.04, 0.055, len, lo ? 5 : 7, 1);
    g.translate(0, len / 2, 0);
    _q.setFromUnitVectors(UP, dir.normalize());
    _m.compose(_p.set(bx, 0.02, bz), _q, _s.set(1, 1, 1));
    g.applyMatrix4(_m);
    const pos = g.getAttribute("position");
    shadeOf(LOG_BARK, key, 0.12, _c2);
    const charC = new THREE.Color(LOG_CHAR);
    tint(g, (vi, out) => out.copy(_c2).lerp(charC, THREE.MathUtils.smoothstep(pos.getY(vi), 0.2, 0.45)));
    parts.push(g);
  }
  for (let i = 0; i < 2; i++) {
    const key = `x${i}`;
    const g = new THREE.CylinderGeometry(0.06, 0.06, 0.78, lo ? 6 : 8, 1);
    place(g, 0, 0.06 + i * 0.07, 0, 0, i * 1.7 + 0.4, Math.PI / 2);
    parts.push(solid(g, i ? LOG_CHAR : LOG_BARK, key, 0.1));
  }

  // ── benches (the island: driftwood) and the seats on them ──
  const seats: THREE.Vector3[] = [];
  const colliders: KgwBox[] = [{ minX: -(R + 0.25), maxX: R + 0.25, minZ: -(R + 0.25), maxZ: R + 0.25 }];
  const benchM = new THREE.Matrix4();
  for (let b = 0; b < 3; b++) {
    const key = `b${b}`;
    const th = -Math.PI / 2 + (b * TAU) / 3 + (rnd(key, 1) - 0.5) * 0.12;
    const cx = Math.cos(th) * BENCH_R, cz = Math.sin(th) * BENCH_R;
    const phi = -th - Math.PI / 2; // the bench's long axis (local x) runs along the tangent
    _e.set(0, phi, 0);
    _q.setFromEuler(_e);
    benchM.compose(_p.set(cx, 0, cz), _q, _s.set(1, 1, 1));
    const local: THREE.BufferGeometry[] = [];
    let seatY: number;
    if (!island) {
      shadeOf(P.bark, key, 0.08, _c2);
      const bark = _c2.clone(), cut = shadeOf(P.cut, key, 0.06, new THREE.Color());
      for (const sx of [-0.52, 0.52]) { // stumps, their sawn tops showing
        const g = new THREE.CylinderGeometry(0.13, 0.15, 0.2, SEG, 1);
        g.translate(sx, 0.1, 0);
        const n = g.getAttribute("normal");
        local.push(tint(g, (i, out) => out.copy(n.getY(i) > 0.9 ? cut : bark)));
      }
      const log = new THREE.CylinderGeometry(0.14, 0.14, 1.5, SEG + 2, 1);
      log.rotateZ(Math.PI / 2);
      log.translate(0, 0.33, 0);
      const ln = log.getAttribute("normal");
      local.push(tint(log, (i, out) => out.copy(Math.abs(ln.getX(i)) > 0.9 ? cut : bark)));
      local.push(solid(new THREE.BoxGeometry(1.42, 0.035, 0.2).translate(0, 0.46, 0), P.plank, `${key}p`, 0.06)); // the split face
      seatY = SEAT_Y;
    } else {
      const j = (s: number): number => (rnd(key, s) - 0.5) * 0.1;
      const curve = new THREE.CatmullRomCurve3([
        new THREE.Vector3(-0.85, 0.15 + j(2), j(3)), new THREE.Vector3(-0.3, 0.18, -0.06 + j(4)),
        new THREE.Vector3(0.3, 0.18, 0.05 + j(5)), new THREE.Vector3(0.85, 0.13 + j(6), j(7)),
      ]);
      const tube = new THREE.TubeGeometry(curve, lo ? 8 : 16, 0.16, lo ? 6 : 9, false);
      const tp = tube.getAttribute("position");
      const pale = new THREE.Color(P.cut), dark = shadeOf(P.bark, key, 0.06, new THREE.Color());
      const streak = rnd(key, 8) * 6;
      local.push(tint(tube, (i, out) => { // weathered streaks along the grain
        const s = 0.5 + 0.5 * Math.sin(Math.atan2(tp.getZ(i), tp.getY(i) - 0.16) * 5 + streak);
        out.copy(dark).lerp(pale, s * 0.7);
      }));
      for (const end of [0, 1] as const) { // rounded, sea-worn ends
        const pt = curve.getPoint(end);
        local.push(solid(new THREE.SphereGeometry(0.155, lo ? 6 : 8, lo ? 4 : 6).scale(0.55, 1, 1).translate(pt.x, pt.y, pt.z), P.cut, `${key}e${end}`, 0.05));
      }
      // a broken-off branch stub near one end
      const stub = new THREE.CylinderGeometry(0.04, 0.07, 0.34, lo ? 5 : 7, 1);
      stub.translate(0, 0.17, 0);
      place(stub, 0.55, 0.22, 0.05, 0.5, 0, -0.7);
      local.push(solid(stub, P.bark, `${key}s`, 0.05));
      seatY = DRIFT_SEAT_Y;
    }
    for (const g of local) parts.push(g.applyMatrix4(benchM));
    const tx = -Math.sin(th), tz = Math.cos(th);
    for (const s of [-0.38, 0.38]) seats.push(new THREE.Vector3(cx + tx * s, seatY, cz + tz * s));
    const ex = Math.abs(Math.cos(phi)) * 0.8 + Math.abs(Math.sin(phi)) * 0.22;
    const ez = Math.abs(Math.sin(phi)) * 0.8 + Math.abs(Math.cos(phi)) * 0.22;
    colliders.push({ minX: cx - ex, maxX: cx + ex, minZ: cz - ez, maxZ: cz + ez });
  }

  const staticGeo = merge(parts);
  geos.push(staticGeo);
  const staticMesh = new THREE.Mesh(staticGeo, warm(new THREE.MeshStandardMaterial({ vertexColors: true, roughness: 0.92, metalness: 0 })));
  staticMesh.name = "kgw-firepit-stones";
  staticMesh.matrixAutoUpdate = false;
  group.add(staticMesh);

  // ── the trampled clearing (the island: a darker sand pit), fading out at its rim ──
  {
    const RG = island ? 1.6 : 2.9;
    const g = new THREE.CircleGeometry(RG, lo ? 28 : 44);
    g.rotateX(-Math.PI / 2);
    g.deleteAttribute("uv");
    const p = g.getAttribute("position");
    const c = new Float32Array(p.count * 4);
    const base = new THREE.Color(P.ground), scorch = new THREE.Color(P.ash);
    for (let i = 0; i < p.count; i++) {
      const r = Math.hypot(p.getX(i), p.getZ(i));
      _c.copy(base).lerp(scorch, 1 - THREE.MathUtils.smoothstep(r, R, R + 0.7));
      c[i * 4] = _c.r;
      c[i * 4 + 1] = _c.g;
      c[i * 4 + 2] = _c.b;
      c[i * 4 + 3] = P.groundA * (1 - THREE.MathUtils.smoothstep(r, RG * 0.72, RG));
    }
    g.setAttribute("color", new THREE.BufferAttribute(c, 4));
    g.translate(0, 0.01, 0);
    geos.push(g);
    const m = warm(new THREE.MeshStandardMaterial({
      vertexColors: true, transparent: true, depthWrite: false, roughness: 1, metalness: 0,
      polygonOffset: true, polygonOffsetFactor: -1, polygonOffsetUnits: -1,
    }));
    const disc = new THREE.Mesh(g, m);
    disc.name = "kgw-firepit-ground";
    disc.renderOrder = -1;
    disc.matrixAutoUpdate = false;
    group.add(disc);
  }

  // ── the coal bed ──
  const emberU = { uTime: { value: 0 }, uEmber: { value: 0 }, uHeat: { value: 0 } };
  {
    const g = new THREE.SphereGeometry(0.4, lo ? 12 : 18, lo ? 4 : 6, 0, TAU, 0, Math.PI / 2);
    g.scale(1, 0.22, 1);
    g.translate(0, 0.005, 0);
    geos.push(g);
    const m = new THREE.ShaderMaterial({ uniforms: emberU, vertexShader: EMBER_VERT, fragmentShader: EMBER_FRAG });
    mats.push(m);
    const bed = new THREE.Mesh(g, m);
    bed.name = "kgw-firepit-embers";
    bed.matrixAutoUpdate = false;
    group.add(bed);
  }

  // ── the flames ──
  const flameU = { uTime: { value: 0 }, uHeat: { value: 0 }, uFlare: { value: 0 }, uGain: { value: 0 } };
  const flames = (() => {
    const tongues: { x: number; z: number; w: number; h: number }[] = [{ x: 0, z: 0, w: 0.62, h: 1.15 }];
    const extra = minimal ? 3 : hi ? 8 : 6;
    for (let i = 0; i < extra; i++) {
      const key = `f${i}`;
      const a = (i / extra) * TAU + 0.5 + (rnd(key, 1) - 0.5) * 0.5;
      const r = 0.12 + 0.09 * rnd(key, 2);
      tongues.push({ x: Math.cos(a) * r, z: Math.sin(a) * r, w: 0.34 + 0.14 * rnd(key, 3), h: 0.58 + 0.32 * rnd(key, 4) });
    }
    const n = tongues.length;
    const pos = new Float32Array(n * 12), uv = new Float32Array(n * 8), cen = new Float32Array(n * 12), seed = new Float32Array(n * 8);
    const idx: number[] = [];
    tongues.forEach((tg, i) => {
      const s = rnd(`fs${i}`, 5);
      for (let c = 0; c < 4; c++) {
        const sx = c & 1 ? 0.5 : -0.5, sy = c & 2 ? 1 : 0, v = i * 4 + c;
        pos[v * 3] = sx * tg.w; pos[v * 3 + 1] = sy * tg.h; pos[v * 3 + 2] = 0;
        uv[v * 2] = sx + 0.5; uv[v * 2 + 1] = sy;
        cen[v * 3] = tg.x; cen[v * 3 + 1] = 0.06; cen[v * 3 + 2] = tg.z;
        seed[v * 2] = s; seed[v * 2 + 1] = 0;
      }
      const b = i * 4;
      idx.push(b, b + 1, b + 2, b + 2, b + 1, b + 3);
    });
    const g = new THREE.BufferGeometry();
    g.setAttribute("position", new THREE.BufferAttribute(pos, 3));
    g.setAttribute("uv", new THREE.BufferAttribute(uv, 2));
    g.setAttribute("aCenter", new THREE.BufferAttribute(cen, 3));
    g.setAttribute("aSeed", new THREE.BufferAttribute(seed, 2));
    g.setIndex(idx);
    geos.push(g);
    const m = new THREE.ShaderMaterial({
      uniforms: flameU, vertexShader: FLAME_VERT, fragmentShader: FLAME_FRAG,
      transparent: true, depthWrite: false, blending: THREE.AdditiveBlending, side: THREE.DoubleSide,
    });
    mats.push(m);
    const mesh = new THREE.Mesh(g, m);
    mesh.name = "kgw-firepit-flames";
    mesh.frustumCulled = false; // the quads are placed in the shader
    mesh.renderOrder = 3;
    mesh.matrixAutoUpdate = false;
    mesh.visible = false;
    group.add(mesh);
    return mesh;
  })();

  // ── the halo over the flames ──
  const haloU = { uCenter: { value: new THREE.Vector3(0, 0.65, 0) }, uScale: { value: 1.7 }, uI: { value: 0 }, uC: { value: new THREE.Color(1.0, 0.55, 0.2) } };
  const halo = (() => {
    const g = new THREE.PlaneGeometry(1, 1);
    geos.push(g);
    const m = new THREE.ShaderMaterial({
      uniforms: haloU, vertexShader: HALO_VERT, fragmentShader: HALO_FRAG,
      transparent: true, depthWrite: false, blending: THREE.AdditiveBlending,
    });
    mats.push(m);
    const mesh = new THREE.Mesh(g, m);
    mesh.name = "kgw-firepit-halo";
    mesh.frustumCulled = false;
    mesh.renderOrder = 2;
    mesh.matrixAutoUpdate = false;
    mesh.visible = false;
    group.add(mesh);
    return mesh;
  })();

  // ── sparks ──
  const sparkU = { uTime: { value: 0 }, uHeat: { value: 0 }, uFlare: { value: 0 }, uSize: { value: 30 } };
  const sparks = (() => {
    const n = minimal ? 14 : lo ? 26 : hi ? 64 : 40;
    const pos = new Float32Array(n * 3), sp = new Float32Array(n * 3);
    for (let i = 0; i < n; i++) {
      const key = `k${i}`;
      const a = rnd(key, 1) * TAU, r = 0.25 * Math.sqrt(rnd(key, 2));
      pos[i * 3] = Math.cos(a) * r; pos[i * 3 + 1] = 0; pos[i * 3 + 2] = Math.sin(a) * r;
      sp[i * 3] = (i + 0.5) / n; // the seeds spread evenly, so the count follows the heat smoothly
      sp[i * 3 + 1] = 0.25 + 0.3 * rnd(key, 3);
      sp[i * 3 + 2] = (rnd(key, 4) - 0.5) * 0.6;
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
    pts.name = "kgw-firepit-sparks";
    pts.frustumCulled = false;
    pts.renderOrder = 4;
    pts.matrixAutoUpdate = false;
    pts.visible = false;
    group.add(pts);
    return pts;
  })();

  // ── smoke (not on the minimal tier) ──
  const smokeU = { uTime: { value: 0 }, uSize: { value: 260 }, uSmoke: { value: 0 }, uWarm: { value: 0 } };
  const smoke = minimal ? null : (() => {
    const n = hi ? 12 : 8;
    const pos = new Float32Array(n * 3), pf = new Float32Array(n * 3);
    for (let i = 0; i < n; i++) {
      const key = `m${i}`;
      pos[i * 3] = (rnd(key, 1) - 0.5) * 0.3; pos[i * 3 + 1] = 0; pos[i * 3 + 2] = (rnd(key, 2) - 0.5) * 0.3;
      pf[i * 3] = (i + rnd(key, 3) * 0.5) / n;
      pf[i * 3 + 1] = 0.1 + 0.06 * rnd(key, 4);
      pf[i * 3 + 2] = (rnd(key, 5) - 0.3) * 0.8; // a light drift one way, as if on a breeze
    }
    const g = new THREE.BufferGeometry();
    g.setAttribute("position", new THREE.BufferAttribute(pos, 3));
    g.setAttribute("aPuff", new THREE.BufferAttribute(pf, 3));
    geos.push(g);
    const m = new THREE.ShaderMaterial({ uniforms: smokeU, vertexShader: SMOKE_VERT, fragmentShader: SMOKE_FRAG, transparent: true, depthWrite: false });
    mats.push(m);
    const pts = new THREE.Points(g, m);
    pts.name = "kgw-firepit-smoke";
    pts.frustumCulled = false;
    pts.renderOrder = 1;
    pts.matrixAutoUpdate = false;
    pts.visible = false;
    group.add(pts);
    return pts;
  })();

  // ── the firelight (not on the minimal tier: the warm shader carries it there) ──
  const fireLight = minimal ? null : new THREE.PointLight(0xff8a3d, 0, LIGHT_RANGE, 2);
  if (fireLight) {
    fireLight.name = "kgw-firepit-light";
    fireLight.position.set(0, FIRE_Y, 0);
    group.add(fireLight);
  }

  // ── the crackle ──
  interface Crackle { ctx: AudioContext; out: GainNode; fx: GainNode; noise: AudioBuffer; bed: AudioBufferSourceNode; timer: number; ahead: number; gain: number }
  let crackle: Crackle | null = null;
  let volume = 1;

  const pop = (c: Crackle, at: number): void => {
    const s = c.ctx.createBufferSource();
    s.buffer = c.noise;
    const f = c.ctx.createBiquadFilter();
    f.type = "bandpass";
    f.frequency.value = 900 + Math.random() * 3800;
    f.Q.value = 0.8 + Math.random() * 2;
    const g = c.ctx.createGain();
    const big = Math.random() < 0.12;
    const peak = big ? 0.9 : 0.25 + Math.random() * 0.35;
    const dur = big ? 0.05 + Math.random() * 0.05 : 0.008 + Math.random() * 0.025;
    g.gain.setValueAtTime(0, at);
    g.gain.linearRampToValueAtTime(peak, at + 0.0015);
    g.gain.exponentialRampToValueAtTime(0.0008, at + dur);
    s.connect(f).connect(g).connect(c.out);
    s.start(at, Math.random() * 1.8, dur + 0.02);
  };

  /** A filtered noise swell through the effects bus: the whoomp of catching, the hiss of going out. */
  const swell = (c: Crackle, type: BiquadFilterType, f0: number, f1: number, peak: number, rise: number, len: number): void => {
    const at = c.ctx.currentTime + 0.01;
    const s = c.ctx.createBufferSource();
    s.buffer = c.noise;
    s.loop = true;
    const f = c.ctx.createBiquadFilter();
    f.type = type;
    f.frequency.setValueAtTime(f0, at);
    f.frequency.exponentialRampToValueAtTime(f1, at + len);
    const g = c.ctx.createGain();
    g.gain.setValueAtTime(0.0001, at);
    g.gain.exponentialRampToValueAtTime(peak, at + rise);
    g.gain.exponentialRampToValueAtTime(0.0001, at + len);
    s.connect(f).connect(g).connect(c.fx);
    s.start(at);
    s.stop(at + len + 0.05);
  };

  function startCrackle(): void {
    if (crackle || disposed || typeof AudioContext === "undefined") return;
    let ctx: AudioContext;
    try { ctx = new AudioContext(); } catch { return; }
    const out = ctx.createGain();
    out.gain.value = 0;
    out.connect(ctx.destination);
    const fx = ctx.createGain();
    fx.gain.value = 0.5 * volume;
    fx.connect(ctx.destination);
    const noise = ctx.createBuffer(1, Math.round(ctx.sampleRate * 2), ctx.sampleRate);
    const ch = noise.getChannelData(0);
    for (let i = 0; i < ch.length; i++) ch[i] = Math.random() * 2 - 1;
    const bed = ctx.createBufferSource();
    bed.buffer = noise;
    bed.loop = true;
    const lp = ctx.createBiquadFilter();
    lp.type = "lowpass";
    lp.frequency.value = 320;
    lp.Q.value = 0.4;
    const roar = ctx.createGain();
    roar.gain.value = 0.22;
    bed.connect(lp).connect(roar).connect(out);
    const hp = ctx.createBiquadFilter();
    hp.type = "highpass";
    hp.frequency.value = 2600;
    const hiss = ctx.createGain();
    hiss.gain.value = 0.012;
    bed.connect(hp).connect(hiss).connect(out);
    bed.start();
    const c: Crackle = { ctx, out, fx, noise, bed, timer: 0, ahead: ctx.currentTime, gain: -1 };
    // pops scheduled a little ahead of the audio clock, as a Poisson stream whose rate follows the fire
    c.timer = window.setInterval(() => {
      if (c.ctx.state === "suspended") { void c.ctx.resume().catch(() => {}); return; }
      const now = c.ctx.currentTime;
      if (c.ahead < now) c.ahead = now;
      const rate = 2 + 22 * heat + 3 * ember;
      while (c.ahead < now + 0.25) {
        c.ahead += -Math.log(1 - Math.random()) / rate;
        if (heat > 0.02 || Math.random() < ember * 0.5) pop(c, c.ahead);
      }
    }, 100);
    if (ctx.state === "suspended") void ctx.resume().catch(() => {});
    crackle = c;
  }

  function stopCrackle(): void {
    const c = crackle;
    if (!c) return;
    crackle = null;
    window.clearInterval(c.timer);
    try { c.bed.stop(); } catch { /* already stopped */ }
    if (c.ctx.state !== "closed") void c.ctx.close().catch(() => {});
  }

  // ── state ──
  let lit = false;
  let heat = 0; // the flames, 0..1
  let ember = 0; // the coals, 0..1
  let flare = 0; // the catch, 1 at lighting and fading fast
  let smokeBurst = 0; // the billow when put out
  let time = 0;
  let disposed = false;

  return {
    group,
    seats,
    colliders,
    radius: R + 0.25,
    get lit() { return lit; },
    light(on: boolean): void {
      if (disposed || on === lit) return;
      lit = on;
      if (on) {
        flare = 1;
        startCrackle();
        if (crackle) swell(crackle, "lowpass", 180, 1600, 0.55, 0.14, 0.9);
      } else {
        smokeBurst = 1;
        if (crackle) swell(crackle, "highpass", 2400, 1400, 0.16, 0.05, 1.5);
      }
    },
    update(t: number, dt: number, motion: boolean): void {
      if (disposed) return;
      const k = Math.min(0.1, Math.max(0, dt));
      if (lit) {
        heat = motion ? Math.min(1, heat + k / 0.9) : 1;
        ember = motion ? Math.min(1, ember + k / 3) : 1;
      } else {
        heat = motion ? Math.max(0, heat - k / 2.4) : 0;
        if (heat < 0.25) ember = Math.max(0, ember - k / EMBER_S);
      }
      flare = motion ? flare * Math.exp(-k * 2.2) : 0;
      if (flare < 0.002) flare = 0;
      smokeBurst = Math.max(0, smokeBurst - k / 8);
      if (motion) time = t;
      const n1 = motion ? noise1(t * 6.1) : 0;
      const n2 = motion ? noise1(t * 15.7 + 3.1) : 0;
      const f = 0.86 + 0.1 * n1 + 0.05 * n2;

      flameU.uTime.value = time;
      flameU.uHeat.value = heat;
      flameU.uFlare.value = flare;
      flameU.uGain.value = 1.7 * Math.min(1, heat * 1.6) * f;
      flames.visible = heat > 0.01;

      const hI = 0.42 * heat * f * (1 + 0.8 * flare) + 0.07 * ember;
      haloU.uI.value = hI;
      halo.visible = hI > 0.003;

      U.uKgwHeat.value = heat * f * (1 + 0.5 * flare);
      U.uKgwEmber.value = ember * (0.9 + 0.1 * f);
      emberU.uTime.value = time;
      emberU.uEmber.value = ember;
      emberU.uHeat.value = heat;
      if (fireLight) fireLight.intensity = LIGHT_I * (heat * f * (1 + 0.6 * flare) + 0.1 * ember);

      sparkU.uTime.value = time;
      sparkU.uHeat.value = heat;
      sparkU.uFlare.value = flare;
      sparks.visible = motion && heat > 0.03;

      if (smoke) {
        const level = 0.3 * heat + 0.9 * smokeBurst * Math.min(1, ember * 3);
        smokeU.uTime.value = time;
        smokeU.uSmoke.value = level;
        smokeU.uWarm.value = Math.max(heat, ember * 0.5);
        smoke.visible = motion && level > 0.01;
      }

      const c = crackle;
      if (c) {
        if (!lit && ember <= 0 && heat <= 0) stopCrackle();
        else {
          const target = 0.5 * volume * Math.min(1, heat + 0.15 * ember);
          if (Math.abs(target - c.gain) > 0.01) {
            c.gain = target;
            c.out.gain.setTargetAtTime(target, c.ctx.currentTime, 0.25);
          }
        }
      }
    },
    startCrackle,
    stopCrackle,
    setCrackleVolume(v: number): void {
      volume = Math.min(1, Math.max(0, Number.isFinite(v) ? v : 0));
      const c = crackle;
      if (c) c.fx.gain.setTargetAtTime(0.5 * volume, c.ctx.currentTime, 0.1);
    },
    probe(): KgwFirePitProbe {
      return { lit, heat, ember, crackle: crackle !== null, light: fireLight?.intensity ?? 0 };
    },
    dispose(): void {
      if (disposed) return;
      stopCrackle();
      disposed = true;
      group.removeFromParent();
      fireLight?.dispose();
      for (const g of geos) g.dispose();
      for (const m of mats) m.dispose();
    },
  };
}
