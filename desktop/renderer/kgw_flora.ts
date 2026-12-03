// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_flora.ts - P-WORLDS.KG2 (ADR-0706): the Knowledge World's banyan flora materials and cards.
// Procedural banyan bark (MeshStandardMaterial patched with kgw noise: vertical fissures, lenticel bands, knobbly
// root plates, damp base, moss and lichen, screen-derivative bump), a painted ficus leaf-cluster atlas with its
// luminance normal map, the leaf-cluster card set and a grass and fern tuft for InstancedMesh, with vertex-stage
// wind, back-lit translucency toward the moon, a warm glow toward the cabin light and a faint rim of the user's hue.
//
// Ported ideas and structure (rewritten on kgw_noise.ts; license texts in THIRD-PARTY-NOTICES.md):
// - dryad src/barkMaterial.js (ridged FBM furrows with per-octave fwidth fade, cross cracks, lenticel dashes,
//   lichen pooling, roughness from height), src/leafTexture.js (makeLeafClusterTexture, buildLeafNormalMap) and
//   src/leafMesh.js (opaque_fragment back-lit translucency): https://github.com/owenyuwono/dryad,
//   Copyright (c) 2026 owenyuwono, MIT.
// - realistic-forest src/veg/treeMaterials.js barkHeight (stretched ridged fissures, cross checks, Worley plates):
//   Copyright (c) 2026 Token Gremlin, MIT.
// - jungle-trail src/world/vegetation.js windOffset (layered sway, travelling gusts, flex-squared amplitude,
//   bend shortening): Copyright (c) 2026 Prasenjit (StarKnightt), MIT.
//
// Contract: bark tubes carry uv (x: metres along, y: metres around) and optionally `aRoot` (1 near the ground);
// the leaf and grass geometries are built here. All three materials share one uniform object (time, wind, moon
// direction, warm light, hue), so update() and setLights() only write numbers.

import * as THREE from "three";
import { BUMP_GLSL, NOISE_GLSL } from "./kgw_noise.ts";
import type { PerfTier } from "./perf_tier.ts";

export interface KgwFlora {
  /** Bark for every tube geometry whose uv is (x: metres along the tube, y: metres around it), plus attribute aRoot (float 0..1: 1 near the ground) when present (missing = 0). */
  readonly bark: THREE.MeshStandardMaterial;
  /** A banyan leaf-cluster card set (alpha-tested crossed quads, origin at the cluster's attachment point, about 1.4 wide, +Y up) for InstancedMesh; instance scale and rotation vary per instance. */
  readonly leafGeometry: THREE.BufferGeometry;
  readonly leaves: THREE.MeshStandardMaterial;
  /** A grass and fern tuft (crossed blades, about 0.5 tall, origin at its base) for InstancedMesh on the ground. */
  readonly grassGeometry: THREE.BufferGeometry;
  readonly grass: THREE.MeshStandardMaterial;
  /** Wind, moonlight direction for leaf back-lighting, and the cabin's warm light position for the lantern-side glow. */
  update(tSec: number, motion: boolean): void;
  setLights(moonDir: THREE.Vector3, warmPos: THREE.Vector3, warmColor: THREE.Color): void;
  /** The leaf tint follows the user's glow hue a little (a faint rim of it on the leaf edges), #rrggbb. */
  setHue(hex: string): void;
  dispose(): void;
}

type Style = "florida" | "ozarks";
/** 0 minimal, 1 reduced, 2 full, 3 ultra and cinematic. */
type Level = 0 | 1 | 2 | 3;

function levelOf(tier: PerfTier): Level {
  switch (tier) {
    case "minimal": return 0;
    case "reduced": return 1;
    case "full": return 2;
    case "ultra":
    case "cinematic": return 3;
  }
}

