// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_fishing_gfx.ts - P-WORLDS.KG7 (ADR-0713): fishing's three.js half. The rod (a thin dark blank
// from the hands to the tip, its tip dipping with the tension), the line (a sagging curve from the tip to the bobber,
// drawn as a crossed ribbon so it reads from any side, lying on the water where it sags below it), a night bobber (red
// over white, a glowing green-yellow tip that catches the bloom), ripples (one instanced additive ring shader), splashes
// (one Points pool of droplets falling back under gravity), the fish's ripple trail toward the rod while it is reeled,
// the catch lifted out of the water on the line, and the predators: the alligator's low snout, eye bumps with glints,
// scutes and tail; the river otter's sleek brown head; the shark's dorsal fin and tail tip; each pushing a V wake.
//
// Every shape is built once (the predator on first use); a frame only moves things and rewrites the line's few dozen
// vertices. With `motion` false nothing animates: the bobber rests, a cast lands at once, no ripples or droplets spawn,
// a predator stands at its spot and a leaving or striking one is gone. The minimal tier keeps fewer ripples, fewer
// droplets and coarser meshes.
//
// P-WORLDS.KG10 (ADR-0715): the tackle and the detailed fish. `setTackle` swaps the plain blank for the crafted rod
// (`rodGeometry`, drawn at its own length from the hands along the hands-to-tip direction, reel side down, stretched
// to the dipping tip so the line still leaves the bent tip) and hangs the equipped lure (`lureGeometry`) 0.25 m under
// the bobber while the line is out, or on a short taut line under the tip when it is in. Geometry is cached per build
// JSON; a changed build disposes the old one. The catch is the species' own mesh (`fishGeometry`, cached per species,
// vertex colors), scaled by `fishLengthM` but at most 0.9 m on the line, head up, hung on a short line under the tip
// and flopping in bursts (tail beats about the head, a curl and a twist), bigger fish harder. A monster is not lifted:
// it surfaces broadside beside the dock for LIFT_T + 2 s at its full length (at most 4 m), rising and rolling with a
// big splash, and sinks again (the Loch Ness Monster raises its neck). While a hooked fish is within 35% of the way
// in, its darkened mesh swims just under the surface toward the rod with a slow tail sway. With `motion` false the
// catch hangs still, a monster rests surfaced, and the lure hangs straight.
//
// P-WORLDS.KG16 (ADR-0721): Advanced fishing. `setAdvanced` (every frame from the HUD) gives the hot spots to mark
// (null in Easy), the aim while the cast is charging and the hooked fish's side run. Each hot spot is two faint
// ripple rings widening to its reach (HOT_R) and a small gold marker bobbing over it; while charging, a dotted arc
// shows the cast's flight to where it would land (gold when that is on a hot spot) with a ring on the water; the side
// run swings the hooked fish off the line's axis and bends the line toward it. `target` takes the aim too.

import * as THREE from "three";
import { mergeGeometries } from "three/examples/jsm/utils/BufferGeometryUtils.js";
import { fishGeometry, fishLengthM } from "./kgw_fish_meshes.ts";
import { AIM_RAD, HOT_R, hotSpotAt, speciesById, type FishStyle, type HotSpot, type PredatorKind } from "./kgw_fishing_model.ts";
import type { LureBuild, RodBuild } from "./kgw_tackle.ts";
import { lureGeometry, rodGeometry } from "./kgw_tackle_meshes.ts";
import type { PerfTier } from "./perf_tier.ts";

export type FishingBobber = "idle" | "nibble" | "bite" | "hooked";
export type FishingPredatorPhase = "approach" | "strike" | "leave";

export interface KgwFishingGfxOptions {
  tier: PerfTier;
  style: FishStyle;
  /** The water's surface height (world y); the scene's lake sits at -0.06. */
  water?: number;
}

export interface KgwFishingGfx {
  readonly group: THREE.Group;
  /** The rod tip (world), each frame while fishing; `butt` (the hands) draws the rod and sets the cast's heading
   *  (butt to tip, flattened; +z without it). null hides the rod. */
  setRod(tip: THREE.Vector3 | null, butt?: THREE.Vector3): void;
  /** The water point `distance` m out from under the rod tip along its heading; KG16: `aim` (-1 left .. 1 right)
   *  swings it AIM_RAD either way (kgw_fishing_model.ts hotSpotAt measures the same). */
  target(distance: number, out?: THREE.Vector3, aim?: number): THREE.Vector3;
  /** KG16, every frame while fishing: the hot spots to mark (null: none, as in Easy), the aim while the cast charges
   *  (null: no aim line) and the distance it would reach (m), and the hooked fish's side run (-1..1, 0 in Easy). */
  setAdvanced(spots: readonly HotSpot[] | null, aim: number | null, aimDist: number, run: number): void;
  /** Throw the bobber from the tip to `to` (on the water), landing after `ms` with a plop ripple. */
  cast(to: THREE.Vector3, ms: number): void;
  bobber(state: FishingBobber): void;
  /** The hooked fish: 1 out where the bobber landed, 0 at the rod; `tension` 0..1 straightens the line. With
   *  `speciesId` its mesh shows just under the surface once it is within 35% of the way in. */
  fish(distance01: number, tension?: number, speciesId?: string): void;
  splash(at: THREE.Vector3, size?: number): void;
  /** A predator: call "approach" every frame with the fish's spot (it swims in from open water and stops short of
   *  it), then "strike" (it lunges and takes the fish) or "leave" (it turns away and sinks out of sight). */
  predator(kind: PredatorKind, phase: FishingPredatorPhase, at: THREE.Vector3): void;
  /** The catch (species mesh, `lb` sets its length) comes up out of the water and flops under the rod tip for a few
   *  seconds; `color` tints its glow, `size01` (0..1 within its species) livens the flop. A monster surfaces
   *  beside the dock instead. */
  lift(speciesId: string, color: number, size01: number, lb: number): void;
  /** The rod's look (`null`: the plain blank) and the lure at the line end (`null`: none shown). */
  setTackle(rod: RodBuild | null, lure: LureBuild | null): void;
  /** Where the bobber (or the hooked fish) is now; read only. */
  bobberAt(): THREE.Vector3;
  /** Take the cast in (no line, no bobber). `all` also drops the predator, the lifted fish and every ripple. */
  reset(all?: boolean): void;
  update(t: number, dt: number, motion: boolean): void;
  dispose(): void;
}

const UP = new THREE.Vector3(0, 1, 0);
const LINE_SEG = 24;
const LINE_W = 0.012;
const RIPPLE_TINT = new THREE.Color(0.5, 0.68, 0.86);
const DROP_COLOR = new THREE.Color(0.78, 0.9, 1.05);
const GLINT = new THREE.Color(0.92, 1.0, 0.5);
const WAKE = new THREE.Color(0.75, 0.88, 1.0);
const SPEED: Readonly<Record<PredatorKind, number>> = { alligator: 1.5, otter: 2.1, shark: 2.4 };
/** How far short of the fish a predator waits (m). */
const STOP_SHORT = 1.3;
const LIFT_T = 3.2;
/** A monster's time beside the dock (s). */
const MONSTER_T = LIFT_T + 2;
/** The longest catch shown on the line and the longest monster (m). */
const LIFT_MAX_M = 0.9;
const MONSTER_MAX_M = 4;
/** How far under the bobber the lure hangs, and under the rod tip when the line is in (m). */
const LURE_DROP = 0.25;
const LURE_DANGLE = 0.35;
/** The hooked fish shows under the surface inside this fraction of the way in. */
const SWIM_NEAR = 0.35;
/** How deep a surfaced monster's middle rides, as a fraction of its length (the rest of the back shows). */
const MONSTER_RIDE: Readonly<Record<string, number>> = { "king-gator": 0.02, "goliath-grouper": 0.07, "tiger-shark": 0.05, "loch-ness": 0.06 };
/** KG16: the hot spots' ring tint, the most marked, rings per spot; the aim arc's dots and colors; how far (m) a full
 *  side run swings the hooked fish and how much it bends the line. */
const HOT_TINT = new THREE.Color(0.5, 0.82, 0.66);
const HOT_MAX = 4;
const HOT_RINGS = 2;
const MARK_COLOR = new THREE.Color(1.6, 1.25, 0.45);
const AIM_DOTS = 16;
const AIM_COLOR = new THREE.Color(0.55, 0.75, 1.0);
const AIM_HOT = new THREE.Color(1.3, 1.0, 0.35);
const SIDE_SWING = 1.2;
const SIDE_BEND = 0.2;

