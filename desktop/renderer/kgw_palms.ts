// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_palms.ts - P-WORLDS.KG6 (ADR-0712): the Island style's knowledge palms. buildPalms draws a
// palmForest (kgw_model) forest: ringed, gently curved trunks with a fibrous crown shaft and a cluster of coconuts,
// crowns of drooping pinnate fronds cut from geometry (no alpha, no image), a glowing midrib on every frond that
// carries a leaf and a thin glowing stem to every leaflet and coconut leaf, and the vines: every vine or root vein of
// the graph hangs as a sagging liana from palm to palm (round the back of the grove between trees, never through the
// house), a dark rope with glowing strands wound around it. Three draw calls: the wood (trunks, crown shafts,
// coconuts, lianas), the fronds (and the lianas' leaves), and the glow (the scene's vein material). The fronds sway a
// little while motion is on; the glowing leaves themselves are the scene's (it draws them at each leaf's pos).

import * as THREE from "three";
import { CABIN_WING_X } from "./kgw_cabin.ts";
import { frondAt, hash01, type KgwForest, type KgwPalm, type Vec3 } from "./kgw_model.ts";
import { BUMP_GLSL, NOISE_GLSL } from "./kgw_noise.ts";
import type { PerfTier } from "./perf_tier.ts";

export interface KgwPalms { group: THREE.Group; update(tSec: number, motion: boolean): void; dispose(): void }

const TAU = Math.PI * 2;
const UP = new THREE.Vector3(0, 1, 0);
const X_AXIS = new THREE.Vector3(1, 0, 0);
/** kgw_scene's moon: a frond between the eye and the moon glows through. */
const MOON_DIR = new THREE.Vector3(-0.4, 0.3, -0.87).normalize();
const MOON_COLOR = new THREE.Color("#b8c8ff");
/** kgw_scene's HOUSE ellipse (the cabin, its wing, porch and steps): no liana hangs through it. */
const HOUSE = { cx: (CABIN_WING_X + 0.35 - 3.9) / 2, cz: 1.05, rx: 9.4, rz: 6.8 };
/** aKgw.y of the wood mesh: what the surface is. */
const TRUNK = 0, ROPE = 1, NUT = 2, FIBRE = 3;

/** Geometry built straight into flat arrays, one mesh per material. Wood and fronds fill color and aKgw; the glow
 *  fills uv, aLen and aSeed (what the scene's vein shader reads). */
class Acc {
  readonly pos: number[] = [];
  readonly nor: number[] = [];
  readonly col: number[] = [];
  readonly kgw: number[] = [];
  readonly uv: number[] = [];
  readonly len: number[] = [];
  readonly seed: number[] = [];
  readonly idx: number[] = [];
  get count(): number { return this.pos.length / 3; }
  vert(p: THREE.Vector3, n: THREE.Vector3): number {
    this.pos.push(p.x, p.y, p.z);
    this.nor.push(n.x, n.y, n.z);
    return this.count - 1;
  }
  build(): THREE.BufferGeometry | null {
    if (!this.idx.length) return null;
    const g = new THREE.BufferGeometry();
    g.setAttribute("position", new THREE.Float32BufferAttribute(this.pos, 3));
    g.setAttribute("normal", new THREE.Float32BufferAttribute(this.nor, 3));
    if (this.col.length) g.setAttribute("color", new THREE.Float32BufferAttribute(this.col, 3));
    if (this.kgw.length) g.setAttribute("aKgw", new THREE.Float32BufferAttribute(this.kgw, 3));
    if (this.uv.length) g.setAttribute("uv", new THREE.Float32BufferAttribute(this.uv, 2));
    if (this.len.length) g.setAttribute("aLen", new THREE.Float32BufferAttribute(this.len, 1));
    if (this.seed.length) g.setAttribute("aSeed", new THREE.Float32BufferAttribute(this.seed, 1));
    g.setIndex(this.idx);
    g.computeBoundingSphere();
    return g;
  }
}

type TubeLook = { color: THREE.Color; kind: number } | { seed: number };

/** A tube through `pts` on parallel-transported frames, radius rad(u) for u 0..1 along. Solid: color and aKgw
 *  (metres along, kind, u). Glow: uv.x = u, aLen = its length (packets keep one speed), aSeed = its phase. */
