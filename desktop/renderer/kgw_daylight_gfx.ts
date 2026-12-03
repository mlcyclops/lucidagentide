// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_daylight_gfx.ts - P-WORLDS.KG17 (ADR-0732): the Knowledge World by day or by night, live.
//
// kgw_scene builds its night (KG2) and hands this the pieces that change with the time of day: the renderer (exposure),
// the scene (fog, the prefiltered sky environment), the hemisphere fill, the key light (the moon or the sun) and the
// vectors and colors the sky shader, the lake and the sea read live (the key light's direction, its glint color, the
// sky gradient the water mirrors). set(day) writes kgw_daylight's look into all of them and prefilters the environment
// again from the sky shader (once per change; never per frame). The knowledge graph's shaders share the uniforms in
// `u` (leaf, vein and halo glow, the leaves' fog), so one write reaches every leaf, vein and halo, built now or later.
//
// The day sky (DAY_SKY_GLSL, in the sky shader beside the night): a saturated blue overhead to a pale blue horizon, a
// warm aureole and glow round the sun with a small bright disc, and a few fair-weather cumulus on a plane overhead (two
// fbm layers), white on top and on the sun's side, blue-grey in their thick middles, thinning into the horizon's haze
// and drifting slowly with the sky's clock.

import * as THREE from "three";
import { timeLook, type KgwLook } from "./kgw_daylight.ts";

/** The day sky, a GLSL function for kgw_scene's sky shader (needs NOISE_GLSL before it). `d` the view direction, `sd`
 *  the sun's, `t` the sky's clock (s), `disc` 1 to draw the sun's disc (0 in the prefiltered environment, so glossy
 *  surfaces do not catch a hot point). `zen`/`hor` the gradient (kgw_daylight DAY_LOOK). */
export const DAY_SKY_GLSL = /* glsl */`
vec3 kgwDaySky(vec3 d, vec3 sd, float t, float disc, vec3 zen, vec3 hor) {
  float h = d.y;
  // a pale band on the horizon, a saturated blue from about 35 degrees up
  vec3 c = h > 0.0 ? mix(hor, zen, pow(clamp(h / 0.6, 0.0, 1.0), 0.5)) : mix(hor, hor * 0.85, min(1.0, -h * 4.0));
  float m = dot(d, sd);
  float ang = acos(clamp(m, -1.0, 1.0));
  // the sun's warm aureole, wide (it warms the sky on the sun's side well out of the frame the sun is in), and its
  // tighter glow
  c += vec3(1.0, 0.76, 0.46) * exp(-ang * 2.2) * 0.22;
  c += vec3(1.0, 0.88, 0.66) * exp(-ang * 20.0) * 0.5;
  // fair-weather cumulus on a plane overhead: few, white on top and on the sun's side, soft blue-grey in their thick
  // middles, thinning to the horizon, drifting
  if (h > 0.0) {
    vec2 cp = d.xz / (h + 0.1) * 0.85 + vec2(t * 0.004, t * 0.0017);
    float v = kgwFbm(cp, 5) * 0.82 + kgwFbm(cp * 2.3 + 5.0, 3) * 0.3;
    float cover = smoothstep(0.6, 0.82, v);
    float thick = smoothstep(0.66, 0.95, v);
    float fade = smoothstep(0.03, 0.22, h);
    vec2 toSun = normalize(sd.xz + vec2(1e-4));
    float lit = 0.5 + 0.5 * dot(normalize(d.xz + vec2(1e-4)), toSun);
    vec3 cloud = mix(vec3(0.66, 0.73, 0.85), vec3(1.0, 0.98, 0.95), clamp(0.3 + 0.45 * lit + 0.5 * (1.0 - thick), 0.0, 1.0));
    cloud += vec3(1.0, 0.88, 0.66) * exp(-ang * 7.0) * 0.25;
    c = mix(c, cloud, cover * fade * 0.92);
  }
  // the disc, small and bright: the bloom gives it its halo
  c += vec3(1.0, 0.96, 0.88) * smoothstep(0.99986, 0.99993, m) * 5.0 * disc;
  // a thin haze lying on the horizon
  c = mix(c, hor * 1.04, (1.0 - smoothstep(-0.03, 0.06, h)) * 0.5);
  return c;
}`;