const RIPPLE_VS = /* glsl */`
varying vec2 vUv; varying float vK;
void main() {
  vUv = uv * 2.0 - 1.0;
#ifdef USE_INSTANCING_COLOR
  vK = instanceColor.r;
#else
  vK = 1.0;
#endif
#ifdef USE_INSTANCING
  gl_Position = projectionMatrix * modelViewMatrix * instanceMatrix * vec4(position, 1.0);
#else
  gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0);
#endif
}`;
/** A soft ring with a fainter inner ring; brightness from the instance color, additive (black is invisible). */
const RIPPLE_FS = /* glsl */`
uniform vec3 tint;
varying vec2 vUv; varying float vK;
void main() {
  float r = length(vUv);
  if (r > 1.0 || vK < 0.003) discard;
  float k = smoothstep(0.14, 0.0, abs(r - 0.84)) + 0.4 * smoothstep(0.1, 0.0, abs(r - 0.58));
  gl_FragColor = vec4(tint * k * vK, 1.0);
}`;

const DROP_VS = /* glsl */`
attribute float aSize; attribute vec3 aColor;
uniform float scale;
varying vec3 vColor;
void main() {
  vec4 mv = modelViewMatrix * vec4(position, 1.0);
  vColor = aColor;
  gl_PointSize = aSize * scale / max(0.5, -mv.z);
  gl_Position = projectionMatrix * mv;
}`;
const DROP_FS = /* glsl */`
varying vec3 vColor;
void main() {
  float r = length(gl_PointCoord - 0.5) * 2.0;
  float a = pow(max(0.0, 1.0 - r), 1.6);
  if (a < 0.01) discard;
  gl_FragColor = vec4(vColor * a, 1.0);
}`;