function tube(acc: Acc, pts: readonly THREE.Vector3[], radial: number, rad: (u: number) => number, look: TubeLook): void {
  const n = pts.length;
  if (n < 2) return;
  const cum: number[] = [0];
  for (let i = 1; i < n; i++) cum.push(cum[i - 1]! + pts[i]!.distanceTo(pts[i - 1]!));
  const total = Math.max(cum[n - 1]!, 1e-4);
  const T = new THREE.Vector3(), N = new THREE.Vector3(), B = new THREE.Vector3(), d = new THREE.Vector3(), p = new THREE.Vector3();
  const base = acc.count;
  for (let i = 0; i < n; i++) {
    T.subVectors(pts[Math.min(i + 1, n - 1)]!, pts[Math.max(i - 1, 0)]!).normalize();
    if (i > 0) N.addScaledVector(T, -N.dot(T));
    if (i === 0 || N.lengthSq() < 1e-8) N.crossVectors(T, Math.abs(T.y) < 0.9 ? UP : X_AXIS);
    N.normalize();
    B.crossVectors(T, N);
    const u = cum[i]! / total, r = rad(u);
    for (let j = 0; j <= radial; j++) {
      const a = (j / radial) * TAU;
      d.copy(N).multiplyScalar(-Math.cos(a)).addScaledVector(B, Math.sin(a));
      acc.vert(p.copy(pts[i]!).addScaledVector(d, r), d);
      if ("seed" in look) { acc.uv.push(u, j / radial); acc.len.push(total); acc.seed.push(look.seed); }
      else { acc.col.push(look.color.r, look.color.g, look.color.b); acc.kgw.push(cum[i]!, look.kind, u); }
    }
  }
  for (let i = 0; i < n - 1; i++) for (let j = 0; j < radial; j++) {
    const a = base + i * (radial + 1) + j, b = a + radial + 1;
    acc.idx.push(a, b, a + 1, b, b + 1, a + 1);
  }
}

/** A copy of `g` (a unit sphere) scaled and moved into the wood mesh. */
function blob(acc: Acc, g: THREE.BufferGeometry, at: THREE.Vector3, s: THREE.Vector3, color: THREE.Color, kind: number): void {
  const P = g.getAttribute("position"), Nn = g.getAttribute("normal"), I = g.getIndex();
  const base = acc.count;
  const p = new THREE.Vector3(), n = new THREE.Vector3();
  for (let i = 0; i < P.count; i++) {
    acc.vert(p.fromBufferAttribute(P, i).multiply(s).add(at), n.fromBufferAttribute(Nn, i).divide(s).normalize());
    acc.col.push(color.r, color.g, color.b);
    acc.kgw.push(0, kind, 1);
  }
  if (I) for (let i = 0; i < I.count; i++) acc.idx.push(base + I.getX(i));
  else for (let i = 0; i < P.count; i++) acc.idx.push(base + i);
}

interface FrondLook { leaflets: number; rows: 2 | 3; color: THREE.Color; tipColor: THREE.Color; phase: number; droop: number }

/** A pinnate frond on frondAt's arch from `from` to `tip`: a narrow midrib strip and a leaflet each side per step,
 *  longest mid-frond, folded up into a shallow V and drooping more toward the tip. aKgw: (sway weight, phase, u). */
