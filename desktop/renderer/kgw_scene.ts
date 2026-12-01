// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_scene.ts - P-WORLDS.KG1 (ADR-0705): the Knowledge World's three.js scene.
//
// A night by the lake: the agent's cabin (kgw_cabin) at the origin facing the lake, the knowledge graph as banyan
// trees around it (kgw_model.growForest: tapered bark tubes for trunks, limbs, aerial prop roots and the ground roots
// between trees; every node a glowing leaf; every edge a vein whose light packets drift slowly along it), alligators
// wading (kgw_gators), fireflies over the shore, and a Reflector lake that mirrors the glow (minimal tier: plain dark
// water). Treasures (kgw_model.eggsFor) twinkle faintly until their leaf is reviewed, then show nestled between the
// limbs; a click collects one. In the Cabin mode the roof and front wall cut away and the avatar (a figure borrowed
// from an installed Lucid Agent World, or the mini Lucid) walks the room by keyboard or click; found items stand
// where the user sets them.
//
// Resource contract (Visualize's, ADR-0522): a DPR-capped canvas sized by a ResizeObserver, a frame loop that parks
// while the page is hidden, and destroy() frees every geometry, material, texture, render target and the context.

import * as THREE from "three";
import { OrbitControls } from "three/examples/jsm/controls/OrbitControls.js";
import { EffectComposer } from "three/examples/jsm/postprocessing/EffectComposer.js";
import { OutputPass } from "three/examples/jsm/postprocessing/OutputPass.js";
import { RenderPass } from "three/examples/jsm/postprocessing/RenderPass.js";
import { UnrealBloomPass } from "three/examples/jsm/postprocessing/UnrealBloomPass.js";
import { Reflector } from "three/examples/jsm/objects/Reflector.js";
import type { PerfTier } from "./perf_tier.ts";
import { buildCabin } from "./kgw_cabin.ts";
import { buildGators } from "./kgw_gators.ts";
import {
  BODY_R, canPlace, hash01, LAKE, resolveBody, stepToward, type KgwEgg, type KgwFlow, type KgwForest, type KgwPlace, type KgwSave, type Vec3,
} from "./kgw_model.ts";
import type { KgwCabin, KgwPart, KgwSurfaceKind } from "./kgw_parts.ts";
import type { WorldFigure, WorldKit } from "./viz_world_api.ts";
import type { MiniActivity } from "./viz_mini_look.ts";

/** The surface a borrowed figure needs here: a world figure or the built-in anime one (same shape). */
export type KgwFigure = Pick<WorldFigure, "group" | "setActivity" | "setIntensity" | "setState" | "update" | "dispose"> & {
  react(kind: "stare" | "outburst", camera: THREE.Camera): void;
};

/** Builds an item's 3D model (a built-in prop or a world throwable), feet at y 0, about 0.45 across. */
export interface KgwItemSource { build(item: string): KgwPart | null }

export type KgwMode = "grove" | "cabin";

export interface KgwSceneEvents {
  /** The first whole frame drew (the view swaps the loading state out then). */
  onFirstFrame(): void;
  /** A leaf was clicked (null: empty space in the grove). */
  onLeaf(id: string | null): void;
  /** A revealed treasure was clicked. */
  onEgg(eggId: string): void;
  onChest(): void;
  /** A placed item in the cabin was clicked. */
  onItem(uid: string): void;
  /** A placement landed (the view saves it). */
  onPlaced(uid: string, at: KgwPlace): void;
  /** The cursor is over a leaf (its id and screen point) or nothing. */
  onHover(id: string | null, x: number, y: number): void;
  /** The context was lost: the view shows its error state. */
  onLost(): void;
}

export interface KgwSceneHandle {
  setWorld(forest: KgwForest, eggs: readonly KgwEgg[]): void;
  /** Options, finds and placements (the scene diffs what changed). */
  setSave(save: KgwSave): void;
  setAvatar(fig: KgwFigure | null): void;
  setMode(mode: KgwMode): void;
  mode(): KgwMode;
  /** Fly to a leaf and reveal its treasure (null: back to the grove view). */
  focusLeaf(id: string | null): void;
  /** The treasure flies home to the cabin; then `done`. */
  collectEgg(eggId: string, done: () => void): void;
  /** Carry an item to a spot in the cabin (switches to the Cabin mode). */
  beginPlace(uid: string, item: string): void;
  cancelPlace(): void;
  placing(): string | null;
  /** Turn the item being placed. */
  turnPlace(dir: 1 | -1): void;
  /** The avatar's walk keys (forward, right in camera space, -1..1). */
  setWalk(fx: number, fz: number): void;
  setChestOpen(open: boolean): void;
  /** A small PNG of an item (cached), or null when it cannot be drawn. */
  thumbnail(item: string): string | null;
  /** Read-only, for the demo probe: screen points of leaves, eggs, the chest, the avatar, placed items. */
  probe(): KgwProbe;
  resize(): void;
  destroy(): void;
}

export interface KgwProbe {
  mode: KgwMode;
  frames: number;
  /** The leaf under the cursor. */
  hovered: string | null;
  /** The reviewed leaf. */
  selected: string | null;
  leaves: { id: string; x: number; y: number; on: boolean }[];
  eggs: { id: string; revealed: boolean; x: number; y: number; on: boolean }[];
  chest: { x: number; y: number; on: boolean } | null;
  /** A clear spot on the cabin floor (no furniture, no placed item), on screen. */
  floorSpot: { x: number; y: number; on: boolean } | null;
  avatar: { x: number; z: number; moving: boolean } | null;
  placed: { uid: string; x: number; y: number; z: number }[];
  quality: { tier: PerfTier; reflector: boolean; bloom: boolean; pixelRatio: number };
}

const WATER_Y = -0.06;
const TAU = Math.PI * 2;
const SKY_R = 420;
const FLOW_SPEED: Record<KgwFlow, number> = { gentle: 0.9, lively: 2.2, still: 0 };
const UP = new THREE.Vector3(0, 1, 0);

interface TierOpts { pixelRatio: number; antialias: boolean; bloom: boolean; reflector: number; tubular: number; radial: number; fireflies: number; foliage: number; fps: number; extras: boolean }

function tierOpts(tier: PerfTier): TierOpts {
  switch (tier) {
    case "minimal": return { pixelRatio: 1, antialias: false, bloom: false, reflector: 0, tubular: 6, radial: 4, fireflies: 80, foliage: 1, fps: 30, extras: false };
    case "reduced": return { pixelRatio: 1, antialias: false, bloom: true, reflector: 0.35, tubular: 8, radial: 5, fireflies: 180, foliage: 2, fps: 45, extras: false };
    case "full": return { pixelRatio: 1.5, antialias: true, bloom: true, reflector: 0.5, tubular: 12, radial: 6, fireflies: 380, foliage: 3, fps: 60, extras: true };
    default: return { pixelRatio: 2, antialias: true, bloom: true, reflector: 0.75, tubular: 16, radial: 8, fireflies: 650, foliage: 4, fps: 60, extras: true };
  }
}

// ------------------------------------------------------------------------------------------------ geometry helpers

/** A tube along `curve` whose radius runs from r0 to r1 (three's TubeGeometry has one radius). uv.x runs 0..1 along. */
function taperTube(curve: THREE.Curve<THREE.Vector3>, tubular: number, radial: number, r0: number, r1: number): THREE.BufferGeometry {
  const frames = curve.computeFrenetFrames(tubular, false);
  const pos: number[] = [], nor: number[] = [], uv: number[] = [], idx: number[] = [];
  const p = new THREE.Vector3(), n = new THREE.Vector3();
  for (let i = 0; i <= tubular; i++) {
    const u = i / tubular;
    curve.getPointAt(u, p);
    const r = r0 + (r1 - r0) * u;
    const N = frames.normals[i]!, B = frames.binormals[i]!;
    for (let j = 0; j <= radial; j++) {
      const a = (j / radial) * TAU;
      const s = Math.sin(a), c = -Math.cos(a);
      n.set(c * N.x + s * B.x, c * N.y + s * B.y, c * N.z + s * B.z).normalize();
      pos.push(p.x + r * n.x, p.y + r * n.y, p.z + r * n.z);
      nor.push(n.x, n.y, n.z);
      uv.push(u, j / radial);
    }
  }
  for (let i = 0; i < tubular; i++) for (let j = 0; j < radial; j++) {
    const a = i * (radial + 1) + j, b = (i + 1) * (radial + 1) + j;
    idx.push(a, b, a + 1, b, b + 1, a + 1);
  }
  const g = new THREE.BufferGeometry();
  g.setAttribute("position", new THREE.Float32BufferAttribute(pos, 3));
  g.setAttribute("normal", new THREE.Float32BufferAttribute(nor, 3));
  g.setAttribute("uv", new THREE.Float32BufferAttribute(uv, 2));
  g.setIndex(idx);
  return g;
}

/** The same tube with a vein's attributes: aLen (its length, so packets keep one speed) and aSeed (its phase). */
function veinTube(curve: THREE.Curve<THREE.Vector3>, tubular: number, radial: number, r0: number, r1: number, seed: number): THREE.BufferGeometry {
  const g = taperTube(curve, tubular, radial, r0, r1);
  const n = g.getAttribute("position").count;
  const len = curve.getLength();
  g.setAttribute("aLen", new THREE.Float32BufferAttribute(new Float32Array(n).fill(len), 1));
  g.setAttribute("aSeed", new THREE.Float32BufferAttribute(new Float32Array(n).fill(seed), 1));
  return g;
}

const v3 = (p: Vec3): THREE.Vector3 => new THREE.Vector3(p[0], p[1], p[2]);

/** A limb from `a` to `b` that arches a little above the straight line (more for long limbs). */
function limbCurve(a: THREE.Vector3, b: THREE.Vector3, arch: number): THREE.CatmullRomCurve3 {
  const m = a.clone().lerp(b, 0.5);
  m.y += a.distanceTo(b) * arch;
  const q = a.clone().lerp(b, 0.22);
  q.y += a.distanceTo(b) * arch * 0.7;
  return new THREE.CatmullRomCurve3([a, q, m, b], false, "centripetal");
}

// ------------------------------------------------------------------------------------------------ shaders

const FOG_DENSITY = 0.0105;
const FOG_COLOR = "#0b1630";