/** What set() writes into. The vectors and colors are the scene's own, shared with the sky shader (keyDir is its
 *  moonDir uniform's value), the lake and the sea, so they follow without being told. */
export interface KgwDaylightRig {
  renderer: THREE.WebGLRenderer;
  scene: THREE.Scene;
  /** scene.fog */
  fog: THREE.FogExp2;
  hemi: THREE.HemisphereLight;
  key: THREE.DirectionalLight;
  keyDir: THREE.Vector3;
  keyColor: THREE.Color;
  skyHorizon: THREE.Color;
  skyZenith: THREE.Color;
  /** The sky dome's material (uniforms day, stars, dayZenith, dayHorizon) and geometry, cloned for the environment. */
  skyMat: THREE.ShaderMaterial;
  skyGeometry: THREE.BufferGeometry;
}

export interface KgwDaylight {
  /** Shared by every leaf (leafGlow, leafFog, fogDensity), vein (veinGlow, fogDensity) and halo (haloGlow) material. */
  readonly u: {
    leafGlow: THREE.IUniform<number>;
    veinGlow: THREE.IUniform<number>;
    haloGlow: THREE.IUniform<number>;
    leafFog: THREE.IUniform<THREE.Color>;
    fogDensity: THREE.IUniform<number>;
  };
  day(): boolean;
  look(): KgwLook;
  /** Apply the day or the night (a no-op when already there, unless `force`). */
  set(day: boolean, force?: boolean): boolean;
  dispose(): void;
}

export function createDaylight(rig: KgwDaylightRig): KgwDaylight {
  const u: KgwDaylight["u"] = {
    leafGlow: { value: 1 },
    veinGlow: { value: 1 },
    haloGlow: { value: 1 },
    leafFog: { value: new THREE.Color() },
    fogDensity: { value: 0 },
  };
  let envRT: THREE.WebGLRenderTarget | null = null;
  let cur: KgwLook | null = null;

  /** The environment the standard materials reflect: the sky alone (no stars, no sun disc), prefiltered once. */
  const bake = (): void => {
    const envScene = new THREE.Scene();
    const m = rig.skyMat.clone();
    m.uniforms.stars!.value = 0;
    envScene.add(new THREE.Mesh(rig.skyGeometry, m));
    const pmrem = new THREE.PMREMGenerator(rig.renderer);
    const rt = pmrem.fromScene(envScene, 0.02, 1, 1000);
    pmrem.dispose();
    m.dispose();
    envRT?.dispose();
    envRT = rt;
    rig.scene.environment = rt.texture;
  };

  return {
    u,
    day: () => !!cur?.day,
    look: () => cur ?? timeLook(false),
    set(day, force = false) {
      const l = timeLook(day);
      if (cur === l && !force) return false;
      cur = l;
      const { renderer, scene, hemi, key } = rig;
      renderer.toneMappingExposure = l.exposure;
      rig.fog.color.set(l.fog);
      rig.fog.density = l.fogDensity;
      hemi.color.set(l.hemiSky);
      hemi.groundColor.set(l.hemiGround);
      hemi.intensity = l.hemi;
      rig.keyDir.set(l.keyDir[0], l.keyDir[1], l.keyDir[2]).normalize();
      key.color.set(l.key);
      key.intensity = l.keyIntensity;
      key.position.copy(rig.keyDir).multiplyScalar(60);
      rig.keyColor.set(l.glint);
      rig.skyHorizon.setRGB(l.skyHorizon[0], l.skyHorizon[1], l.skyHorizon[2]);
      rig.skyZenith.setRGB(l.skyZenith[0], l.skyZenith[1], l.skyZenith[2]);
      const su = rig.skyMat.uniforms;
      su.day!.value = l.day ? 1 : 0;
      (su.dayZenith!.value as THREE.Color).copy(rig.skyZenith);
      (su.dayHorizon!.value as THREE.Color).copy(rig.skyHorizon);
      u.leafGlow.value = l.leafGlow;
      u.veinGlow.value = l.veinGlow;
      u.haloGlow.value = l.haloGlow;
      u.leafFog.value.setRGB(l.leafFog[0], l.leafFog[1], l.leafFog[2]);
      u.fogDensity.value = l.fogDensity;
      scene.environmentIntensity = l.env;
      bake();
      return true;
    },
    dispose() {
      envRT?.dispose();
      envRT = null;
    },
  };
}