function frond(acc: Acc, from: Vec3, tip: Vec3, k: FrondLook): void {
  const len = Math.hypot(tip[0] - from[0], tip[1] - from[1], tip[2] - from[2]);
  const P = new THREE.Vector3(), Q = new THREE.Vector3(), t = new THREE.Vector3(), side = new THREE.Vector3(), dir = new THREE.Vector3();
  const nrm = new THREE.Vector3(), v = new THREE.Vector3(), mid = new THREE.Vector3(), end = new THREE.Vector3(), c = new THREE.Color(), c2 = new THREE.Color();
  const at = (u: number, out: THREE.Vector3): THREE.Vector3 => {
    const q = frondAt(from, tip, Math.min(1, Math.max(0, u)));
    return out.set(q[0], q[1], q[2]);
  };
  const frame = (u: number): void => {
    t.subVectors(at(u + 0.015, Q), at(u - 0.015, P)).normalize();
    at(u, P);
    side.crossVectors(t, UP);
    if (side.lengthSq() < 1e-6) side.copy(X_AXIS);
    side.normalize();
  };
  const push = (p: THREE.Vector3, n: THREE.Vector3, col: THREE.Color, sway: number, u: number): number => {
    const i = acc.vert(p, n);
    acc.col.push(col.r, col.g, col.b);
    acc.kgw.push(sway, k.phase, u);
    return i;
  };
  // the midrib: a narrow strip facing up, paler than the leaflets
  const m = Math.max(4, k.leaflets);
  let prev = -1;
  for (let i = 0; i <= m; i++) {
    const u = i / m;
    frame(u);
    nrm.crossVectors(side, t).normalize();
    const w = 0.035 * (1 - 0.6 * u);
    c.copy(k.color).lerp(k.tipColor, u * 0.6).multiplyScalar(1.3);
    const a = push(v.copy(P).addScaledVector(side, -w), nrm, c, u * u, u);
    push(v.copy(P).addScaledVector(side, w), nrm, c, u * u, u);
    if (prev >= 0) acc.idx.push(prev, a, prev + 1, a, a + 1, prev + 1);
    prev = a;
  }
  const fold = 0.35 - k.droop * 0.6;
  for (let i = 0; i < k.leaflets; i++) {
    const u = 0.1 + (0.88 * (i + 0.5)) / k.leaflets;
    frame(u);
    const ll = len * 0.3 * Math.pow(Math.sin(Math.PI * (0.12 + 0.86 * u)), 0.6) + 0.08;
    const w = Math.max(0.03, 0.07 * (len / 3.5) * (1 - 0.45 * u));
    const drop = ll * (0.3 + 0.5 * u) * (0.6 + k.droop);
    c.copy(k.color).lerp(k.tipColor, u * u).multiplyScalar(0.85);
    c2.copy(k.color).lerp(k.tipColor, Math.min(1, u * u + 0.25)).multiplyScalar(1.1);
    const sway = u * u, swayTip = u * u + 0.1 * ll;
    for (const s of [-1, 1]) {
      dir.copy(side).multiplyScalar(s * Math.cos(fold)).addScaledVector(UP, Math.sin(fold)).addScaledVector(t, 0.45).normalize();
      end.copy(P).addScaledVector(dir, ll);
      end.y -= drop;
      nrm.crossVectors(dir, t).normalize();
      if (nrm.y < 0) nrm.negate();
      const b0 = push(v.copy(P).addScaledVector(t, -w), nrm, c, sway, u);
      const b1 = push(v.copy(P).addScaledVector(t, w * 0.6), nrm, c, sway, u);
      if (k.rows === 3) {
        mid.copy(P).addScaledVector(dir, ll * 0.5);
        mid.y -= drop * 0.3;
        const m0 = push(v.copy(mid).addScaledVector(t, -w * 0.7), nrm, c2, (sway + swayTip) / 2, u);
        const m1 = push(v.copy(mid).addScaledVector(t, w * 0.5), nrm, c2, (sway + swayTip) / 2, u);
        const e = push(end, nrm, c2, swayTip, u);
        acc.idx.push(b0, b1, m1, b0, m1, m0, m0, m1, e);
      } else {
        const e0 = push(v.copy(end).addScaledVector(t, -w * 0.25), nrm, c2, swayTip, u);
        const e1 = push(v.copy(end).addScaledVector(t, w * 0.25), nrm, c2, swayTip, u);
        acc.idx.push(b0, b1, e1, b0, e1, e0);
      }
    }
  }
}

/** A small hanging leaf (a diamond) on a liana. */
function lianaLeaf(acc: Acc, at: THREE.Vector3, ang: number, size: number, color: THREE.Color, phase: number): void {
  const r = new THREE.Vector3(Math.cos(ang), 0, Math.sin(ang));
  const n = new THREE.Vector3(Math.sin(ang), 0.35, -Math.cos(ang)).normalize();
  const base = acc.count;
  const corners = [
    at.clone(),
    at.clone().addScaledVector(r, size * 0.42).add(new THREE.Vector3(0, -size * 0.45, 0)),
    at.clone().add(new THREE.Vector3(0, -size, 0)),
    at.clone().addScaledVector(r, -size * 0.42).add(new THREE.Vector3(0, -size * 0.45, 0)),
  ];
  corners.forEach((p, i) => {
    acc.vert(p, n);
    acc.col.push(color.r, color.g, color.b);
    acc.kgw.push(i === 0 ? 0.15 : 0.3, phase, 0.5);
  });
  acc.idx.push(base, base + 1, base + 2, base, base + 2, base + 3);
}