/** Light packets drifting along a vein; additive, faded by distance like the fog. */
const VEIN_VS = /* glsl */`
attribute float aLen; attribute float aSeed;
varying float vD; varying float vSeed; varying float vRim; varying float vDepth;
void main() {
  vD = uv.x * aLen; vSeed = aSeed;
  vec4 mv = modelViewMatrix * vec4(position, 1.0);
  vec3 n = normalize(normalMatrix * normal);
  vRim = 1.0 - abs(dot(n, normalize(-mv.xyz)));
  vDepth = -mv.z;
  gl_Position = projectionMatrix * mv;
}`;
const VEIN_FS = /* glsl */`
uniform vec3 color; uniform float time; uniform float speed; uniform float base; uniform float strength; uniform float fogDensity;
varying float vD; varying float vSeed; varying float vRim; varying float vDepth;
void main() {
  float s = fract((vD - time * speed) / 3.2 + vSeed);
  float packet = smoothstep(0.0, 0.1, s) * (1.0 - smoothstep(0.1, 0.42, s));
  float a = base * (0.3 + 0.7 * vRim) + packet * strength * (0.55 + 0.45 * vRim);
  float fogF = exp(-fogDensity * fogDensity * vDepth * vDepth);
  gl_FragColor = vec4(color * a * fogF, 1.0);
}`;

const LEAF_VS = /* glsl */`
attribute float aPhase; attribute vec3 aColor; attribute float aState;
uniform float time; uniform float sway;
varying vec3 vColor; varying float vState; varying vec2 vUv; varying float vDepth; varying float vPulse;
void main() {
  vec3 p = position;
  float t = time * 0.9 + aPhase;
  p.z += sin(t + p.y * 2.0) * 0.05 * sway * p.y;
  p.x += cos(t * 0.7) * 0.03 * sway * p.y;
  vec4 mv = modelViewMatrix * instanceMatrix * vec4(p, 1.0);
  vColor = aColor; vState = aState; vUv = uv; vDepth = -mv.z;
  vPulse = 0.5 + 0.5 * sin(time * 1.3 + aPhase * 3.0);
  gl_Position = projectionMatrix * mv;
}`;
const LEAF_FS = /* glsl */`
uniform float fogDensity;
varying vec3 vColor; varying float vState; varying vec2 vUv; varying float vDepth; varying float vPulse;
void main() {
  float rib = 1.0 - smoothstep(0.0, 0.07, abs(vUv.x - 0.5));
  float edge = smoothstep(0.0, 0.35, min(vUv.x, 1.0 - vUv.x) * 2.0);
  float lift = vState > 1.5 ? 1.55 : vState > 0.5 ? 1.3 : vState < -0.5 ? 0.25 : 1.0;
  vec3 c = vColor * (0.7 + 0.5 * edge + 1.1 * rib) * (0.85 + 0.25 * vPulse) * lift;
  float fogF = exp(-fogDensity * fogDensity * vDepth * vDepth);
  gl_FragColor = vec4(mix(vec3(0.043, 0.086, 0.188), c, fogF), 1.0);
}`;

/** Soft round glows (leaf halos, fireflies, treasure twinkles). aSize in world units; additive. */
const GLOW_VS = /* glsl */`
attribute float aSize; attribute vec3 aColor; attribute float aPhase;
uniform float time; uniform float scale; uniform float blink; uniform float drift;
varying vec3 vColor; varying float vA;
void main() {
  vec3 p = position;
  float t = time + aPhase * 6.2831;
  p += drift * vec3(sin(t * 0.37) * 0.6, sin(t * 0.53) * 0.35, cos(t * 0.41) * 0.6);
  vec4 mv = modelViewMatrix * vec4(p, 1.0);
  float on = mix(1.0, pow(max(0.0, sin(t * 0.9)), 6.0), blink);
  vA = on * exp(-0.0001 * mv.z * mv.z);
  vColor = aColor;
  gl_PointSize = aSize * scale / max(0.5, -mv.z);
  gl_Position = projectionMatrix * mv;
}`;
const GLOW_FS = /* glsl */`
uniform float star;
varying vec3 vColor; varying float vA;
void main() {
  vec2 q = gl_PointCoord - 0.5;
  float r = length(q) * 2.0;
  float a = pow(max(0.0, 1.0 - r), 2.2);
  float spike = star * (max(0.0, 1.0 - abs(q.x) * 18.0) + max(0.0, 1.0 - abs(q.y) * 18.0)) * max(0.0, 1.0 - r);
  float k = (a + spike) * vA;
  if (k < 0.004) discard;
  gl_FragColor = vec4(vColor * k, 1.0);
}`;

const SKY_VS = /* glsl */`
varying vec3 vDir;
void main() { vDir = normalize(position); gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0); }`;
const SKY_FS = /* glsl */`
uniform vec3 moonDir;
varying vec3 vDir;
float hash(vec3 p) { p = fract(p * 0.3183099 + 0.1); p *= 17.0; return fract(p.x * p.y * p.z * (p.x + p.y + p.z)); }
void main() {
  vec3 d = normalize(vDir);
  float h = clamp(d.y, -1.0, 1.0);
  vec3 zenith = vec3(0.004, 0.008, 0.026), horizon = vec3(0.03, 0.048, 0.1), below = vec3(0.012, 0.02, 0.04);
  vec3 c = h > 0.0 ? mix(horizon, zenith, pow(h, 0.55)) : mix(horizon, below, min(1.0, -h * 4.0));
  vec3 g = d * 420.0;
  vec3 cell = floor(g);
  float s = hash(cell);
  float dot3 = 1.0 - smoothstep(0.08, 0.32, length(fract(g) - 0.5)); // a round point, not the whole cell
  float star = step(0.993, s) * dot3 * smoothstep(0.0, 0.25, h) * (0.5 + 0.5 * hash(cell + 7.0));
  c += vec3(0.8, 0.85, 1.0) * star * 1.4;
  float m = dot(d, normalize(moonDir));
  c += vec3(0.85, 0.9, 1.0) * smoothstep(0.9993, 0.99965, m) * 1.7;
  c += vec3(0.25, 0.32, 0.5) * pow(max(0.0, m), 400.0) * 0.6;
  c += vec3(0.08, 0.1, 0.18) * pow(max(0.0, m), 24.0) * 0.2;
  gl_FragColor = vec4(c, 1.0);
}`;

const WATER_FS = /* glsl */`
uniform vec3 color; uniform sampler2D tDiffuse; uniform float time;
varying vec4 vUv; varying vec3 vPos;
#include <logdepthbuf_pars_fragment>
void main() {
  #include <logdepthbuf_fragment>
  vec2 w = vec2(sin(vPos.x * 1.7 + time * 0.6) + sin(vPos.z * 2.3 - time * 0.45), cos(vPos.z * 1.5 + time * 0.5) + sin(vPos.x * 0.8 - time * 0.35)) * 0.006;
  vec4 r = texture2DProj(tDiffuse, vec4(vUv.xy + w * vUv.w, vUv.zw));
  vec3 c = color + r.rgb * 0.5;
  gl_FragColor = vec4(c, 1.0);
  #include <tonemapping_fragment>
  #include <colorspace_fragment>
}`;
const WATER_VS = /* glsl */`
uniform mat4 textureMatrix;
varying vec4 vUv; varying vec3 vPos;
#include <common>
#include <logdepthbuf_pars_vertex>
void main() {
  vUv = textureMatrix * vec4(position, 1.0);
  vPos = (modelMatrix * vec4(position, 1.0)).xyz;
  gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0);
  #include <logdepthbuf_vertex>
}`;

// ------------------------------------------------------------------------------------------------ the scene

export interface KgwSceneInit {
  tier: PerfTier;
  motion: boolean;
  kit: WorldKit;
  items: KgwItemSource;
  save: KgwSave;
}