/** mulberry32: a deterministic 0..1 generator. */
function random(seed: number): () => number {
  let a = (seed >>> 0) || 0x9e3779b9;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

const f4 = (n: number): string => n.toFixed(4);
/** An sRGB hex as a linear GLSL vec3 (THREE.Color converts to the linear working space). */
function v3(hex: number): string {
  const c = new THREE.Color(hex);
  return `vec3(${f4(c.r)}, ${f4(c.g)}, ${f4(c.b)})`;
}

/** Replace one three.js chunk include, failing loudly if three renamed it. */
function patch(src: string, chunk: string, code: string): string {
  const key = `#include <${chunk}>`;
  if (!src.includes(key)) throw new Error(`kgw_flora: shader chunk <${chunk}> not found`);
  return src.replace(key, () => code);
}

// ---------------------------------------------------------------------------------------------------------------
// Shared uniforms
// ---------------------------------------------------------------------------------------------------------------

interface FloraUniforms {
  uKgwTime: { value: number };
  /** 1 with motion, 0 when reduced motion is on (wind and the hue shimmer stop). */
  uKgwWind: { value: number };
  uKgwWindDir: { value: THREE.Vector2 };
  /** World-space direction toward the moon (normalised). */
  uKgwMoonDir: { value: THREE.Vector3 };
  uKgwWarmPos: { value: THREE.Vector3 };
  uKgwWarmColor: { value: THREE.Color };
  uKgwHue: { value: THREE.Color };
}

// ---------------------------------------------------------------------------------------------------------------
// Bark
// ---------------------------------------------------------------------------------------------------------------

interface BarkStyle {
  a: number; b: number; crest: number; groove: number; lent: number; damp: number;
  moss: number; mossDeep: number; lichen: number; mossAmt: number; lichenAmt: number;
}

const BARK: Record<Style, BarkStyle> = {
  florida: {
    a: 0x9a9384, b: 0x776f62, crest: 0xaba597, groove: 0x3d352d, lent: 0xc2b59b, damp: 0x2e3024,
    moss: 0x55722c, mossDeep: 0x2c4519, lichen: 0xa9bca4, mossAmt: 1.0, lichenAmt: 1.0,
  },
  ozarks: {
    a: 0x85776a, b: 0x64574a, crest: 0x968a7c, groove: 0x33291f, lent: 0xa8967d, damp: 0x2c2a22,
    moss: 0x5d6b2e, mossDeep: 0x34401b, lichen: 0xb0b498, mossAmt: 0.55, lichenAmt: 0.75,
  },
};

const BARK_VERT_PARS = /* glsl */ `
attribute float aRoot;
varying vec2 vKgwUv;
varying float vKgwRoot;
varying vec3 vKgwWp;
varying vec3 vKgwWN;
`;

const BARK_BEGIN_VERTEX = /* glsl */ `
#include <begin_vertex>
vKgwUv = uv;
vKgwRoot = aRoot;
{
  mat4 kgwM = modelMatrix;
#ifdef USE_INSTANCING
  kgwM = modelMatrix * instanceMatrix;
#endif
  vKgwWp = (kgwM * vec4(transformed, 1.0)).xyz;
  vKgwWN = normalize(mat3(kgwM) * objectNormal);
}
`;

/** Band-limited ridged FBM, contour lines and the bark surface. `h` is in centimetres of relief. */
const BARK_FRAG_FNS = /* glsl */ `
varying vec2 vKgwUv;
varying float vKgwRoot;
varying vec3 vKgwWp;
varying vec3 vKgwWN;

// Ridged FBM whose octaves fade to their mean once they go sub-pixel (dryad ridgedFBM aaFade).
float kgwRidgedAA(vec2 p, int oct) {
  vec2 d = fwidth(p);
  float fp = max(d.x, d.y);
  float s = 0.0, a = 0.55, f = 1.0;
  for (int i = 0; i < 8; i++) {
    if (i >= oct) break;
    float n = 1.0 - abs(kgwNoise(p) * 2.0 - 1.0);
    s += a * mix(0.42, n * n, 1.0 - smoothstep(0.2, 0.6, fp * f));
    p = mat2(1.7, 1.1, -1.1, 1.7) * p + 9.1;
    f *= 2.02;
    a *= 0.5;
  }
  return s;
}
float kgwFbmAA(vec2 p, int oct) {
  vec2 d = fwidth(p);
  float fp = max(d.x, d.y);
  float s = 0.0, a = 0.5, f = 1.0;
  for (int i = 0; i < 8; i++) {
    if (i >= oct) break;
    s += a * mix(0.5, kgwNoise(p), 1.0 - smoothstep(0.2, 0.6, fp * f));
    p = mat2(1.6, 1.2, -1.2, 1.6) * p + 17.3;
    f *= 2.0;
    a *= 0.5;
  }
  return s;
}
// A thin line on the 0.5 contour of v (half-width w in v units); dims instead of aliasing when sub-pixel.
float kgwLine(float v, float w) {
  float fw = fwidth(v);
  float d = abs(v - 0.5);
  return (1.0 - smoothstep(w * 0.3, w + fw, d)) * clamp(w / (w + fw * 0.6), 0.0, 1.0);
}

void kgwBark(vec2 uv, float root, vec3 wp, vec3 wn, out float h, out vec3 alb, out float rough) {
  float l = uv.x;   // metres along the tube
  float a = uv.y;   // metres around it
  float fwm = length(fwidth(uv));
  // Fissures meander side to side but run long along the grain (realistic-forest barkHeight stretch).
  float warp = kgwNoise(vec2(a * 0.9, l * 0.12) + 3.1) - 0.5;
  float relief = kgwRidgedAA(vec2(a * 1.8 + warp * 0.9, l * 0.32), KGW_OCT) / (0.55 * (2.0 - exp2(1.0 - float(KGW_OCT))));
  float groove = kgwLine(kgwNoise(vec2(a * 2.6 + warp * 1.3, l * 0.30) + 17.0), 0.035);
  float crack = 0.0, grain = 0.0, lent = 0.0, knob = 0.0, lich = 0.0;
#if KGW_TIER >= 2
  groove = max(groove, kgwLine(kgwNoise(vec2(a * 6.1 + warp * 2.0, l * 0.75) + 41.0), 0.03) * 0.55);
  // Cross cracks chop the ridge crests (dryad BARK_XCRACK, realistic-forest cross checks).
  float cr = 1.0 - abs(kgwNoise(vec2(a * 0.45, l * 2.2) + 7.0) * 2.0 - 1.0);
  crack = cr * cr * cr * cr * smoothstep(0.35, 0.75, relief);
  grain = kgwFbmAA(vec2(a * 16.0, l * 3.5) + 41.0, 3) / 0.875 - 0.5;
#endif
#if KGW_TIER >= 1
  // Horizontal lenticel bands: broken pale corky dashes around the trunk.
  float band = l * 3.1 + kgwNoise(vec2(a * 0.8, l * 0.3)) * 0.9;
  float fb = fwidth(band);
  float bd = abs(fract(band) - 0.5);
  float gate = kgwNoise(vec2(a * 4.2, floor(band) * 1.73 + 0.5));
  lent = (1.0 - smoothstep(0.03, 0.06 + fb, bd)) * smoothstep(0.5, 0.68, gate) * clamp(0.06 / (0.06 + fb), 0.0, 1.0);
  // Knobbly plates (Worley domes), much stronger on the roots.
  knob = 1.0 - smoothstep(0.0, 0.75, kgwWorley(vec2(a * 1.3, l * 0.8) + 5.0).x);
  vec2 wl = kgwWorley(vec2(a * 3.4, l * 2.6) + 23.0);
  lich = (1.0 - smoothstep(0.16, 0.3, wl.x)) * step(0.62, wl.y);
#endif
  float mossN = kgwFbmAA(vec2(a * 1.7, l * 0.9) + 13.0, 3) / 0.875;
  float damp = clamp(smoothstep(0.35, 1.0, root) * 0.8 + (1.0 - smoothstep(0.0, 0.8, wp.y)) * 0.6, 0.0, 1.0);
  float moss = smoothstep(0.42, 0.72, wn.y * 0.55 + root * 0.45 + (mossN - 0.5) * 0.7 + groove * 0.12) * KGW_MOSS;
  lich *= (1.0 - moss) * (1.0 - damp * 0.7) * KGW_LICHEN;

  float tone = kgwFbmAA(vec2(a * 0.35, l * 0.08) + 5.0, 2) / 0.75;
  vec3 c = mix(KGW_BARK_B, KGW_BARK_A, smoothstep(0.25, 0.75, tone));
  c = mix(c, KGW_BARK_CREST, clamp(smoothstep(0.55, 0.95, relief) * 0.45 + knob * 0.15, 0.0, 1.0));
  c *= 0.9 + 0.2 * relief;
  c = mix(c, KGW_BARK_GROOVE, clamp(groove * 0.85 + crack * 0.4, 0.0, 1.0));
  c = mix(c, KGW_BARK_LENT, lent * 0.3);
  c += grain * 0.04;
  c = mix(c, c * 0.55 + KGW_BARK_DAMP * 0.25, damp * 0.75);
  float mt = mix(0.5, kgwNoise(vec2(a, l) * 9.0 + 3.0), 1.0 - smoothstep(0.03, 0.1, fwm));
  vec3 mossC = mix(KGW_MOSS_DEEP, KGW_MOSS_LIT, smoothstep(0.2, 0.8, mt) * (0.6 + 0.4 * max(wn.y, 0.0)));
  c = mix(c, mossC, moss);
  c = mix(c, KGW_LICHEN_C, lich * 0.8);
  alb = max(c, vec3(0.0));

  h = relief * 0.5 - groove * 0.7 - crack * 0.25 + lent * 0.18 + knob * mix(0.5, 2.6, root) + grain * 0.24;
  h = mix(h, h * 0.4 + mossN * 0.5 + mt * 0.15, moss);   // moss fills the grooves
  rough = 0.82 - smoothstep(0.55, 0.95, relief) * 0.1 + groove * 0.1 - damp * 0.32;
  rough = mix(rough, 0.96, moss);
  rough = mix(rough, 0.9, lich);
  rough = clamp(rough, 0.3, 1.0);
}
`;

const BARK_MAP_FRAGMENT = /* glsl */ `
#include <map_fragment>
float kgwH = 0.0;
float kgwRough = 0.8;
vec3 kgwAlb = vec3(0.5);
kgwBark(vKgwUv, vKgwRoot, vKgwWp, normalize(vKgwWN), kgwH, kgwAlb, kgwRough);
diffuseColor.rgb *= kgwAlb;
`;

const BARK_ROUGHNESS_FRAGMENT = /* glsl */ `
float roughnessFactor = roughness * kgwRough;
`;

const BARK_NORMAL_FRAGMENT = /* glsl */ `
#include <normal_fragment_maps>
#ifdef KGW_BUMP
{
  float kgwFw = length(fwidth(vKgwUv));
  normal = kgwBump(-vViewPosition, normal, kgwH, 0.01 * mix(0.35, 1.0, 1.0 - smoothstep(0.012, 0.06, kgwFw)));
}
#endif
`;

function createBark(level: Level, style: Style, U: FloraUniforms): THREE.MeshStandardMaterial {
  const s = BARK[style];
  const oct = [2, 3, 4, 5][level] ?? 4;
  const defs = [
    `#define KGW_TIER ${level}`,
    `#define KGW_OCT ${oct}`,
    level >= 1 ? "#define KGW_BUMP" : "",
    `#define KGW_MOSS ${f4(s.mossAmt)}`,
    `#define KGW_LICHEN ${f4(s.lichenAmt)}`,
    `#define KGW_BARK_A ${v3(s.a)}`,
    `#define KGW_BARK_B ${v3(s.b)}`,
    `#define KGW_BARK_CREST ${v3(s.crest)}`,
    `#define KGW_BARK_GROOVE ${v3(s.groove)}`,
    `#define KGW_BARK_LENT ${v3(s.lent)}`,
    `#define KGW_BARK_DAMP ${v3(s.damp)}`,
    `#define KGW_MOSS_LIT ${v3(s.moss)}`,
    `#define KGW_MOSS_DEEP ${v3(s.mossDeep)}`,
    `#define KGW_LICHEN_C ${v3(s.lichen)}`,
  ].join("\n");
  const m = new THREE.MeshStandardMaterial({ color: 0xffffff, roughness: 1, metalness: 0 });
  m.onBeforeCompile = (shader) => {
    Object.assign(shader.uniforms, U);
    let vs = shader.vertexShader;
    vs = patch(vs, "common", `#include <common>\n${BARK_VERT_PARS}`);
    vs = patch(vs, "begin_vertex", BARK_BEGIN_VERTEX);
    shader.vertexShader = vs;
    let fs = shader.fragmentShader;
    fs = patch(fs, "common", `#include <common>\n${defs}\n${NOISE_GLSL}\n${BUMP_GLSL}\n${BARK_FRAG_FNS}`);
    fs = patch(fs, "map_fragment", BARK_MAP_FRAGMENT);
    fs = patch(fs, "roughnessmap_fragment", BARK_ROUGHNESS_FRAGMENT);
    fs = patch(fs, "normal_fragment_maps", BARK_NORMAL_FRAGMENT);
    shader.fragmentShader = fs;
  };
  m.customProgramCacheKey = () => `kgw-bark-${level}-${style}`;
  return m;
}

// ---------------------------------------------------------------------------------------------------------------
// Foliage shaders (leaves and grass)
// ---------------------------------------------------------------------------------------------------------------

const FOLIAGE_VERT_PARS = /* glsl */ `
uniform float uKgwTime;
uniform float uKgwWind;
uniform vec2 uKgwWindDir;
varying vec3 vKgwWp;
varying vec3 vKgwTint;
varying float vKgwHash;
#ifdef KGW_LEAF
varying vec3 vKgwSphN;
#endif
// jungle-trail windOffset: three layered sways phased by position, a slow travelling gust, amplitude growing with
// flex squared (a cantilever), and the bend shortening the stem; plus a small leaf flutter.
vec3 kgwWindOffset(vec3 wp, vec3 origin, float flex, float amp) {
  float t = uKgwTime;
  float ph = origin.x * 0.24 + origin.z * 0.31 + wp.y * 0.05;
  float gust = 0.5 + 0.5 * sin(t * 0.21 - wp.x * 0.030 - wp.z * 0.024);
  gust *= gust;
  float sway = sin(t * 0.95 + ph) * 0.60 + sin(t * 2.13 + ph * 1.7) * 0.26 + sin(t * 4.60 + ph * 3.1) * 0.11;
  float k = flex * flex * amp * uKgwWind * (0.22 + 0.90 * gust);
  vec3 o = vec3(uKgwWindDir.x, 0.0, uKgwWindDir.y) * sway * k;
  o.y -= abs(sway) * k * 0.30;
  float flutter = sin(t * 5.7 + dot(wp, vec3(1.9, 2.3, 1.7))) * k * 0.18;
  o += vec3(-uKgwWindDir.y, 0.6, uKgwWindDir.x) * flutter;
  return o;
}
`;

const FOLIAGE_BEGIN_VERTEX = /* glsl */ `
#include <begin_vertex>
{
  mat4 kgwM = modelMatrix;
#ifdef USE_INSTANCING
  kgwM = modelMatrix * instanceMatrix;
#endif
  vec3 kgwOrigin = kgwM[3].xyz;
  vec3 kgwW = (kgwM * vec4(transformed, 1.0)).xyz;
  float kgwFlex = KGW_FLEX;
  vec3 kgwOff = kgwWindOffset(kgwW, kgwOrigin, kgwFlex, KGW_SWAY);
  // Back into the local frame so project_vertex and worldpos_vertex both see the swayed position.
  transformed += inverse(mat3(kgwM)) * kgwOff;
  vKgwWp = kgwW + kgwOff;
  float kgwH = kgwHash12(kgwOrigin.xz * 0.731 + vec2(kgwOrigin.y * 1.37, 3.1));
  vKgwHash = kgwH;
  vKgwTint = mix(KGW_TINT_LO, KGW_TINT_HI, kgwH) * mix(KGW_SHADE, 1.0, kgwFlex);
#ifdef KGW_LEAF
  if (fract(kgwH * 13.73) > KGW_YELLOW) vKgwTint *= vec3(1.3, 1.12, 0.55);
  vec3 kgwS = position - vec3(0.0, 0.55, 0.0);
#ifdef USE_INSTANCING
  kgwS = mat3(instanceMatrix) * kgwS;
#endif
  vKgwSphN = normalMatrix * kgwS;
#endif
}
`;

const FOLIAGE_FRAG_PARS = /* glsl */ `
uniform float uKgwTime;
uniform float uKgwWind;
uniform vec3 uKgwMoonDir;
uniform vec3 uKgwWarmPos;
uniform vec3 uKgwWarmColor;
uniform vec3 uKgwHue;
varying vec3 vKgwWp;
varying vec3 vKgwTint;
varying float vKgwHash;
#ifdef KGW_LEAF
varying vec3 vKgwSphN;
#endif
`;

/** Keeps alpha-tested leaves from thinning out in the far mips (alpha scaled by the mip level). */
const LEAF_MAP_FRAGMENT = /* glsl */ `
#include <map_fragment>
float kgwEdge = 0.0;
#ifdef USE_MAP
{
  vec2 kgwD = fwidth(vMapUv * vec2(textureSize(map, 0)));
  float kgwLod = max(0.0, log2(max(max(kgwD.x, kgwD.y), 1e-6)));
  diffuseColor.a *= 1.0 + kgwLod * 0.25;
}
#endif
`;

const FOLIAGE_COLOR_FRAGMENT = /* glsl */ `
#include <color_fragment>
diffuseColor.rgb *= vKgwTint;
`;

/** The normal map's alpha carries the leaf-edge proximity used by the hue rim; the normal bends toward the
 *  cluster's sphere for soft volumetric shading (dryad canopy normal). */
const LEAF_NORMAL_FRAGMENT = /* glsl */ `
#ifdef USE_NORMALMAP_TANGENTSPACE
{
  vec4 kgwNm = texture2D(normalMap, vNormalMapUv);
  vec3 mapN = kgwNm.xyz * 2.0 - 1.0;
  mapN.xy *= normalScale;
  normal = normalize(tbn * mapN);
  kgwEdge = kgwNm.a;
}
#else
#include <normal_fragment_maps>
#endif
{
  vec3 kgwS = normalize(vKgwSphN);
  normal = normalize(normal + kgwS * 0.8 * (0.5 + 0.5 * dot(normal, kgwS)));
}
`;

/** Grass normals point mostly up: undo the DOUBLE_SIDED flip so back faces are not lit from below. */
const GRASS_NORMAL_FRAGMENT = /* glsl */ `
#include <normal_fragment_maps>
normal = normalize(vNormal);
`;

/** dryad leafMesh opaque_fragment block: wrap-diffuse back transmission plus a forward-scatter lobe, tinted
 *  yellow-green; a warm glow toward the cabin light; the faint hue rim on leaf edges. */
const FOLIAGE_OPAQUE_FRAGMENT = /* glsl */ `
{
  vec3 kN = normalize(normal);
  vec3 kV = normalize(vViewPosition);
#if KGW_TIER >= 1
  vec3 kLm = normalize((viewMatrix * vec4(uKgwMoonDir, 0.0)).xyz);
  vec3 kTrans = clamp(diffuseColor.rgb * vec3(1.35, 1.5, 0.95), 0.0, 1.0);
  float kBack = clamp(dot(-kN, kLm) * 0.6 + 0.4, 0.0, 1.0);
  float kSc = pow(max(dot(-kV, kLm), 0.0), 3.0) * (gl_FrontFacing ? 0.12 : 0.35);
  outgoingLight += kTrans * KGW_MOON_TINT * (kBack * 0.3 + kSc) * KGW_TRANS;
  vec3 kToW = uKgwWarmPos - vKgwWp;
  float kD = length(kToW);
  vec3 kLw = (viewMatrix * vec4(kToW / max(kD, 1e-3), 0.0)).xyz;
  float kAtt = 1.0 / (1.0 + 0.05 * kD * kD);
  float kWrap = abs(dot(kN, kLw)) * 0.5 + 0.5;
  outgoingLight += mix(diffuseColor.rgb, kTrans, 0.5) * uKgwWarmColor * kAtt * kWrap * KGW_WARM;
#endif
#ifdef KGW_LEAF
  float kFres = 1.0 - abs(dot(kN, kV));
  float kPulse = 1.0 + 0.3 * sin(uKgwTime * 0.9 + vKgwHash * 6.2832) * uKgwWind;
  outgoingLight += uKgwHue * kgwEdge * (0.35 + 0.65 * kFres * kFres) * KGW_RIM * kPulse;
#endif
}
#include <opaque_fragment>
`;

interface FoliageKind {
  kind: "leaf" | "grass";
  sway: number;
  flex: string;
  tintLo: string;
  tintHi: string;
  shade: number;
  yellow: number;
  trans: number;
  warm: number;
}

function patchFoliage(m: THREE.MeshStandardMaterial, level: Level, style: Style, k: FoliageKind, U: FloraUniforms): void {
  const defs = [
    `#define KGW_TIER ${level}`,
    k.kind === "leaf" ? "#define KGW_LEAF" : "",
    `#define KGW_SWAY ${f4(k.sway)}`,
    `#define KGW_FLEX ${k.flex}`,
    `#define KGW_TINT_LO ${k.tintLo}`,
    `#define KGW_TINT_HI ${k.tintHi}`,
    `#define KGW_SHADE ${f4(k.shade)}`,
    `#define KGW_YELLOW ${f4(k.yellow)}`,
    `#define KGW_TRANS ${f4(k.trans)}`,
    `#define KGW_WARM ${f4(k.warm)}`,
    "#define KGW_RIM 0.10",
    "#define KGW_MOON_TINT vec3(0.30, 0.42, 0.62)",
  ].join("\n");
  m.onBeforeCompile = (shader) => {
    Object.assign(shader.uniforms, U);
    let vs = shader.vertexShader;
    vs = patch(vs, "common", `#include <common>\n${defs}\n${NOISE_GLSL}\n${FOLIAGE_VERT_PARS}`);
    vs = patch(vs, "begin_vertex", FOLIAGE_BEGIN_VERTEX);
    shader.vertexShader = vs;
    let fs = shader.fragmentShader;
    fs = patch(fs, "common", `#include <common>\n${defs}\n${FOLIAGE_FRAG_PARS}`);
    if (k.kind === "leaf") fs = patch(fs, "map_fragment", LEAF_MAP_FRAGMENT);
    fs = patch(fs, "color_fragment", FOLIAGE_COLOR_FRAGMENT);
    fs = patch(fs, "normal_fragment_maps", k.kind === "leaf" ? LEAF_NORMAL_FRAGMENT : GRASS_NORMAL_FRAGMENT);
    fs = patch(fs, "opaque_fragment", FOLIAGE_OPAQUE_FRAGMENT);
    shader.fragmentShader = fs;
  };
  m.customProgramCacheKey = () => `kgw-${k.kind}-${level}-${style}`;
}

// ---------------------------------------------------------------------------------------------------------------
// Leaf atlas (dryad makeLeafClusterTexture + buildLeafNormalMap)
// ---------------------------------------------------------------------------------------------------------------

interface LeafPalette {
  hue: [number, number]; sat: [number, number]; light: [number, number];
  yellow: number; yellowHue: [number, number]; twig: string; seed: number;
}

const LEAF_PAL: Record<Style, LeafPalette> = {
  florida: { hue: [92, 126], sat: [34, 52], light: [19, 31], yellow: 0.03, yellowHue: [48, 60], twig: "#5d5043", seed: 0xb4a7 },
  ozarks: { hue: [84, 116], sat: [28, 44], light: [17, 28], yellow: 0.1, yellowHue: [32, 52], twig: "#4d3f33", seed: 0x0242 },
};

function hsl(h: number, s: number, l: number, a = 1): string {
  const pc = (v: number): string => Math.max(0, Math.min(100, v)).toFixed(1);
  return `hsla(${(((h % 360) + 360) % 360).toFixed(1)}, ${pc(s)}%, ${pc(l)}%, ${a.toFixed(3)})`;
}

/** Ficus leaf outline: broad ovate blade, base at the origin, short acuminate tip at (0, -len). */
function leafPath(ctx: CanvasRenderingContext2D, len: number, wid: number): void {
  ctx.beginPath();
  ctx.moveTo(0, 0);
  ctx.bezierCurveTo(wid * 0.62, -len * 0.04, wid * 0.66, -len * 0.58, wid * 0.1, -len * 0.9);
  ctx.quadraticCurveTo(wid * 0.02, -len * 0.95, 0, -len);
  ctx.quadraticCurveTo(-wid * 0.02, -len * 0.95, -wid * 0.1, -len * 0.9);
  ctx.bezierCurveTo(-wid * 0.66, -len * 0.58, -wid * 0.62, -len * 0.04, 0, 0);
  ctx.closePath();
}

function drawLeaf(ctx: CanvasRenderingContext2D, x: number, y: number, angle: number, len: number, h: number, s: number, l: number): void {
  const wid = len * 0.56;
  ctx.save();
  ctx.translate(x, y);
  ctx.rotate(angle);
  // Blade: the two halves fold slightly, one a touch lighter; a waxy lift toward the base.
  leafPath(ctx, len, wid);
  const across = ctx.createLinearGradient(-wid * 0.5, 0, wid * 0.5, 0);
  across.addColorStop(0, hsl(h, s, l - 4));
  across.addColorStop(0.49, hsl(h, s, l));
  across.addColorStop(0.51, hsl(h, s - 4, l + 5));
  across.addColorStop(1, hsl(h, s, l + 1));
  ctx.fillStyle = across;
  ctx.fill();
  const along = ctx.createLinearGradient(0, 0, 0, -len);
  along.addColorStop(0, hsl(h - 6, s + 8, l + 10, 0.35));
  along.addColorStop(0.5, hsl(h - 6, s + 8, l + 10, 0));
  ctx.fillStyle = along;
  ctx.fill();
  // Pale veins, clipped to the blade: ficus laterals leave the midrib at a wide angle and curve to the margin.
  ctx.save();
  leafPath(ctx, len, wid);
  ctx.clip();
  const vein = hsl(h - 4, s - 10, l + 22);
  ctx.strokeStyle = vein;
  ctx.lineCap = "round";
  ctx.globalAlpha = 0.45;
  ctx.lineWidth = Math.max(1, len * 0.008);
  for (let k = 0; k < 7; k++) {
    const t = 0.13 + k * 0.115;
    const hw = wid * 0.48 * Math.pow(Math.sin(Math.PI * Math.min(0.999, Math.pow(t, 0.8))), 0.8);
    for (const side of [-1, 1]) {
      ctx.beginPath();
      ctx.moveTo(0, -len * t);
      ctx.quadraticCurveTo(side * hw * 0.45, -len * (t + 0.035), side * hw * 0.92, -len * (t + 0.12));
      ctx.stroke();
    }
  }
  ctx.globalAlpha = 0.85;
  ctx.fillStyle = vein;
  ctx.beginPath();
  ctx.moveTo(-len * 0.014, 0);
  ctx.lineTo(0, -len * 0.93);
  ctx.lineTo(len * 0.014, 0);
  ctx.closePath();
  ctx.fill();
  ctx.restore();
  // Darker margin so the silhouette reads in the painterly style.
  leafPath(ctx, len, wid);
  ctx.globalAlpha = 0.6;
  ctx.strokeStyle = hsl(h, s, l - 8);
  ctx.lineWidth = Math.max(1, len * 0.012);
  ctx.stroke();
  ctx.restore();
}

interface LeafSpot { x: number; y: number; angle: number; len: number }

/** One cluster in the tile starting at x0: a twig rising from the bottom centre with alternating leaves. */
function paintCluster(ctx: CanvasRenderingContext2D, x0: number, S: number, rnd: () => number, pal: LeafPalette): void {
  ctx.save();
  ctx.beginPath();
  ctx.rect(x0 + 2, 2, S - 4, S - 4);
  ctx.clip();
  const ax = x0 + S * 0.5, ay = S - 3;
  const cx = ax + (rnd() - 0.5) * S * 0.1, cy = S * 0.66;
  const tx = ax + (rnd() - 0.5) * S * 0.12, ty = S * 0.34;
  ctx.strokeStyle = pal.twig;
  ctx.lineCap = "round";
  ctx.lineWidth = S * 0.014;
  ctx.beginPath();
  ctx.moveTo(ax, ay);
  ctx.quadraticCurveTo(cx, cy, tx, ty);
  ctx.stroke();

  const spots: LeafSpot[] = [];
  const n = 10 + Math.floor(rnd() * 3);
  for (let i = 0; i < n; i++) {
    const t = 0.22 + 0.78 * Math.pow((i + 0.5) / n, 0.7);
    const u = 1 - t;
    const px = u * u * ax + 2 * u * t * cx + t * t * tx;
    const py = u * u * ay + 2 * u * t * cy + t * t * ty;
    const side = i % 2 === 0 ? -1 : 1;
    const angle = side * (1.3 - 0.75 * t) * (0.75 + 0.35 * rnd());
    spots.push({ x: px, y: py, angle, len: S * (0.3 + 0.09 * rnd()) * (1 - 0.18 * t) });
  }
  spots.push({ x: tx, y: ty, angle: -0.22 + 0.1 * rnd(), len: S * (0.22 + 0.04 * rnd()) });
  spots.push({ x: tx, y: ty, angle: 0.2 + 0.1 * rnd(), len: S * (0.2 + 0.04 * rnd()) });

  ctx.lineWidth = Math.max(1, S * 0.006);
  spots.forEach((p, i) => {
    const pet = S * 0.035;
    const bx = p.x + Math.sin(p.angle) * pet, by = p.y - Math.cos(p.angle) * pet;
    ctx.strokeStyle = pal.twig;
    ctx.beginPath();
    ctx.moveTo(p.x, p.y);
    ctx.lineTo(bx, by);
    ctx.stroke();
    const r = rnd();
    const lerp = (a: number, b: number): number => a + (b - a) * rnd();
    const depth = (1 - i / spots.length) * 5;
    // a few aging and young leaves, kept dark enough that a moonlit crown does not read as speckled orange
    if (r < pal.yellow) drawLeaf(ctx, bx, by, p.angle, p.len, lerp(pal.yellowHue[0], pal.yellowHue[1]), lerp(40, 50), lerp(28, 34) - depth);
    else if (r < pal.yellow + 0.07) drawLeaf(ctx, bx, by, p.angle, p.len, lerp(84, 92), 42, lerp(26, 31) - depth);
    else drawLeaf(ctx, bx, by, p.angle, p.len, lerp(pal.hue[0], pal.hue[1]), lerp(pal.sat[0], pal.sat[1]), lerp(pal.light[0], pal.light[1]) - depth);
  });
  ctx.restore();
}

/** Separable box blur with running sums (clamped edges). */
function boxBlur(src: Float32Array, W: number, H: number, r: number, tmp: Float32Array, out: Float32Array): void {
  const inv = 1 / (2 * r + 1);
  for (let y = 0; y < H; y++) {
    const row = y * W;
    let s = 0;
    for (let k = -r; k <= r; k++) s += src[row + Math.min(W - 1, Math.max(0, k))] ?? 0;
    for (let x = 0; x < W; x++) {
      tmp[row + x] = s * inv;
      s += (src[row + Math.min(W - 1, x + r + 1)] ?? 0) - (src[row + Math.max(0, x - r)] ?? 0);
    }
  }
  for (let x = 0; x < W; x++) {
    let s = 0;
    for (let k = -r; k <= r; k++) s += tmp[Math.min(H - 1, Math.max(0, k)) * W + x] ?? 0;
    for (let y = 0; y < H; y++) {
      out[y * W + x] = s * inv;
      s += (tmp[Math.min(H - 1, y + r + 1) * W + x] ?? 0) - (tmp[Math.max(0, y - r) * W + x] ?? 0);
    }
  }
}

function dataTexture(data: Uint8Array, W: number, H: number, srgb: boolean): THREE.DataTexture {
  const t = new THREE.DataTexture(data, W, H, THREE.RGBAFormat, THREE.UnsignedByteType);
  t.colorSpace = srgb ? THREE.SRGBColorSpace : THREE.NoColorSpace;
  t.generateMipmaps = true;
  t.minFilter = THREE.LinearMipmapLinearFilter;
  t.magFilter = THREE.LinearFilter;
  t.wrapS = t.wrapT = THREE.ClampToEdgeWrapping;
  t.anisotropy = 4;
  t.needsUpdate = true;
  return t;
}

/** Two cluster variants side by side (u 0..0.5 and 0.5..1). Colour with RGB bled into the transparent texels (so
 *  mips do not fringe dark), and a tangent normal map from luminance plus a dome from the blurred alpha, whose
 *  alpha channel stores the leaf-edge proximity (1 at the edge). Rows are flipped so v = 1 is the canvas top. */
function paintAtlas(S: number, style: Style): { color: THREE.DataTexture; normal: THREE.DataTexture } {
  const pal = LEAF_PAL[style];
  const W = S * 2, H = S;
  const canvas = document.createElement("canvas");
  canvas.width = W;
  canvas.height = H;
  const ctx = canvas.getContext("2d", { willReadFrequently: true });
  if (!ctx) throw new Error("kgw_flora: 2d canvas unavailable");
  ctx.clearRect(0, 0, W, H);
  const rnd = random(pal.seed);
  paintCluster(ctx, 0, S, rnd, pal);
  paintCluster(ctx, S, S, rnd, pal);
  const src = ctx.getImageData(0, 0, W, H).data;

  const N = W * H;
  const A = new Float32Array(N), R = new Float32Array(N), G = new Float32Array(N), B = new Float32Array(N);
  let mr = 0, mg = 0, mb = 0, mn = 0;
  for (let i = 0; i < N; i++) {
    const a = (src[i * 4 + 3] ?? 0) / 255;
    const r = (src[i * 4] ?? 0) / 255, g = (src[i * 4 + 1] ?? 0) / 255, b = (src[i * 4 + 2] ?? 0) / 255;
    A[i] = a; R[i] = r * a; G[i] = g * a; B[i] = b * a;
    if (a > 0.5) { mr += r; mg += g; mb += b; mn++; }
  }
  mn = Math.max(1, mn);
  mr /= mn; mg /= mn; mb /= mn;
  const r0 = Math.max(2, Math.round(S / 64));
  const tmp = new Float32Array(N);
  const bA = new Float32Array(N), bR = new Float32Array(N), bG = new Float32Array(N), bB = new Float32Array(N);
  boxBlur(A, W, H, r0, tmp, bA);
  boxBlur(R, W, H, r0, tmp, bR);
  boxBlur(G, W, H, r0, tmp, bG);
  boxBlur(B, W, H, r0, tmp, bB);

  const hgt = new Float32Array(N);
  for (let i = 0; i < N; i++) {
    const a = A[i] ?? 0;
    if (a <= 0.03) continue;
    const lum = (0.299 * (src[i * 4] ?? 0) + 0.587 * (src[i * 4 + 1] ?? 0) + 0.114 * (src[i * 4 + 2] ?? 0)) / 255;
    hgt[i] = lum * 0.6 + (bA[i] ?? 0) * 0.5;
  }

  const col = new Uint8Array(N * 4), nrm = new Uint8Array(N * 4);
  const strength = 2.5 * (S / 512);
  const to8 = (v: number): number => Math.round(Math.max(0, Math.min(1, v)) * 255);
  for (let y = 0; y < H; y++) {
    for (let x = 0; x < W; x++) {
      const i = y * W + x;
      const o = ((H - 1 - y) * W + x) * 4;
      const a = A[i] ?? 0;
      if (a > 0.1) {
        col[o] = src[i * 4] ?? 0; col[o + 1] = src[i * 4 + 1] ?? 0; col[o + 2] = src[i * 4 + 2] ?? 0;
      } else {
        const ba = bA[i] ?? 0;
        const k = ba > 0.02 ? 1 / ba : 0;
        col[o] = to8(k ? (bR[i] ?? 0) * k : mr);
        col[o + 1] = to8(k ? (bG[i] ?? 0) * k : mg);
        col[o + 2] = to8(k ? (bB[i] ?? 0) * k : mb);
      }
      col[o + 3] = src[i * 4 + 3] ?? 0;

      const xl = hgt[y * W + (x > 0 ? x - 1 : x)] ?? 0;
      const xr = hgt[y * W + (x < W - 1 ? x + 1 : x)] ?? 0;
      const yu = hgt[(y > 0 ? y - 1 : y) * W + x] ?? 0;
      const yd = hgt[(y < H - 1 ? y + 1 : y) * W + x] ?? 0;
      const nx = (xl - xr) * strength, ny = (yd - yu) * strength;
      const inv = 1 / Math.sqrt(nx * nx + ny * ny + 1);
      nrm[o] = to8(nx * inv * 0.5 + 0.5);
      nrm[o + 1] = to8(ny * inv * 0.5 + 0.5);
      nrm[o + 2] = to8(inv * 0.5 + 0.5);
      nrm[o + 3] = a >= 0.5 ? to8((1 - (bA[i] ?? 0)) * 2.2) : 255;
    }
  }
  return { color: dataTexture(col, W, H, true), normal: dataTexture(nrm, W, H, false) };
}

// ---------------------------------------------------------------------------------------------------------------
// Geometry
// ---------------------------------------------------------------------------------------------------------------

/** Three crossed 1.4 x 1.4 cards rising from the origin, splayed at different leans; the third is mirrored. */
function buildLeafGeometry(): THREE.BufferGeometry {
  const cards = [
    { yaw: 0, tilt: 0.26, u0: 0, u1: 0.5 },
    { yaw: Math.PI / 3, tilt: -0.35, u0: 0.5, u1: 1 },
    { yaw: (2 * Math.PI) / 3, tilt: 0.6, u0: 0.5, u1: 0 },
  ];
  const pos: number[] = [], nor: number[] = [], uv: number[] = [], idx: number[] = [];
  const m = new THREE.Matrix4(), r = new THREE.Matrix4(), p = new THREE.Vector3(), n = new THREE.Vector3();
  const corners: [number, number, number, number][] = [[-0.7, 0, 0, 0], [0.7, 0, 1, 0], [0.7, 1.4, 1, 1], [-0.7, 1.4, 0, 1]];
  cards.forEach((c, ci) => {
    m.makeRotationY(c.yaw).multiply(r.makeRotationX(-c.tilt));
    for (const [x, y, su, sv] of corners) {
      p.set(x, y, 0).applyMatrix4(m);
      n.set(0, 0, 1).transformDirection(m);
      pos.push(p.x, p.y, p.z);
      nor.push(n.x, n.y, n.z);
      uv.push(c.u0 + (c.u1 - c.u0) * su, sv);
    }
    const b = ci * 4;
    idx.push(b, b + 1, b + 2, b, b + 2, b + 3);
  });
  const g = new THREE.BufferGeometry();
  g.setAttribute("position", new THREE.Float32BufferAttribute(pos, 3));
  g.setAttribute("normal", new THREE.Float32BufferAttribute(nor, 3));
  g.setAttribute("uv", new THREE.Float32BufferAttribute(uv, 2));
  g.setIndex(idx);
  g.computeBoundingSphere();
  return g;
}

interface GrassPalette { root: number; tip: number; dry: number; fernRoot: number; fernTip: number; dryChance: number; seed: number }

const GRASS_PAL: Record<Style, GrassPalette> = {
  florida: { root: 0x1c2e12, tip: 0x86a64c, dry: 0xb2a25e, fernRoot: 0x1d3314, fernTip: 0x5f8f3a, dryChance: 0.1, seed: 0x5eed61 },
  ozarks: { root: 0x232a14, tip: 0x93994f, dry: 0xb89a5c, fernRoot: 0x1f2c14, fernTip: 0x6a8038, dryChance: 0.25, seed: 0x0a2c51 },
};

/** Eight curved tapering blades leaning outward plus one small fern frond (rachis and paired pinnae). */
function buildGrassGeometry(style: Style): THREE.BufferGeometry {
  const pal = GRASS_PAL[style];
  const rnd = random(pal.seed);
  const pos: number[] = [], nor: number[] = [], col: number[] = [], idx: number[] = [];
  const root = new THREE.Color(pal.root), tip = new THREE.Color(pal.tip), dry = new THREE.Color(pal.dry);
  const fRoot = new THREE.Color(pal.fernRoot), fTip = new THREE.Color(pal.fernTip);
  const c = new THREE.Color(), n = new THREE.Vector3();
  const vert = (x: number, y: number, z: number, nx: number, ny: number, nz: number, cc: THREE.Color): number => {
    pos.push(x, y, z);
    n.set(nx, ny, nz).normalize();
    nor.push(n.x, n.y, n.z);
    col.push(cc.r, cc.g, cc.b);
    return pos.length / 3 - 1;
  };

  const BLADES = 8, SEG = 4;
  for (let b = 0; b < BLADES; b++) {
    const ang = (b / BLADES) * Math.PI * 2 + (rnd() - 0.5) * 0.7;
    const r0 = 0.015 + rnd() * 0.05;
    const bx = Math.cos(ang) * r0, bz = Math.sin(ang) * r0;
    const lean = ang + (rnd() - 0.5) * 0.6;
    const dx = Math.cos(lean), dz = Math.sin(lean);
    const sx = -dz, sz = dx;
    const hgt = 0.3 + rnd() * 0.24, bend = 0.12 + rnd() * 0.35, w0 = 0.028 + rnd() * 0.02;
    const tipC = rnd() < pal.dryChance ? dry : tip;
    const vary = 0.85 + rnd() * 0.3;
    const base = pos.length / 3;
    for (let j = 0; j <= SEG; j++) {
      const t = j / SEG;
      const off = bend * hgt * t * t;
      const y = hgt * t * (1 - 0.3 * bend * t);
      const x = bx + dx * off, z = bz + dz * off;
      const w = (w0 * Math.pow(1 - t, 0.9) + 0.0015) * 0.5;
      c.copy(root).lerp(tipC, Math.pow(t, 0.8)).multiplyScalar(vary);
      vert(x - sx * w, y, z - sz * w, dx * 0.3, 0.75, dz * 0.3, c);
      vert(x + sx * w, y, z + sz * w, dx * 0.3, 0.75, dz * 0.3, c);
    }
    for (let j = 0; j < SEG; j++) {
      const a = base + j * 2;
      idx.push(a, a + 1, a + 3, a, a + 3, a + 2);
    }
  }

  // Fern frond: an arching rachis with paired pinnae shrinking toward the tip.
  const fa = rnd() * Math.PI * 2;
  const fdx = Math.cos(fa), fdz = Math.sin(fa);
  const sideX = -fdz, sideZ = fdx;
  const rx = (t: number): number => fdx * 0.36 * t;
  const ry = (t: number): number => 0.03 + 0.3 * t - 0.22 * t * t;
  const rz = (t: number): number => fdz * 0.36 * t;
  const RSEG = 6;
  const rBase = pos.length / 3;
  for (let j = 0; j <= RSEG; j++) {
    const t = j / RSEG;
    const w = 0.004 * (1 - 0.6 * t);
    c.copy(fRoot).lerp(fTip, t * 0.7);
    vert(rx(t) - sideX * w, ry(t), rz(t) - sideZ * w, 0, 1, 0, c);
    vert(rx(t) + sideX * w, ry(t), rz(t) + sideZ * w, 0, 1, 0, c);
  }
  for (let j = 0; j < RSEG; j++) {
    const a = rBase + j * 2;
    idx.push(a, a + 1, a + 3, a, a + 3, a + 2);
  }
  const T = new THREE.Vector3();
  for (let k = 1; k <= 9; k++) {
    const t = k / 10;
    const px = rx(t), py = ry(t), pz = rz(t);
    T.set(fdx * 0.36, 0.3 - 0.44 * t, fdz * 0.36).normalize();
    const pl = 0.085 * (1 - 0.7 * t) + 0.012;
    const d = 0.014 * (1 - 0.5 * t);
    for (const s of [-1, 1]) {
      c.copy(fRoot).lerp(fTip, 0.35 + 0.5 * t);
      const a0 = vert(px - T.x * d, py - T.y * d, pz - T.z * d, 0, 1, 0, c);
      const a1 = vert(px + T.x * d, py + T.y * d, pz + T.z * d, 0, 1, 0, c);
      c.copy(fTip).multiplyScalar(1.05);
      const a2 = vert(px + sideX * s * pl + T.x * pl * 0.3, py + T.y * pl * 0.3 - pl * 0.25, pz + sideZ * s * pl + T.z * pl * 0.3, 0, 1, 0, c);
      idx.push(a0, a1, a2);
    }
  }
  {
    T.set(fdx * 0.36, 0.3 - 0.44, fdz * 0.36).normalize();
    const px = rx(1), py = ry(1), pz = rz(1);
    c.copy(fTip);
    const a0 = vert(px - sideX * 0.008, py, pz - sideZ * 0.008, 0, 1, 0, c);
    const a1 = vert(px + sideX * 0.008, py, pz + sideZ * 0.008, 0, 1, 0, c);
    const a2 = vert(px + T.x * 0.04, py + T.y * 0.04, pz + T.z * 0.04, 0, 1, 0, c);
    idx.push(a0, a1, a2);
  }

  const g = new THREE.BufferGeometry();
  g.setAttribute("position", new THREE.Float32BufferAttribute(pos, 3));
  g.setAttribute("normal", new THREE.Float32BufferAttribute(nor, 3));
  g.setAttribute("color", new THREE.Float32BufferAttribute(col, 3));
  g.setIndex(idx);
  g.computeBoundingSphere();
  return g;
}

// ---------------------------------------------------------------------------------------------------------------
// Factory
// ---------------------------------------------------------------------------------------------------------------

export function createFlora(o: { tier: PerfTier; style: "florida" | "ozarks"; hue: string }): KgwFlora {
  const level = levelOf(o.tier);
  const style = o.style;
  const U: FloraUniforms = {
    uKgwTime: { value: 0 },
    uKgwWind: { value: 1 },
    uKgwWindDir: { value: new THREE.Vector2(0.8, 0.6) },
    uKgwMoonDir: { value: new THREE.Vector3(-0.4, 0.8, -0.45).normalize() },
    uKgwWarmPos: { value: new THREE.Vector3(0, 1.5, 0) },
    uKgwWarmColor: { value: new THREE.Color(0xffa055) },
    uKgwHue: { value: new THREE.Color(o.hue) },
  };

  const bark = createBark(level, style, U);

  const atlas = paintAtlas(level === 0 ? 256 : level === 3 ? 1024 : 512, style);
  const leafGeometry = buildLeafGeometry();
  const leaves = new THREE.MeshStandardMaterial({
    map: atlas.color,
    normalMap: atlas.normal,
    alphaTest: 0.5,
    side: THREE.DoubleSide,
    roughness: 0.68,
    metalness: 0,
    // a card seen at a glancing angle mirrored the sky as a pale ghost leaf; keep the waxy glint, drop the sheen
    envMapIntensity: 0.25,
  });
  patchFoliage(leaves, level, style, {
    kind: "leaf",
    sway: 0.16,
    flex: "clamp(length(position) / 1.4, 0.0, 1.0)",
    tintLo: "vec3(0.78, 0.88, 0.80)",
    tintHi: "vec3(1.12, 1.08, 0.92)",
    shade: 0.62,
    yellow: style === "ozarks" ? 0.9 : 0.97,
    trans: 0.3,
    warm: 0.4,
  }, U);

  const grassGeometry = buildGrassGeometry(style);
  const grass = new THREE.MeshStandardMaterial({ vertexColors: true, side: THREE.DoubleSide, roughness: 0.78, metalness: 0 });
  patchFoliage(grass, level, style, {
    kind: "grass",
    sway: 0.06,
    flex: "clamp(position.y / 0.5, 0.0, 1.0)",
    tintLo: "vec3(0.85, 0.90, 0.85)",
    tintHi: "vec3(1.10, 1.06, 0.95)",
    shade: 1,
    yellow: 1,
    trans: 0.35,
    warm: 0.45,
  }, U);

  return {
    bark,
    leafGeometry,
    leaves,
    grassGeometry,
    grass,
    update(tSec: number, motion: boolean): void {
      U.uKgwTime.value = tSec;
      U.uKgwWind.value = motion ? 1 : 0;
    },
    setLights(moonDir: THREE.Vector3, warmPos: THREE.Vector3, warmColor: THREE.Color): void {
      U.uKgwMoonDir.value.copy(moonDir).normalize();
      U.uKgwWarmPos.value.copy(warmPos);
      U.uKgwWarmColor.value.copy(warmColor);
    },
    setHue(hex: string): void {
      U.uKgwHue.value.set(hex);
    },
    dispose(): void {
      bark.dispose();
      leaves.dispose();
      grass.dispose();
      atlas.color.dispose();
      atlas.normal.dispose();
      leafGeometry.dispose();
      grassGeometry.dispose();
    },
  };
}