/** Points wound round a curve (a strand round a rope): `radius` off it, a turn every `pitch` metres. */
function helix(pts: readonly THREE.Vector3[], radius: number, phase: number, pitch: number): THREE.Vector3[] {
  const out: THREE.Vector3[] = [];
  const T = new THREE.Vector3(), N = new THREE.Vector3(), B = new THREE.Vector3(), p = new THREE.Vector3();
  let along = 0;
  const sub = 3;
  for (let i = 0; i < pts.length - 1; i++) {
    const a = pts[i]!, b = pts[i + 1]!;
    T.subVectors(b, a);
    const seg = T.length();
    T.normalize();
    N.crossVectors(T, Math.abs(T.y) < 0.95 ? UP : X_AXIS).normalize();
    B.crossVectors(N, T);
    for (let k = 0; k < sub || (i === pts.length - 2 && k === sub); k++) {
      const f = k / sub;
      const th = phase + (TAU * (along + seg * f)) / pitch;
      p.copy(a).lerp(b, f);
      out.push(p.clone().addScaledVector(N, Math.cos(th) * radius).addScaledVector(B, Math.sin(th) * radius));
    }
    along += seg;
  }
  return out;
}

const WOOD_FNS = /* glsl */ `
varying vec3 vKgwA;
varying vec3 vKgwW;
// The surface of the palm wood mesh, a multiplier on the vertex colour; h: a height for the bump.
vec3 kgwPalmWood(out float h, out float rough) {
  // one exit, every value set first: ANGLE's HLSL compiler flags early returns as a possibly unset result
  h = 0.0; rough = 0.9;
  vec3 res = vec3(1.0);
  float along = vKgwA.x, kind = vKgwA.y, u = vKgwA.z;
  vec3 w = vKgwW;
  if (kind < 0.5) {
    // leaf-scar rings every 16 cm or so, a little irregular, fading to their mean once sub-pixel; long fibres between
    float rc = along * 6.2 + (kgwNoise(w.xz * 5.0 + along * 0.7) - 0.5) * 0.45;
    float fw = fwidth(rc);
    float fr = fract(rc);
    float groove = (1.0 - smoothstep(0.03, 0.16 + fw, min(fr, 1.0 - fr))) * clamp(0.15 / (0.15 + fw), 0.0, 1.0);
    float swell = sin(fr * 3.14159);
    float fib = kgwNoise(vec2((w.x - w.z) * 11.0, along * 1.3));
    vec3 t = vec3(0.8 + 0.3 * fib) * (0.92 + 0.12 * swell) * (1.0 - 0.45 * groove);
    // the crown shaft under the fronds is fibrous and browner; the foot is damp from the sand
    t = mix(t, vec3(0.62, 0.48, 0.32) * (0.7 + 0.5 * fib), smoothstep(0.86, 0.97, u));
    t *= mix(0.62, 1.0, smoothstep(-0.2, 0.7, w.y));
    h = swell * 0.5 - groove + fib * 0.25;
    rough = 0.9;
    res = t;
  } else if (kind < 1.5) {
    float tw = kgwNoise(vec2(along * 9.0 + (w.x + w.z) * 4.0, w.y * 6.0));
    h = tw;
    rough = 0.82;
    res = vec3(0.75 + 0.45 * tw);
  } else if (kind < 2.5) {
    float n = kgwNoise(w.xy * 24.0 + w.z * 7.0);
    h = n * 0.2;
    rough = 0.45;
    res = vec3(0.85 + 0.3 * n);
  } else {
    float n = kgwNoise(vec2(w.x * 20.0 + w.z * 13.0, w.y * 30.0));
    h = n;
    rough = 0.95;
    res = vec3(0.7 + 0.5 * n);
  }
  return res;
}
`;

function woodMaterial(tier: PerfTier): THREE.MeshStandardMaterial {
  const bump = tier !== "minimal";
  const m = new THREE.MeshStandardMaterial({ vertexColors: true, roughness: 0.88, metalness: 0 });
  m.onBeforeCompile = (shader) => {
    shader.vertexShader = shader.vertexShader
      .replace("#include <common>", "#include <common>\nattribute vec3 aKgw;\nvarying vec3 vKgwA;\nvarying vec3 vKgwW;")
      .replace("#include <begin_vertex>", "#include <begin_vertex>\nvKgwA = aKgw;\nvKgwW = (modelMatrix * vec4(transformed, 1.0)).xyz;");
    shader.fragmentShader = shader.fragmentShader
      .replace("#include <common>", `#include <common>\n${NOISE_GLSL}\n${BUMP_GLSL}\n${WOOD_FNS}`)
      .replace("#include <color_fragment>", "#include <color_fragment>\nfloat kgwH = 0.0, kgwRough = 0.88;\ndiffuseColor.rgb *= kgwPalmWood(kgwH, kgwRough);")
      .replace("#include <roughnessmap_fragment>", "#include <roughnessmap_fragment>\nroughnessFactor = kgwRough;")
      .replace("#include <normal_fragment_maps>", bump ? "#include <normal_fragment_maps>\nnormal = kgwBump(-vViewPosition, normal, kgwH, 0.012);" : "#include <normal_fragment_maps>");
  };
  m.customProgramCacheKey = () => `kgw-palm-wood-${bump ? 1 : 0}`;
  return m;
}