export function mountKgwScene(host: HTMLElement, init: KgwSceneInit, ev: KgwSceneEvents): KgwSceneHandle {
  const o = tierOpts(init.tier);
  const kit = init.kit;
  const motion = init.motion;
  let save = init.save;
  const renderer = new THREE.WebGLRenderer({ antialias: o.antialias, alpha: false, powerPreference: "high-performance" });
  renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, o.pixelRatio));
  renderer.toneMapping = THREE.ACESFilmicToneMapping;
  renderer.toneMappingExposure = 1.15;
  renderer.outputColorSpace = THREE.SRGBColorSpace;
  const canvas = renderer.domElement;
  canvas.className = "kgw-canvas";
  canvas.style.opacity = "0";
  host.appendChild(canvas);

  const scene = new THREE.Scene();
  scene.fog = new THREE.FogExp2(FOG_COLOR, FOG_DENSITY);
  const camera = new THREE.PerspectiveCamera(48, 1, 0.1, 900);
  camera.position.set(10, 7.5, 36);
  const controls = new OrbitControls(camera, canvas);
  controls.enableDamping = true;
  controls.dampingFactor = 0.08;
  controls.target.set(0, 3, 0);
  controls.maxPolarAngle = Math.PI * 0.47;
  controls.minDistance = 3;
  controls.maxDistance = 140;

  // Everything this scene made, freed by destroy() (world parts free their own).
  const geos = new Set<THREE.BufferGeometry>();
  const mats = new Set<THREE.Material>();
  const texs = new Set<THREE.Texture>();
  const keepG = <G extends THREE.BufferGeometry>(g: G): G => { geos.add(g); return g; };
  const keepM = <M extends THREE.Material>(m: M): M => { mats.add(m); return m; };

  // ---- light
  scene.add(new THREE.HemisphereLight("#5a74b8", "#14261a", 1.0));
  const moon = new THREE.DirectionalLight("#b8c8ff", 1.3);
  // low over the grove behind the cabin, so it hangs in the home view and its glint lands on the lake
  const moonDir = new THREE.Vector3(-0.4, 0.3, -0.87).normalize();
  moon.position.copy(moonDir).multiplyScalar(60);
  scene.add(moon);

  // ---- sky
  const sky = new THREE.Mesh(keepG(new THREE.SphereGeometry(SKY_R, 32, 16)), keepM(new THREE.ShaderMaterial({
    vertexShader: SKY_VS, fragmentShader: SKY_FS, side: THREE.BackSide, depthWrite: false, fog: false, uniforms: { moonDir: { value: moonDir } },
  })));
  sky.renderOrder = -10;
  scene.add(sky);

  // ---- ground with the lake cut out, a muddy shore, the water
  const groundTex = kit.canvasTexture(256, 256, (c) => {
    const rnd = kit.random(7);
    c.fillStyle = "#16301e"; c.fillRect(0, 0, 256, 256);
    for (let i = 0; i < 900; i++) {
      const t = rnd();
      c.fillStyle = t < 0.4 ? "#1d3a23" : t < 0.7 ? "#122818" : t < 0.9 ? "#243f26" : "#2b2a1c";
      const s = 2 + rnd() * 9;
      c.beginPath(); c.ellipse(rnd() * 256, rnd() * 256, s, s * (0.4 + rnd() * 0.6), rnd() * 3, 0, TAU); c.fill();
    }
  });
  groundTex.wrapS = groundTex.wrapT = THREE.RepeatWrapping;
  groundTex.repeat.set(1 / 9, 1 / 9);
  texs.add(groundTex);
  const groundShape = new THREE.Shape();
  groundShape.absarc(0, 0, 170, 0, TAU, false);
  const hole = new THREE.Path();
  hole.absellipse(LAKE.cx, -LAKE.cz, LAKE.rx, LAKE.rz, 0, TAU, true, 0);
  groundShape.holes.push(hole);
  const ground = new THREE.Mesh(keepG(new THREE.ShapeGeometry(groundShape, 48).rotateX(-Math.PI / 2)), keepM(new THREE.MeshLambertMaterial({ map: groundTex, color: "#9fb8a0" })));
  scene.add(ground);
  const shore = new THREE.Mesh(keepG(new THREE.RingGeometry(0.985, 1.09, 96, 1).scale(LAKE.rx, LAKE.rz, 1).rotateX(-Math.PI / 2)), keepM(new THREE.MeshLambertMaterial({ color: "#3a3224" })));
  shore.position.set(LAKE.cx, 0.012, LAKE.cz);
  scene.add(shore);
  const waterGeo = keepG(new THREE.CircleGeometry(1, 96).scale(LAKE.rx * 1.01, LAKE.rz * 1.01, 1));
  let water: THREE.Mesh;
  let waterTime: { value: number } | null = null;
  if (o.reflector > 0) {
    const w = Math.max(256, Math.round(host.clientWidth * renderer.getPixelRatio() * o.reflector));
    const h = Math.max(256, Math.round(host.clientHeight * renderer.getPixelRatio() * o.reflector));
    const r = new Reflector(waterGeo, {
      color: new THREE.Color("#030914"), textureWidth: w, textureHeight: h, clipBias: 0.003, multisample: o.antialias ? 4 : 0,
      shader: { name: "KgwWater", uniforms: { color: { value: null }, tDiffuse: { value: null }, textureMatrix: { value: null }, time: { value: 0 } }, vertexShader: WATER_VS, fragmentShader: WATER_FS },
    });
    waterTime = (r.material as THREE.ShaderMaterial).uniforms.time!;
    water = r;
  } else {
    water = new THREE.Mesh(waterGeo, keepM(new THREE.MeshLambertMaterial({ color: "#071426", emissive: "#050d1c" })));
  }
  water.rotation.x = -Math.PI / 2;
  water.position.set(LAKE.cx, WATER_Y, LAKE.cz);
  scene.add(water);

  // ---- the shore's furniture: a dock with a lantern, stepping stones from the porch, lily pads, cattails, a treeline
  const decor = new THREE.Group();
  scene.add(decor);
  const plank = keepM(kit.toon({ color: "#6b5238" }, false));
  const dark = keepM(kit.toon({ color: "#3b2d20" }, false));
  {
    const z0 = LAKE.cz - LAKE.rz - 1.4, z1 = LAKE.cz - LAKE.rz + 3.4;
    const parts: THREE.BufferGeometry[] = [];
    for (let z = z0; z < z1; z += 0.34) parts.push(new THREE.BoxGeometry(1.7, 0.07, 0.3).translate(0, 0.32, z + 0.15));
    const dockG = kit.merge(parts);
    parts.forEach((g) => g.dispose());
    if (dockG) decor.add(new THREE.Mesh(keepG(dockG), plank));
    const posts: THREE.BufferGeometry[] = [];
    for (const z of [z0 + 0.3, (z0 + z1) / 2, z1 - 0.2]) for (const x of [-0.8, 0.8]) posts.push(new THREE.CylinderGeometry(0.08, 0.09, 1.1, 6).translate(x, -0.1, z));
    posts.push(new THREE.CylinderGeometry(0.05, 0.05, 1.5, 6).translate(0.8, 1.05, z1 - 0.2));
    const postG = kit.merge(posts);
    posts.forEach((g) => g.dispose());
    if (postG) decor.add(new THREE.Mesh(keepG(postG), dark));
    const lantern = new THREE.Mesh(keepG(new THREE.SphereGeometry(0.11, 10, 8)), keepM(new THREE.MeshBasicMaterial({ color: new THREE.Color("#ffcf7a").multiplyScalar(3), toneMapped: false })));
    lantern.position.set(0.8, 1.9, z1 - 0.2);
    decor.add(lantern);
    if (o.extras) {
      const l = new THREE.PointLight("#ffb45e", 6, 9, 1.6);
      l.position.copy(lantern.position);
      decor.add(l);
    }
    const stones: THREE.BufferGeometry[] = [];
    const rnd = kit.random(11);
    for (let z = 5.6; z < z0; z += 0.9) stones.push(new THREE.CylinderGeometry(0.32 + rnd() * 0.12, 0.36, 0.08, 8).translate((rnd() - 0.5) * 0.5, 0.03, z));
    const stoneG = kit.merge(stones);
    stones.forEach((g) => g.dispose());
    if (stoneG) decor.add(new THREE.Mesh(keepG(stoneG), keepM(kit.toon({ color: "#5d6169" }, false))));
  }
  {
    const rnd = kit.random(23);
    const pad = keepG(new THREE.CircleGeometry(0.42, 10, 0.3, TAU - 0.3).rotateX(-Math.PI / 2));
    const pads = new THREE.InstancedMesh(pad, keepM(kit.toon({ color: "#2f6b3c" }, false)), 46);
    const m = new THREE.Matrix4(), q = new THREE.Quaternion(), s = new THREE.Vector3(), p = new THREE.Vector3();
    for (let i = 0; i < 46; i++) {
      const a = rnd() * TAU, r = 0.72 + rnd() * 0.24;
      p.set(LAKE.cx + Math.sin(a) * LAKE.rx * r, WATER_Y + 0.02, LAKE.cz + Math.cos(a) * LAKE.rz * r);
      q.setFromAxisAngle(UP, rnd() * TAU);
      const k = 0.6 + rnd() * 0.8;
      pads.setMatrixAt(i, m.compose(p, q, s.set(k, 1, k)));
    }
    decor.add(pads);
    const stalk = keepG(kit.merge([new THREE.CylinderGeometry(0.018, 0.022, 1.3, 4).translate(0, 0.65, 0), new THREE.CapsuleGeometry(0.05, 0.22, 2, 6).translate(0, 1.2, 0)])!);
    const tails = new THREE.InstancedMesh(stalk, keepM(kit.toon({ color: "#5a4a2a" }, false)), 90);
    for (let i = 0; i < 90; i++) {
      const a = rnd() * TAU, r = 1.0 + rnd() * 0.1;
      p.set(LAKE.cx + Math.sin(a) * LAKE.rx * r + (rnd() - 0.5) * 0.6, 0, LAKE.cz + Math.cos(a) * LAKE.rz * r);
      if (Math.abs(p.x) < 1.6 && p.z < LAKE.cz) p.x += 2.4; // keep the dock clear
      q.setFromEuler(new THREE.Euler((rnd() - 0.5) * 0.25, rnd() * TAU, (rnd() - 0.5) * 0.25));
      const k = 0.7 + rnd() * 0.6;
      tails.setMatrixAt(i, m.compose(p, q, s.set(k, k, k)));
    }
    decor.add(tails);
    const cone = keepG(new THREE.ConeGeometry(1, 1, 6).translate(0, 0.5, 0));
    const line = new THREE.InstancedMesh(cone, keepM(new THREE.MeshBasicMaterial({ color: "#07110d" })), 240);
    for (let i = 0; i < 240; i++) {
      const a = (i / 240) * TAU + rnd() * 0.02, r = 105 + rnd() * 35;
      p.set(Math.sin(a) * r, -0.5, Math.cos(a) * r);
      const h = 10 + rnd() * 16;
      line.setMatrixAt(i, m.compose(p, q.identity(), s.set(3 + rnd() * 3, h, 3 + rnd() * 3)));
    }
    decor.add(line);
  }

  // ---- fireflies: over the near shore, around the porch and through the grove, low and slow
  const fireflies = (() => {
    const n = o.fireflies;
    const rnd = kit.random(31);
    const pos = new Float32Array(n * 3), size = new Float32Array(n), col = new Float32Array(n * 3), ph = new Float32Array(n);
    const c = new THREE.Color();
    for (let i = 0; i < n; i++) {
      const t = rnd();
      let x: number, z: number;
      if (t < 0.55) { x = (rnd() - 0.5) * 34; z = 4 + rnd() * 11; }
      else if (t < 0.75) { const a = rnd() * TAU, r = LAKE.rx * (1.02 + rnd() * 0.3); x = LAKE.cx + Math.sin(a) * r; z = LAKE.cz + Math.cos(a) * LAKE.rz * (1.02 + rnd() * 0.3); }
      else { const a = Math.PI * (0.35 + rnd() * 1.3), r = 10 + rnd() * 30; x = Math.sin(a) * r; z = Math.cos(a) * r; }
      pos.set([x, 0.3 + rnd() * rnd() * 3.2, z], i * 3);
      size[i] = 0.16 + rnd() * 0.16;
      c.set(rnd() < 0.8 ? "#d9ff6e" : "#ffe27a").multiplyScalar(2.4);
      col.set([c.r, c.g, c.b], i * 3);
      ph[i] = rnd();
    }
    const g = keepG(new THREE.BufferGeometry());
    g.setAttribute("position", new THREE.BufferAttribute(pos, 3));
    g.setAttribute("aSize", new THREE.BufferAttribute(size, 1));
    g.setAttribute("aColor", new THREE.BufferAttribute(col, 3));
    g.setAttribute("aPhase", new THREE.BufferAttribute(ph, 1));
    const m = keepM(new THREE.ShaderMaterial({
      vertexShader: GLOW_VS, fragmentShader: GLOW_FS, transparent: true, depthWrite: false, blending: THREE.AdditiveBlending,
      uniforms: { time: { value: 0 }, scale: { value: 600 }, blink: { value: 1 }, drift: { value: 1 }, star: { value: 0 } },
    }));
    const pts = new THREE.Points(g, m);
    pts.frustumCulled = false;
    scene.add(pts);
    return { pts, mat: m };
  })();

  // ---- the cabin, the gators, the avatar
  let cabin: KgwCabin = buildCabin(kit, { style: save.style, tier: init.tier });
  scene.add(cabin.group);
  let gators: KgwPart | null = null;
  const syncGators = (): void => {
    if (save.gators && !gators) { gators = buildGators(kit, { tier: init.tier, count: 4, lake: LAKE, waterY: WATER_Y, seed: 5 }); scene.add(gators.group); }
    if (!save.gators && gators) { scene.remove(gators.group); gators.dispose(); gators = null; }
  };
  syncGators();
  fireflies.pts.visible = save.fireflies;

  let avatar: KgwFigure | null = null;
  const av = { x: 0, z: 0, yaw: 0, tx: 0, tz: 0, walking: false, keyX: 0, keyZ: 0, moving: false };
  const placeAvatar = (): void => {
    if (!avatar) return;
    avatar.group.position.set(av.x, cabin.floorY, av.z);
    avatar.group.rotation.y = av.yaw;
  };
  const avatarHome = (): void => {
    const p = mode === "cabin" ? cabin.doorInside : cabin.porchSpot;
    av.x = av.tx = p.x; av.z = av.tz = p.z; av.yaw = mode === "cabin" ? Math.PI : 0; av.walking = false;
    placeAvatar();
  };

  // ---- the grove (rebuilt by setWorld)
  const grove = new THREE.Group();
  scene.add(grove);
  const groveGeos: THREE.BufferGeometry[] = [];
  const groveMats: THREE.Material[] = [];
  let forest: KgwForest | null = null;
  let eggs: KgwEgg[] = [];
  let leafIds: string[] = [];
  let leafMesh: THREE.InstancedMesh | null = null;
  let pickMesh: THREE.InstancedMesh | null = null;
  let halos: THREE.Points | null = null;
  let hints: THREE.Points | null = null;
  const veinMats: THREE.ShaderMaterial[] = [];
  let leafMat: THREE.ShaderMaterial | null = null;
  let foliageMat: THREE.MeshToonMaterial | null = null;
  let hiVeins: THREE.Mesh | null = null;
  /** The leaf hiVeins was built for. */
  let hiFor: string | null = null;
  const revealed = new Map<string, { group: THREE.Group; part: KgwPart; glow: THREE.Points; base: THREE.Vector3; spin: number }>();
  let selected: string | null = null;
  let hovered: string | null = null;
  const owned = (): ReadonlySet<string> => new Set(Object.keys(save.owned));

  const hueColor = (kind: string, weight: number, out: THREE.Color): THREE.Color => {
    out.set(save.hue);
    if (save.byKind) {
      const hsl = { h: 0, s: 0, l: 0 };
      out.getHSL(hsl);
      out.setHSL((hsl.h + (hash01(kind, 3) - 0.5) * 0.36 + 1) % 1, Math.min(1, hsl.s * 1.05), hsl.l);
    }
    return out.multiplyScalar(0.95 + weight * 1.15);
  };

  const veinMaterial = (base: number, strength: number): THREE.ShaderMaterial => {
    const m = new THREE.ShaderMaterial({
      vertexShader: VEIN_VS, fragmentShader: VEIN_FS, transparent: true, depthWrite: false, blending: THREE.AdditiveBlending,
      uniforms: { color: { value: new THREE.Color(save.hue).multiplyScalar(1.2) }, time: { value: 0 }, speed: { value: FLOW_SPEED[save.flow] }, base: { value: base }, strength: { value: strength }, fogDensity: { value: FOG_DENSITY } },
    });
    veinMats.push(m);
    groveMats.push(m);
    return m;
  };

  const clearGrove = (): void => {
    for (const r of revealed.values()) { r.part.dispose(); }
    revealed.clear();
    grove.traverse((x) => { if (x instanceof THREE.InstancedMesh) x.dispose(); }); // frees their instance buffers
    grove.clear();
    for (const g of groveGeos) g.dispose();
    for (const m of groveMats) m.dispose();
    groveGeos.length = 0; groveMats.length = 0; veinMats.length = 0;
    leafMesh = pickMesh = null; halos = hints = null; leafMat = null; foliageMat = null; hiVeins = null; hiFor = null;
    leafIds = [];
  };

  function buildGrove(f: KgwForest): void {
    clearGrove();
    const bark = kit.toon({ color: "#56493d" }, false);
    const barkDeep = kit.toon({ color: "#3e342b" }, false);
    groveMats.push(bark, barkDeep);
    const T = o.tubular, R = o.radial;
    const limbR = (load: number): number => Math.min(0.62, 0.07 + 0.075 * Math.sqrt(load));
    const veinParts: THREE.BufferGeometry[] = [];
    const vineParts: THREE.BufferGeometry[] = [];
    let seedN = 0;
    for (const t of f.trees) {
      const parts: THREE.BufferGeometry[] = [];
      const base = v3(t.base), top = v3(t.top);
      // A banyan trunk is many fused roots: strands from a ring on the ground twisting up to the crown.
      const strands = 3 + Math.min(5, Math.floor(t.size / 9));
      const ringR = 0.55 + Math.min(1.4, Math.sqrt(t.size) * 0.16);
      for (let s = 0; s < strands; s++) {
        const a = (s / strands) * TAU + hash01(`${t.root}s${s}`, 1) * 0.6;
        const pts = [
          new THREE.Vector3(base.x + Math.sin(a) * ringR * 1.25, -0.1, base.z + Math.cos(a) * ringR * 1.25),
          new THREE.Vector3(base.x + Math.sin(a + 0.5) * ringR * 0.75, top.y * 0.35, base.z + Math.cos(a + 0.5) * ringR * 0.75),
          new THREE.Vector3(base.x + Math.sin(a + 1.1) * ringR * 0.55, top.y * 0.72, base.z + Math.cos(a + 1.1) * ringR * 0.55),
          new THREE.Vector3(top.x + Math.sin(a + 1.6) * ringR * 0.35, top.y + 0.2, top.z + Math.cos(a + 1.6) * ringR * 0.35),
        ];
        parts.push(taperTube(new THREE.CatmullRomCurve3(pts), T + 4, R + 1, 0.42 + ringR * 0.18, 0.28 + ringR * 0.08));
        // the buttress root this strand grew from, snaking out over the ground
        const out = new THREE.Vector3(Math.sin(a), 0, Math.cos(a));
        const rootPts = [pts[0]!.clone().setY(0.25), pts[0]!.clone().addScaledVector(out, 1.4).setY(0.18), pts[0]!.clone().addScaledVector(out, 2.8 + hash01(`${t.root}r${s}`, 2) * 1.6).setY(-0.15)];
        parts.push(taperTube(new THREE.CatmullRomCurve3(rootPts), Math.max(4, T - 4), R, 0.3, 0.06));
      }
      for (const l of f.limbs) {
        if (l.tree !== t.index) continue;
        const a = v3(l.from), b = v3(l.to);
        const curve = limbCurve(a, b, 0.1);
        const r0 = limbR(l.load), r1 = Math.max(0.05, limbR(l.load) * 0.55);
        parts.push(taperTube(curve, T, R, r0, r1));
        veinParts.push(veinTube(curve, T, R, r0 * 1.12 + 0.012, r1 * 1.12 + 0.012, hash01(l.child, 9)));
      }
      for (const r of f.roots) {
        if (f.leaves.get(r.leaf)?.tree !== t.index) continue;
        const a = v3(r.from), b = v3(r.to);
        const mid = a.clone().lerp(b, 0.5);
        mid.x += (hash01(r.leaf, 4) - 0.5) * 0.4;
        parts.push(taperTube(new THREE.CatmullRomCurve3([a, mid, b]), Math.max(4, T - 2), Math.max(3, R - 2), 0.05, 0.09));
      }
      const merged = kit.merge(parts);
      parts.forEach((g) => g.dispose());
      if (merged) {
        groveGeos.push(merged);
        const mesh = new THREE.Mesh(merged, bark);
        if (o.extras) { const hull = kit.outline(mesh, 0.025); hull.renderOrder = -1; }
        grove.add(mesh);
      }
      seedN++;
    }
    // Veins between leaves that are not parent and child: vines within a tree, ground roots between trees.
    const pairs = new Map<string, number>();
    for (const v of f.veins) {
      if (v.kind === "limb") continue;
      const la = f.leaves.get(v.a)!, lb = f.leaves.get(v.b)!;
      if (v.kind === "vine") {
        const a = v3(la.pos), b = v3(lb.pos);
        const m = a.clone().lerp(b, 0.5);
        m.y -= a.distanceTo(b) * 0.22;
        const curve = new THREE.CatmullRomCurve3([a, a.clone().lerp(m, 0.5).setY(m.y * 0.4 + a.y * 0.6), m, b.clone().lerp(m, 0.5).setY(m.y * 0.4 + b.y * 0.6), b]);
        vineParts.push(taperTube(curve, T, Math.max(3, R - 2), 0.035, 0.035));
        veinParts.push(veinTube(curve, T, Math.max(3, R - 2), 0.06, 0.06, hash01(v.a + v.b, 9)));
        continue;
      }
      const ta = Math.min(la.tree, lb.tree), tb = Math.max(la.tree, lb.tree);
      const k = `${ta}:${tb}`;
      pairs.set(k, (pairs.get(k) ?? 0) + 1);
    }
    // One gnarled ground root per pair of trees, thicker for more shared edges, with a vein per edge.
    for (const [k, count] of pairs) {
      const [ta, tb] = k.split(":").map(Number) as [number, number];
      const A = v3(f.trees[ta]!.base), B = v3(f.trees[tb]!.base);
      const dir = B.clone().sub(A).setY(0).normalize();
      const a = A.clone().addScaledVector(dir, 1.2).setY(0.12), b = B.clone().addScaledVector(dir, -1.2).setY(0.12);
      const side = new THREE.Vector3(-dir.z, 0, dir.x);
      const pts: THREE.Vector3[] = [];
      const steps = 6;
      for (let i = 0; i <= steps; i++) {
        const u = i / steps;
        const p = a.clone().lerp(b, u);
        p.addScaledVector(side, Math.sin(u * Math.PI * 2 + ta) * 1.1);
        p.y = 0.08 + Math.sin(u * Math.PI * 5 + tb) * 0.1 + (i % 3 === 1 ? 0.22 : 0);
        pts.push(p);
      }
      const curve = new THREE.CatmullRomCurve3(pts);
      const r = Math.min(0.32, 0.1 + 0.04 * count);
      vineParts.push(taperTube(curve, T * 3, R, r, r));
      // the veins run along the root's back, one thin strand per shared edge, side by side
      for (let i = 0; i < Math.min(count, 4); i++) {
        const off = (i - (Math.min(count, 4) - 1) / 2) * 0.07;
        const back = new THREE.CatmullRomCurve3(pts.map((p) => p.clone().addScaledVector(side, off).setY(p.y + r * 0.82)));
        veinParts.push(veinTube(back, T * 3, 4, 0.035, 0.035, hash01(`${k}#${i}`, 9)));
      }
    }
    const vines = kit.merge(vineParts);
    vineParts.forEach((g) => g.dispose());
    if (vines) { groveGeos.push(vines); grove.add(new THREE.Mesh(vines, barkDeep)); }
    const veinsG = kit.merge(veinParts);
    veinParts.forEach((g) => g.dispose());
    if (veinsG) {
      groveGeos.push(veinsG);
      const vm = new THREE.Mesh(veinsG, veinMaterial(0.07, 1.25));
      vm.renderOrder = 2;
      grove.add(vm);
    }

    // Foliage: small dark tufts along the limbs (never on the leaves), so the crowns read as banyans while every
    // glowing leaf stays in the open at a limb's tip.
    const all = [...f.leaves.values()];
    const perLimb = o.foliage;
    const clusterG = new THREE.IcosahedronGeometry(1, init.tier === "minimal" ? 0 : 1);
    groveGeos.push(clusterG);
    foliageMat = kit.toon({ color: "#1d3a2a", emissive: new THREE.Color(save.hue).multiplyScalar(0.03) }, false);
    groveMats.push(foliageMat);
    const foliage = new THREE.InstancedMesh(clusterG, foliageMat, Math.max(1, f.limbs.length * perLimb));
    const m4 = new THREE.Matrix4(), q = new THREE.Quaternion(), s = new THREE.Vector3(), p = new THREE.Vector3(), e = new THREE.Euler();
    let fi = 0;
    for (const l of f.limbs) {
      if (l.from === f.trees[l.tree]!.top) continue; // the crown root's own limb is the trunk's top
      for (let k = 0; k < perLimb; k++) {
        const u = 0.25 + hash01(l.child, 50 + k) * 0.45;
        const a = hash01(l.child, 60 + k) * TAU, r = 0.25 + hash01(l.child, 65 + k) * 0.35;
        p.set(l.from[0] + (l.to[0] - l.from[0]) * u + Math.sin(a) * r, l.from[1] + (l.to[1] - l.from[1]) * u + 0.15 + hash01(l.child, 70 + k) * 0.35, l.from[2] + (l.to[2] - l.from[2]) * u + Math.cos(a) * r);
        const sc = 0.32 + hash01(l.child, 80 + k) * 0.38;
        q.setFromEuler(e.set(hash01(l.child, 90 + k) * 3, hash01(l.child, 95 + k) * 3, 0));
        foliage.setMatrixAt(fi++, m4.compose(p, q, s.set(sc * 1.4, sc * 0.6, sc * 1.4)));
      }
    }
    foliage.count = fi;
    grove.add(foliage);
    // Florida: Spanish moss hanging in grey-green beards from about a third of the limbs
    if (save.style === "florida" && init.tier !== "minimal") {
      const beardG = new THREE.ConeGeometry(0.11, 1, 5, 1, true).rotateX(Math.PI).translate(0, -0.5, 0);
      groveGeos.push(beardG);
      const mossMat = kit.toon({ color: "#6f7d68", side: THREE.DoubleSide }, false);
      groveMats.push(mossMat);
      const moss = new THREE.InstancedMesh(beardG, mossMat, Math.max(1, f.limbs.length));
      let mi = 0;
      for (const l of f.limbs) {
        if (l.from === f.trees[l.tree]!.top || hash01(l.child, 120) > 0.36) continue;
        const u = 0.3 + hash01(l.child, 121) * 0.4;
        p.set(l.from[0] + (l.to[0] - l.from[0]) * u, l.from[1] + (l.to[1] - l.from[1]) * u - 0.05, l.from[2] + (l.to[2] - l.from[2]) * u);
        const len = 0.7 + hash01(l.child, 122) * 1.1;
        q.setFromEuler(e.set((hash01(l.child, 123) - 0.5) * 0.15, hash01(l.child, 124) * TAU, 0));
        moss.setMatrixAt(mi++, m4.compose(p, q, s.set(1 + hash01(l.child, 125) * 0.6, len, 1)));
      }
      moss.count = mi;
      grove.add(moss);
    }

    // The leaves: one glowing leaf per node (instanced), a halo, and an invisible pick sphere.
    leafIds = all.map((l) => l.id);
    const leafShape = new THREE.Shape();
    leafShape.moveTo(0, 0);
    leafShape.bezierCurveTo(0.42, 0.22, 0.4, 0.78, 0, 1.15);
    leafShape.bezierCurveTo(-0.4, 0.78, -0.42, 0.22, 0, 0);
    const leafG = new THREE.ShapeGeometry(leafShape, 8);
    // uv.x across the blade (0..1), uv.y root to tip; a slight cup so it catches the light like a real leaf
    const lp = leafG.getAttribute("position"), luv = leafG.getAttribute("uv");
    for (let i = 0; i < lp.count; i++) {
      const x = lp.getX(i), y = lp.getY(i);
      luv.setXY(i, x / 0.84 + 0.5, y / 1.15);
      lp.setZ(i, x * x * 0.6);
    }
    leafG.translate(0, -0.1, 0);
    groveGeos.push(leafG);
    const n = all.length;
    const aPhase = new Float32Array(n), aColor = new Float32Array(n * 3), aState = new Float32Array(n);
    leafMat = new THREE.ShaderMaterial({ vertexShader: LEAF_VS, fragmentShader: LEAF_FS, side: THREE.DoubleSide, uniforms: { time: { value: 0 }, sway: { value: motion ? 1 : 0 }, fogDensity: { value: FOG_DENSITY } } });
    groveMats.push(leafMat);
    leafMesh = new THREE.InstancedMesh(leafG, leafMat, Math.max(1, n));
    const pickG = new THREE.SphereGeometry(1, 6, 4);
    groveGeos.push(pickG);
    const pickMat = new THREE.MeshBasicMaterial({ visible: false });
    groveMats.push(pickMat);
    pickMesh = new THREE.InstancedMesh(pickG, pickMat, Math.max(1, n));
    const hp = new Float32Array(n * 3), hs = new Float32Array(n), hc = new Float32Array(n * 3), hph = new Float32Array(n);
    const c = new THREE.Color();
    all.forEach((l, i) => {
      const tree = f.trees[l.tree]!;
      const out = new THREE.Vector3(l.pos[0] - tree.base[0], 0, l.pos[2] - tree.base[2]);
      const yaw = out.lengthSq() > 1e-4 ? Math.atan2(out.x, out.z) : hash01(l.id, 2) * TAU;
      q.setFromEuler(e.set(-0.5 - hash01(l.id, 3) * 0.6, yaw + (hash01(l.id, 5) - 0.5) * 1.2, (hash01(l.id, 6) - 0.5) * 0.8, "YXZ"));
      const sc = 0.62 + l.weight * 0.8 + (l.depth === 0 ? 0.3 : 0);
      leafMesh!.setMatrixAt(i, m4.compose(p.set(l.pos[0], l.pos[1], l.pos[2]), q, s.set(sc, sc, sc)));
      pickMesh!.setMatrixAt(i, m4.compose(p, q.identity(), s.setScalar(Math.max(0.55, sc * 0.9))));
      aPhase[i] = hash01(l.id, 8) * TAU;
      hueColor(l.kind, l.weight, c);
      aColor.set([c.r, c.g, c.b], i * 3);
      aState[i] = l.trust === "quarantined" ? -1 : 0;
      hp.set(l.pos, i * 3);
      hs[i] = 0.7 + l.weight * 1.3;
      hc.set([c.r * 0.32, c.g * 0.32, c.b * 0.32], i * 3);
      hph[i] = hash01(l.id, 12);
    });
    leafG.setAttribute("aPhase", new THREE.InstancedBufferAttribute(aPhase, 1));
    leafG.setAttribute("aColor", new THREE.InstancedBufferAttribute(aColor, 3));
    leafG.setAttribute("aState", new THREE.InstancedBufferAttribute(aState, 1));
    leafMesh.count = n; pickMesh.count = n;
    leafMesh.frustumCulled = false;
    grove.add(leafMesh, pickMesh);
    const hg = new THREE.BufferGeometry();
    hg.setAttribute("position", new THREE.BufferAttribute(hp, 3));
    hg.setAttribute("aSize", new THREE.BufferAttribute(hs, 1));
    hg.setAttribute("aColor", new THREE.BufferAttribute(hc, 3));
    hg.setAttribute("aPhase", new THREE.BufferAttribute(hph, 1));
    groveGeos.push(hg);
    const hm = new THREE.ShaderMaterial({
      vertexShader: GLOW_VS, fragmentShader: GLOW_FS, transparent: true, depthWrite: false, blending: THREE.AdditiveBlending,
      uniforms: { time: { value: 0 }, scale: { value: 600 }, blink: { value: 0 }, drift: { value: 0 }, star: { value: 0 } },
    });
    groveMats.push(hm);
    halos = new THREE.Points(hg, hm);
    halos.frustumCulled = false;
    grove.add(halos);
    buildHints();
    if (selected && f.leaves.has(selected)) focusLeafNow(selected, false); else selected = null;
  }

  /** A new glow color: leaves, halos, veins and the foliage's tint change in place (a color picker drag fires many). */
  function recolor(): void {
    if (!forest || !leafMesh || !halos) return;
    const lc = leafMesh.geometry.getAttribute("aColor") as THREE.InstancedBufferAttribute;
    const hc = halos.geometry.getAttribute("aColor") as THREE.BufferAttribute;
    const c = new THREE.Color();
    leafIds.forEach((id, i) => {
      const l = forest!.leaves.get(id)!;
      hueColor(l.kind, l.weight, c);
      lc.setXYZ(i, c.r, c.g, c.b);
      hc.setXYZ(i, c.r * 0.32, c.g * 0.32, c.b * 0.32);
    });
    lc.needsUpdate = true;
    hc.needsUpdate = true;
    for (const m of veinMats) (m.uniforms.color!.value as THREE.Color).set(save.hue).multiplyScalar(1.2);
    foliageMat?.emissive.set(save.hue).multiplyScalar(0.03);
  }

  /** Twinkles over the leaves that still hide something (when hints are on). */
  function buildHints(): void {
    if (hints) { grove.remove(hints); hints.geometry.dispose(); (hints.material as THREE.Material).dispose(); hints = null; }
    const have = owned();
    const open = eggs.filter((e) => !have.has(e.id) && !revealed.has(e.id));
    if (!open.length) return;
    const pos = new Float32Array(open.length * 3), size = new Float32Array(open.length), col = new Float32Array(open.length * 3), ph = new Float32Array(open.length);
    const c = new THREE.Color("#ffd772");
    open.forEach((e, i) => {
      pos.set(e.pos, i * 3);
      size[i] = e.rarity === "legendary" ? 1.1 : e.rarity === "rare" ? 0.85 : 0.65;
      const k = e.rarity === "legendary" ? 3.2 : 2.4;
      col.set([c.r * k, c.g * k, c.b * k], i * 3);
      ph[i] = hash01(e.id, 4);
    });
    const g = new THREE.BufferGeometry();
    g.setAttribute("position", new THREE.BufferAttribute(pos, 3));
    g.setAttribute("aSize", new THREE.BufferAttribute(size, 1));
    g.setAttribute("aColor", new THREE.BufferAttribute(col, 3));
    g.setAttribute("aPhase", new THREE.BufferAttribute(ph, 1));
    const m = new THREE.ShaderMaterial({
      vertexShader: GLOW_VS, fragmentShader: GLOW_FS, transparent: true, depthWrite: false, blending: THREE.AdditiveBlending,
      uniforms: { time: { value: 0 }, scale: { value: 600 }, blink: { value: 1 }, drift: { value: 0 }, star: { value: 1 } },
    });
    hints = new THREE.Points(g, m);
    hints.frustumCulled = false;
    hints.visible = save.hints;
    grove.add(hints);
  }

  const eggPickG = keepG(new THREE.SphereGeometry(0.75, 8, 6));
  const eggPickM = keepM(new THREE.MeshBasicMaterial({ visible: false }));

  /** Normalize a model: about `size` across, feet at y 0, centered. */
  const box = new THREE.Box3();
  const fit = (obj: THREE.Object3D, size: number): void => {
    obj.updateMatrixWorld(true);
    box.setFromObject(obj);
    if (box.isEmpty()) return;
    const dim = Math.max(box.max.x - box.min.x, box.max.y - box.min.y, box.max.z - box.min.z);
    const k = dim > 1e-4 ? size / dim : 1;
    obj.scale.multiplyScalar(k);
    obj.position.set(-((box.min.x + box.max.x) / 2) * k, -box.min.y * k, -((box.min.z + box.max.z) / 2) * k);
  };
  const itemModel = (item: string, size: number): { holder: THREE.Group; part: KgwPart } | null => {
    const part = init.items.build(item);
    if (!part) return null;
    const holder = new THREE.Group();
    const inner = new THREE.Group();
    inner.add(part.group);
    fit(inner, size);
    holder.add(inner);
    return { holder, part };
  };

  function revealEgg(e: KgwEgg): void {
    if (revealed.has(e.id) || owned().has(e.id)) return;
    const built = itemModel(e.item, 1.0);
    if (!built) return;
    const group = new THREE.Group();
    group.add(built.holder);
    built.holder.position.y = -0.4;
    group.position.set(e.pos[0], e.pos[1], e.pos[2]);
    // a generous invisible sphere around the find takes the click (a flat coin or a thin feather is a tiny target)
    const pick = new THREE.Mesh(eggPickG, eggPickM);
    pick.position.y = 0.1;
    group.add(pick);
    group.traverse((obj) => { obj.userData.kgwEgg = e.id; });
    const g = new THREE.BufferGeometry();
    g.setAttribute("position", new THREE.BufferAttribute(new Float32Array([0, 0.1, 0]), 3));
    g.setAttribute("aSize", new THREE.BufferAttribute(new Float32Array([e.rarity === "legendary" ? 3.8 : 2.8]), 1));
    const gc = new THREE.Color(e.rarity === "legendary" ? "#ffcf5a" : e.rarity === "rare" ? "#b9a2ff" : "#fff2c4").multiplyScalar(1.1);
    g.setAttribute("aColor", new THREE.BufferAttribute(new Float32Array([gc.r, gc.g, gc.b]), 3));
    g.setAttribute("aPhase", new THREE.BufferAttribute(new Float32Array([0]), 1));
    groveGeos.push(g);
    const gm = new THREE.ShaderMaterial({
      vertexShader: GLOW_VS, fragmentShader: GLOW_FS, transparent: true, depthWrite: false, blending: THREE.AdditiveBlending,
      uniforms: { time: { value: 0 }, scale: { value: 600 }, blink: { value: 0 }, drift: { value: 0 }, star: { value: 1 } },
    });
    groveMats.push(gm);
    const glow = new THREE.Points(g, gm);
    glow.frustumCulled = false;
    group.add(glow);
    grove.add(group);
    revealed.set(e.id, { group, part: built.part, glow, base: group.position.clone(), spin: hash01(e.id, 3) * TAU });
    buildHints();
  }

  function dropRevealed(id: string): void {
    const r = revealed.get(id);
    if (!r) return;
    grove.remove(r.group);
    r.part.dispose();
    revealed.delete(id);
  }

  // ---- the selected leaf: brighter, its veins lit, its treasure shown; the hovered leaf a little brighter
  function highlight(id: string | null): void {
    if (!leafMesh || !forest) return;
    const st = leafMesh.geometry.getAttribute("aState") as THREE.InstancedBufferAttribute;
    for (let i = 0; i < leafIds.length; i++) {
      const l = forest.leaves.get(leafIds[i]!)!;
      st.setX(i, leafIds[i] === id ? 2 : leafIds[i] === hovered ? 1 : l.trust === "quarantined" ? -1 : 0);
    }
    st.needsUpdate = true;
    if (id === hiFor) return; // a hover change: the lit veins stay
    hiFor = id;
    if (hiVeins) {
      const m = hiVeins.material as THREE.ShaderMaterial;
      grove.remove(hiVeins); hiVeins.geometry.dispose(); m.dispose();
      veinMats.splice(veinMats.indexOf(m), 1);
      groveMats.splice(groveMats.indexOf(m), 1);
      hiVeins = null;
    }
    if (!id) return;
    const parts: THREE.BufferGeometry[] = [];
    for (const v of forest.veins) {
      if (v.a !== id && v.b !== id) continue;
      const a = v3(forest.leaves.get(v.a)!.pos), b = v3(forest.leaves.get(v.b)!.pos);
      parts.push(veinTube(limbCurve(a, b, v.kind === "limb" ? 0.1 : -0.18), o.tubular, 5, 0.06, 0.06, hash01(v.a + v.b, 9)));
    }
    const g = kit.merge(parts);
    parts.forEach((x) => x.dispose());
    if (!g) return;
    const m = veinMaterial(0.12, 1.7);
    hiVeins = new THREE.Mesh(g, m);
    hiVeins.renderOrder = 3;
    grove.add(hiVeins);
  }

  // ---- the camera's flights
  const fly = { on: false, t: 0, dur: 1.2, p0: new THREE.Vector3(), t0: new THREE.Vector3(), p1: new THREE.Vector3(), t1: new THREE.Vector3() };
  const flyTo = (pos: THREE.Vector3, target: THREE.Vector3, dur = 1.2): void => {
    fly.p0.copy(camera.position); fly.t0.copy(controls.target);
    fly.p1.copy(pos); fly.t1.copy(target);
    fly.t = 0; fly.dur = motion ? dur : 0.001; fly.on = true;
    controls.enabled = false;
  };
  const HOME_POS = new THREE.Vector3(10, 7.5, 36), HOME_TARGET = new THREE.Vector3(0, 3.2, 0);

  function focusLeafNow(id: string, flight: boolean): void {
    if (!forest) return;
    const l = forest.leaves.get(id);
    if (!l) return;
    selected = id;
    highlight(id);
    const tree = forest.trees[l.tree]!;
    const out = new THREE.Vector3(l.pos[0] - tree.base[0], 0, l.pos[2] - tree.base[2]);
    if (out.lengthSq() < 1e-4) out.set(-tree.base[0], 0, -tree.base[2]);
    out.normalize();
    const target = v3(l.pos);
    const pos = target.clone().addScaledVector(out, 7.5).add(new THREE.Vector3(0, 1.8, 0));
    if (flight) flyTo(pos, target, 1.4);
    const e = eggs.find((x) => x.leaf === id);
    if (e) revealEgg(e);
  }

  // ---- mode
  let mode: KgwMode = "grove";
  const CABIN_OFF = new THREE.Vector3(0, 5.2, 6.4);
  function setModeNow(next: KgwMode): void {
    if (next === mode) return;
    mode = next;
    cabin.setCutaway(next === "cabin");
    if (next === "cabin") {
      selected = null; highlight(null);
      avatarHome();
      av.tz = cabin.doorInside.z - 1.4; av.walking = true;
      const t = new THREE.Vector3(av.x, cabin.floorY + 0.7, av.z - 0.8);
      flyTo(t.clone().add(CABIN_OFF), t, 1.3);
      controls.minDistance = 3; controls.maxDistance = 12;
      controls.minPolarAngle = 0.35; controls.maxPolarAngle = 1.15;
    } else {
      cancelPlaceNow();
      avatarHome();
      cabin.setChestOpen(false);
      controls.minDistance = 3; controls.maxDistance = 140;
      controls.minPolarAngle = 0; controls.maxPolarAngle = Math.PI * 0.47;
      flyTo(HOME_POS, HOME_TARGET, 1.3);
    }
  }

  // ---- placed items in the cabin
  const placedObjs = new Map<string, { holder: THREE.Group; part: KgwPart; item: string; at: KgwPlace }>();
  const syncPlaced = (): void => {
    for (const [uid, p] of placedObjs) {
      const want = save.owned[uid];
      if (want?.place && want.item === p.item && sameAt(want.place, p.at) && uid !== carry?.uid) continue;
      cabin.group.remove(p.holder);
      p.part.dispose();
      placedObjs.delete(uid);
    }
    for (const [uid, own] of Object.entries(save.owned)) {
      if (!own.place || placedObjs.has(uid) || uid === carry?.uid) continue;
      const built = itemModel(own.item, 0.42);
      if (!built) continue;
      built.holder.position.set(own.place.x, own.place.y, own.place.z);
      built.holder.rotation.y = own.place.r;
      built.holder.traverse((obj) => { obj.userData.kgwOwned = uid; });
      cabin.group.add(built.holder);
      placedObjs.set(uid, { holder: built.holder, part: built.part, item: own.item, at: own.place });
    }
    cabin.setChestGlow(Math.min(1, Object.values(save.owned).filter((x) => !x.place).length / 12));
  };
  const sameAt = (a: KgwPlace, b: KgwPlace): boolean => a.x === b.x && a.y === b.y && a.z === b.z && a.r === b.r && a.s === b.s;

  // ---- placing
  let carry: { uid: string; item: string; holder: THREE.Group; part: KgwPart; r: number; ok: boolean; at: KgwPlace | null } | null = null;
  const ringMat = keepM(new THREE.MeshBasicMaterial({ color: "#7dffb0", transparent: true, opacity: 0.85, toneMapped: false, depthWrite: false }));
  const ring = new THREE.Mesh(keepG(new THREE.RingGeometry(0.2, 0.26, 32).rotateX(-Math.PI / 2)), ringMat);
  ring.visible = false;
  ring.renderOrder = 4;
  scene.add(ring);
  function cancelPlaceNow(): void {
    if (!carry) return;
    scene.remove(carry.holder);
    carry.part.dispose();
    carry = null;
    ring.visible = false;
    syncPlaced();
  }

  // ---- picking
  const ray = new THREE.Raycaster();
  const ndc = new THREE.Vector2();
  const setNdc = (e: PointerEvent): void => {
    const r = canvas.getBoundingClientRect();
    ndc.set(((e.clientX - r.left) / r.width) * 2 - 1, -((e.clientY - r.top) / r.height) * 2 + 1);
    ray.setFromCamera(ndc, camera);
  };
  const pickLeaf = (): string | null => {
    if (!pickMesh) return null;
    const hit = ray.intersectObject(pickMesh, false)[0];
    return hit && hit.instanceId !== undefined ? leafIds[hit.instanceId] ?? null : null;
  };
  const pickEgg = (): string | null => {
    for (const hit of ray.intersectObjects([...revealed.values()].map((r) => r.group), true)) if (typeof hit.object.userData.kgwEgg === "string") return hit.object.userData.kgwEgg;
    return null;
  };
  const pickSurface = (): { point: THREE.Vector3; kind: KgwSurfaceKind } | null => {
    // the front sills hide with the front wall in the Cabin's cutaway, so nothing may be set on them
    const hit = ray.intersectObjects(cabin.surfaces.filter((s) => !s.userData.kgwCutaway), false)[0];
    if (!hit) return null;
    return { point: cabin.group.worldToLocal(hit.point.clone()), kind: hit.object.userData.kgwSurface as KgwSurfaceKind };
  };

  let down: { x: number; y: number } | null = null;
  const onDown = (e: PointerEvent): void => { down = { x: e.clientX, y: e.clientY }; };
  const onUp = (e: PointerEvent): void => {
    const d = down; down = null;
    if (!d || Math.hypot(e.clientX - d.x, e.clientY - d.y) > 5 || e.button !== 0) return; // a drag turned the camera
    if (carry) {
      // resolve the spot under this very click (the hover pass runs per frame and may not have seen it yet)
      hoverAt = { x: e.clientX, y: e.clientY, dirty: true };
      updateHover();
      if (carry.ok && carry.at) { const at = carry.at, uid = carry.uid; cancelPlaceNow(); ev.onPlaced(uid, at); }
      return;
    }
    setNdc(e);
    if (mode === "grove") {
      const egg = pickEgg();
      if (egg) { ev.onEgg(egg); return; }
      const leaf = pickLeaf();
      ev.onLeaf(leaf);
      return;
    }
    const hits = ray.intersectObject(cabin.group, true);
    for (const h of hits) {
      if (h.object.userData.kgwChest) { ev.onChest(); return; }
      if (typeof h.object.userData.kgwOwned === "string") { ev.onItem(h.object.userData.kgwOwned); return; }
    }
    const s = pickSurface();
    if (s && s.kind === "floor") { av.tx = s.point.x; av.tz = s.point.z; av.walking = true; }
  };
  let hoverAt = { x: 0, y: 0, dirty: false };
  const onMove = (e: PointerEvent): void => { hoverAt = { x: e.clientX, y: e.clientY, dirty: true }; };
  const onLeave = (): void => { if (hovered) { hovered = null; highlight(selected); } ev.onHover(null, 0, 0); };
  canvas.addEventListener("pointerdown", onDown);
  canvas.addEventListener("pointerup", onUp);
  canvas.addEventListener("pointermove", onMove);
  canvas.addEventListener("pointerleave", onLeave);
  controls.addEventListener("start", () => { fly.on = false; controls.enabled = true; });

  const updateHover = (): void => {
    if (!hoverAt.dirty) return;
    hoverAt.dirty = false;
    const r = canvas.getBoundingClientRect();
    ndc.set(((hoverAt.x - r.left) / r.width) * 2 - 1, -((hoverAt.y - r.top) / r.height) * 2 + 1);
    ray.setFromCamera(ndc, camera);
    if (carry) {
      const s = pickSurface();
      if (!s) { carry.ok = false; carry.at = null; ring.visible = false; carry.holder.visible = false; return; }
      const others = [...placedObjs.entries()].filter(([u]) => u !== carry!.uid).map(([, p]) => p.at);
      const at: KgwPlace = { x: s.point.x, y: s.point.y, z: s.point.z, r: carry.r, s: s.kind };
      carry.ok = canPlace(at, others, cabin.colliders);
      carry.at = at;
      carry.holder.visible = true;
      carry.holder.position.copy(cabin.group.localToWorld(s.point.clone()));
      carry.holder.rotation.y = carry.r;
      ring.visible = true;
      ring.position.copy(carry.holder.position).y += 0.01;
      ringMat.color.set(carry.ok ? "#7dffb0" : "#ff6b6b");
      canvas.style.cursor = carry.ok ? "copy" : "not-allowed";
      return;
    }
    if (mode !== "grove") {
      const hits = ray.intersectObject(cabin.group, true);
      const over = hits.find((h) => h.object.userData.kgwChest || typeof h.object.userData.kgwOwned === "string");
      canvas.style.cursor = over ? "pointer" : "default";
      return;
    }
    const egg = pickEgg();
    const leaf = egg ? null : pickLeaf();
    canvas.style.cursor = egg || leaf ? "pointer" : "grab";
    if (leaf !== hovered) { hovered = leaf; highlight(selected); }
    ev.onHover(leaf, hoverAt.x, hoverAt.y);
  };

  // ---- post
  let composer: EffectComposer | null = null;
  let bloom: UnrealBloomPass | null = null;
  if (o.bloom) {
    composer = new EffectComposer(renderer);
    composer.addPass(new RenderPass(scene, camera));
    bloom = new UnrealBloomPass(new THREE.Vector2(256, 256), 0.6, 0.5, 0.86);
    composer.addPass(bloom);
    composer.addPass(new OutputPass());
  }

  // ---- size
  const resize = (): void => {
    const w = Math.max(1, host.clientWidth), h = Math.max(1, host.clientHeight);
    renderer.setSize(w, h, false);
    canvas.style.width = "100%";
    canvas.style.height = "100%";
    camera.aspect = w / h;
    camera.updateProjectionMatrix();
    composer?.setSize(w, h);
    const scale = h * renderer.getPixelRatio() * 0.55;
    fireflies.mat.uniforms.scale!.value = scale;
    for (const m of groveMats) if (m instanceof THREE.ShaderMaterial && m.uniforms.scale) m.uniforms.scale.value = scale;
  };
  const ro = new ResizeObserver(() => resize());
  ro.observe(host);
  resize();

  // ---- the loop
  let raf = 0, last = performance.now(), acc = 0, frames = 0, lost = false;
  const frameMs = 1000 / o.fps;
  const t0 = performance.now();
  const tmpV = new THREE.Vector3();
  const flyEase = (t: number): number => (t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2);
  let walkFx = 0, walkFz = 0;
  const camFwd = new THREE.Vector3(), camRight = new THREE.Vector3();

  function stepAvatar(dt: number): void {
    if (!avatar) return;
    let moving = false;
    if (mode === "cabin" && !carry && (walkFx || walkFz)) {
      camera.getWorldDirection(camFwd).setY(0).normalize();
      camRight.set(-camFwd.z, 0, camFwd.x);
      const dx = camFwd.x * walkFx + camRight.x * walkFz, dz = camFwd.z * walkFx + camRight.z * walkFz;
      const len = Math.hypot(dx, dz) || 1;
      av.tx = av.x + (dx / len) * 0.5; av.tz = av.z + (dz / len) * 0.5; av.walking = true;
    }
    if (av.walking) {
      const s = stepToward(av.x, av.z, av.tx, av.tz, 1.6, dt);
      const [x, z] = mode === "cabin" ? resolveBody(s.x, s.z, BODY_R, cabin.bounds, cabin.colliders) : [s.x, s.z];
      moving = Math.hypot(x - av.x, z - av.z) > 1e-4;
      av.x = x; av.z = z;
      if (s.heading !== null && moving) av.yaw = turn(av.yaw, s.heading, dt * 8);
      if (s.arrived || !moving) av.walking = false;
    }
    if (moving !== av.moving) {
      av.moving = moving;
      avatar.setState(moving ? "working" : "idle");
      avatar.setActivity((moving ? "dash" : "scan") as MiniActivity);
      avatar.setIntensity(moving ? 0.7 : 0.25);
    }
    placeAvatar();
  }
  const turn = (from: number, to: number, k: number): number => {
    let d = ((to - from + Math.PI) % TAU + TAU) % TAU - Math.PI;
    d = Math.max(-k, Math.min(k, d));
    return from + d;
  };

  function frame(now: number): void {
    raf = requestAnimationFrame(frame);
    if (lost || document.hidden) { last = now; return; }
    acc += now - last;
    const dtMs = now - last;
    last = now;
    if (acc < frameMs - 1) return;
    acc = 0;
    const dt = Math.min(0.1, dtMs / 1000);
    const t = (now - t0) / 1000;
    const anim = motion ? t : 0;
    if (fly.on) {
      fly.t = Math.min(1, fly.t + dt / fly.dur);
      const k = flyEase(fly.t);
      camera.position.lerpVectors(fly.p0, fly.p1, k);
      controls.target.lerpVectors(fly.t0, fly.t1, k);
      if (fly.t >= 1) { fly.on = false; controls.enabled = true; }
    }
    stepAvatar(dt);
    if (mode === "cabin" && avatar && !fly.on) {
      // the camera keeps the avatar in view without taking the user's angle away
      tmpV.set(av.x, cabin.floorY + 0.7, av.z);
      const dx = tmpV.x - controls.target.x, dz = tmpV.z - controls.target.z;
      controls.target.x += dx * Math.min(1, dt * 4);
      controls.target.z += dz * Math.min(1, dt * 4);
      camera.position.x += dx * Math.min(1, dt * 4);
      camera.position.z += dz * Math.min(1, dt * 4);
    }
    controls.update();
    // a pan never takes the camera under the ground or off the edge of the world
    if (controls.target.y < 0.3) controls.target.y = 0.3;
    const reach = Math.hypot(controls.target.x, controls.target.z);
    if (reach > 80) { controls.target.x *= 80 / reach; controls.target.z *= 80 / reach; }
    if (camera.position.y < 0.9) camera.position.y = 0.9;
    updateHover();
    for (const m of veinMats) m.uniforms.time!.value = anim;
    if (leafMat) leafMat.uniforms.time!.value = anim;
    if (halos) (halos.material as THREE.ShaderMaterial).uniforms.time!.value = anim;
    if (hints) (hints.material as THREE.ShaderMaterial).uniforms.time!.value = t;
    fireflies.mat.uniforms.time!.value = anim;
    if (waterTime) waterTime.value = anim;
    for (const r of revealed.values()) {
      r.group.position.set(r.base.x, r.base.y + Math.sin(t * 1.4 + r.spin) * 0.12, r.base.z);
      r.group.rotation.y = r.spin + anim * 0.5;
      r.part.update(t, dt, motion);
    }
    for (const p of placedObjs.values()) p.part.update(t, dt, motion);
    if (carry) carry.part.update(t, dt, motion);
    cabin.update(t, dt, motion);
    gators?.update(t, dt, motion);
    avatar?.update(t, dt, motion);
    flight?.(dt);
    if (composer) composer.render(dt); else renderer.render(scene, camera);
    frames++;
    if (frames === 2) { canvas.style.opacity = "1"; ev.onFirstFrame(); }
  }
  raf = requestAnimationFrame(frame);

  // ---- a treasure flying home
  let flight: ((dt: number) => void) | null = null;

  const onLost = (e: Event): void => { e.preventDefault(); lost = true; ev.onLost(); };
  canvas.addEventListener("webglcontextlost", onLost);

  // ---- thumbnails: the item drawn in a small studio into a render target, read back as a PNG
  const thumbs = new Map<string, string | null>();
  let studio: { scene: THREE.Scene; cam: THREE.PerspectiveCamera; rt: THREE.WebGLRenderTarget } | null = null;
  function thumbnail(item: string): string | null {
    if (thumbs.has(item)) return thumbs.get(item)!;
    if (lost) return null;
    const S = 128;
    if (!studio) {
      const s = new THREE.Scene();
      s.add(new THREE.HemisphereLight("#fff6e8", "#2a2236", 2.2));
      const d = new THREE.DirectionalLight("#ffffff", 1.6);
      d.position.set(2, 3, 4);
      s.add(d);
      const cam = new THREE.PerspectiveCamera(30, 1, 0.05, 20);
      studio = { scene: s, cam, rt: new THREE.WebGLRenderTarget(S, S, { samples: 4 }) };
    }
    const built = itemModel(item, 1);
    if (!built) { thumbs.set(item, null); return null; }
    built.holder.rotation.y = -0.5;
    studio.scene.add(built.holder);
    built.part.update(1, 0, false);
    studio.cam.position.set(0, 1.0, 2.6);
    studio.cam.lookAt(0, 0.42, 0);
    const prevTarget = renderer.getRenderTarget();
    renderer.setRenderTarget(studio.rt);
    renderer.setClearColor(0x000000, 0);
    renderer.clear();
    renderer.render(studio.scene, studio.cam);
    const px = new Uint8Array(S * S * 4);
    renderer.readRenderTargetPixels(studio.rt, 0, 0, S, S, px);
    renderer.setRenderTarget(prevTarget);
    renderer.setClearColor(0x000000, 1);
    studio.scene.remove(built.holder);
    built.part.dispose();
    const cv = document.createElement("canvas");
    cv.width = S; cv.height = S;
    const ctx = cv.getContext("2d");
    if (!ctx) { thumbs.set(item, null); return null; }
    const img = ctx.createImageData(S, S);
    // the target holds linear color, bottom row first: flip and encode to sRGB
    const enc = (v: number): number => Math.round(255 * Math.pow(Math.min(1, v / 255), 1 / 2.2));
    for (let y = 0; y < S; y++) for (let x = 0; x < S; x++) {
      const si = ((S - 1 - y) * S + x) * 4, di = (y * S + x) * 4;
      img.data[di] = enc(px[si]!); img.data[di + 1] = enc(px[si + 1]!); img.data[di + 2] = enc(px[si + 2]!); img.data[di + 3] = px[si + 3]!;
    }
    ctx.putImageData(img, 0, 0);
    const url = cv.toDataURL("image/png");
    thumbs.set(item, url);
    return url;
  }

  const project = (p: THREE.Vector3): { x: number; y: number; on: boolean } => {
    const r = canvas.getBoundingClientRect();
    tmpV.copy(p).project(camera);
    return { x: r.left + ((tmpV.x + 1) / 2) * r.width, y: r.top + ((1 - tmpV.y) / 2) * r.height, on: tmpV.z < 1 && Math.abs(tmpV.x) < 1 && Math.abs(tmpV.y) < 1 };
  };

  const handle: KgwSceneHandle = {
    setWorld(f, list) {
      forest = f;
      eggs = [...list];
      buildGrove(f);
    },
    setSave(next) {
      const prev = save;
      save = next;
      if (prev.style !== next.style) {
        scene.remove(cabin.group);
        for (const p of placedObjs.values()) p.part.dispose();
        placedObjs.clear();
        cabin.dispose();
        cabin = buildCabin(kit, { style: next.style, tier: init.tier });
        scene.add(cabin.group);
        cabin.setCutaway(mode === "cabin");
        placeAvatar();
      }
      if (prev.gators !== next.gators) syncGators();
      fireflies.pts.visible = next.fireflies;
      if (hints) hints.visible = next.hints;
      if (prev.flow !== next.flow) for (const m of veinMats) m.uniforms.speed!.value = FLOW_SPEED[next.flow];
      if (prev.style !== next.style && forest) buildGrove(forest);
      else if (prev.hue !== next.hue || prev.byKind !== next.byKind) recolor();
      for (const id of [...revealed.keys()]) if (Object.prototype.hasOwnProperty.call(next.owned, id)) dropRevealed(id);
      if (Object.keys(prev.owned).length !== Object.keys(next.owned).length) buildHints();
      syncPlaced();
    },
    setAvatar(fig) {
      if (avatar) { scene.remove(avatar.group); avatar.dispose(); }
      avatar = fig;
      if (!fig) return;
      scene.add(fig.group);
      fig.setState("idle");
      fig.setActivity("scan" as MiniActivity);
      fig.setIntensity(0.25);
      av.moving = false;
      placeAvatar();
    },
    setMode: setModeNow,
    mode: () => mode,
    focusLeaf(id) {
      if (mode !== "grove") return;
      if (!id) { selected = null; highlight(null); flyTo(HOME_POS, HOME_TARGET); return; }
      focusLeafNow(id, true);
    },
    collectEgg(id, done) {
      const r = revealed.get(id);
      if (!r) { done(); return; }
      revealed.delete(id);
      const from = r.group.position.clone();
      const to = new THREE.Vector3(0, cabin.floorY + 4.5, 0);
      const mid = from.clone().lerp(to, 0.5).add(new THREE.Vector3(0, 6, 0));
      const curve = new THREE.QuadraticBezierCurve3(from, mid, to);
      let u = 0;
      const dur = motion ? 1.6 : 0.01;
      flight = (dt) => {
        u = Math.min(1, u + dt / dur);
        curve.getPoint(flyEase(u), r.group.position);
        r.group.scale.setScalar(1 - u * 0.8);
        r.group.rotation.y += dt * 6;
        if (u >= 1) {
          flight = null;
          grove.remove(r.group);
          r.part.dispose();
          done();
        }
      };
    },
    beginPlace(uid, item) {
      cancelPlaceNow();
      const p = placedObjs.get(uid);
      const r = p?.at.r ?? 0;
      const built = itemModel(item, 0.42);
      if (!built) return;
      if (p) { cabin.group.remove(p.holder); p.part.dispose(); placedObjs.delete(uid); }
      carry = { uid, item, holder: built.holder, part: built.part, r, ok: false, at: null };
      built.holder.visible = false;
      scene.add(built.holder);
      if (mode !== "cabin") setModeNow("cabin");
      cabin.setChestOpen(false);
    },
    cancelPlace: cancelPlaceNow,
    placing: () => carry?.uid ?? null,
    turnPlace(dir) {
      if (!carry) return;
      carry.r = (carry.r + dir * (Math.PI / 8) + TAU) % TAU;
      hoverAt.dirty = true;
      if (carry.at) carry.at = { ...carry.at, r: carry.r };
    },
    setWalk(fx, fz) { walkFx = fx; walkFz = fz; },
    setChestOpen(open) { cabin.setChestOpen(open); },
    thumbnail,
    probe() {
      const r = canvas.getBoundingClientRect();
      const inView = (p: { x: number; y: number; on: boolean }): boolean => p.on && p.x >= r.left && p.x <= r.right && p.y >= r.top && p.y <= r.bottom;
      const leaves = forest ? leafIds.map((id) => { const p = project(v3(forest!.leaves.get(id)!.pos)); return { id, x: p.x, y: p.y, on: inView(p) }; }) : [];
      const chestP = new THREE.Vector3();
      cabin.chest.getWorldPosition(chestP);
      chestP.y += 0.3;
      const cp = project(chestP);
      // the clear floor point nearest the room's center, on a 0.4 grid
      const taken = [...placedObjs.values()].map((p) => p.at);
      let spot: { x: number; y: number; on: boolean } | null = null, best = Infinity;
      for (let x = cabin.bounds.minX + 0.4; x < cabin.bounds.maxX; x += 0.4) for (let z = cabin.bounds.minZ + 0.4; z < cabin.bounds.maxZ; z += 0.4) {
        if (!canPlace({ x, y: cabin.floorY, z, s: "floor" }, taken, cabin.colliders, 0.6) || Math.hypot(x - av.x, z - av.z) < 0.8) continue;
        const d = Math.hypot(x, z);
        if (d < best) { best = d; spot = project(cabin.group.localToWorld(new THREE.Vector3(x, cabin.floorY, z))); }
      }
      return {
        mode, frames, hovered, selected,
        leaves,
        floorSpot: spot && { ...spot, on: inView(spot) },
        eggs: eggs.map((e) => {
          const rv = revealed.get(e.id);
          const p = project(rv ? rv.group.position : v3(e.pos));
          return { id: e.id, revealed: !!rv, x: p.x, y: p.y, on: inView(p) };
        }),
        chest: { x: cp.x, y: cp.y, on: inView(cp) },
        avatar: avatar ? { x: av.x, z: av.z, moving: av.moving } : null,
        placed: [...placedObjs.entries()].map(([uid, p]) => ({ uid, x: p.at.x, y: p.at.y, z: p.at.z })),
        quality: { tier: init.tier, reflector: o.reflector > 0, bloom: !!composer, pixelRatio: renderer.getPixelRatio() },
      };
    },
    resize,
    destroy() {
      cancelAnimationFrame(raf);
      ro.disconnect();
      canvas.removeEventListener("pointerdown", onDown);
      canvas.removeEventListener("pointerup", onUp);
      canvas.removeEventListener("pointermove", onMove);
      canvas.removeEventListener("pointerleave", onLeave);
      canvas.removeEventListener("webglcontextlost", onLost);
      controls.dispose();
      cancelPlaceNow();
      clearGrove();
      for (const p of placedObjs.values()) p.part.dispose();
      placedObjs.clear();
      if (avatar) { avatar.dispose(); avatar = null; }
      cabin.dispose();
      gators?.dispose();
      if (water instanceof Reflector) water.dispose();
      for (const g of geos) g.dispose();
      for (const m of mats) m.dispose();
      for (const t of texs) t.dispose();
      for (const obj of [decor]) obj.traverse((x) => { if (x instanceof THREE.InstancedMesh) x.dispose(); });
      if (studio) studio.rt.dispose();
      bloom?.dispose();
      composer?.dispose();
      renderer.dispose();
      renderer.forceContextLoss();
      canvas.remove();
    },
  };
  syncPlaced();
  avatarHome();
  return handle;
}