/** A small seeded 0..1 stream for the effects (mulberry32). */
function stream(seed: number): () => number {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

const ease = (x: number): number => (x <= 0 ? 0 : x >= 1 ? 1 : x * x * (3 - 2 * x));
const clamp01 = (x: number): number => (x > 0 ? (x < 1 ? x : 1) : 0);

/** A typical weight for a species (the geometric middle of its range), for a hooked fish not yet weighed. */
function typicalLb(id: string): number {
  const f = speciesById(id);
  return f ? Math.sqrt(Math.max(0.05, f.min) * Math.max(0.05, f.max)) : 2;
}

/** The fish's length in meters at `lb`, capped; a bad value falls back to a small fish. */
function lengthOf(id: string, lb: number, cap: number): number {
  const m = fishLengthM(id, Number.isFinite(lb) && lb > 0 ? lb : typicalLb(id));
  return Math.min(cap, Number.isFinite(m) && m > 0.05 ? m : 0.35);
}

/** A part for a merged predator: position, normal and one vertex color, never indexed, no uvs. */
function part(g: THREE.BufferGeometry, color: number): THREE.BufferGeometry {
  const flat = g.index ? g.toNonIndexed() : g;
  if (flat !== g) g.dispose();
  flat.deleteAttribute("uv");
  const c = new THREE.Color(color);
  const n = flat.getAttribute("position").count;
  const a = new Float32Array(n * 3);
  for (let i = 0; i < n; i++) { a[i * 3] = c.r; a[i * 3 + 1] = c.g; a[i * 3 + 2] = c.b; }
  flat.setAttribute("color", new THREE.BufferAttribute(a, 3));
  return flat;
}

/** The V wake: two thin strips flaring back from the apex, brightest mid-arm (as kgw_gators.ts draws it). */
function chevron(seg: number): THREE.BufferGeometry {
  const pos: number[] = [], col: number[] = [], idx: number[] = [];
  const w = 0.02;
  for (const s of [-1, 1]) {
    const base = pos.length / 3;
    for (let i = 0; i <= seg; i++) {
      const t = i / seg;
      const a = 0.4 + 0.14 * t;
      const cx = s * Math.sin(a) * t, cz = -Math.cos(a) * t;
      const px = Math.cos(a), pz = s * Math.sin(a);
      pos.push(cx - px * w, 0, cz - pz * w, cx + px * w, 0, cz + pz * w);
      const k = Math.pow(Math.sin(Math.PI * t), 0.8);
      col.push(k, k, k, k, k, k);
      if (i < seg) {
        const v = base + i * 2;
        idx.push(v, v + 1, v + 2, v + 1, v + 3, v + 2);
      }
    }
  }
  const g = new THREE.BufferGeometry();
  g.setAttribute("position", new THREE.Float32BufferAttribute(pos, 3));
  g.setAttribute("color", new THREE.Float32BufferAttribute(col, 3));
  g.setIndex(idx);
  return g;
}

interface Ripple { x: number; z: number; age: number; life: number; r0: number; r1: number; k: number }
interface Drop { x: number; y: number; z: number; vx: number; vy: number; vz: number; age: number; life: number; size: number }

interface PredatorLook {
  kind: PredatorKind;
  group: THREE.Group;
  /** The parts that pitch (the head end); the group carries the yaw. */
  body: THREE.Group;
  wake: THREE.Mesh<THREE.BufferGeometry, THREE.MeshBasicMaterial>;
  geos: THREE.BufferGeometry[];
  mats: THREE.Material[];
}

interface PredatorRun {
  look: PredatorLook;
  phase: FishingPredatorPhase;
  t: number;
  pos: THREE.Vector3;
  from: THREE.Vector3;
  target: THREE.Vector3;
  yaw: number;
  y: number;
  pitch: number;
  speed: number;
  splashed: boolean;
  rippleT: number;
}

export function createFishingGfx(scene: THREE.Scene, o: KgwFishingGfxOptions): KgwFishingGfx {
  const low = o.tier === "minimal";
  const fine = o.tier === "ultra" || o.tier === "cinematic";
  const water = o.water ?? -0.06;
  const ws = low ? 10 : fine ? 20 : 14, hs = low ? 7 : fine ? 14 : 10;
  const rnd = stream(0x5f15);

  const group = new THREE.Group();
  group.name = "kgw-fishing";
  scene.add(group);
  const geos: THREE.BufferGeometry[] = [];
  const mats: THREE.Material[] = [];
  const keepG = <G extends THREE.BufferGeometry>(g: G): G => { geos.push(g); return g; };
  const keepM = <M extends THREE.Material>(m: M): M => { mats.push(m); return m; };

  // ---- the rod: a tapered blank (unit length along +y, scaled to the butt-to-tip span) and a small reel
  const rodGroup = new THREE.Group();
  rodGroup.visible = false;
  const rodMat = keepM(new THREE.MeshLambertMaterial({ color: 0x2b2119, emissive: 0x0c0806 }));
  const rod = new THREE.Mesh(keepG(new THREE.CylinderGeometry(0.005, 0.016, 1, low ? 5 : 8, 1).translate(0, 0.5, 0)), rodMat);
  const reelMat = keepM(new THREE.MeshLambertMaterial({ color: 0x8c96a0, emissive: 0x101418 }));
  const reel = new THREE.Mesh(keepG(new THREE.CylinderGeometry(0.035, 0.035, 0.03, low ? 8 : 14).rotateZ(Math.PI / 2)), reelMat);
  // KG10: the crafted rod (its own blank, handle, reel, guides and wraps) replaces both when `setTackle` gives one
  const emptyGeo = keepG(new THREE.BufferGeometry());
  const craftedMat = keepM(new THREE.MeshLambertMaterial({ vertexColors: true, emissive: 0x060403 }));
  const crafted = new THREE.Mesh<THREE.BufferGeometry, THREE.MeshLambertMaterial>(emptyGeo, craftedMat);
  crafted.visible = false;
  rodGroup.add(rod, reel, crafted);
  group.add(rodGroup);
  let rodKey = "", rodGeo: THREE.BufferGeometry | null = null, rodLen = 2;

  // ---- KG10: the lure, hanging from its line eye (vertex colors; the finish sets the glow)
  const lureMat = keepM(new THREE.MeshLambertMaterial({ vertexColors: true }));
  const lure = new THREE.Mesh<THREE.BufferGeometry, THREE.MeshLambertMaterial>(emptyGeo, lureMat);
  lure.visible = false;
  group.add(lure);
  let lureKey = "", lureGeo: THREE.BufferGeometry | null = null;

  // ---- the line: two crossed ribbons along a quadratic sag
  const lineVerts = (LINE_SEG + 1) * 4;
  const linePos = new Float32Array(lineVerts * 3);
  const lineIdx: number[] = [];
  for (let strip = 0; strip < 2; strip++) {
    const base = strip * (LINE_SEG + 1) * 2;
    for (let i = 0; i < LINE_SEG; i++) {
      const v = base + i * 2;
      lineIdx.push(v, v + 1, v + 2, v + 1, v + 3, v + 2);
    }
  }
  const lineGeo = keepG(new THREE.BufferGeometry());
  const lineAttr = new THREE.BufferAttribute(linePos, 3).setUsage(THREE.DynamicDrawUsage);
  lineGeo.setAttribute("position", lineAttr);
  lineGeo.setIndex(lineIdx);
  const lineMat = keepM(new THREE.MeshBasicMaterial({ color: 0xd6ecff, transparent: true, opacity: 0.85, side: THREE.DoubleSide, depthWrite: false }));
  const line = new THREE.Mesh(lineGeo, lineMat);
  line.frustumCulled = false;
  line.visible = false;
  line.renderOrder = 3;
  group.add(line);

  // ---- the bobber: red over white, a stick and a glowing tip
  const bob = new THREE.Group();
  bob.visible = false;
  const bobBody = (() => {
    const g = new THREE.SphereGeometry(0.06, low ? 10 : 16, low ? 8 : 12);
    const n = g.getAttribute("position");
    const a = new Float32Array(n.count * 3);
    const red = new THREE.Color(0xd8322a), white = new THREE.Color(0xf2efe6), band = new THREE.Color(0x1c1c1c);
    for (let i = 0; i < n.count; i++) {
      const y = n.getY(i);
      const c = Math.abs(y) < 0.006 ? band : y > 0 ? red : white;
      a[i * 3] = c.r; a[i * 3 + 1] = c.g; a[i * 3 + 2] = c.b;
    }
    g.setAttribute("color", new THREE.BufferAttribute(a, 3));
    return keepG(g);
  })();
  const bobMat = keepM(new THREE.MeshLambertMaterial({ vertexColors: true, emissive: 0x1a0808 }));
  const stick = keepG(new THREE.CylinderGeometry(0.005, 0.007, 0.1, 5).translate(0, 0.1, 0));
  const tipGeo = keepG(new THREE.SphereGeometry(0.017, 8, 6).translate(0, 0.155, 0));
  const tipMat = keepM(new THREE.MeshBasicMaterial({ color: new THREE.Color(0.95, 1.6, 0.45), toneMapped: false }));
  bob.add(new THREE.Mesh(bobBody, bobMat), new THREE.Mesh(stick, bobMat), new THREE.Mesh(tipGeo, tipMat));
  group.add(bob);

  // ---- ripples: one instanced ring shader
  const RIPPLES = low ? 6 : 14;
  const rippleMat = keepM(new THREE.ShaderMaterial({
    vertexShader: RIPPLE_VS, fragmentShader: RIPPLE_FS, transparent: true, depthWrite: false, blending: THREE.AdditiveBlending,
    uniforms: { tint: { value: RIPPLE_TINT.clone() } },
  }));
  const rippleMesh = new THREE.InstancedMesh(keepG(new THREE.PlaneGeometry(2, 2).rotateX(-Math.PI / 2)), rippleMat, RIPPLES);
  rippleMesh.instanceMatrix.setUsage(THREE.DynamicDrawUsage);
  rippleMesh.frustumCulled = false;
  rippleMesh.renderOrder = 2;
  const _m = new THREE.Matrix4();
  const _c = new THREE.Color();
  _m.makeScale(0, 0, 0);
  for (let i = 0; i < RIPPLES; i++) { rippleMesh.setMatrixAt(i, _m); rippleMesh.setColorAt(i, _c.setRGB(0, 0, 0)); }
  group.add(rippleMesh);
  const ripples: Ripple[] = [];
  let rippleNext = 0;
  const ripple = (x: number, z: number, r1: number, life: number, k = 1): void => {
    const r: Ripple = { x, z, age: 0, life, r0: r1 * 0.12, r1, k };
    if (ripples.length < RIPPLES) ripples.push(r); else { ripples[rippleNext] = r; rippleNext = (rippleNext + 1) % RIPPLES; }
  };

  // ---- droplets: one Points pool
  const DROPS = low ? 24 : 72;
  const dropPos = new Float32Array(DROPS * 3), dropSize = new Float32Array(DROPS), dropCol = new Float32Array(DROPS * 3);
  const dropGeo = keepG(new THREE.BufferGeometry());
  const dropPosAttr = new THREE.BufferAttribute(dropPos, 3).setUsage(THREE.DynamicDrawUsage);
  const dropSizeAttr = new THREE.BufferAttribute(dropSize, 1).setUsage(THREE.DynamicDrawUsage);
  const dropColAttr = new THREE.BufferAttribute(dropCol, 3).setUsage(THREE.DynamicDrawUsage);
  dropGeo.setAttribute("position", dropPosAttr);
  dropGeo.setAttribute("aSize", dropSizeAttr);
  dropGeo.setAttribute("aColor", dropColAttr);
  const dropMat = keepM(new THREE.ShaderMaterial({
    vertexShader: DROP_VS, fragmentShader: DROP_FS, transparent: true, depthWrite: false, blending: THREE.AdditiveBlending,
    uniforms: { scale: { value: 600 } },
  }));
  const drops = new THREE.Points(dropGeo, dropMat);
  drops.frustumCulled = false;
  drops.visible = false;
  group.add(drops);
  const dropList: Drop[] = [];

  // ---- KG16: the hot spots (instanced faint rings in the ripple shader, instanced gold markers) and the aim arc
  const hotMat = keepM(new THREE.ShaderMaterial({
    vertexShader: RIPPLE_VS, fragmentShader: RIPPLE_FS, transparent: true, depthWrite: false, blending: THREE.AdditiveBlending,
    uniforms: { tint: { value: HOT_TINT.clone() } },
  }));
  const hotMesh = new THREE.InstancedMesh(keepG(new THREE.PlaneGeometry(2, 2).rotateX(-Math.PI / 2)), hotMat, HOT_MAX * HOT_RINGS);
  hotMesh.instanceMatrix.setUsage(THREE.DynamicDrawUsage);
  hotMesh.frustumCulled = false;
  hotMesh.renderOrder = 2;
  hotMesh.visible = false;
  for (let i = 0; i < HOT_MAX * HOT_RINGS; i++) { hotMesh.setMatrixAt(i, _m); hotMesh.setColorAt(i, _c.setRGB(0, 0, 0)); }
  group.add(hotMesh);
  const markMat = keepM(new THREE.MeshBasicMaterial({ color: MARK_COLOR, toneMapped: false }));
  const markMesh = new THREE.InstancedMesh(keepG(new THREE.OctahedronGeometry(0.07, 0).scale(1, 1.5, 1)), markMat, HOT_MAX);
  markMesh.instanceMatrix.setUsage(THREE.DynamicDrawUsage);
  markMesh.frustumCulled = false;
  markMesh.visible = false;
  group.add(markMesh);
  const dotMat = keepM(new THREE.MeshBasicMaterial({ color: AIM_COLOR, transparent: true, opacity: 0.85, blending: THREE.AdditiveBlending, depthWrite: false, toneMapped: false }));
  const dotMesh = new THREE.InstancedMesh(keepG(new THREE.SphereGeometry(0.03, 6, 4)), dotMat, AIM_DOTS);
  dotMesh.instanceMatrix.setUsage(THREE.DynamicDrawUsage);
  dotMesh.frustumCulled = false;
  dotMesh.visible = false;
  group.add(dotMesh);
  const aimRingMat = keepM(new THREE.MeshBasicMaterial({
    color: AIM_COLOR, transparent: true, opacity: 0.8, blending: THREE.AdditiveBlending, depthWrite: false, side: THREE.DoubleSide, toneMapped: false,
  }));
  const aimRing = new THREE.Mesh(keepG(new THREE.RingGeometry(0.3, 0.38, low ? 20 : 32).rotateX(-Math.PI / 2)), aimRingMat);
  aimRing.visible = false;
  aimRing.renderOrder = 2;
  group.add(aimRing);
  let hotSpots: readonly HotSpot[] | null = null;
  let aimOn = false, aimK = 0, aimDist = 0;
  /** The side run as told (target) and as drawn (eased toward it). */
  let runTo = 0, side = 0;

  // ---- KG10: the fish meshes, one geometry per species (built on first use; model +z is the head, +y the back)
  const fishGeos = new Map<string, THREE.BufferGeometry>();
  const fishGeo = (id: string): THREE.BufferGeometry => {
    const hit = fishGeos.get(id);
    if (hit) return hit;
    const g = fishGeometry(id, o.tier);
    fishGeos.set(id, g);
    return g;
  };
  const catchMat = keepM(new THREE.MeshLambertMaterial({ vertexColors: true, side: THREE.DoubleSide }));

  // the lifted catch: the pivot is its head on the line (spin and swing); the wag group turns the head up and flops
  // the tail about the head; the mesh hangs below it and twists about its own length
  const liftPivot = new THREE.Group();
  const liftWag = new THREE.Group();
  const liftFish = new THREE.Mesh<THREE.BufferGeometry, THREE.MeshLambertMaterial>(emptyGeo, catchMat);
  liftWag.add(liftFish);
  liftPivot.add(liftWag);
  liftPivot.visible = false;
  group.add(liftPivot);
  let liftT = -1;
  let liftLen = 0.3;
  let flopK = 1;

  // a monster: surfaces broadside beside the dock (yaw, then pitch, then roll about its length)
  const monster = new THREE.Mesh<THREE.BufferGeometry, THREE.MeshLambertMaterial>(emptyGeo, catchMat);
  monster.rotation.order = "YXZ";
  monster.visible = false;
  group.add(monster);
  let monT = -1, monLen = 1, monId = "", monYaw = 0, monSank = false;
  const monAt = new THREE.Vector3();

  // the hooked fish near the rod: its mesh just under the surface, darkened by the water
  const swimMat = keepM(new THREE.MeshLambertMaterial({ vertexColors: true, side: THREE.DoubleSide, color: 0x4a5866, transparent: true, opacity: 0.8 }));
  const swim = new THREE.Mesh<THREE.BufferGeometry, THREE.MeshLambertMaterial>(emptyGeo, swimMat);
  swim.visible = false;
  group.add(swim);
  let hookedId: string | null = null, swimId = "", swimLen = 0.3;

  // ---- state
  const tip = new THREE.Vector3(0, 1, 0);
  const bentTip = new THREE.Vector3();
  let butt: THREE.Vector3 | null = null;
  let rodOn = false;
  const heading = new THREE.Vector3(0, 0, 1);
  const castFrom = new THREE.Vector3(), castTo = new THREE.Vector3();
  let castT = 0, castDur = 0, flying = false, out = false;
  let bobState: FishingBobber = "idle";
  let stateT = 0;
  let fishK = 1, tension = 0.3;
  const bobAt = new THREE.Vector3();
  let rippleT = 0;
  let clock = 0;
  let pred: PredatorRun | null = null;
  const looks = new Map<PredatorKind, PredatorLook>();

  const _a = new THREE.Vector3(), _b = new THREE.Vector3(), _ctl = new THREE.Vector3();
  const _t = new THREE.Vector3(), _s1 = new THREE.Vector3(), _s2 = new THREE.Vector3(), _q = new THREE.Quaternion();
  const _rx = new THREE.Vector3(), _rz = new THREE.Vector3(), _rm = new THREE.Matrix4();
  const _hp = new THREE.Vector3(), _side = new THREE.Vector3();
  const pts: THREE.Vector3[] = Array.from({ length: LINE_SEG + 1 }, () => new THREE.Vector3());

  /** The water point under the rod tip, a little out along the heading (where a reeled fish arrives). */
  const nearPoint = (v: THREE.Vector3): THREE.Vector3 => v.set(tip.x, water, tip.z).addScaledVector(heading, 0.6);

  function splash(at: THREE.Vector3, size = 1): void {
    const s = Math.max(0.3, Math.min(2.5, size));
    ripple(at.x, at.z, 0.7 + 0.7 * s, 1.6 + 0.4 * s, 1);
    ripple(at.x, at.z, 0.35 + 0.4 * s, 1.1, 0.7);
    const n = Math.min(DROPS, Math.round((low ? 6 : 14) * s));
    for (let i = 0; i < n; i++) {
      const a = rnd() * Math.PI * 2, sp = (0.4 + rnd() * 1.1) * Math.sqrt(s);
      const d: Drop = {
        x: at.x, y: water + 0.02, z: at.z, vx: Math.cos(a) * sp, vy: (1.4 + rnd() * 1.8) * Math.sqrt(s), vz: Math.sin(a) * sp,
        age: 0, life: 0.6 + rnd() * 0.5, size: 0.035 + rnd() * 0.04,
      };
      if (dropList.length >= DROPS) dropList.shift();
      dropList.push(d);
    }
  }

  // ---- predators: built on first use, one merged body per kind (vertex colors), glints, a wake
  function ellipsoid(rx: number, ry: number, rz: number, x: number, y: number, z: number, color: number): THREE.BufferGeometry {
    return part(new THREE.SphereGeometry(1, ws, hs).scale(rx, ry, rz).translate(x, y, z), color);
  }

  function finGeo(scale: number, color: number): THREE.BufferGeometry {
    const sh = new THREE.Shape();
    sh.moveTo(0.28, 0);
    sh.quadraticCurveTo(0.1, 0.18, -0.08, 0.48);
    sh.quadraticCurveTo(-0.06, 0.16, -0.2, 0);
    sh.lineTo(0.28, 0);
    const g = new THREE.ExtrudeGeometry(sh, { depth: 0.04, bevelEnabled: false, curveSegments: low ? 3 : 6 });
    g.translate(0, -0.06, -0.02).scale(scale, scale, 1).rotateY(-Math.PI / 2);
    return part(g, color);
  }

  function buildLook(kind: PredatorKind): PredatorLook {
    const lg: THREE.BufferGeometry[] = [];
    const lm: THREE.Material[] = [];
    const parts: THREE.BufferGeometry[] = [];
    const glints: THREE.BufferGeometry[] = [];
    const glint = (x: number, y: number, z: number, r: number): void => { glints.push(new THREE.SphereGeometry(r, 6, 4).translate(x, y, z)); };
    if (kind === "alligator") {
      const top = 0x36421d, dark = 0x27311a;
      parts.push(
        ellipsoid(0.11, 0.045, 0.3, 0, -0.01, 0.34, top), // the snout
        ellipsoid(0.16, 0.075, 0.2, 0, -0.02, 0.02, top), // the skull
        ellipsoid(0.045, 0.04, 0.05, -0.075, 0.035, 0.03, dark), ellipsoid(0.045, 0.04, 0.05, 0.075, 0.035, 0.03, dark), // eye bumps
        ellipsoid(0.04, 0.025, 0.04, 0, 0.02, 0.6, dark), // the nostrils
        ellipsoid(0.26, 0.07, 0.6, 0, -0.055, -0.62, top), // the back, mostly under
        ellipsoid(0.08, 0.04, 0.6, 0, -0.045, -1.55, top), // the tail
      );
      for (let i = 0; i < (low ? 4 : 8); i++) {
        const z = -0.28 - i * (low ? 0.26 : 0.13);
        const x = i % 2 ? 0.06 : -0.06;
        parts.push(part(new THREE.ConeGeometry(0.03, 0.05, 4).translate(x, 0.02, z), dark));
      }
      glint(-0.08, 0.068, 0.06, 0.014);
      glint(0.08, 0.068, 0.06, 0.014);
    } else if (kind === "otter") {
      const fur = 0x4a3322, light = 0x7a5a3c;
      parts.push(
        ellipsoid(0.11, 0.1, 0.13, 0, 0.05, 0, fur), // the head
        ellipsoid(0.07, 0.05, 0.07, 0, 0.03, 0.11, light), // the muzzle
        ellipsoid(0.022, 0.018, 0.018, 0, 0.055, 0.176, 0x111111), // the nose
        ellipsoid(0.025, 0.025, 0.015, -0.08, 0.13, -0.03, 0x3a281a), ellipsoid(0.025, 0.025, 0.015, 0.08, 0.13, -0.03, 0x3a281a), // ears
        ellipsoid(0.1, 0.05, 0.3, 0, -0.01, -0.34, fur), // the back
        ellipsoid(0.045, 0.03, 0.32, 0, -0.015, -0.78, fur), // the tail
      );
      glint(-0.055, 0.1, 0.085, 0.011);
      glint(0.055, 0.1, 0.085, 0.011);
    } else {
      const grey = 0x55616d;
      parts.push(
        finGeo(1, grey), // the dorsal fin
        ellipsoid(0.3, 0.18, 1.2, 0, -0.32, -0.4, 0x2a3138), // the body under the surface
      );
      const tail = finGeo(0.55, grey);
      tail.translate(0, 0, -1.45);
      parts.push(tail);
    }
    const merged = mergeGeometries(parts, false);
    for (const p of parts) p.dispose();
    if (!merged) throw new Error("kgw_fishing_gfx: a predator's geometry did not merge");
    lg.push(merged);
    const bodyMat = new THREE.MeshLambertMaterial({ vertexColors: true, emissive: 0x060806 });
    lm.push(bodyMat);
    const body = new THREE.Group();
    body.add(new THREE.Mesh(merged, bodyMat));
    if (glints.length) {
      const gm = mergeGeometries(glints, false);
      for (const g of glints) g.dispose();
      if (gm) {
        lg.push(gm);
        const glintMat = new THREE.MeshBasicMaterial({ color: kind === "otter" ? new THREE.Color(0.8, 0.9, 1.0) : GLINT, toneMapped: false });
        lm.push(glintMat);
        body.add(new THREE.Mesh(gm, glintMat));
      }
    }
    const wakeGeo = chevron(low ? 6 : 10);
    lg.push(wakeGeo);
    const wakeMat = new THREE.MeshBasicMaterial({
      vertexColors: true, transparent: true, blending: THREE.AdditiveBlending, depthWrite: false, side: THREE.DoubleSide, toneMapped: false, color: 0x000000,
    });
    lm.push(wakeMat);
    const wake = new THREE.Mesh(wakeGeo, wakeMat);
    wake.renderOrder = 2;
    wake.position.set(0, 0.012, kind === "shark" ? 0.3 : 0.55);
    wake.scale.set(kind === "otter" ? 1.1 : 1.5, 1, kind === "otter" ? 1.8 : 2.6);
    const g = new THREE.Group();
    g.name = `kgw-fishing-${kind}`;
    g.visible = false;
    g.rotation.order = "YXZ";
    g.add(body, wake);
    group.add(g);
    return { kind, group: g, body, wake, geos: lg, mats: lm };
  }

  function lookFor(kind: PredatorKind): PredatorLook {
    let l = looks.get(kind);
    if (!l) { l = buildLook(kind); looks.set(kind, l); }
    return l;
  }

  function hidePredator(): void {
    if (pred) pred.look.group.visible = false;
    pred = null;
  }

  /** Where a predator waits: STOP_SHORT from the fish on its own side. */
  function goalOf(p: PredatorRun, v: THREE.Vector3): THREE.Vector3 {
    v.subVectors(p.pos, p.target).setY(0);
    const d = v.length();
    if (d < 1e-4) v.set(heading.x, 0, heading.z); else v.multiplyScalar(1 / d);
    return v.multiplyScalar(STOP_SHORT).add(p.target);
  }

  function predator(kind: PredatorKind, phase: FishingPredatorPhase, at: THREE.Vector3): void {
    if (phase === "approach") {
      if (pred && pred.look.kind === kind && pred.phase === "approach") { pred.target.set(at.x, water, at.z); return; }
      if (pred && pred.look.kind !== kind) hidePredator();
      const look = lookFor(kind);
      // in from open water: out past the fish, swung to one side
      const away = _a.set(at.x - tip.x, 0, at.z - tip.z);
      if (away.lengthSq() < 1e-6) away.copy(heading);
      away.normalize().applyAxisAngle(UP, (rnd() < 0.5 ? -1 : 1) * (0.5 + rnd() * 0.5));
      const pos = new THREE.Vector3(at.x, water, at.z).addScaledVector(away, 8);
      pred = {
        look, phase, t: 0, pos, from: pos.clone(), target: new THREE.Vector3(at.x, water, at.z),
        yaw: Math.atan2(at.x - pos.x, at.z - pos.z), y: kind === "shark" ? 0 : -0.04, pitch: 0, speed: 0, splashed: false, rippleT: 0,
      };
      look.group.visible = true;
      return;
    }
    if (!pred || pred.look.kind !== kind) {
      // a strike or a leave with nothing approaching yet: start it where it stands, at the fish
      predator(kind, "approach", at);
      if (!pred) return;
      goalOf(pred, pred.pos);
    }
    const p: PredatorRun = pred;
    p.phase = phase;
    p.t = 0;
    p.splashed = false;
    p.from.copy(p.pos);
    p.target.set(at.x, water, at.z);
  }

  function updatePredator(h: number, motion: boolean): void {
    const p = pred;
    if (!p) return;
    p.t += h;
    const g = p.look.group;
    const kind = p.look.kind;
    let wake = 0;
    if (p.phase === "approach") {
      const goal = goalOf(p, _b);
      if (!motion) p.pos.copy(goal);
      else {
        const d = _a.subVectors(goal, p.pos).setY(0);
        const dist = d.length();
        const speed = SPEED[kind] * Math.min(1, 0.25 + dist / 2.5);
        if (dist > 1e-3) p.pos.addScaledVector(d.multiplyScalar(1 / dist), Math.min(dist, speed * h));
        p.speed = dist > 0.05 ? speed : 0;
      }
      const want = Math.atan2(p.target.x - p.pos.x, p.target.z - p.pos.z);
      const weave = kind === "shark" && motion ? Math.sin(p.t * 2.2) * 0.22 : kind === "alligator" && motion ? Math.sin(p.t * 1.4) * 0.08 : 0;
      p.yaw = motion ? lerpAngle(p.yaw, want + weave, Math.min(1, h * 2.5)) : want;
      p.y = (kind === "shark" ? 0 : -0.04) + (motion ? Math.sin(clock * 1.3 + 1.1) * 0.012 : 0);
      p.pitch = 0;
      wake = p.speed / SPEED[kind];
      if (motion) {
        p.rippleT -= h;
        if (p.rippleT <= 0 && p.speed > 0.1) { ripple(p.pos.x, p.pos.z, 0.6, 1.4, 0.45); p.rippleT = 0.55; }
      }
    } else if (p.phase === "strike") {
      if (!motion) { hidePredator(); return; }
      const lunge = 0.5;
      const u = Math.min(1, p.t / lunge);
      p.pos.lerpVectors(p.from, p.target, ease(u));
      p.yaw = Math.atan2(p.target.x - p.from.x, p.target.z - p.from.z);
      if (kind === "alligator") { p.y = 0.28 * Math.sin(Math.PI * u) - 0.04; p.pitch = -0.55 * Math.sin(Math.PI * u); }
      else if (kind === "otter") { p.y = 0.12 * Math.sin(Math.PI * u); p.pitch = 0.9 * ease(u); }
      else { p.y = 0.22 * Math.sin(Math.PI * u); p.pitch = -0.2 * Math.sin(Math.PI * u); }
      if (u >= 1 && !p.splashed) { p.splashed = true; splash(p.target, kind === "shark" ? 2.2 : kind === "alligator" ? 1.9 : 1.2); }
      if (p.t > lunge) { p.y -= 0.5 * (p.t - lunge); p.pitch += kind === "otter" ? 0.3 * (p.t - lunge) : 0; }
      wake = u < 1 ? 1 : 0;
      if (p.t > 2.2) { hidePredator(); return; }
    } else {
      if (!motion) { hidePredator(); return; }
      const want = Math.atan2(p.pos.x - p.target.x, p.pos.z - p.target.z);
      p.yaw = lerpAngle(p.yaw, want, Math.min(1, h * 3));
      p.pos.x += Math.sin(p.yaw) * SPEED[kind] * 1.15 * h;
      p.pos.z += Math.cos(p.yaw) * SPEED[kind] * 1.15 * h;
      if (p.t > 1.5) p.y -= 0.35 * h;
      p.pitch = p.t > 1.5 ? 0.25 : 0;
      wake = Math.max(0, 1 - p.t / 3);
      if (p.t > 4) { hidePredator(); return; }
    }
    g.position.set(p.pos.x, water + p.y, p.pos.z);
    g.rotation.set(0, p.yaw, 0);
    p.look.body.rotation.x = p.pitch;
    p.look.wake.material.color.copy(WAKE).multiplyScalar(0.55 * Math.max(0, Math.min(1, wake)));
    p.look.wake.visible = wake > 0.02 && p.y > -0.3;
  }

  // ---- per frame
  function layoutRod(): void {
    const k = out && bobState === "hooked" ? tension : out ? 0.08 : 0;
    // a longer crafted rod dips further at its tip
    const reach = rodGeo && butt ? rodLen / 2 : 1;
    bentTip.copy(tip).addScaledVector(heading, 0.08 * k * reach).addScaledVector(UP, -0.16 * k * reach);
    if (!butt) { rodGroup.visible = false; return; }
    rodGroup.visible = rodOn;
    _a.subVectors(bentTip, butt);
    const len = _a.length();
    if (len < 1e-3) { rodGroup.visible = false; return; }
    _a.multiplyScalar(1 / len);
    rod.visible = reel.visible = !rodGeo;
    crafted.visible = !!rodGeo;
    if (rodGeo) {
      // local +y along the blank, local -z (the reel and guides) toward the water, stretched to the dipped tip
      _rz.copy(UP).addScaledVector(_a, -_a.dot(UP));
      if (_rz.lengthSq() < 1e-6) _rz.copy(heading).multiplyScalar(-1);
      _rz.normalize();
      _rx.crossVectors(_a, _rz);
      _rm.makeBasis(_rx, _a, _rz);
      crafted.position.copy(butt);
      crafted.quaternion.setFromRotationMatrix(_rm);
      crafted.scale.set(1, len / rodLen, 1);
      return;
    }
    _q.setFromUnitVectors(UP, _a);
    rod.position.copy(butt);
    rod.quaternion.copy(_q);
    rod.scale.set(1, len, 1);
    reel.position.copy(butt).addScaledVector(_a, 0.22).addScaledVector(UP, -0.05);
    reel.quaternion.copy(_q);
  }

  function layoutBobber(h: number, motion: boolean): void {
    if (flying) {
      castT += h;
      const u = motion && castDur > 0 ? Math.min(1, castT / castDur) : 1;
      bobAt.lerpVectors(castFrom, castTo, u);
      bobAt.y += Math.sin(Math.PI * u) * (0.8 + castFrom.distanceTo(castTo) * 0.12);
      if (u >= 1) {
        flying = false;
        bobAt.copy(castTo);
        if (motion) { ripple(castTo.x, castTo.z, 0.8, 1.6, 1); ripple(castTo.x, castTo.z, 0.45, 1.1, 0.6); }
      }
      bob.rotation.set(0, 0, 0);
      return;
    }
    const tt = motion ? clock : 0;
    if (bobState === "hooked") {
      const near = nearPoint(_a);
      bobAt.lerpVectors(near, castTo, Math.max(0, Math.min(1, fishK)));
      if (motion) {
        // the fish zig-zags across the line as it comes
        _b.crossVectors(heading, UP).normalize();
        bobAt.addScaledVector(_b, Math.sin(clock * 1.7) * 0.5 * fishK + Math.sin(clock * 4.3) * 0.08);
      }
      // KG16: the side run swings it off the line's axis (more the farther out it is)
      if (side !== 0) bobAt.addScaledVector(_side.crossVectors(heading, UP).normalize(), side * SIDE_SWING * (0.3 + 0.7 * fishK));
      bobAt.y = water - 0.035 + Math.sin(tt * 9) * 0.01;
      bob.rotation.set(0.5 + Math.sin(tt * 7) * 0.2, 0, 0);
      if (motion) {
        rippleT -= h;
        if (rippleT <= 0) { ripple(bobAt.x, bobAt.z, 0.45 + 0.4 * tension, 1.5, 0.8); rippleT = 0.3; }
      }
      return;
    }
    bobAt.copy(castTo);
    if (bobState === "idle") {
      bobAt.y = water + 0.005 + Math.sin(tt * 2.1) * 0.012;
      bob.rotation.set(Math.sin(tt * 1.3) * 0.08, 0, Math.sin(tt * 1.7) * 0.08);
    } else if (bobState === "nibble") {
      const twitch = motion ? Math.abs(Math.sin(stateT * 26)) * Math.max(0, 1 - stateT / 0.8) : 0.5;
      bobAt.y = water - 0.035 * twitch;
      bob.rotation.set(0.25 * twitch, 0, 0);
    } else {
      // the bite: pulled under, jerking, only the glowing tip showing
      const jerk = motion ? Math.sin(stateT * 19) * 0.02 : 0;
      bobAt.y = water - 0.09 + jerk;
      bobAt.addScaledVector(heading, motion ? -Math.min(0.25, stateT * 0.3) : 0);
      bob.rotation.set(0.35, 0, Math.sin(stateT * 11) * 0.2);
      if (motion) {
        rippleT -= h;
        if (rippleT <= 0) { ripple(bobAt.x, bobAt.z, 0.55, 1.2, 0.9); rippleT = 0.22; }
      }
    }
  }

  function layoutLine(): void {
    // out: tip to bobber; in: a short taut drop to the lifted catch's head or the dangling lure
    const cast = rodOn && (out || flying);
    const drop = rodOn && !cast && (liftPivot.visible || lure.visible);
    line.visible = cast || drop;
    if (!line.visible) return;
    _a.copy(bentTip);
    if (cast) {
      _b.copy(bobAt);
      if (bobState === "hooked" && !flying) _b.y = water - 0.02;
    } else _b.copy(liftPivot.visible ? liftPivot.position : lure.position);
    const span = Math.hypot(_b.x - _a.x, _b.z - _a.z);
    const taut = drop ? 1 : flying ? 0.85 : bobState === "hooked" ? Math.max(0, Math.min(1, tension)) : bobState === "bite" ? 0.7 : 0.15;
    const sag = span * (0.03 + 0.18 * (1 - taut)) + (flying ? 0 : 0.15 * (1 - taut));
    _ctl.addVectors(_a, _b).multiplyScalar(0.5);
    _ctl.y = Math.min(_a.y, _b.y) + (Math.max(_a.y, _b.y) - Math.min(_a.y, _b.y)) * 0.35 - sag;
    // KG16: a side run bows the line toward the fish's side, more as it tightens
    if (cast && side !== 0 && bobState === "hooked") _ctl.addScaledVector(_side.crossVectors(heading, UP).normalize(), side * span * SIDE_BEND * (0.4 + 0.6 * taut));
    for (let i = 0; i <= LINE_SEG; i++) {
      const u = i / LINE_SEG, iu = 1 - u;
      const p = pts[i]!;
      p.set(
        iu * iu * _a.x + 2 * iu * u * _ctl.x + u * u * _b.x,
        iu * iu * _a.y + 2 * iu * u * _ctl.y + u * u * _b.y,
        iu * iu * _a.z + 2 * iu * u * _ctl.z + u * u * _b.z,
      );
      // a sagging line lies on the water instead of going under it
      if (i < LINE_SEG && !flying) p.y = Math.max(p.y, water + 0.004);
    }
    for (let i = 0; i <= LINE_SEG; i++) {
      const p = pts[i]!;
      const prev = pts[Math.max(0, i - 1)]!, next = pts[Math.min(LINE_SEG, i + 1)]!;
      _t.subVectors(next, prev);
      if (_t.lengthSq() < 1e-10) _t.copy(heading);
      _t.normalize();
      _s1.crossVectors(_t, UP);
      if (_s1.lengthSq() < 1e-8) _s1.set(1, 0, 0);
      _s1.normalize().multiplyScalar(LINE_W * 0.5);
      _s2.crossVectors(_t, _s1).normalize().multiplyScalar(LINE_W * 0.5);
      const a = i * 2, b = (LINE_SEG + 1) * 2 + i * 2;
      lineAttr.setXYZ(a, p.x - _s1.x, p.y - _s1.y, p.z - _s1.z);
      lineAttr.setXYZ(a + 1, p.x + _s1.x, p.y + _s1.y, p.z + _s1.z);
      lineAttr.setXYZ(b, p.x - _s2.x, p.y - _s2.y, p.z - _s2.z);
      lineAttr.setXYZ(b + 1, p.x + _s2.x, p.y + _s2.y, p.z + _s2.z);
    }
    lineAttr.needsUpdate = true;
  }

  function updateRipples(h: number, motion: boolean): void {
    if (!motion && ripples.length) ripples.length = 0;
    let i = 0;
    for (const r of ripples) {
      r.age += h;
      const u = r.age / r.life;
      if (u >= 1) { _m.makeScale(0, 0, 0); rippleMesh.setColorAt(i, _c.setRGB(0, 0, 0)); }
      else {
        const rad = r.r0 + (r.r1 - r.r0) * (1 - (1 - u) * (1 - u));
        _m.makeScale(rad, 1, rad).setPosition(r.x, water + 0.008, r.z);
        const k = Math.pow(1 - u, 1.5) * r.k * 0.9;
        rippleMesh.setColorAt(i, _c.setRGB(k, k, k));
      }
      rippleMesh.setMatrixAt(i, _m);
      i++;
    }
    for (; i < RIPPLES; i++) { _m.makeScale(0, 0, 0); rippleMesh.setMatrixAt(i, _m); rippleMesh.setColorAt(i, _c.setRGB(0, 0, 0)); }
    rippleMesh.instanceMatrix.needsUpdate = true;
    if (rippleMesh.instanceColor) rippleMesh.instanceColor.needsUpdate = true;
  }

  function updateDrops(h: number, motion: boolean): void {
    if (!motion && dropList.length) dropList.length = 0;
    for (const d of dropList) {
      d.age += h;
      d.vy -= 9.8 * h;
      d.x += d.vx * h; d.y += d.vy * h; d.z += d.vz * h;
    }
    for (let j = dropList.length - 1; j >= 0; j--) {
      const d = dropList[j]!;
      if (d.age >= d.life || d.y < water - 0.02) dropList.splice(j, 1);
    }
    drops.visible = dropList.length > 0;
    if (!drops.visible) return;
    let i = 0;
    for (const d of dropList) {
      const k = Math.max(0, 1 - d.age / d.life);
      dropPos[i * 3] = d.x; dropPos[i * 3 + 1] = d.y; dropPos[i * 3 + 2] = d.z;
      dropSize[i] = d.size;
      dropCol[i * 3] = DROP_COLOR.r * k; dropCol[i * 3 + 1] = DROP_COLOR.g * k; dropCol[i * 3 + 2] = DROP_COLOR.b * k;
      i++;
    }
    for (; i < DROPS; i++) dropSize[i] = 0;
    dropGeo.setDrawRange(0, dropList.length);
    dropPosAttr.needsUpdate = true;
    dropSizeAttr.needsUpdate = true;
    dropColAttr.needsUpdate = true;
  }

  function updateLift(h: number, motion: boolean): void {
    if (liftT < 0) return;
    liftT += h;
    if (liftT > LIFT_T || !rodOn) { liftT = -1; liftPivot.visible = false; return; }
    // up out of the water in the first 0.4 s (head first, the body still in the water), then swinging under the tip
    const u = motion ? Math.min(1, liftT / 0.4) : 1;
    const L = liftLen;
    nearPoint(_a).addScaledVector(UP, L * 0.5);
    _b.copy(bentTip).addScaledVector(UP, -0.45);
    liftPivot.position.lerpVectors(_a, _b, ease(u));
    const decay = Math.max(0.25, 1 - liftT / LIFT_T);
    liftPivot.rotation.set(0, motion ? liftT * 1.4 : 0.6, motion ? Math.sin(liftT * 3.2) * 0.3 * decay : 0);
    // the flop: bursts of quick tail beats about the head, the body curling and twisting with them
    const beat = liftT * (11 - 1.5 * (flopK - 1));
    const amp = motion ? flopK * decay * (0.5 + 0.5 * Math.sin(liftT * 2.3) ** 2) : 0;
    liftWag.rotation.set(-Math.PI / 2 + Math.abs(Math.sin(beat * 0.5)) * 0.24 * amp, Math.sin(beat) * 0.45 * amp, 0);
    liftFish.position.set(0, 0, -0.5 * L);
    liftFish.rotation.set(0, 0, Math.sin(beat * 0.5 + 1) * 0.35 * amp);
    liftFish.scale.setScalar(L);
    liftPivot.visible = true;
  }

  function updateMonster(h: number, motion: boolean): void {
    if (monT < 0) return;
    monT += h;
    if (monT > MONSTER_T || !rodOn) { monT = -1; monster.visible = false; return; }
    // up from the deep in the first second rolling upright, resting at the surface, then under again in the last 1.2 s
    const L = monLen;
    const rise = motion ? ease(monT / 1) : 1;
    const sink = motion ? ease((monT - (MONSTER_T - 1.2)) / 1.2) : 0;
    if (motion && sink > 0 && !monSank) { monSank = true; splash(monster.position, 1.6); }
    const top = water - (MONSTER_RIDE[monId] ?? 0.06) * L;
    const deep = water - 0.35 * L - 0.4;
    const drift = motion ? monT * 0.22 : 0;
    monster.position.set(
      monAt.x + Math.sin(monYaw) * drift,
      top - (top - deep) * Math.min(1, 1 - rise + sink) + (motion ? Math.sin(monT * 1.6) * 0.012 * L : 0),
      monAt.z + Math.cos(monYaw) * drift,
    );
    const neck = monId === "loch-ness" ? -0.5 * rise * (1 - sink) : 0;
    monster.rotation.set(neck - 0.3 * (1 - rise) + 0.3 * sink, monYaw, 1.1 * (1 - rise) + (motion ? Math.sin(monT * 1.3) * 0.2 : 0));
    monster.scale.setScalar(L);
    monster.visible = true;
  }

  function layoutLure(motion: boolean): void {
    // hidden with no lure, no rod, or in the lifted catch's mouth
    lure.visible = !!lureGeo && rodOn && (out || flying || !liftPivot.visible);
    if (!lure.visible) return;
    const tt = motion ? clock : 0;
    if (out && !flying && bobState === "hooked") {
      // in the fish's mouth, trailing away from the rod just under the surface
      lure.position.set(bobAt.x, water - 0.06, bobAt.z);
      lure.rotation.set(0, Math.atan2(bobAt.x - tip.x, bobAt.z - tip.z), 0);
      return;
    }
    // hanging from its eye (local +z turned straight down), turning slowly about the line
    if (out || flying) lure.position.copy(bobAt).addScaledVector(UP, -LURE_DROP);
    else lure.position.copy(bentTip).addScaledVector(UP, -LURE_DANGLE).addScaledVector(heading, Math.sin(tt * 1.6) * 0.03);
    lure.rotation.set(Math.PI / 2 + Math.sin(tt * 1.6) * 0.08, 0, tt * 0.7);
  }

  function updateSwim(motion: boolean): void {
    const id = hookedId;
    swim.visible = !!id && rodOn && out && !flying && bobState === "hooked" && fishK < SWIM_NEAR;
    if (!id || !swim.visible) return;
    if (id !== swimId) {
      swim.geometry = fishGeo(id);
      swimLen = lengthOf(id, typicalLb(id), speciesById(id)?.monster === true ? MONSTER_MAX_M : 2);
      swimId = id;
    }
    // fades in over the first tenth of the way inside SWIM_NEAR; the head at the line, pointing at the rod
    swimMat.opacity = 0.8 * clamp01((SWIM_NEAR - fishK) / 0.1);
    const L = swimLen;
    const yaw = Math.atan2(tip.x - bobAt.x, tip.z - bobAt.z);
    swim.position.set(bobAt.x - Math.sin(yaw) * 0.5 * L, water - 0.05 - 0.14 * L, bobAt.z - Math.cos(yaw) * 0.5 * L);
    swim.rotation.set(0, yaw + (motion ? Math.sin(clock * 3.4) * 0.2 : 0), motion ? Math.sin(clock * 1.9) * 0.08 : 0);
    swim.scale.setScalar(L);
  }

  /** The water point `distance` m out along the heading swung by `aim` (-1..1) x AIM_RAD toward the rod's right. */
  function aimed(v: THREE.Vector3, distance: number, aim: number): THREE.Vector3 {
    const d = Math.max(0, distance);
    v.set(tip.x, water, tip.z);
    if (!aim) return v.addScaledVector(heading, d);
    const a = Math.max(-1, Math.min(1, aim)) * AIM_RAD;
    return v.addScaledVector(heading, Math.cos(a) * d).addScaledVector(_side.crossVectors(heading, UP).normalize(), Math.sin(a) * d);
  }

  /** KG16: each hot spot's two widening rings and its bobbing marker (the one the aim is on brighter). */
  function updateHot(motion: boolean): void {
    const spots = hotSpots;
    const on = !!spots && spots.length > 0 && rodOn;
    hotMesh.visible = markMesh.visible = on;
    if (!on || !spots) return;
    const aimedAt = aimOn ? hotSpotAt(o.style, aimK, aimDist) : null;
    const n = Math.min(HOT_MAX, spots.length);
    for (let i = 0; i < HOT_MAX; i++) {
      const h = i < n ? spots[i] : undefined;
      if (!h) {
        _m.makeScale(0, 0, 0);
        markMesh.setMatrixAt(i, _m);
        for (let k = 0; k < HOT_RINGS; k++) { hotMesh.setMatrixAt(i * HOT_RINGS + k, _m); hotMesh.setColorAt(i * HOT_RINGS + k, _c.setRGB(0, 0, 0)); }
        continue;
      }
      aimed(_hp, h.dist, h.aim);
      const lit = h === aimedAt ? 2.2 : 1;
      for (let k = 0; k < HOT_RINGS; k++) {
        const u = motion ? (clock * 0.3 + k / HOT_RINGS + i * 0.27) % 1 : 0.55 + 0.3 * k;
        const rad = 0.35 + (HOT_R - 0.35) * u;
        _m.makeScale(rad, 1, rad).setPosition(_hp.x, water + 0.006, _hp.z);
        hotMesh.setMatrixAt(i * HOT_RINGS + k, _m);
        const b = 0.3 * lit * Math.sin(Math.PI * u);
        hotMesh.setColorAt(i * HOT_RINGS + k, _c.setRGB(b, b, b));
      }
      const bob = motion ? Math.sin(clock * 2 + i * 1.7) * 0.03 : 0;
      _m.makeRotationY(motion ? clock * 1.2 + i : i).setPosition(_hp.x, water + 0.28 + bob, _hp.z);
      if (lit > 1) _m.scale(_s1.set(1.4, 1.4, 1.4));
      markMesh.setMatrixAt(i, _m);
    }
    hotMesh.instanceMatrix.needsUpdate = true;
    if (hotMesh.instanceColor) hotMesh.instanceColor.needsUpdate = true;
    markMesh.instanceMatrix.needsUpdate = true;
  }

  /** KG16: while the cast charges, the dotted flight arc from the tip to where it would land, and a ring there. */
  function updateAim(motion: boolean): void {
    const on = aimOn && rodOn && !flying && !out;
    dotMesh.visible = aimRing.visible = on;
    if (!on) return;
    const to = aimed(_hp, aimDist, aimK);
    const hot = hotSpotAt(o.style, aimK, aimDist) !== null;
    dotMat.color.copy(hot ? AIM_HOT : AIM_COLOR);
    aimRingMat.color.copy(hot ? AIM_HOT : AIM_COLOR);
    const from = bentTip.lengthSq() > 0 ? bentTip : tip;
    const lift = 0.8 + from.distanceTo(to) * 0.12;
    // the dots march toward the landing point
    const drift = motion ? (clock * 0.5) % (1 / AIM_DOTS) : 0;
    for (let i = 0; i < AIM_DOTS; i++) {
      const u = Math.min(1, i / AIM_DOTS + drift);
      _a.lerpVectors(from, to, u);
      _a.y += Math.sin(Math.PI * u) * lift;
      _m.makeTranslation(_a.x, _a.y, _a.z);
      dotMesh.setMatrixAt(i, _m);
    }
    dotMesh.instanceMatrix.needsUpdate = true;
    const pulse = motion ? 1 + 0.12 * Math.sin(clock * 6) : 1;
    aimRing.position.set(to.x, water + 0.012, to.z);
    aimRing.scale.setScalar(pulse * (hot ? 1.25 : 1));
  }

  return {
    group,
    setRod(t, b) {
      if (!t) { rodOn = false; rodGroup.visible = false; return; }
      rodOn = true;
      tip.copy(t);
      if (b) {
        butt = (butt ?? new THREE.Vector3()).copy(b);
        const hx = t.x - b.x, hz = t.z - b.z, l = Math.hypot(hx, hz);
        if (l > 1e-3) heading.set(hx / l, 0, hz / l);
        // a crafted rod reaches its own length along the hands-to-tip direction
        const span = t.distanceTo(b);
        if (rodGeo && span > 1e-3) tip.sub(b).multiplyScalar(rodLen / span).add(b);
      } else butt = null;
    },
    target(distance, v = new THREE.Vector3(), aim = 0) {
      return aimed(v, distance, Number.isFinite(aim) ? aim : 0);
    },
    setAdvanced(spots, aim, dist, run) {
      hotSpots = spots;
      aimOn = aim !== null && Number.isFinite(aim);
      aimK = aimOn && aim !== null ? Math.max(-1, Math.min(1, aim)) : 0;
      aimDist = Number.isFinite(dist) ? Math.max(0, dist) : 0;
      runTo = Number.isFinite(run) ? Math.max(-1, Math.min(1, run)) : 0;
    },
    cast(to, ms) {
      castFrom.copy(bentTip.lengthSq() > 0 ? bentTip : tip);
      castTo.set(to.x, water, to.z);
      castT = 0;
      castDur = Math.max(0, ms) / 1000;
      flying = true;
      out = true;
      bobState = "idle";
      stateT = 0;
      fishK = 1;
      bob.visible = true;
      bobAt.copy(castFrom);
    },
    bobber(state) {
      if (state === bobState) return;
      bobState = state;
      stateT = 0;
      rippleT = 0;
      if (state === "nibble" || state === "bite") ripple(castTo.x, castTo.z, state === "bite" ? 0.7 : 0.4, 1.2, state === "bite" ? 1 : 0.6);
    },
    fish(distance01, t = 0.5, speciesId) {
      fishK = clamp01(Number.isFinite(distance01) ? distance01 : 0);
      tension = Math.max(0, Math.min(1.2, Number.isFinite(t) ? t : 0.5));
      if (speciesId !== undefined) hookedId = speciesId || null;
    },
    splash,
    predator,
    lift(speciesId, color, size01, lb) {
      const geo = fishGeo(speciesId);
      catchMat.emissive.setHex(color).multiplyScalar(0.08);
      if (speciesId && speciesById(speciesId)?.monster === true) {
        // too big for any line: it surfaces broadside beside the dock, a little out from the rod
        liftT = -1;
        liftPivot.visible = false;
        monster.geometry = geo;
        monId = speciesId;
        monLen = lengthOf(speciesId, lb, MONSTER_MAX_M);
        _rx.crossVectors(heading, UP).normalize();
        nearPoint(monAt).addScaledVector(heading, 0.6 + 0.3 * monLen).addScaledVector(_rx, 0.25 * monLen);
        monYaw = Math.atan2(_rx.x, _rx.z);
        monT = 0;
        monSank = false;
        splash(monAt, 2.5);
        return;
      }
      monT = -1;
      monster.visible = false;
      liftFish.geometry = geo;
      const full = lengthOf(speciesId, lb, Infinity);
      liftLen = Math.min(LIFT_MAX_M, full);
      // a fish too long for the line flops harder, and so does a big one of its kind
      flopK = 1 + 0.8 * clamp01((full - LIFT_MAX_M) / 1.2) + 0.3 * clamp01(Number.isFinite(size01) ? size01 : 0.5);
      liftT = 0;
    },
    setTackle(r, l) {
      const rk = r ? JSON.stringify(r) : "";
      if (rk !== rodKey) {
        rodKey = rk;
        rodGeo?.dispose();
        rodGeo = r ? rodGeometry(r, o.tier) : null;
        crafted.geometry = rodGeo ?? emptyGeo;
        rodLen = r && Number.isFinite(r.lengthM) && r.lengthM > 0.5 ? r.lengthM : 2;
      }
      const lk = l ? JSON.stringify(l) : "";
      if (lk !== lureKey) {
        lureKey = lk;
        lureGeo?.dispose();
        lureGeo = l ? lureGeometry(l, o.tier) : null;
        lure.geometry = lureGeo ?? emptyGeo;
        // glow and the Leviathan's moonstone light up in the dark; metal catches a little light
        const e = lureMat.emissive.setHex(0x000000);
        if (l && (l.finish === "glow" || l.kind === "leviathan")) e.setHex(l.accent).multiplyScalar(0.55);
        else if (l?.finish === "metal") e.setHex(l.body).multiplyScalar(0.12);
      }
    },
    bobberAt: () => bobAt,
    reset(all = false) {
      out = false;
      flying = false;
      bob.visible = false;
      line.visible = false;
      bobState = "idle";
      tension = 0.3;
      fishK = 1;
      hookedId = null;
      swim.visible = false;
      runTo = side = 0;
      if (all) {
        hotSpots = null;
        aimOn = false;
        hotMesh.visible = markMesh.visible = dotMesh.visible = aimRing.visible = false;
        hidePredator();
        liftT = -1;
        liftPivot.visible = false;
        monT = -1;
        monster.visible = false;
        ripples.length = 0;
        dropList.length = 0;
        drops.visible = false;
      }
    },
    update(t, dt, motion) {
      const h = Math.min(Math.max(dt, 0), 0.1);
      clock = t;
      stateT += h;
      // KG16: the drawn side run eases toward the told one (and settles at exactly 0 again in Easy)
      side = motion ? side + (runTo - side) * (1 - Math.exp(-2.5 * h)) : runTo;
      if (runTo === 0 && Math.abs(side) < 1e-3) side = 0;
      layoutRod();
      if (out) layoutBobber(h, motion);
      bob.visible = out && rodOn;
      bob.position.copy(bobAt);
      updateLift(h, motion);
      updateMonster(h, motion);
      layoutLure(motion);
      updateSwim(motion);
      layoutLine();
      updatePredator(h, motion);
      updateRipples(h, motion);
      updateDrops(h, motion);
      updateHot(motion);
      updateAim(motion);
    },
    dispose() {
      scene.remove(group);
      for (const g of geos) g.dispose();
      for (const m of mats) m.dispose();
      for (const g of fishGeos.values()) g.dispose();
      fishGeos.clear();
      rodGeo?.dispose();
      lureGeo?.dispose();
      rodGeo = lureGeo = null;
      rodKey = lureKey = "";
      for (const l of looks.values()) {
        for (const g of l.geos) g.dispose();
        for (const m of l.mats) m.dispose();
      }
      looks.clear();
      rippleMesh.dispose();
      hotMesh.dispose();
      markMesh.dispose();
      dotMesh.dispose();
      hotSpots = null;
      pred = null;
    },
  };
}

/** Turn angle a toward b by k (0..1), the short way around. */
function lerpAngle(a: number, b: number, k: number): number {
  let d = (b - a) % (Math.PI * 2);
  if (d > Math.PI) d -= Math.PI * 2;
  if (d < -Math.PI) d += Math.PI * 2;
  return a + d * k;
}