/** The fronds: double-sided, swaying (aKgw.x the weight, .y the phase), mottled; lit through by the moon when it
 *  stands behind them, and their tips catch a faint glow of the leaves' hue. */
function frondMaterial(time: { value: number }, hue: string): THREE.MeshStandardMaterial {
  const m = new THREE.MeshStandardMaterial({ vertexColors: true, roughness: 0.68, metalness: 0, side: THREE.DoubleSide });
  const moonDir = { value: MOON_DIR.clone() }, moonColor = { value: MOON_COLOR.clone() }, hueC = { value: new THREE.Color(hue) };
  m.onBeforeCompile = (shader) => {
    shader.uniforms.uKgwTime = time;
    shader.uniforms.uKgwMoonDir = moonDir;
    shader.uniforms.uKgwMoonColor = moonColor;
    shader.uniforms.uKgwHue = hueC;
    shader.vertexShader = shader.vertexShader
      .replace("#include <common>", "#include <common>\nattribute vec3 aKgw;\nuniform float uKgwTime;\nvarying vec3 vKgwW;\nvarying float vKgwTip;")
      .replace("#include <begin_vertex>", `#include <begin_vertex>
{
  float kgwT = uKgwTime * 1.3 + aKgw.y * 6.2831853;
  transformed += vec3(sin(kgwT) * 0.6 + sin(kgwT * 2.3) * 0.25, sin(kgwT * 1.7 + 1.0) * 0.35, cos(kgwT * 0.8) * 0.5) * aKgw.x * 0.09;
}
vKgwTip = aKgw.z;
vKgwW = (modelMatrix * vec4(transformed, 1.0)).xyz;`);
    shader.fragmentShader = shader.fragmentShader
      .replace("#include <common>", `#include <common>\nuniform vec3 uKgwMoonDir;\nuniform vec3 uKgwMoonColor;\nuniform vec3 uKgwHue;\nvarying vec3 vKgwW;\nvarying float vKgwTip;\n${NOISE_GLSL}`)
      .replace("#include <color_fragment>", "#include <color_fragment>\ndiffuseColor.rgb *= 0.86 + 0.28 * kgwNoise(vKgwW.xz * 7.0 + vKgwW.y * 3.0);")
      .replace("#include <emissivemap_fragment>", `#include <emissivemap_fragment>
{
  float kgwBack = pow(max(dot(normalize(vKgwW - cameraPosition), normalize(uKgwMoonDir)), 0.0), 6.0);
  totalEmissiveRadiance += uKgwMoonColor * diffuseColor.rgb * kgwBack * 1.1 + uKgwHue * (vKgwTip * vKgwTip * vKgwTip * 0.04);
}`);
  };
  m.customProgramCacheKey = () => "kgw-palm-frond";
  return m;
}

/** The palms of a palmForest forest (it throws on a forest palmForest did not lay out). `veinMaterial` is the
 *  scene's (it stays the scene's to free); `tubular`/`radial` are the scene's tier tube resolutions. */
