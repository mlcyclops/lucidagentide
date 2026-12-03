// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_island.ts - P-WORLDS.KG6 (ADR-0712): the Island style's world around the beach house. A
// moonlit ocean to the horizon (swell normals, Fresnel sky, a broken silver moon path that reaches through the haze,
// sparkles, tropical shallows over the sand, surf rolling in to a white swash line and round the islets); the island
// (kgw_model ISLAND: wet sand at the waterline, a pale rippled beach with shell flecks, tropical grass and a dark
// jungle floor inland, shade under the palms, a trodden path from the porch to the pier); a wooden pier into the bay
// with a lantern; dark beach rocks; a jungle wall along the island's inland edge; a range of jungle-covered volcanic
// peaks 110 to 220 m behind the house (ridged slopes, canopy texture by Worley noise, rock on the steep faces, moonlit
// rims, a waterfall, mist at their feet, a notch where the moon hangs so it stays in view); and islets and sea stacks
// on the horizon. Shaders are written here by hand (noise from kgw_noise); no texture or model files.
//
// Draw calls: ocean, ground, pier, lantern, rocks (and islets), mountains, jungle wall: 7 on every tier (plus the
// lantern's point light from the full tier). The minimal tier keeps one cheap ocean (two swells, a still surf line),
// fewer cells everywhere and no islets.

import * as THREE from "three";
import { mergeGeometries } from "three/examples/jsm/utils/BufferGeometryUtils.js";
import { CABIN_WING_X } from "./kgw_cabin.ts";
import { ISLAND, islandShore, LAKE_ARC, type Vec3 } from "./kgw_model.ts";
import { BUMP_GLSL, NOISE_GLSL } from "./kgw_noise.ts";
import type { PerfTier } from "./perf_tier.ts";

export interface KgwIsland {
  group: THREE.Group;
  update(tSec: number, dt: number, motion: boolean): void;
  setTrees(trees: readonly { base: Vec3; crown: number }[]): void;
  /** P-WORLDS.KG17 (ADR-0732): the time of day: `day` 0 the night (as built), 1 the day; the sky gradient the sea
   *  mirrors, and the scene's fog (the mountains' haze leans toward the horizon from it). */
  setSky(s: { day: number; horizon: THREE.Color; zenith: THREE.Color; fog: THREE.Color; fogDensity: number }): void;
  dispose(): void;
}

const TAU = Math.PI * 2;
const MAX_CROWNS = 9;
const OCEAN_R = 400;
/** kgw_scene's night sky gradient (horizon band, zenith), the sea's mirror until setSky gives the day's. */
const NIGHT_SKY_H = new THREE.Color(0.045, 0.066, 0.12), NIGHT_SKY_Z = new THREE.Color(0.003, 0.006, 0.02);
/** The house's middle (kgw_scene's HOUSE centre): sand round it, the hills kept flat near it. */
const HOUSE_X = (CABIN_WING_X + 0.35 - 3.9) / 2, HOUSE_Z = 1.05;

const f3 = (x: number): string => x.toFixed(3);
const smooth = (a: number, b: number, x: number): number => {
  const t = Math.min(1, Math.max(0, (x - a) / (b - a)));
  return t * t * (3 - 2 * t);
};

/** islandShore (kgw_model) in GLSL: signed metres from the waterline, positive on land. Keep the two in step. */
const SHORE_GLSL = /* glsl */ `
float kgwShore(vec2 p) {
  float outer = ${f3(ISLAND.radius)} - length(p - vec2(${f3(ISLAND.cx)}, ${f3(ISLAND.cz)}));
  float bay = length(p - vec2(${f3(ISLAND.bay.cx)}, ${f3(ISLAND.bay.cz)})) - ${f3(ISLAND.bay.r)};
  return min(outer, bay) + 1.1 * sin(p.x * 0.11 + 0.7) * cos(p.y * 0.09 - 0.3) + 0.55 * sin(p.x * 0.23 - p.y * 0.17 + 1.1);
}
`;

// ------------------------------------------------------------------------------------------------ small helpers

