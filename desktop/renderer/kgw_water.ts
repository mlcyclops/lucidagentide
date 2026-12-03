// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_water.ts - P-WORLDS.KG2 (ADR-0706): the Knowledge World lake. A calm, black-glass night
// lake (cypress-swamp tannin): rotating-gradient ripple normals faded to a glassy mirror with distance, a planar
// reflection (three's Reflector) distorted in screen space and weighted by Schlick Fresnel, a broken silver moon path
// with geometric specular anti-aliasing, sparse fish-rise and dew-drop rings, a soft meniscus and a faint lace of
// foam at the shore, and exp2 fog. The minimal tier mirrors the sky colours and a fake moon instead.
//
// Ported (adapted to GLSL here, noise from kgw_noise.ts):
// - realistic-forest src/world/Water.js (https://github.com/Token-Gremlin/realistic-forest), Copyright (c) 2026 Token
//   Gremlin, MIT: the rippleNormal octave stack with the close-range octave faded by pixel footprint and distance,
//   the Worley-cell ring ripples, the shore foam lace and meniscus block, the pow moon lobe and the Fresnel cap.
// - Ultra-Water src/water/OceanSurface.js, Copyright (c) 2026 Humpalumps, MIT: geometric specular anti-aliasing
//   (normal derivatives add lobe variance), unresolved-slope roughness, and the projection of the normal's tilt to a
//   screen-space reflection offset.

import * as THREE from "three";
import { Reflector } from "three/examples/jsm/objects/Reflector.js";
import { NOISE_GLSL } from "./kgw_noise.ts";
import type { KgwLake } from "./kgw_parts.ts";
import type { PerfTier } from "./perf_tier.ts";

export interface LakeWater {
  readonly mesh: THREE.Mesh;
  update(tSec: number, motion: boolean): void;
  /** P-WORLDS.KG17 (ADR-0732): the scene's fog changed with the time of day (the night's is the default). */
  setFog(color: THREE.Color, density: number): void;
  dispose(): void;
}

const FOG_COLOR = "#0b1630";
const FOG_DENSITY = 0.0105;
/** The water mesh reaches a hair past the shoreline ellipse so the bank always covers its rim. */
const RIM_OVERLAP = 1.012;

const WATER_VS = /* glsl */ `
#ifdef KGW_REFLECT
uniform mat4 textureMatrix;
#endif
varying vec4 vReflUv;
varying vec3 vWorld;
varying vec3 vViewPos;
#include <common>
#include <logdepthbuf_pars_vertex>
void main() {
#ifdef KGW_REFLECT
  vReflUv = textureMatrix * vec4(position, 1.0);
#else
  vReflUv = vec4(0.0, 0.0, 0.0, 1.0);
#endif
  vec4 wp = modelMatrix * vec4(position, 1.0);
  vWorld = wp.xyz;
  vec4 mv = viewMatrix * wp;
  vViewPos = mv.xyz;
  gl_Position = projectionMatrix * mv;
  #include <logdepthbuf_vertex>
}
`;