export function buildPalms(f: KgwForest, o: { tier: PerfTier; tubular: number; radial: number; veinMaterial: THREE.Material; hue: string }): KgwPalms {
  const palms = f.palms;
  if (!palms) throw new Error("kgw_palms: buildPalms draws a palmForest() forest");
  const minimal = o.tier === "minimal";
  const rich = o.tier === "full" || o.tier === "ultra" || o.tier === "cinematic";
  const trunkSegs = o.tubular + 6, sides = Math.max(5, o.radial);
  const leaflets = minimal ? 7 : o.tier === "reduced" ? 10 : o.tier === "full" ? 14 : 18;
  const rows: 2 | 3 = rich ? 3 : 2;
  const glowSides = minimal ? 3 : 4;
  const wood = new Acc(), leaf = new Acc(), glow = new Acc();
  const sphere = new THREE.SphereGeometry(1, minimal ? 6 : 9, minimal ? 4 : 7);
  const v = (p: Vec3): THREE.Vector3 => new THREE.Vector3(p[0], p[1], p[2]);
  const ropeColor = new THREE.Color(0.1, 0.085, 0.055);
  const lianaGreen = new THREE.Color(0.07, 0.17, 0.05);

  // ---- trunks, crown shafts, coconuts and fronds
  for (const p of palms) {
    const id = p.head;
    const B = v(p.base), T = v(p.top);
    const lx = T.x - B.x, lz = T.z - B.z, h = T.y + 0.3;
    const pts: THREE.Vector3[] = [];
    // leaning at the foot, straightening toward the crown
    for (let i = 0; i <= trunkSegs; i++) {
      const u = i / trunkSegs, s = u * (2 - u);
      pts.push(new THREE.Vector3(B.x + lx * s, -0.3 + h * u, B.z + lz * s));
    }
    const r0 = 0.17 + 0.014 * T.y;
    const bark = new THREE.Color(0.42, 0.37, 0.31).multiplyScalar(0.85 + hash01(id, 3) * 0.3);
    tube(wood, pts, sides, (u) => r0 * (1 - 0.42 * u) * (1 + 0.5 * Math.pow(1 - u, 10)), { color: bark, kind: TRUNK });
    const rTop = r0 * 0.58;
    blob(wood, sphere, T.clone().add(new THREE.Vector3(0, 0.12, 0)), new THREE.Vector3(rTop * 1.5, 0.34, rTop * 1.5), new THREE.Color(0.3, 0.24, 0.14), FIBRE);
    const nuts = minimal ? 3 : 3 + Math.floor(hash01(id, 4) * 4);
    for (let i = 0; i < nuts; i++) {
      const a = hash01(id, 5) * TAU + (i * TAU) / nuts;
      const k = 0.9 + hash01(id, 20 + i) * 0.2;
      const ripe = hash01(id, 40 + i) < 0.35;
      blob(
        wood, sphere, T.clone().add(new THREE.Vector3(Math.sin(a) * 0.27, -0.22 - (i % 2) * 0.12, Math.cos(a) * 0.27)), new THREE.Vector3(0.14 * k, 0.16 * k, 0.14 * k),
        ripe ? new THREE.Color(0.32, 0.2, 0.09) : new THREE.Color(0.17, 0.25, 0.06), NUT,
      );
    }
    const heartY = p.heart[1];
    p.fronds.forEach((tip, k) => {
      const reach = Math.hypot(tip[0] - p.heart[0], tip[2] - p.heart[2]);
      frond(leaf, p.heart, tip, {
        leaflets, rows,
        color: new THREE.Color(0.1 + 0.05 * hash01(id, 60 + k), 0.22 + 0.08 * hash01(id, 61 + k), 0.05 + 0.03 * hash01(id, 62 + k)),
        tipColor: new THREE.Color(0.28, 0.32, 0.1),
        phase: hash01(id, 63 + k),
        droop: Math.min(1, Math.max(0, (heartY - tip[1]) / Math.max(1, reach))),
      });
    });
    // a couple of dead fronds hanging against the trunk
    if (rich) for (let k = 0; k < 2; k++) {
      const a = hash01(id, 90 + k) * TAU;
      const tip: Vec3 = [p.heart[0] + Math.sin(a) * 0.8, heartY - 2.3 - hash01(id, 92 + k) * 0.6, p.heart[2] + Math.cos(a) * 0.8];
      frond(leaf, [p.heart[0], heartY - 0.15, p.heart[2]], tip, {
        leaflets: Math.max(5, Math.round(leaflets * 0.7)), rows, color: new THREE.Color(0.26, 0.18, 0.09), tipColor: new THREE.Color(0.32, 0.24, 0.12), phase: hash01(id, 94 + k), droop: 1.2,
      });
    }
  }

  // ---- the veins on the palms: a glowing midrib along each frond that carries a leaf, a short glowing stem to each
  // leaflet, a coconut leaf's stalk from its palm's heart
  const byTree = new Map<number, KgwPalm[]>();
  for (const p of palms) byTree.set(p.tree, [...(byTree.get(p.tree) ?? []), p]);
  const steps = minimal ? 6 : Math.max(8, o.tubular);
  for (const l of f.limbs) {
    const shape = l.shape;
    if (!shape || shape === "crown" || shape === "link") continue;
    const pts: THREE.Vector3[] = [];
    if (shape === "frond") {
      for (let i = 0; i <= steps; i++) { const q = frondAt(l.from, l.to, i / steps); pts.push(new THREE.Vector3(q[0], q[1] + 0.035, q[2])); }
    } else if (shape === "nut") {
      let heart = v(l.from), best = Infinity;
      for (const p of byTree.get(l.tree) ?? []) {
        const d = Math.hypot(p.heart[0] - l.to[0], p.heart[2] - l.to[2]);
        if (d < best) { best = d; heart = v(p.heart); }
      }
      const to = v(l.to);
      const out = to.clone().sub(heart).setY(0);
      if (out.lengthSq() > 1e-6) out.normalize();
      for (let i = 0; i <= 5; i++) {
        const u = i / 5;
        pts.push(heart.clone().lerp(to, u).addScaledVector(out, Math.sin(Math.PI * u) * 0.12));
      }
    } else {
      const a = v(l.from), b = v(l.to), d = a.distanceTo(b);
      for (let i = 0; i <= 5; i++) {
        const u = i / 5;
        pts.push(a.clone().lerp(b, u).add(new THREE.Vector3(0, -Math.sin(Math.PI * u) * 0.08 * d, 0)));
      }
    }
    tube(glow, pts, glowSides, () => (shape === "frond" ? 0.022 : 0.018), { seed: hash01(l.child, 9) });
  }

  // ---- the lianas. Which palm each leaf hangs on: the nearest palm head up its parents.
  const palmOf = new Map<string, number>();
  palms.forEach((p, i) => palmOf.set(p.head, i));
  const onPalm = new Map<string, number>();
  const which = (id: string): number => {
    const seen: string[] = [];
    let cur: string | null = id, at = -1;
    while (cur !== null) {
      const known = onPalm.get(cur) ?? palmOf.get(cur);
      if (known !== undefined) { at = known; break; }
      seen.push(cur);
      cur = f.leaves.get(cur)?.parent ?? null;
    }
    for (const s of seen) onPalm.set(s, at);
    return at;
  };
  const mainOf = new Map<number, number>();
  for (const t of f.trees) { const i = palmOf.get(t.root); if (i !== undefined) mainOf.set(t.index, i); }
  // trees in order round the house (all stand outside the bay's arc), so a liana between two trees steps round the
  // back of the grove from tree to tree and never crosses the front
  const angle = (i: number): number => { const b = f.trees[i]?.base ?? [0, 0, 0]; return (Math.atan2(b[0], b[2]) + TAU) % TAU; };
  const ring = f.trees.map((t) => t.index).sort((a, b) => angle(a) - angle(b));
  const hops = new Map<string, { a: number; b: number; n: number }>();
  const hop = (a: number, b: number): void => {
    if (a < 0 || b < 0 || a === b) return;
    const lo = Math.min(a, b), hi = Math.max(a, b), key = `${lo}:${hi}`;
    const h = hops.get(key);
    if (h) h.n++; else hops.set(key, { a: lo, b: hi, n: 1 });
  };
  for (const l of f.limbs) {
    if (l.shape !== "link") continue;
    const parent = f.leaves.get(l.child)?.parent;
    const pi = palmOf.get(l.child);
    if (parent && pi !== undefined) hop(which(parent), pi);
  }
  const short: [THREE.Vector3, THREE.Vector3, number][] = [];
  for (const vn of f.veins) {
    if (vn.kind === "limb") continue;
    const pa = which(vn.a), pb = which(vn.b);
    if (pa < 0 || pb < 0) continue;
    if (pa === pb) {
      const la = f.leaves.get(vn.a), lb = f.leaves.get(vn.b);
      if (la && lb) short.push([v(la.pos), v(lb.pos), hash01(vn.a + vn.b, 9)]);
      continue;
    }
    const ta = palms[pa]!.tree, tb = palms[pb]!.tree;
    if (ta === tb) { hop(pa, pb); continue; }
    const ia = ring.indexOf(ta), ib = ring.indexOf(tb);
    const chain = ring.slice(Math.min(ia, ib), Math.max(ia, ib) + 1).map((t) => mainOf.get(t) ?? -1);
    if (ia > ib) chain.reverse();
    let prev = pa;
    for (const c of chain) { hop(prev, c); if (c >= 0) prev = c; }
    hop(prev, pb);
  }
  const inHouse = (p: THREE.Vector3): boolean => p.y < 7.5 && Math.hypot((p.x - HOUSE.cx) / HOUSE.rx, (p.z - HOUSE.cz) / HOUSE.rz) < 1;
  for (const h of hops.values()) {
    const A = v(palms[h.a]!.heart), Bp = v(palms[h.b]!.heart);
    A.y -= 0.55;
    Bp.y -= 0.55;
    const flat = Bp.clone().sub(A).setY(0);
    const d = flat.length();
    if (d < 0.6) continue;
    flat.normalize();
    A.addScaledVector(flat, 0.22);
    Bp.addScaledVector(flat, -0.22);
    const key = `${palms[h.a]!.head}\u0000${palms[h.b]!.head}`;
    const sag = Math.max(0.3, Math.min(0.5 + 0.1 * d + hash01(key, 1) * 0.4, Math.min(A.y, Bp.y) - 2.6));
    const n = Math.min(48, Math.max(8, Math.ceil(d / (minimal ? 0.9 : 0.5))));
    const pts: THREE.Vector3[] = [];
    for (let i = 0; i <= n; i++) {
      const u = i / n;
      pts.push(A.clone().lerp(Bp, u).add(new THREE.Vector3(0, -4 * u * (1 - u) * sag, 0)));
    }
    if (pts.some(inHouse)) continue;
    const ropeR = Math.min(0.09, 0.04 + 0.012 * h.n);
    tube(wood, pts, minimal ? 4 : 6, () => ropeR, { color: ropeColor, kind: ROPE });
    // the glow: up to three strands wound round the rope (one along its back on the minimal tier)
    const strands = Math.min(3, h.n);
    for (let s = 0; s < strands; s++) {
      const path = minimal ? pts.map((p) => p.clone().add(new THREE.Vector3(0, ropeR + 0.012, 0))) : helix(pts, ropeR + 0.014, (s * TAU) / strands, 1.3);
      tube(glow, path, glowSides, () => 0.018, { seed: hash01(`${key}#${s}`, 9) });
      if (minimal) break;
    }
    if (rich) {
      // leaves along the rope and a tendril or two dangling from its belly
      const count = Math.floor(d / 0.9);
      for (let i = 1; i < count; i++) {
        const p = pts[Math.round((i / count) * n)]!;
        lianaLeaf(leaf, p.clone().add(new THREE.Vector3(0, -ropeR, 0)), hash01(key, 10 + i) * TAU, 0.2 + hash01(key, 50 + i) * 0.12, lianaGreen, hash01(key, 90 + i));
      }
      if (d > 4) for (const u of [0.35, 0.65]) {
        const p = pts[Math.round(u * n)]!;
        const len = 0.6 + hash01(key, u * 100) * 1.0;
        const end = p.clone().add(new THREE.Vector3((hash01(key, u * 100 + 1) - 0.5) * 0.3, -len, (hash01(key, u * 100 + 2) - 0.5) * 0.3));
        tube(wood, [p, p.clone().lerp(end, 0.5).add(new THREE.Vector3(0.05, 0, 0)), end], 3, (t) => 0.022 * (1 - 0.6 * t), { color: ropeColor, kind: ROPE });
      }
    }
  }
  // two leaves of one palm linked: a short sagging strand between them
  for (const [a, b, seed] of short) {
    const d = a.distanceTo(b);
    if (d < 0.4) continue;
    const pts: THREE.Vector3[] = [];
    for (let i = 0; i <= 8; i++) {
      const u = i / 8;
      pts.push(a.clone().lerp(b, u).add(new THREE.Vector3(0, -4 * u * (1 - u) * 0.25 * d, 0)));
    }
    if (!minimal) tube(wood, pts, 3, () => 0.016, { color: ropeColor, kind: ROPE });
    tube(glow, pts, glowSides, () => 0.02, { seed });
  }
  sphere.dispose();

  // ---- the meshes
  const group = new THREE.Group();
  group.name = "kgw-palms";
  const time = { value: 0 };
  const woodMat = woodMaterial(o.tier), frondMat = frondMaterial(time, o.hue);
  const geos: THREE.BufferGeometry[] = [];
  const add = (acc: Acc, mat: THREE.Material, order: number): void => {
    const g = acc.build();
    if (!g) return;
    geos.push(g);
    const mesh = new THREE.Mesh(g, mat);
    mesh.renderOrder = order;
    group.add(mesh);
  };
  add(wood, woodMat, 0);
  add(leaf, frondMat, 0);
  add(glow, o.veinMaterial, 2);

  let last = Number.NaN;
  let disposed = false;
  return {
    group,
    update(tSec: number, motion: boolean): void {
      // the clock runs only with motion, so a pause freezes the fronds and a resume does not jump
      if (motion && !Number.isNaN(last)) time.value += Math.min(Math.max(tSec - last, 0), 0.25);
      last = tSec;
    },
    dispose(): void {
      if (disposed) return;
      disposed = true;
      group.clear();
      for (const g of geos) g.dispose();
      woodMat.dispose();
      frondMat.dispose();
    },
  };
}