function random(seed: number): () => number {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

function hash2(x: number, y: number): number {
  let h = (Math.imul(x, 374761393) + Math.imul(y, 668265263)) | 0;
  h = Math.imul(h ^ (h >>> 13), 1274126177);
  return ((h ^ (h >>> 16)) >>> 0) / 4294967296;
}

/** Value noise 0..1. */
function vnoise(x: number, y: number): number {
  const xi = Math.floor(x), yi = Math.floor(y);
  const fx = x - xi, fy = y - yi;
  const u = fx * fx * (3 - 2 * fx), v = fy * fy * (3 - 2 * fy);
  const a = hash2(xi, yi), b = hash2(xi + 1, yi), c = hash2(xi, yi + 1), d = hash2(xi + 1, yi + 1);
  return a + (b - a) * u + (c - a) * v + (a - b - c + d) * u * v;
}

/** Ridged fbm about 0..1: sharp crests, soft gullies. */
function ridged(x: number, y: number, oct: number): number {
  let s = 0, a = 0.55, px = x, py = y;
  for (let i = 0; i < oct; i++) {
    const n = 1 - Math.abs(vnoise(px, py) * 2 - 1);
    s += a * n * n;
    const nx = 1.7 * px - 1.1 * py + 9.1;
    py = 1.1 * px + 1.7 * py + 9.1;
    px = nx;
    a *= 0.5;
  }
  return s;
}

/** The island's height at (x, z), `d` its islandShore: the seabed slopes away under the water, the beach rises from
 *  the waterline (at the sea's height) to y 0, a soft berm runs behind the beach, and low swells roll inland. The
 *  house's ground stays flat at y 0. */
function groundY(x: number, z: number, d: number): number {
  if (d < 0) return ISLAND.seaY + Math.max(d, -14) * 0.16;
  const away = smooth(12, 20, Math.hypot(x - HOUSE_X, z - HOUSE_Z));
  const berm = 0.22 * Math.exp(-(((d - 7.5) / 2.2) ** 2)) * away;
  const swell = 0.3 * smooth(14, 26, d) * away * (vnoise(x * 0.06, z * 0.06) - 0.35);
  return ISLAND.seaY - ISLAND.seaY * smooth(0, 5.5, d) + berm + swell;
}

/** A non-indexed copy of `g` with one vertex colour and no uv, ready for mergeGeometries (frees `g` if it copied). */
function painted(g: THREE.BufferGeometry, c: THREE.Color): THREE.BufferGeometry {
  const flat = g.index ? g.toNonIndexed() : g;
  if (flat !== g) g.dispose();
  flat.deleteAttribute("uv");
  const n = flat.getAttribute("position").count;
  const col = new Float32Array(n * 3);
  for (let i = 0; i < n; i++) col.set([c.r, c.g, c.b], i * 3);
  flat.setAttribute("color", new THREE.BufferAttribute(col, 3));
  return flat;
}

/** Shift every vertex by a hash of where it sits (so shared corners move together) and refacet. */
function roughen(g: THREE.BufferGeometry, amount: number, seed: number): THREE.BufferGeometry {
  const flat = g.index ? g.toNonIndexed() : g;
  if (flat !== g) g.dispose();
  const p = flat.getAttribute("position");
  for (let i = 0; i < p.count; i++) {
    const x = p.getX(i), y = p.getY(i), z = p.getZ(i);
    const kx = Math.round(x * 100), ky = Math.round(y * 100), kz = Math.round(z * 100);
    const k = 1 + (hash2(kx + seed, ky * 31 + kz) - 0.5) * amount;
    p.setXYZ(i, x * k, y * (1 + (hash2(ky + seed, kz * 17 + kx) - 0.5) * amount * 0.6), z * k);
  }
  flat.computeVertexNormals();
  return flat;
}

/** A palm leaf blade as two triangles from `base` outward along `ang`, arching and drooping to its tip. */
function blade(base: THREE.Vector3, ang: number, len: number, droop: number, w: number): THREE.BufferGeometry {
  const dir = new THREE.Vector3(Math.sin(ang), 0, Math.cos(ang));
  const side = new THREE.Vector3(dir.z, 0, -dir.x).multiplyScalar(w);
  const mid = base.clone().addScaledVector(dir, len * 0.5).add(new THREE.Vector3(0, len * 0.12, 0));
  const tip = base.clone().addScaledVector(dir, len).add(new THREE.Vector3(0, -droop, 0));
  const pts = [base, mid.clone().add(side), tip, base, tip, mid.clone().sub(side)];
  const g = new THREE.BufferGeometry();
  g.setAttribute("position", new THREE.Float32BufferAttribute(pts.flatMap((p) => [p.x, p.y, p.z]), 3));
  g.computeVertexNormals();
  return g;
}

/** A small palm silhouette (trunk and blades) for the islets, the jungle wall: parts in `out`. */
function palmSilhouette(out: THREE.BufferGeometry[], at: THREE.Vector3, h: number, lean: number, ang: number, trunk: THREE.Color, crown: THREE.Color, blades: number): void {
  const top = at.clone().add(new THREE.Vector3(Math.sin(ang) * lean, h, Math.cos(ang) * lean));
  const mid = at.clone().lerp(top, 0.5);
  const len = at.distanceTo(top);
  // the cylinder runs along y: turn it onto +z, then lookAt points +z along the trunk
  const g = new THREE.CylinderGeometry(h * 0.018, h * 0.028, len, 5).rotateX(Math.PI / 2);
  g.lookAt(top.clone().sub(at));
  out.push(painted(g.translate(mid.x, mid.y, mid.z), trunk));
  for (let k = 0; k < blades; k++) out.push(painted(blade(top, (k / blades) * TAU + ang, h * 0.32, h * 0.16, h * 0.045), crown));
}

function merged(parts: THREE.BufferGeometry[]): THREE.BufferGeometry | null {
  if (!parts.length) return null;
  const g = mergeGeometries(parts, false) as THREE.BufferGeometry | null;
  parts.forEach((p) => p.dispose());
  return g;
}

// ------------------------------------------------------------------------------------------------ the ocean

const OCEAN_VS = /* glsl */ `
varying vec3 vW;
#include <common>
#include <fog_pars_vertex>
#include <logdepthbuf_pars_vertex>
void main() {
  vec4 wp = modelMatrix * vec4(position, 1.0);
  vW = wp.xyz;
  vec4 mvPosition = viewMatrix * wp;
  gl_Position = projectionMatrix * mvPosition;
  #include <logdepthbuf_vertex>
  #include <fog_vertex>
}
`;

const OCEAN_FS = /* glsl */ `
uniform float uTime;
uniform float uFoamTime;
uniform vec3 uMoonDir;
uniform vec3 uMoonColor;
#ifdef KGW_ISLETS
uniform vec4 uIslets[KGW_ISLETS];
#endif
varying vec3 vW;
#include <common>
#include <fog_pars_fragment>
#include <logdepthbuf_pars_fragment>
${NOISE_GLSL}
${SHORE_GLSL}
// kgw_scene's sky: its horizon band and zenith (P-WORLDS.KG17: the night's, or the day's; setSky)
uniform vec3 uSkyH;
uniform vec3 uSkyZ;
#define KGW_SKY_H uSkyH
#define KGW_SKY_Z uSkyZ

// 1 while a wave is resolved, 0 once it nears Nyquist (cycles per pixel)
float kgwLod(float cyclesPerPx) { return 1.0 - smoothstep(0.1, 0.4, cyclesPerPx); }

// One swell (deep-water speed): its slope adds to g; once unresolved its slope variance goes to "lost" instead,
// which widens the moon's lobe, so the far sea turns to a soft sheen rather than shimmering.
void kgwSwell(vec2 p, float t, float px, vec2 dir, float lambda, float amp, inout vec2 g, inout float lost) {
  float k = 6.2831853 / lambda;
  float f = kgwLod(px / lambda);
  float ph = dot(dir, p) * k - t * sqrt(9.8 * k);
  g += dir * (cos(ph) * amp * f);
  lost += (1.0 - f) * amp * amp * 0.5;
}

// The sky the sea mirrors: the gradient and the moon (disc, glow, halo) as the sky shader draws them.
vec3 kgwSky(vec3 R) {
  vec3 c = mix(KGW_SKY_H, KGW_SKY_Z, smoothstep(0.0, 0.75, max(R.y, 0.0)));
  float m = dot(R, uMoonDir);
  float ang = acos(clamp(m, -1.0, 1.0));
  c += uMoonColor * (smoothstep(0.99955, 0.99968, m) * 1.6 + exp(-ang * 55.0) * 0.3 + exp(-ang * 9.0) * 0.06);
  return c;
}

void main() {
  #include <logdepthbuf_fragment>
  vec2 p = vW.xz;
  float t = uTime;
  vec3 toCam = cameraPosition - vW;
  float dist = length(toCam);
  vec3 V = toCam / max(dist, 1e-4);
  vec2 fw = fwidth(p);
  float px = max(max(fw.x, fw.y), 1e-5);
  float sea = -kgwShore(p); // metres out from the waterline

  // ---- the surface: swells from the open sea, calmer in the shallows
  vec2 g = vec2(0.0);
  float lost = 0.0;
  kgwSwell(p, t, px, vec2(0.287, 0.958), 13.0, 0.05, g, lost);
  kgwSwell(p, t, px, vec2(-0.514, 0.857), 7.1, 0.045, g, lost);
#if KGW_OCT >= 2
  kgwSwell(p, t, px, vec2(0.914, 0.406), 3.9, 0.04, g, lost);
  kgwSwell(p, t, px, vec2(-0.196, -0.981), 2.3, 0.032, g, lost);
#endif
#if KGW_OCT >= 3
  float fo = kgwLod(px * 1.3);
  vec3 chop = kgwSrd(p * 1.3 + vec2(t * 0.11, -t * 0.07), t * 0.05);
  g += chop.yz * 0.012 * fo;
  lost += (1.0 - fo) * 0.012 * 0.012 * 6.0;
#endif
  g *= mix(0.35, 1.0, smoothstep(0.0, 8.0, sea));
  vec3 N = normalize(vec3(-g.x, 1.0, -g.y));
  N = dot(N, V) < 0.0 ? reflect(N, V) : N;
  // geometric specular anti-aliasing: the normal's change across the pixel widens the moon's lobe
  vec3 dndx = dFdx(N);
  vec3 dndy = dFdy(N);
  float geoVar = min(0.25 * (dot(dndx, dndx) + dot(dndy, dndy)), 0.18);

  // ---- the water: deep navy, moonlit turquoise over the sand near the shore, and the sky by Fresnel
  float shallow = 1.0 - smoothstep(0.0, 16.0, sea + (kgwNoise(p * 0.12) - 0.5) * 6.0);
  vec3 amb = KGW_SKY_H * 0.6 + KGW_SKY_Z * 0.4 + uMoonColor * max(uMoonDir.y, 0.0) * 0.05;
  vec3 body = mix(vec3(0.025, 0.08, 0.15), vec3(0.36, 1.35, 1.26), shallow) * amb;
  float cosV = clamp(dot(N, V), 0.0, 1.0);
  float F = min(0.02 + 0.98 * pow(1.0 - cosV, 5.0), 0.9);
  vec3 col = mix(body, kgwSky(reflect(-V, N)), F);

  // ---- the moon path: a narrow renormalised lobe (it dims as it widens), a broad sheen, sparkles near the path
  vec3 H = normalize(uMoonDir + V);
  float nh = max(dot(N, H), 0.0);
  float a2 = 0.0012 + geoVar + lost;
  float nExp = 2.0 / a2 - 2.0;
  float lobe = pow(nh, nExp) * (nExp + 2.0) * 0.0006;
  float sheen = pow(nh, 50.0) * 0.1;
  float moonUp = smoothstep(-0.02, 0.06, uMoonDir.y);
  vec3 glint = uMoonColor * (lobe * 3.0 + sheen) * moonUp;
#ifdef KGW_SPARKLE
  vec2 sc = floor(p * 2.5);
  float flick = step(0.9, kgwHash12(sc + floor(t * 4.0 + kgwHash12(sc) * 4.0)));
  glint += uMoonColor * flick * pow(nh, 400.0) * 4.0 * kgwLod(px * 2.5) * moonUp;
#endif

  // ---- the surf: a breathing swash line on the sand, breakers rolling in, lace round the islets
  float ft = uFoamTime;
  float lace = smoothstep(0.35, 0.75, kgwFbm(p * 0.8 + vec2(ft * 0.05, -ft * 0.03), 3) / 0.875);
  float swash = 1.0 - smoothstep(0.0, 0.55 + 0.3 * sin(ft * 0.7 + p.x * 0.15 + p.y * 0.1), sea);
  float ph = sea * 0.5 + ft * 0.32 + kgwNoise(p * 0.07) * 2.0;
  float roll = exp(-pow((fract(ph) - 0.5) * 6.0, 2.0)) * (1.0 - smoothstep(0.8, 5.5, sea)) * smoothstep(0.0, 0.6, sea);
  float foam = max(swash * (0.5 + 0.5 * lace), roll * lace * 0.8);
#ifdef KGW_ISLETS
  for (int i = 0; i < KGW_ISLETS; i++) {
    float s = length(p - uIslets[i].xy) - uIslets[i].z;
    foam = max(foam, (1.0 - smoothstep(0.0, 2.5, s)) * smoothstep(-1.0, 0.0, s) * (0.4 + 0.6 * lace));
  }
#endif
  foam = clamp(foam, 0.0, 1.0) * (1.0 - smoothstep(0.3, 1.2, px));
  vec3 foamCol = vec3(0.75, 0.8, 0.85) * (KGW_SKY_H * 1.3 + uMoonColor * 0.14);
  col = mix(col, foamCol, foam * 0.85);

  gl_FragColor = vec4(col, 1.0);
  #include <tonemapping_fragment>
  #include <colorspace_fragment>
  #include <fog_fragment>
  // the moon path reaches through the haze further than the sea's own colour
  float keep = 1.0;
#ifdef USE_FOG
#ifdef FOG_EXP2
  keep = exp(-fogDensity * fogDensity * vFogDepth * vFogDepth * 0.25);
#else
  keep = 1.0 - smoothstep(fogNear, fogFar * 2.0, vFogDepth);
#endif
#endif
  gl_FragColor.rgb += glint * keep * (1.0 - foam);
}
`;

function oceanMaterial(tier: PerfTier, moonDir: THREE.Vector3, moonColor: THREE.Color, islets: readonly THREE.Vector4[]): THREE.ShaderMaterial {
  const oct = tier === "minimal" ? 1 : tier === "reduced" ? 2 : 3;
  const defines: Record<string, string | number> = { KGW_OCT: oct };
  if (tier !== "minimal") defines.KGW_SPARKLE = "";
  if (islets.length) defines.KGW_ISLETS = islets.length;
  return new THREE.ShaderMaterial({
    name: "KgwOcean",
    defines,
    fog: true,
    vertexShader: OCEAN_VS,
    fragmentShader: OCEAN_FS,
    uniforms: THREE.UniformsUtils.merge([
      THREE.UniformsLib.fog,
      {
        uTime: { value: 0 }, uFoamTime: { value: 0 }, uMoonDir: { value: moonDir.clone().normalize() }, uMoonColor: { value: moonColor.clone() },
        uIslets: { value: [...islets] },
        uSkyH: { value: NIGHT_SKY_H.clone() }, uSkyZ: { value: NIGHT_SKY_Z.clone() },
      },
    ]),
  });
}

// ------------------------------------------------------------------------------------------------ the island ground

/** The island's ground: MeshStandardMaterial with a procedural albedo, bump and roughness in world x/z. Wet, glossy
 *  sand at the waterline, a pale beach with wind ripples and shell flecks, the sand reaching round the house and
 *  thinning into tropical grass, a dark jungle floor with leaf litter further in, shade and litter under each palm
 *  grove (setTrees), and a trodden path from the porch steps to the pier. */
function groundMaterial(tier: PerfTier): { material: THREE.MeshStandardMaterial; setTrees(trees: readonly { base: Vec3; crown: number }[]): void } {
  const oct = tier === "minimal" ? 2 : tier === "reduced" ? 3 : 5;
  const crowns = { value: Array.from({ length: MAX_CROWNS }, () => new THREE.Vector4(0, 0, 0, 0)) };
  const material = new THREE.MeshStandardMaterial({ color: "#ffffff", roughness: 0.95, metalness: 0 });
  material.onBeforeCompile = (shader) => {
    shader.uniforms.kgwCrowns = crowns;
    shader.vertexShader = shader.vertexShader
      .replace("#include <common>", "#include <common>\nvarying vec3 vKgwWorld;")
      .replace("#include <begin_vertex>", "#include <begin_vertex>\nvKgwWorld = (modelMatrix * vec4(transformed, 1.0)).xyz;");
    shader.fragmentShader = shader.fragmentShader
      .replace("#include <common>", `#include <common>
varying vec3 vKgwWorld;
uniform vec4 kgwCrowns[${MAX_CROWNS}];
${NOISE_GLSL}
${BUMP_GLSL}
${SHORE_GLSL}
float kgwIsland(vec2 p, out vec3 albedo, out float rough) {
  float lod = clamp(1.0 - length(fwidth(p)) * 2.0, 0.0, 1.0);
  float d = kgwShore(p);
  float big = kgwFbm(p * 0.05, 3);
  float mid = kgwFbm(p * 0.4 + 3.0, ${oct});
  float fine = kgwNoise(p * 5.0) * lod;
  float canopy = 0.0;
  for (int i = 0; i < ${MAX_CROWNS}; i++) {
    vec4 t = kgwCrowns[i];
    if (t.w < 0.5) continue;
    float q = length(p - t.xy) / max(t.z, 1.0);
    canopy = max(canopy, 1.0 - smoothstep(0.35, 1.15, q));
  }
  float beach = ${f3(ISLAND.beachWidth)};
  float wet = 1.0 - smoothstep(0.4, 1.8 + (mid - 0.5) * 0.8, d);
  float sandy = 1.0 - smoothstep(beach - 2.0, beach + 3.0 + (big - 0.5) * 6.0, d);
  // the house stands on the sand; behind it the sand thins into grass
  float yard = 1.0 - smoothstep(0.8, 1.3, length((p - vec2(${f3(HOUSE_X)}, ${f3(HOUSE_Z)})) / vec2(11.0, 9.0)) + (mid - 0.5) * 0.3);
  sandy = max(sandy, yard * 0.85);
  // the path: the porch steps to the pier's foot
  float px = abs(p.x - ${f3(ISLAND.pier.x)} - sin(p.y * 0.5) * 0.25);
  float path = (1.0 - smoothstep(0.6, 1.2, px + (kgwNoise(p * 2.1) - 0.5) * 0.4)) * smoothstep(4.0, 4.8, p.y) * (1.0 - smoothstep(${f3(ISLAND.pier.z0 - 0.3)}, ${f3(ISLAND.pier.z0 + 0.6)}, p.y));
  float ripple = sin(dot(p, vec2(0.8, 0.6)) * 9.0 + kgwNoise(p * 0.7) * 6.0) * 0.5 + 0.5;
  vec3 sand = mix(vec3(0.62, 0.57, 0.47), vec3(0.74, 0.69, 0.58), mid) * (0.92 + 0.12 * ripple * lod);
  vec2 sh = kgwWorley(p * 2.2);
  float shell = (1.0 - smoothstep(0.04, 0.09, sh.x)) * step(0.82, sh.y) * lod;
  sand = mix(sand, vec3(0.9, 0.86, 0.8), shell * 0.6);
  vec3 wetSand = mix(vec3(0.22, 0.2, 0.17), vec3(0.3, 0.27, 0.22), fine);
  vec3 grass = mix(vec3(0.05, 0.11, 0.03), vec3(0.09, 0.16, 0.04), mid) * (0.85 + 0.3 * fine);
  vec3 loam = mix(vec3(0.06, 0.045, 0.03), vec3(0.1, 0.075, 0.045), mid);
  vec3 litter = mix(vec3(0.16, 0.1, 0.05), vec3(0.24, 0.17, 0.08), kgwNoise(p * 6.0 + 2.0));
  float jungle = smoothstep(beach + 6.0, beach + 18.0, d + (big - 0.5) * 10.0);
  vec3 land = mix(grass, loam, max(jungle * 0.7, canopy * 0.8));
  vec2 w = kgwWorley(p * 3.1);
  float leaf = (1.0 - smoothstep(0.1, 0.3, w.x)) * step(0.5 - canopy * 0.4 - jungle * 0.2, w.y);
  land = mix(land, litter, leaf * (0.15 + 0.5 * max(canopy, jungle)) * lod);
  land *= 1.0 - canopy * 0.3;
  vec3 c = mix(land, sand, sandy);
  c = mix(c, sand * 0.8, path * 0.7);
  c = mix(c, wetSand, wet);
  albedo = c * (0.9 + 0.2 * fine);
  rough = mix(mix(0.95, 0.9, sandy), 0.32, wet);
  return big * 0.5 + mid * 0.3 + ripple * 0.12 * sandy * (1.0 - wet) + fine * 0.06 - path * 0.12 + shell * 0.2 + leaf * (1.0 - sandy) * 0.1;
}`)
      .replace("#include <map_fragment>", `#include <map_fragment>
vec3 kgwAlb; float kgwRough;
float kgwH = kgwIsland(vKgwWorld.xz, kgwAlb, kgwRough);
diffuseColor.rgb = kgwAlb;`)
      .replace("#include <roughnessmap_fragment>", "#include <roughnessmap_fragment>\nroughnessFactor = kgwRough;")
      .replace("#include <normal_fragment_maps>", "#include <normal_fragment_maps>\nnormal = kgwBump(-vViewPosition, normal, kgwH, 0.45);");
  };
  material.customProgramCacheKey = () => `kgw-island-ground-${oct}`;
  return {
    material,
    setTrees(trees) {
      crowns.value.forEach((v, i) => {
        const t = trees[i];
        if (t) v.set(t.base[0], t.base[2], t.crown, 1); else v.set(0, 0, 0, 0);
      });
    },
  };
}

/** The island as a height grid over its disc (cells wholly deep under the sea are left out). */
function groundGeometry(tier: PerfTier): THREE.BufferGeometry {
  const step = tier === "minimal" ? 2.4 : tier === "reduced" ? 1.8 : tier === "full" ? 1.25 : 1.0;
  const half = ISLAND.radius + 10;
  const n = Math.ceil((half * 2) / step);
  const pos: number[] = [], idx: number[] = [];
  const deep: boolean[] = [];
  for (let j = 0; j <= n; j++) for (let i = 0; i <= n; i++) {
    const x = ISLAND.cx - half + (i * 2 * half) / n, z = ISLAND.cz - half + (j * 2 * half) / n;
    const d = islandShore(x, z);
    pos.push(x, groundY(x, z, d), z);
    deep.push(d < -5);
  }
  for (let j = 0; j < n; j++) for (let i = 0; i < n; i++) {
    const a = j * (n + 1) + i, b = a + 1, c = a + n + 1, e = c + 1;
    if (deep[a] && deep[b] && deep[c] && deep[e]) continue;
    idx.push(a, c, b, b, c, e);
  }
  const g = new THREE.BufferGeometry();
  g.setAttribute("position", new THREE.Float32BufferAttribute(pos, 3));
  g.setIndex(idx);
  g.computeVertexNormals();
  return g;
}

// ------------------------------------------------------------------------------------------------ wood and stone

/** Weathered planks and posts (grain along world x, a board pattern along z, dark and green with algae near the
 *  water) or beach stone (lichen-spotted, wet and glossy low down): MeshStandardMaterial with vertex colours and a
 *  world-space procedural tint, bump and roughness above the minimal tier. */
function detailMaterial(kind: "wood" | "stone", tier: PerfTier): THREE.MeshStandardMaterial {
  const material = new THREE.MeshStandardMaterial({ vertexColors: true, roughness: kind === "wood" ? 0.85 : 0.9, metalness: 0, side: kind === "stone" ? THREE.DoubleSide : THREE.FrontSide });
  if (tier === "minimal") return material;
  const body = kind === "wood" ? `
  float board = floor(p.z / 0.32);
  float grain = kgwNoise(vec2(p.x * 1.4, p.z * 26.0 + board * 7.0)) * 0.6 + kgwNoise(vec2(p.x * 6.0 + p.y * 9.0, p.z * 80.0)) * 0.4;
  float seam = smoothstep(0.0, 0.02, abs(fract(p.z / 0.32) - 0.5) - 0.47);
  float algae = 1.0 - smoothstep(-0.3, 0.35, p.y);
  tint = vec3((0.75 + 0.25 * kgwHash12(vec2(board, 3.0))) * (0.82 + 0.25 * grain) * (1.0 - seam * 0.5));
  tint = mix(tint, vec3(0.35, 0.5, 0.3), algae * 0.6);
  rough = mix(0.82 + 0.1 * grain, 0.5, algae);
  h = grain * 0.5 - seam;` : `
  vec2 w = kgwWorley(p.xz * 3.0 + p.y * 2.0);
  float n = kgwFbm(p.xz * 6.0 + p.y * 3.0, 3);
  float lichen = smoothstep(0.58, 0.78, kgwNoise(p.xz * 3.0 + p.y + 5.0));
  float wet = 1.0 - smoothstep(-0.1, 0.35, p.y);
  tint = vec3(0.8 + 0.35 * n);
  tint = mix(tint, vec3(1.5, 1.45, 1.2), lichen * 0.3 * (1.0 - wet));
  tint *= 1.0 - wet * 0.45;
  rough = mix(0.9, 0.38, wet);
  h = n * 0.6 - w.x * 0.25;`;
  material.onBeforeCompile = (shader) => {
    shader.vertexShader = shader.vertexShader
      .replace("#include <common>", "#include <common>\nvarying vec3 vKgwWorld;")
      .replace("#include <begin_vertex>", "#include <begin_vertex>\nvKgwWorld = (modelMatrix * vec4(transformed, 1.0)).xyz;");
    shader.fragmentShader = shader.fragmentShader
      .replace("#include <common>", `#include <common>
varying vec3 vKgwWorld;
${NOISE_GLSL}
${BUMP_GLSL}
float kgwDetail(vec3 p, out vec3 tint, out float rough) {
  float h = 0.0;${body}
  return h;
}`)
      .replace("#include <color_fragment>", `#include <color_fragment>
vec3 kgwTint; float kgwRough;
float kgwH = kgwDetail(vKgwWorld, kgwTint, kgwRough);
diffuseColor.rgb *= kgwTint;`)
      .replace("#include <roughnessmap_fragment>", "#include <roughnessmap_fragment>\nroughnessFactor = kgwRough;")
      .replace("#include <normal_fragment_maps>", "#include <normal_fragment_maps>\nnormal = kgwBump(-vViewPosition, normal, kgwH, 0.02);");
  };
  material.customProgramCacheKey = () => `kgw-island-${kind}`;
  return material;
}

// ------------------------------------------------------------------------------------------------ the mountains

const MOUNT_VS = /* glsl */ `
varying vec3 vW;
varying vec3 vN;
void main() {
  vec4 wp = modelMatrix * vec4(position, 1.0);
  vW = wp.xyz;
  vN = normalize(mat3(modelMatrix) * normal);
  gl_Position = projectionMatrix * viewMatrix * wp;
}
`;

const MOUNT_FS = /* glsl */ `
uniform float uTime;
uniform vec3 uMoonDir;
uniform vec3 uMoonColor;
uniform vec3 uHaze;
uniform float uFogDensity;
uniform float uDay; // P-WORLDS.KG17: 0 the night as built, 1 the day (a sky-lit range, thin mist)
uniform vec4 uFall; // the waterfall: x, the z its face starts at, the y it ends and starts
varying vec3 vW;
varying vec3 vN;
#include <common>
${NOISE_GLSL}
void main() {
  vec3 N = normalize(vN);
  vec3 toCam = cameraPosition - vW;
  float dist = length(toCam);
  vec3 V = toCam / max(dist, 1e-4);
  vec3 L = normalize(uMoonDir);
  // the canopy: a crown per Worley cell, lighter on the crowns, dark in the gaps; bare rock on the steep faces
  vec2 cp = vec2(vW.x + vW.z * 0.3, vW.z - vW.y * 0.8) * 0.16;
  vec2 w = kgwWorley(cp);
  float crown = 1.0 - smoothstep(0.05, 0.85, w.x);
  float tone = kgwFbm(vW.xz * 0.02 + 4.0, KGW_OCT);
  vec3 jungle = mix(vec3(0.012, 0.03, 0.016), vec3(0.03, 0.06, 0.028), tone) * (0.55 + 0.7 * crown) * (0.8 + 0.4 * w.y);
  float steep = 1.0 - smoothstep(0.45, 0.75, N.y);
  vec3 rock = vec3(0.035, 0.036, 0.042) * (0.8 + 0.4 * kgwNoise(vW.xy * 0.3));
  vec3 alb = mix(jungle, rock, steep * 0.75);
  // lit by the sky from above and wrapped round by the moon behind the range
  float hemi = 0.5 + 0.5 * N.y;
  vec3 amb = mix(vec3(0.02, 0.025, 0.03), vec3(0.11, 0.14, 0.24), hemi);
  float wrap = max(dot(N, L) * 0.5 + 0.5, 0.0);
  vec3 col = alb * (amb + uMoonColor * wrap * wrap * 0.5);
  if (uDay > 0.5) {
    // by day: the jungle greener and lighter, lit by the sky and the sun's wrap
    vec3 dayAlb = alb * vec3(2.4, 2.8, 2.2);
    col = dayAlb * (mix(vec3(0.2, 0.22, 0.2), vec3(0.62, 0.72, 0.9), hemi) + uMoonColor * wrap * wrap * 1.6);
  }
  // moonlit rims along the ridges
  float rim = pow(1.0 - max(dot(N, V), 0.0), 3.0) * smoothstep(-0.25, 0.45, dot(N, L));
  col += uMoonColor * rim * (0.05 + 0.1 * crown);
#ifdef KGW_FALL
  // a thin waterfall down the big peak's face, streaming
  float fx = abs(vW.x - uFall.x + sin(vW.y * 0.25) * 0.9);
  float fall = (1.0 - smoothstep(0.5, 1.4, fx)) * smoothstep(uFall.z, uFall.z + 2.0, vW.y) * (1.0 - smoothstep(uFall.w - 2.0, uFall.w, vW.y)) * step(uFall.y, vW.z);
  float streak = kgwNoise(vec2(vW.x * 2.2, vW.y * 0.45 + uTime * 2.4));
  col += vec3(0.32, 0.38, 0.5) * fall * (0.35 + 0.65 * streak) * 0.5;
  float plume = (1.0 - smoothstep(0.0, 10.0, length(vec2(vW.x - uFall.x, vW.y - uFall.z) * vec2(0.5, 1.0)))) * step(uFall.y, vW.z);
#else
  float plume = 0.0;
#endif
  // mist lying at the feet of the range, drifting
  float mistN = kgwFbm(vW.xz * 0.018 + vec2(uTime * 0.008, uTime * 0.003), 3);
  float mist = (1.0 - smoothstep(1.5, 16.0 + mistN * 10.0, vW.y)) * (0.45 + 0.55 * mistN);
  if (uDay > 0.5) col = mix(col, uHaze * 1.05, clamp(mist * 0.3 + plume * 0.4, 0.0, 1.0));
  else col = mix(col, vec3(0.075, 0.09, 0.13), clamp(mist * 0.85 + plume * 0.5, 0.0, 1.0));
  // haze toward the horizon (lighter than the scene's fog, so the ridges stand in layers against the sky)
  float haze = 1.0 - exp(-pow(dist * uFogDensity * 0.55, 2.0));
  col = mix(col, uHaze, haze);
  gl_FragColor = vec4(col, 1.0);
  #include <tonemapping_fragment>
  #include <colorspace_fragment>
}
`;

interface Peak { phi: number; rho: number; h: number; r: number }
/** The range's peaks: phi from straight behind the house (-z), positive toward +x; rho metres from the house. */
const PEAKS: readonly Peak[] = [
  { phi: 0.2, rho: 150, h: 64, r: 62 },
  { phi: -1.08, rho: 135, h: 46, r: 50 },
  { phi: 0.85, rho: 125, h: 36, r: 40 },
  { phi: 1.45, rho: 155, h: 28, r: 45 },
  { phi: -1.6, rho: 165, h: 30, r: 50 },
];
const peakAt = (k: Peak): [number, number] => [Math.sin(k.phi) * k.rho, -Math.cos(k.phi) * k.rho];

/** The range as a polar height grid behind the house: volcanic cones with concave flanks (the big one with a crater),
 *  a lower ridge joining them, ridged-noise gullies, feet in the sea, and a notch toward the moon. */
function mountainGeometry(tier: PerfTier, moonDir: THREE.Vector3): THREE.BufferGeometry {
  const nPhi = tier === "minimal" ? 90 : tier === "reduced" ? 140 : tier === "full" ? 200 : 240;
  const nRho = tier === "minimal" ? 22 : tier === "reduced" ? 30 : tier === "full" ? 44 : 52;
  const oct = tier === "minimal" ? 3 : 5;
  const moonPhi = Math.atan2(moonDir.x, -moonDir.z);
  const pos: number[] = [], idx: number[] = [];
  for (let j = 0; j <= nRho; j++) for (let i = 0; i <= nPhi; i++) {
    const phi = -1.85 + (3.7 * i) / nPhi, rho = 108 + (112 * j) / nRho;
    const x = Math.sin(phi) * rho, z = -Math.cos(phi) * rho;
    let h = 0;
    PEAKS.forEach((k, ki) => {
      const [px, pz] = peakAt(k);
      const q = Math.hypot(x - px, z - pz) / k.r;
      if (q >= 1) return;
      let ph = k.h * Math.pow(1 - q, 1.7);
      if (ki === 0 && q < 0.08) ph -= 5 * (1 - q / 0.08);
      h = Math.max(h, ph);
    });
    const range = (9 + 9 * vnoise(phi * 4 + 3, 0.5)) * smooth(112, 135, rho) * (1 - smooth(190, 220, rho));
    h = Math.max(h, range) + 0.25 * Math.min(h, range);
    h *= 0.7 + 0.55 * ridged(x * 0.03, z * 0.03, oct);
    h *= smooth(108, 122, rho) * (1 - smooth(1.5, 1.85, Math.abs(phi)));
    // the moon hangs low behind the range: keep a saddle under it
    h = Math.min(h, 20 + 400 * smooth(0.16, 0.42, Math.abs(phi - moonPhi)));
    pos.push(x, h - 1.5, z);
  }
  for (let j = 0; j < nRho; j++) for (let i = 0; i < nPhi; i++) {
    const a = j * (nPhi + 1) + i, b = a + 1, c = a + nPhi + 1, e = c + 1;
    idx.push(a, b, c, b, e, c);
  }
  const g = new THREE.BufferGeometry();
  g.setAttribute("position", new THREE.Float32BufferAttribute(pos, 3));
  g.setIndex(idx);
  g.computeVertexNormals();
  return g;
}

// ------------------------------------------------------------------------------------------------ the island

/** The Island style's world (the house and the palms are the scene's). `moonDir`/`moonColor` are the scene's light
 *  (read live each update); `fogColor` tints the mountains' haze. */
export function createIsland(o: { tier: PerfTier; motion: boolean; moonDir: THREE.Vector3; moonColor: THREE.Color; fogColor: THREE.Color }): KgwIsland {
  const { tier } = o;
  const minimal = tier === "minimal";
  const rich = tier === "full" || tier === "ultra" || tier === "cinematic";
  const group = new THREE.Group();
  group.name = "kgw-island";
  const geos: THREE.BufferGeometry[] = [];
  const mats: THREE.Material[] = [];
  const mesh = (g: THREE.BufferGeometry | null, m: THREE.Material): THREE.Mesh | null => {
    if (!g) return null;
    geos.push(g);
    const out = new THREE.Mesh(g, m);
    group.add(out);
    return out;
  };
  const rnd = random(0x15a7d);
  const pier = ISLAND.pier;

  // ---- islets and sea stacks out on the horizon, past the bay's mouth and to the sides (never behind the range)
  const isletSpots = minimal ? [] : [
    { a: 0.25, dist: 205, r: 13 }, { a: -0.45, dist: 260, r: 17 }, { a: 1.05, dist: 185, r: 9 }, { a: -1.15, dist: 225, r: 11 },
  ];
  const stackSpots = minimal ? [] : [{ a: 0.55, dist: 125, r: 3, h: 14 }, { a: -0.72, dist: 145, r: 2.5, h: 11 }];
  const islets: THREE.Vector4[] = [
    ...isletSpots.map((s) => new THREE.Vector4(Math.sin(s.a) * s.dist, Math.cos(s.a) * s.dist, s.r * 1.15, 1)),
    ...stackSpots.map((s) => new THREE.Vector4(Math.sin(s.a) * s.dist, Math.cos(s.a) * s.dist, s.r, 1)),
  ];

  // ---- the ocean
  const oceanMat = oceanMaterial(tier, o.moonDir, o.moonColor, islets);
  mats.push(oceanMat);
  const ocean = mesh(new THREE.CircleGeometry(OCEAN_R, minimal ? 48 : 96).rotateX(-Math.PI / 2), oceanMat);
  if (ocean) { ocean.position.y = ISLAND.seaY; ocean.name = "kgw-ocean"; }
  const uOcean = oceanMat.uniforms;

  // ---- the island
  const ground = groundMaterial(tier);
  mats.push(ground.material);
  mesh(groundGeometry(tier), ground.material);

  // ---- the pier: planks across the walk on two stringers, posts down into the bay, a lantern on the end post
  const woodMat = detailMaterial("wood", tier);
  mats.push(woodMat);
  {
    const parts: THREE.BufferGeometry[] = [];
    const plank = new THREE.Color(0.42, 0.33, 0.24), post = new THREE.Color(0.24, 0.19, 0.14);
    for (let z = pier.z0; z < pier.z1; z += 0.32) {
      parts.push(painted(new THREE.BoxGeometry(1.8, 0.06, 0.28).translate(pier.x, pier.y, z + 0.14), plank.clone().multiplyScalar(0.8 + rnd() * 0.3)));
    }
    for (const x of [-0.7, 0.7]) parts.push(painted(new THREE.BoxGeometry(0.12, 0.16, pier.z1 - pier.z0).translate(pier.x + x, pier.y - 0.11, (pier.z0 + pier.z1) / 2), post));
    for (let z = pier.z0 + 0.3; z <= pier.z1; z += 2.4) {
      for (const x of [-0.85, 0.85]) {
        const end = z + 2.4 > pier.z1;
        const top = pier.y + (end ? 0.9 : 0.05);
        parts.push(painted(new THREE.CylinderGeometry(0.09, 0.1, top + 2.2, 6).translate(pier.x + x, (top - 2.2) / 2, z), post));
      }
    }
    // the lantern post at the end, and a step down onto the sand at the foot
    parts.push(painted(new THREE.CylinderGeometry(0.05, 0.05, 1.5, 6).translate(pier.x + 0.85, pier.y + 0.75, pier.z1 - 0.2), post));
    parts.push(painted(new THREE.BoxGeometry(0.26, 0.05, 0.26).translate(pier.x + 0.85, pier.y + 1.52, pier.z1 - 0.2), post));
    parts.push(painted(new THREE.BoxGeometry(1.6, 0.08, 0.3).translate(pier.x, pier.y * 0.45, pier.z0 - 0.35), plank));
    const pierMesh = mesh(merged(parts), woodMat);
    if (pierMesh) pierMesh.userData.kgwOutdoor = "fish"; // P-WORLDS.KG7: a click on the pier fishes (kgw_scene pickOutdoor)
  }
  const lanternMat = new THREE.MeshBasicMaterial({ color: new THREE.Color("#ffcf7a").multiplyScalar(3), toneMapped: false });
  mats.push(lanternMat);
  const lantern = mesh(new THREE.SphereGeometry(0.11, 10, 8), lanternMat);
  lantern?.position.set(pier.x + 0.85, pier.y + 1.38, pier.z1 - 0.2);
  if (rich && lantern) {
    const l = new THREE.PointLight("#ffb45e", 6, 9, 1.6);
    l.position.copy(lantern.position);
    group.add(l);
  }

  // ---- rocks on the beach and at the headlands; the islets and sea stacks share their material
  const stoneMat = detailMaterial("stone", tier);
  mats.push(stoneMat);
  {
    const parts: THREE.BufferGeometry[] = [];
    const rock = new THREE.Color(0.11, 0.105, 0.1);
    const clusters = minimal ? 6 : 12;
    let placed = 0;
    for (let tries = 0; tries < 400 && placed < clusters; tries++) {
      const a = rnd() * TAU, r = 20 + rnd() * (ISLAND.radius + 4);
      const x = ISLAND.cx + Math.sin(a) * r, z = ISLAND.cz + Math.cos(a) * r;
      const d = islandShore(x, z);
      if (d < -0.5 || d > 3.5) continue;
      if (Math.abs(x - pier.x) < 6 && z > 0 && z < pier.z1 + 4) continue; // the path and the pier stay clear
      placed++;
      const n = 1 + Math.floor(rnd() * 3);
      for (let k = 0; k < n; k++) {
        const s = 0.4 + rnd() * 0.8;
        const g = roughen(new THREE.IcosahedronGeometry(1, 1), 0.35, placed * 7 + k)
          .scale(s * 1.3, s * 0.7, s)
          .rotateY(rnd() * TAU)
          .translate(x + (rnd() - 0.5) * 1.6, groundY(x, z, d) - 0.15, z + (rnd() - 0.5) * 1.6);
        parts.push(painted(g, rock.clone().multiplyScalar(0.8 + rnd() * 0.4)));
      }
    }
    const sand = new THREE.Color(0.3, 0.27, 0.21), green = new THREE.Color(0.04, 0.07, 0.04), trunk = new THREE.Color(0.1, 0.08, 0.06);
    for (const s of isletSpots) {
      const cx = Math.sin(s.a) * s.dist, cz = Math.cos(s.a) * s.dist;
      parts.push(painted(roughen(new THREE.SphereGeometry(1, 14, 5, 0, TAU, 0, Math.PI / 2), 0.2, 11).scale(s.r * 1.15, 1.2, s.r * 0.95).translate(cx, -0.6, cz), sand));
      parts.push(painted(roughen(new THREE.SphereGeometry(1, 12, 6, 0, TAU, 0, Math.PI / 2), 0.3, 13).scale(s.r * 0.8, s.r * 0.32, s.r * 0.65).translate(cx, -0.2, cz), green));
      const palms = 2 + Math.floor(rnd() * 3);
      for (let k = 0; k < palms; k++) {
        const a = rnd() * TAU, r = rnd() * s.r * 0.5;
        palmSilhouette(parts, new THREE.Vector3(cx + Math.sin(a) * r, 0.5, cz + Math.cos(a) * r), 6 + rnd() * 4, 0.8 + rnd() * 1.4, rnd() * TAU, trunk, green, 6);
      }
    }
    for (const s of stackSpots) {
      const cx = Math.sin(s.a) * s.dist, cz = Math.cos(s.a) * s.dist;
      parts.push(painted(roughen(new THREE.CylinderGeometry(s.r * 0.6, s.r, s.h, 7, 4), 0.3, 17).translate(cx, s.h / 2 - 1, cz), rock));
      parts.push(painted(roughen(new THREE.IcosahedronGeometry(s.r * 0.75, 1), 0.3, 19).scale(1, 0.5, 1).translate(cx, s.h - 0.8, cz), green));
    }
    mesh(merged(parts), stoneMat);
  }

  // ---- the jungle range behind the house
  const mountMat = new THREE.ShaderMaterial({
    name: "KgwMountains",
    defines: minimal ? { KGW_OCT: 2 } : { KGW_OCT: 3, KGW_FALL: "" },
    vertexShader: MOUNT_VS,
    fragmentShader: MOUNT_FS,
    uniforms: {
      uTime: { value: 0 },
      uMoonDir: { value: o.moonDir.clone().normalize() },
      uMoonColor: { value: o.moonColor.clone() },
      uHaze: { value: o.fogColor.clone().lerp(new THREE.Color(0.045, 0.066, 0.12), 0.55) },
      uFogDensity: { value: 0.0105 },
      uDay: { value: 0 },
      uFall: { value: (() => { const [px, pz] = peakAt(PEAKS[0]!); return new THREE.Vector4(px - 7, pz + 10, 4, 30); })() },
    },
  });
  mats.push(mountMat);
  mesh(mountainGeometry(tier, o.moonDir), mountMat);

  // ---- the jungle wall along the island's inland edge: clumps of broadleaf crowns with a palm or two over them,
  // dark and moon-rimmed; never in front of the house, never inside a palm grove (setTrees)
  const clumpParts: THREE.BufferGeometry[] = [];
  {
    const leafC = new THREE.Color(0.06, 0.11, 0.06), trunkC = new THREE.Color(0.08, 0.07, 0.06), palmC = new THREE.Color(0.05, 0.085, 0.04);
    clumpParts.push(painted(new THREE.CylinderGeometry(0.04, 0.06, 0.5, 5).translate(0, 0.25, 0), trunkC));
    for (let k = 0; k < 5; k++) {
      const a = k * 1.9;
      clumpParts.push(painted(new THREE.IcosahedronGeometry(0.3 + (k % 2) * 0.08, 1).scale(1.25, 0.8, 1.25).translate(Math.sin(a) * 0.28, 0.45 + (k % 3) * 0.12, Math.cos(a) * 0.25), leafC.clone().multiplyScalar(0.85 + (k % 3) * 0.12)));
    }
    palmSilhouette(clumpParts, new THREE.Vector3(0.3, 0.3, 0.1), 0.95, 0.12, 0.6, trunkC, palmC, 7);
    palmSilhouette(clumpParts, new THREE.Vector3(-0.35, 0.3, -0.1), 0.75, 0.1, 3.4, trunkC, palmC, 6);
  }
  const clumpG = merged(clumpParts);
  const jungleMat = new THREE.MeshLambertMaterial({ vertexColors: true, side: THREE.DoubleSide });
  mats.push(jungleMat);
  const want = minimal ? 70 : tier === "reduced" ? 150 : tier === "full" ? 260 : 360;
  const spots: { x: number; z: number; r: number; m: THREE.Matrix4 }[] = [];
  {
    const q = new THREE.Quaternion(), s = new THREE.Vector3(), p = new THREE.Vector3(), up = new THREE.Vector3(0, 1, 0);
    const near = ISLAND.beachWidth + 1.5, far = ISLAND.beachWidth + 15;
    for (let tries = 0; tries < want * 40 && spots.length < want; tries++) {
      const a = rnd() * TAU, r = ISLAND.radius - far - 4 + rnd() * (far + 4);
      const x = ISLAND.cx + Math.sin(a) * r, z = ISLAND.cz + Math.cos(a) * r;
      const d = islandShore(x, z);
      if (d < near || d > far) continue;
      if (Math.hypot(x, z) < 42 && Math.abs(Math.atan2(x, z)) < LAKE_ARC + 0.2) continue; // the view from the porch
      const h = 7 + rnd() * 6;
      q.setFromAxisAngle(up, rnd() * TAU);
      const m = new THREE.Matrix4().compose(p.set(x, groundY(x, z, d) - 0.2, z), q, s.set(h * (1.1 + rnd() * 0.4), h, h * (1.1 + rnd() * 0.4)));
      spots.push({ x, z, r: h * 0.6, m });
    }
  }
  let jungle: THREE.InstancedMesh | null = null;
  if (clumpG && spots.length) {
    geos.push(clumpG);
    jungle = new THREE.InstancedMesh(clumpG, jungleMat, spots.length);
    jungle.frustumCulled = false;
    spots.forEach((sp, i) => jungle?.setMatrixAt(i, sp.m));
    group.add(jungle);
  }
  const hidden = new THREE.Matrix4().makeScale(0, 0, 0);

  let time = 0;
  let disposed = false;
  return {
    group,
    update(_tSec: number, dt: number, motion: boolean): void {
      // the clock runs only with motion, so a pause freezes the sea and a resume does not jump
      if (motion) time += Math.min(Math.max(dt, 0), 0.25);
      uOcean.uTime!.value = time;
      uOcean.uFoamTime!.value = minimal ? 0 : time;
      (uOcean.uMoonDir!.value as THREE.Vector3).copy(o.moonDir).normalize();
      (uOcean.uMoonColor!.value as THREE.Color).copy(o.moonColor);
      mountMat.uniforms.uTime!.value = time;
      (mountMat.uniforms.uMoonDir!.value as THREE.Vector3).copy(o.moonDir).normalize();
      (mountMat.uniforms.uMoonColor!.value as THREE.Color).copy(o.moonColor);
    },
    setTrees(trees): void {
      ground.setTrees(trees);
      if (!jungle) return;
      spots.forEach((sp, i) => {
        const inGrove = trees.some((t) => Math.hypot(sp.x - t.base[0], sp.z - t.base[2]) < t.crown + 4 + sp.r);
        jungle?.setMatrixAt(i, inGrove ? hidden : sp.m);
      });
      jungle.instanceMatrix.needsUpdate = true;
    },
    setSky(s): void {
      (uOcean.uSkyH!.value as THREE.Color).copy(s.horizon);
      (uOcean.uSkyZ!.value as THREE.Color).copy(s.zenith);
      const mu = mountMat.uniforms;
      mu.uDay!.value = s.day;
      (mu.uHaze!.value as THREE.Color).copy(s.fog).lerp(s.horizon, 0.55); // the night's: as created above
      mu.uFogDensity!.value = s.fogDensity;
    },
    dispose(): void {
      if (disposed) return;
      disposed = true;
      jungle?.dispose();
      group.clear();
      for (const g of geos) g.dispose();
      for (const m of mats) m.dispose();
    },
  };
}