const WATER_FS = /* glsl */ `
uniform vec3 color;
#ifdef KGW_REFLECT
uniform sampler2D tDiffuse;
#endif
uniform float uTime;
uniform vec4 uLake;
uniform vec3 uMoonDir;
uniform vec3 uMoonColor;
uniform vec3 uSkyHorizon;
uniform vec3 uSkyZenith;
uniform vec3 uFogColor;
uniform float uFogDensity;
uniform float uRipple;
uniform float uGlint;
uniform float uDistort;
varying vec4 vReflUv;
varying vec3 vWorld;
varying vec3 vViewPos;
#include <common>
#include <logdepthbuf_pars_fragment>
${NOISE_GLSL}
const mat2 KGW_R1 = mat2(0.8, 0.6, -0.6, 0.8);
const mat2 KGW_R2 = mat2(0.28, 0.96, -0.96, 0.28);
const mat2 KGW_R3 = mat2(-0.5, 0.866, -0.866, -0.5);
// base lobe variance of the moon glint (pow exponent about 2200) before the anti-aliasing widens it
const float KGW_A0SQ = 0.0009;

// 1 while an octave is resolved, 0 once it nears Nyquist (cycles per pixel)
float kgwWLod(float cyclesPerPx) { return 1.0 - smoothstep(0.10, 0.40, cyclesPerPx); }

// Ripple slope (dh/dx, dh/dz) from kgwSrd octaves with slow drift and slowly rotating gradients (realistic-forest
// rippleNormal). Each weight is amplitude * frequency, so the slopes stay calm at every scale. An octave fades as its
// pixel footprint approaches Nyquist and its slope variance moves to "lost" (the unresolved roughness of
// Ultra-Water), so the far field turns to a glassy mirror while the moon path keeps its width.
vec2 kgwWSlope(vec2 p, float t, float px, float dist, out float lost) {
  float f = kgwWLod(px * 0.32);
  vec3 n = kgwSrd(p * 0.32 + vec2(t * 0.040, t * 0.017), t * 0.021);
  vec2 g = n.yz * (0.0072 * f);
  lost = (1.0 - f) * 0.0072 * 0.0072;
#if KGW_OCT >= 2
  f = kgwWLod(px * 0.85);
  n = kgwSrd(KGW_R1 * p * 0.85 + vec2(-t * 0.052, t * 0.030) + 11.0, 0.31 - t * 0.034);
  g += (n.yz * KGW_R1) * (0.0056 * f);
  lost += (1.0 - f) * 0.0056 * 0.0056;
#endif
#if KGW_OCT >= 3
  f = kgwWLod(px * 2.1);
  n = kgwSrd(KGW_R2 * p * 2.1 + vec2(t * 0.083, t * 0.061) + 27.0, 0.67 + t * 0.052);
  g += (n.yz * KGW_R2) * (0.0046 * f);
  lost += (1.0 - f) * 0.0046 * 0.0046;
#endif
#ifdef KGW_FINE
  // close-range catspaw octave: only near the camera, never at the pixel limit
  f = kgwWLod(px * 6.5) * (1.0 - smoothstep(6.0, 28.0, dist));
  n = kgwSrd(KGW_R3 * p * 6.5 + vec2(t * 0.21, -t * 0.13) + 41.0, t * 0.11);
  g += (n.yz * KGW_R3) * (0.0042 * f);
  lost += (1.0 - f) * 0.0042 * 0.0042;
#endif
  lost *= 6.0; // mean square of kgwSrd's gradient, about 2.5^2
  return g;
}

#ifdef KGW_RINGS
// Fish rises and dew drops: sparse ring events per Worley cell (realistic-forest rain rings), one per cell per time
// slot and only when the slot's hash passes "gate". The 3x3 neighbourhood is summed so a ring never clips at a cell
// edge. Returns vec3(slope x, slope z, crest highlight).
vec3 kgwWRings(vec2 p, float t, float cell, float period, float seed, float gate, float reach, float k, float amp) {
  vec2 ic = floor(p / cell);
  float w = k * k * 0.055;
  vec3 acc = vec3(0.0);
  for (int y = -1; y <= 1; y++) {
    for (int x = -1; x <= 1; x++) {
      vec2 c = ic + vec2(float(x), float(y));
      float tc = t / period + kgwHash12(c + seed);
      float slot = floor(tc);
      float ph = tc - slot;
      if (kgwHash12(c * 1.37 + slot * 7.31 + seed * 2.1) > gate) continue;
      vec2 fp = (c + 0.2 + 0.6 * kgwHash22(c + slot * 3.97 + seed + 5.3)) * cell;
      vec2 d = p - fp;
      float r = length(d);
      float xr = r - (0.06 + ph * reach);
      float decay = (1.0 - ph) * (1.0 - ph) * smoothstep(0.0, 0.04, ph);
      float env = exp(-xr * xr * w) * decay;
      float sn = sin(xr * k);
      float cs = cos(xr * k);
      acc.xy += (d / max(r, 1e-3)) * (env * (k * cs - 2.0 * w * xr * sn) * amp);
      acc.z += env * max(sn, 0.0);
    }
  }
  return acc;
}
#endif

#ifndef KGW_REFLECT
// No planar reflection: the sky's gradient and a fake mirror of the moon (disc, glow and halo like the sky shader).
vec3 kgwWSky(vec3 R) {
  vec3 c = mix(uSkyHorizon, uSkyZenith, smoothstep(0.0, 0.75, max(R.y, 0.0)));
  float m = dot(R, uMoonDir);
  float ang = acos(clamp(m, -1.0, 1.0));
  c += uMoonColor * (smoothstep(0.99955, 0.99968, m) * 1.6 + exp(-ang * 55.0) * 0.32 + exp(-ang * 9.0) * 0.07);
  return c;
}
#endif

void main() {
  #include <logdepthbuf_fragment>
  vec2 p = vWorld.xz;
  float t = uTime;
  vec3 toCam = cameraPosition - vWorld;
  float dist = length(toCam);
  vec3 V = toCam / max(dist, 1e-4);
  vec2 fw = fwidth(p);
  float px = max(max(fw.x, fw.y), 1e-5); // metres per pixel along the longer screen axis

  // the shoreline from the ellipse: a depth proxy (1 centre, 0 shore) and the distance to the shore in metres
  vec2 e = (p - uLake.xy) / uLake.zw;
  float q = dot(e, e);
  float s = sqrt(q);
  float depth = clamp(1.0 - q, 0.0, 1.0);
  float sd = (1.0 - s) * (length(e) + 1e-4) / (length(e / uLake.zw) + 1e-4 / min(uLake.z, uLake.w));
  float sdc = max(sd, 0.0);

  // ---- normal: calm octaves, damped in the shallows, plus the rings
  float lost;
  vec2 g = kgwWSlope(p, t, px, dist, lost) * (uRipple * mix(0.35, 1.0, smoothstep(0.0, 1.2, sdc)));
  vec3 rings = vec3(0.0);
#ifdef KGW_RINGS
  float rf = (1.0 - smoothstep(0.04, 0.12, px)) * smoothstep(0.4, 1.5, sdc);
  if (rf > 0.001) {
    rings = kgwWRings(p, t, 9.0, 7.0, 0.0, 0.16, 1.5, 22.0, 0.0035)
          + kgwWRings(p, t, 4.2, 3.4, 31.0, 0.09, 0.6, 38.0, 0.0016) * vec3(1.0, 1.0, 0.7);
    rings *= rf;
  }
  g += rings.xy * uRipple;
#endif
  vec3 N = normalize(vec3(-g.x, 1.0, -g.y));
  N = dot(N, V) < 0.0 ? reflect(N, V) : N;

  // geometric specular AA (Ultra-Water, after Kaplanyan): normal change across the pixel widens the lobe
  vec3 dndx = dFdx(N);
  vec3 dndy = dFdy(N);
  float geoVar = min(0.25 * (dot(dndx, dndx) + dot(dndy, dndy)), 0.18);

  // ---- the water body: tea-dark green-blue in the deep, lighter and browner over the shallows, slow tannin swirls
  float swirl = kgwFbm(p * 0.21 + vec2(t * 0.004, -t * 0.003) + 3.0, 2) / 0.75;
  float deepMix = smoothstep(0.0, 0.6, depth + (swirl - 0.5) * 0.18);
  vec3 amb = uSkyHorizon * 0.55 + uSkyZenith * 0.45 + uMoonColor * max(uMoonDir.y, 0.0) * 0.035;
  vec3 body = mix(vec3(0.40, 0.29, 0.14), vec3(0.05, 0.13, 0.12), deepMix) * amb;
  body *= mix(0.72, 1.0, smoothstep(0.0, 0.35, sdc)); // the wet-mud lip absorbs a little more

  // ---- reflection with Schlick Fresnel (F0 0.02, capped at 0.86 at grazing angles)
  float cosV = clamp(dot(N, V), 0.0, 1.0);
  float F = min(0.02 + 0.98 * pow(1.0 - cosV, 5.0), 0.86);
#ifdef KGW_REFLECT
  // the normal's tilt projected to the screen (Ultra-Water); dividing by view depth makes it strong near, weak far
  vec3 dv = mat3(viewMatrix) * vec3(N.x, 0.0, N.z);
  vec2 nS = dv.xy - vViewPos.xy / vViewPos.z * dv.z;
  vec2 ruv = vReflUv.xy / vReflUv.w + clamp(nS * uDistort / max(-vViewPos.z, 2.0), vec2(-0.035), vec2(0.035));
  vec3 refl = texture2D(tDiffuse, clamp(ruv, vec2(0.001), vec2(0.999))).rgb * color;
#else
  vec3 refl = kgwWSky(reflect(-V, N)) * color;
#endif
  vec3 col = mix(body, refl, F);

  // ---- moon glint: a narrow lobe (the broken silver path) and a broad low sheen; the lobe is widened by the
  // anti-aliasing variance and renormalised so a widened lobe dims instead of shimmering
  vec3 H = normalize(uMoonDir + V);
  float nh = max(dot(N, H), 0.0);
  float a2 = KGW_A0SQ + geoVar + lost;
  float nExp = 2.0 / a2 - 2.0;
  float lobe = pow(nh, nExp) * (nExp + 2.0) * (KGW_A0SQ * 0.5);
  float sheen = pow(nh, 60.0) * 0.12;
  float Fs = 0.02 + 0.98 * pow(1.0 - max(dot(V, H), 0.0), 5.0);
  float moonUp = smoothstep(-0.02, 0.06, uMoonDir.y);
  col += uMoonColor * (lobe * uGlint + sheen) * (0.25 + Fs) * moonUp;

  // ---- ring crests catch a faint light
  col += (uSkyHorizon * 0.9 + uMoonColor * 0.05) * rings.z * 0.55;

  // ---- shore: a faint lace of foam in the last few decimetres and a soft meniscus line (realistic-forest)
  float n1 = kgwFbm(p * 1.15 + vec2(t * 0.03, -t * 0.02), 3) / 0.875;
  float n2 = kgwFbm(p * 2.4 - vec2(t * 0.05, t * 0.04) + 9.0, 2) / 0.75;
  float lace = mix(0.45, smoothstep(0.42, 0.80, n1 * 0.4 + n2 * 0.6), kgwWLod(px * 2.4));
  float band = 0.30 * (0.85 + 0.15 * sin(t * 0.6 + n1 * 6.0));
  float foam = (1.0 - smoothstep(0.0, band, sdc)) * 0.7 * mix(0.06, 1.0, lace);
  vec3 foamCol = vec3(0.62, 0.62, 0.56) * (uSkyHorizon * 0.9 + uSkyZenith * 0.5 + uMoonColor * max(uMoonDir.y, 0.0) * 0.06) * 1.4;
  col = mix(col, foamCol, foam * 0.14);
  float meniscus = exp(-sdc * sdc * 48.0) * (1.0 - smoothstep(0.10, 0.26, sdc)) * (1.0 - smoothstep(0.12, 0.45, px));
  col = mix(col, foamCol * 1.08, meniscus * 0.12);

  gl_FragColor = vec4(col, 1.0);
  #include <tonemapping_fragment>
  #include <colorspace_fragment>
  // exp2 fog on view depth, after the output transform like three's fog_fragment
  float fogDepth = -vViewPos.z;
  gl_FragColor.rgb = mix(gl_FragColor.rgb, uFogColor, 1.0 - exp(-uFogDensity * uFogDensity * fogDepth * fogDepth));
}
`;

function need<T>(u: { [k: string]: THREE.IUniform }, k: string): THREE.IUniform<T> {
  const v = u[k];
  if (!v) throw new Error(`kgw_water: missing uniform ${k}`);
  return v as THREE.IUniform<T>;
}

/** The lake surface. With `reflector > 0` (and above the minimal tier) a planar Reflector whose target is
 *  `canvas * reflector`; otherwise a ShaderMaterial that mirrors the sky colours and a fake moon. */
export function createLakeWater(o: {
  lake: KgwLake; waterY: number; tier: PerfTier; reflector: number; width: number; height: number;
  moonDir: THREE.Vector3; moonColor: THREE.Color; skyHorizon: THREE.Color; skyZenith: THREE.Color;
}): LakeWater {
  const { lake, tier } = o;
  const rich = tier === "full" || tier === "ultra" || tier === "cinematic";
  const octaves = tier === "minimal" ? 1 : tier === "reduced" ? 2 : 3;
  const reflect = o.reflector > 0 && tier !== "minimal";
  const defines = [
    `#define KGW_OCT ${octaves}`,
    rich ? "#define KGW_FINE" : "",
    rich ? "#define KGW_RINGS" : "",
    reflect ? "#define KGW_REFLECT" : "",
  ].filter((l) => l !== "").join("\n") + "\n";
  const vertexShader = defines + WATER_VS;
  const fragmentShader = defines + WATER_FS;

  const uniforms: { [k: string]: THREE.IUniform } = {
    color: { value: new THREE.Color(0.94, 0.96, 0.98) },
    uTime: { value: 0 },
    uLake: { value: new THREE.Vector4(lake.cx, lake.cz, lake.rx, lake.rz) },
    uMoonDir: { value: o.moonDir.clone().normalize() },
    uMoonColor: { value: o.moonColor.clone() },
    uSkyHorizon: { value: o.skyHorizon.clone() },
    uSkyZenith: { value: o.skyZenith.clone() },
    uFogColor: { value: new THREE.Color(FOG_COLOR) },
    uFogDensity: { value: FOG_DENSITY },
    uRipple: { value: 1 },
    uGlint: { value: 3 },
    uDistort: { value: 12 },
  };

  const geometry = new THREE.CircleGeometry(RIM_OVERLAP, 128).scale(lake.rx, lake.rz, 1);
  let reflector: Reflector | null = null;
  let mesh: THREE.Mesh;
  if (reflect) {
    uniforms["tDiffuse"] = { value: null };
    uniforms["textureMatrix"] = { value: null };
    reflector = new Reflector(geometry, {
      color: uniforms["color"]?.value as THREE.Color,
      textureWidth: Math.max(256, Math.round(o.width * o.reflector)),
      textureHeight: Math.max(256, Math.round(o.height * o.reflector)),
      clipBias: 0.003,
      multisample: tier === "reduced" ? 0 : 4,
      shader: { name: "KgwLakeWater", uniforms, vertexShader, fragmentShader },
    });
    mesh = reflector;
  } else {
    mesh = new THREE.Mesh(geometry, new THREE.ShaderMaterial({ name: "KgwLakeWater", uniforms, vertexShader, fragmentShader }));
  }
  // the circle lies in local XY facing +Z; rotating the mesh (not the geometry) turns that normal up, as Reflector needs
  mesh.rotation.x = -Math.PI / 2;
  mesh.position.set(lake.cx, o.waterY, lake.cz);
  mesh.name = "kgw-lake-water";

  // Reflector clones the uniforms, so drive the live ones on the material.
  const material = mesh.material as THREE.ShaderMaterial;
  const live = material.uniforms;
  const uTime = need<number>(live, "uTime");
  const uMoonDir = need<THREE.Vector3>(live, "uMoonDir");
  const uMoonColor = need<THREE.Color>(live, "uMoonColor");
  const uSkyHorizon = need<THREE.Color>(live, "uSkyHorizon");
  const uSkyZenith = need<THREE.Color>(live, "uSkyZenith");
  const uFogColor = need<THREE.Color>(live, "uFogColor");
  const uFogDensity = need<number>(live, "uFogDensity");

  let time = 0;
  let last = Number.NaN;
  let disposed = false;

  return {
    mesh,
    update(tSec: number, motion: boolean): void {
      // accumulate only while in motion, so a pause freezes the water and a resume does not jump
      if (motion && !Number.isNaN(last)) time += Math.min(Math.max(tSec - last, 0), 0.25);
      last = tSec;
      uTime.value = time;
      uMoonDir.value.copy(o.moonDir).normalize();
      uMoonColor.value.copy(o.moonColor);
      uSkyHorizon.value.copy(o.skyHorizon);
      uSkyZenith.value.copy(o.skyZenith);
    },
    setFog(color: THREE.Color, density: number): void {
      uFogColor.value.copy(color);
      uFogDensity.value = density;
    },
    dispose(): void {
      if (disposed) return;
      disposed = true;
      if (reflector) reflector.dispose(); // its render target and its material
      else material.dispose();
      geometry.dispose();
    },
  };
}
