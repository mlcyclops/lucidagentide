// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_sasquatch_world.ts - P-WORLDS.KG19 (ADR-0734): the Sasquatch in the Grove. The scene builds this
// once and calls it each frame; the view connects its save and hears its events. It holds the behavior model
// (kgw_sasquatch_model, seeded), the model (kgw_sasquatch), the signs and the sounds (kgw_sound_sasquatch).
//
// Where it lives is read from the scene: the trunks and the house's corners for cover, a ring of points at the grove's
// edge, drinking spots on the shore of the lake (the island: its bay), the house's keep-out box with the spots by its
// walls, the porch steps and the far bench at the fire pit. Rebuilt when the walkable world is (a new forest, a style).
//
// Signs: its prints are one instanced mesh (PRINT_MAX big bare footprints, dark mud with a pale pushed-up rim, fading
// by age through an instanced attribute, under the fog); an old trail from the woods to the water is seeded when it
// connects, with a broken branch and a rock stack beside it; the warning it leaves after a theft is a board on a post
// carved LEAVE ME BE with muddy hand prints and a rock stack at its foot, standing by the porch steps until it is a
// friend. A thud on the house rings the wall bell (it swings), shakes the house a little and the camera (both only with
// motion on), and the avatar startles: a hop over its pose (a flinch with motion off) and a look round. Hunting:
// arrow() is the hunt's ward: an arrow into it is caught (and snapped) or glances off, a near miss makes it duck.
//
// Per frame: the model step, the pose, the prints' matrices only when the ring changed and their fade once a second;
// nothing is allocated.

import * as THREE from "three";
import { midiOf, type HarpNote } from "./kgw_harmonica.ts";
import { ISLAND, LAKE } from "./kgw_model.ts";
import type { RoamCircle, RoamWorld } from "./kgw_roam.ts";
import { buildSasquatch, type KgwSasquatchModel, type SqPoseIn } from "./kgw_sasquatch.ts";
import {
  arrowTest, befriend, faceOf, forceSasquatch, newSasquatch, peekOut, PRINT_F, PRINT_LIFE, PRINT_MAX, seedTrail, shakeOf, shareMeal, shotAt,
  sqRand, sqRunSpeed, startleOf, stashLoot, stepSasquatch, type SasquatchSave, type SqBox, type SqCover, type SqEvent, type SqForce, type SqLoot, type SqPlace,
  type SqPoint, type SqSim, type SqSpot, type SqWorld,
} from "./kgw_sasquatch_model.ts";
import { playSqHuff, playSqHum, playSqRoar, playSqRumble, playSqSip, playSqSnap, playSqStep, playSqThud, playSqWhoop, type SqHeard } from "./kgw_sound_sasquatch.ts";
import type { PerfTier } from "./perf_tier.ts";
import type { WorldKit } from "./viz_world_api.ts";

/** What the scene lends it. */
export interface SqHost {
  readonly scene: THREE.Scene;
  readonly camera: THREE.Camera;
  readonly kit: WorldKit;
  readonly tier: PerfTier;
  readonly motion: boolean;
  readonly island: boolean;
  /** The house's footprint: the cabin and its wing, out to the porch steps' foot (z max). */
  readonly house: SqBox;
  /** The Grove's land disk (the lake style), for the forest's edge. */
  readonly grove: { readonly cz: number; readonly r: number };
  readonly fireAt: THREE.Vector3;
  /** The walkable world now (a new object after the forest or the style changed) and its trunks. */
  roam(): RoamWorld;
  trunks(): Iterable<RoamCircle>;
  ground(x: number, z: number): number;
  /** The fire pit's seats (pit-local). */
  seats(): readonly THREE.Vector3[];
  cabin(): { readonly group: THREE.Object3D; ringBell(): void };
  /** Where the avatar is (into `out`); false when there is none. */
  avatarAt(out: { x: number; z: number }): boolean;
  inCabin(): boolean;
  /** Seated (by the fire, on the dock, up a tree). */
  seated(): boolean;
  avatarGroup(): THREE.Object3D | null;
  /** The avatar's figure looks round (its react layer). */
  startle(): void;
  avatarRun(): number;
  fireLit(): boolean;
  spitFood(): boolean;
  hunting(): boolean;
  /** Daylight (KG17), when the scene knows it. */
  day?(): boolean;
}

export type SqNotice = "steal" | "warn" | "return" | "sit" | "react" | "appear";

export interface KgwSasquatchWorld {
  /** The save and the owner's ears: the save after each change, the events the owner tells the user about. */
  connect(o: { save: SasquatchSave; seed: number; onSave(s: SasquatchSave): void; onEvent(kind: SqNotice, loot: readonly SqLoot[] | null): void }): void;
  /** A landed fish: a Leviathan-class monster makes it a friend; true when it just became one. */
  befriend(speciesId: string): boolean;
  /** Into its stash: what it borrowed from the house (the owner took it out of the house), or what it could not hand
   *  back yet (no room in the larder). */
  keep(loot: readonly SqLoot[]): void;
  update(t: number, dt: number): void;
  /** After the avatar's pose: the startle over it. */
  afterAvatar(): void;
  /** Around the render: the camera's shake on and off again. */
  preRender(): void;
  postRender(): void;
  /** The hunt's ward for one arrow's step: the cue to show when it stopped the arrow (true: the arrow is used up). */
  arrow(id: number, x0: number, y0: number, z0: number, x1: number, y1: number, z1: number): { cue: string; stop: boolean } | null;
  /** The meal off the spit was eaten: its share, when it sits by the fire. */
  share(): boolean;
  /** A harmonica note at the fire: it hums along. */
  harp(n: HarpNote | null): void;
  /** The sample grove's demo: force a beat. */
  force(kind: SqForce): boolean;
  probe(): SqProbe | null;
  dispose(): void;
}

export interface SqProbe {
  state: string; x: number; z: number; y: number; yaw: number; speed: number; face: string; blueEyes: boolean; carry: boolean; arrow: boolean;
  prints: number; visiblePrints: number; signs: number; warnSign: boolean; shake: number; startle: number; grudge: number; save: SasquatchSave;
  tris: number; peek: number; phase: number;
  /** Seconds in this state; the avatar's run and its own (m/s); a print of the seeded trail (x, z). */
  t: number; avatarRun: number; runSpeed: number; printAt: [number, number] | null;
  /** Diagnostics for a demo (world units): whether the model draws, its world bounds and height, the render camera
   *  (position and its forward on the ground), the avatar, and what the last forced beat aimed at. */
  visible: boolean;
  box: { min: [number, number, number]; max: [number, number, number] };
  height: number;
  camera: { pos: [number, number, number]; fwd: [number, number] };
  avatar: [number, number] | null;
  staged: { kind: SqForce; ok: boolean; at: [number, number]; path: number[]; cover: { x: number; z: number; r: number } | null; camera: [number, number, number, number] } | null;
}

const TAU = Math.PI * 2;
const EDGE_N = 28;
const SHORE_N = 22;

// ------------------------------------------------------------------------------------------------ prints

const PRINT_VS = /* glsl */`
attribute float aTone;
attribute float aFade;
varying float vTone;
varying float vFade;
#include <fog_pars_vertex>
void main() {
  vTone = aTone;
  vFade = aFade;
  vec4 mvPosition = modelViewMatrix * instanceMatrix * vec4(position, 1.0);
  gl_Position = projectionMatrix * mvPosition;
  #include <fog_vertex>
}`;
const PRINT_FS = /* glsl */`
uniform vec3 uMud;
uniform vec3 uRim;
uniform float uOpacity;
uniform float uSheen;
varying float vTone;
varying float vFade;
#include <fog_pars_fragment>
void main() {
  if (vFade <= 0.0) discard;
  // the dark wet mud of the print with a cool sheen toward its middle, inside a paler pushed-up rim
  float wet = smoothstep(0.0, 0.25, 1.0 - vTone) * uSheen;
  gl_FragColor = vec4(mix(uMud, uRim, vTone) + vec3(0.55, 0.62, 0.75) * wet, uOpacity * vFade * mix(0.92, 0.8, vTone));
  #include <fog_fragment>
}`;

/** A big bare footprint lying flat (toes toward +Z, about 0.46 m long): a pale rim (aTone 1) under the dark print. */
function footprintGeometry(kit: WorldKit): THREE.BufferGeometry {
  const parts: THREE.BufferGeometry[] = [];
  const disc = (x: number, z: number, rx: number, rz: number, y: number, tone: number): void => {
    const g = new THREE.CircleGeometry(1, 12).rotateX(-Math.PI / 2).scale(rx, 1, rz).translate(x, y, z);
    g.setAttribute("aTone", new THREE.BufferAttribute(new Float32Array(g.getAttribute("position").count).fill(tone), 1));
    parts.push(g);
  };
  const shape = (k: number, y: number, tone: number): void => {
    disc(0, 0.02, 0.09 * k, 0.17 * k, y, tone);
    disc(-0.005, -0.12, 0.075 * k, 0.08 * k, y, tone);
    for (let i = 0; i < 5; i++) {
      const r = (i === 0 ? 0.034 : 0.026 - i * 0.002) * k;
      disc(0.055 - i * 0.03, 0.21 - Math.abs(i - 1.2) * 0.012, r, r * 1.15, y, tone);
    }
  };
  shape(1.25, 0, 1);
  shape(1, 0.003, 0);
  const g = kit.merge(parts);
  for (const p of parts) p.dispose();
  if (!g) throw new Error("kgw_sasquatch_world: footprint merge failed");
  return g;
}

// ------------------------------------------------------------------------------------------------ signs

function signsOf(kit: WorldKit, mat: THREE.Material, geos: THREE.BufferGeometry[]): { branch: THREE.Group; rocks: THREE.Group; warning: THREE.Group; boardTex: THREE.Texture; boardMat: THREE.Material } {
  const colored = (g: THREE.BufferGeometry, hex: number, rnd?: () => number): THREE.BufferGeometry => {
    const n = g.getAttribute("position").count, c = new THREE.Color(hex), a = new Float32Array(n * 3);
    for (let i = 0; i < n; i++) {
      const k = rnd ? 0.85 + 0.3 * rnd() : 1;
      a[i * 3] = c.r * k; a[i * 3 + 1] = c.g * k; a[i * 3 + 2] = c.b * k;
    }
    g.setAttribute("color", new THREE.BufferAttribute(a, 3));
    return g;
  };
  const put = (parent: THREE.Object3D, parts: THREE.BufferGeometry[], m: THREE.Material = mat): THREE.Mesh => {
    const g = kit.merge(parts);
    for (const p of parts) p.dispose();
    if (!g) throw new Error("kgw_sasquatch_world: sign merge failed");
    geos.push(g);
    const mesh = new THREE.Mesh(g, m);
    parent.add(mesh);
    kit.outline(mesh, 0.012);
    return mesh;
  };
  const rnd = kit.random(0x51a5);
  // a sapling snapped at head height: the stump, the pale splintered break, the top hanging down
  const branch = new THREE.Group();
  put(branch, [
    colored(new THREE.CylinderGeometry(0.045, 0.06, 1.7, 7, 1).translate(0, 0.85, 0), 0x5a4330, rnd),
    colored(new THREE.ConeGeometry(0.05, 0.16, 6).translate(0, 1.76, 0), 0xd9c08c),
    colored(new THREE.CylinderGeometry(0.03, 0.045, 1.2, 7, 1).translate(0, -0.6, 0).rotateZ(2.6).translate(0.02, 1.7, 0), 0x5a4330, rnd),
    colored(new THREE.ConeGeometry(0.035, 0.12, 6).rotateZ(Math.PI).translate(0.02, 1.62, 0), 0xd9c08c),
    colored(new THREE.SphereGeometry(0.22, 7, 5).scale(1.2, 0.6, 1).translate(0.6, 0.7, 0), 0x2f5a2a, rnd),
  ]);
  // a careful stack of river stones, biggest at the bottom
  const stones = (s: number): THREE.BufferGeometry[] => {
    const out: THREE.BufferGeometry[] = [];
    let y = 0;
    for (let i = 0; i < 4; i++) {
      const r = (0.27 - i * 0.055) * s, hgt = r * 0.55;
      out.push(colored(new THREE.SphereGeometry(1, 9, 6).scale(r, hgt, r * 0.85).rotateY(i * 1.3).translate((rnd() - 0.5) * 0.04, y + hgt, 0), 0x8a8a84, rnd));
      y += hgt * 1.8;
    }
    return out;
  };
  const rocks = new THREE.Group();
  put(rocks, stones(1));
  // the warning: a board on a post, carved and smeared with mud
  const boardTex = kit.canvasTexture(512, 200, (c) => {
    c.fillStyle = "#5c4129";
    c.fillRect(0, 0, 512, 200);
    for (let i = 0; i < 14; i++) { // the grain
      c.strokeStyle = `rgba(30,18,8,${0.18 + 0.12 * (i % 3)})`;
      c.lineWidth = 2;
      c.beginPath();
      c.moveTo(0, 12 + i * 13 + Math.sin(i) * 4);
      c.bezierCurveTo(170, 6 + i * 13, 340, 20 + i * 13, 512, 10 + i * 13);
      c.stroke();
    }
    c.font = "bold 74px Georgia, 'Times New Roman', serif";
    c.textAlign = "center";
    c.textBaseline = "middle";
    c.lineWidth = 9;
    c.strokeStyle = "#24160b";
    c.strokeText("LEAVE ME BE", 256, 104);
    c.fillStyle = "#efd6a4";
    c.fillText("LEAVE ME BE", 256, 104);
    // two muddy hand prints and a smear
    c.fillStyle = "rgba(38,24,12,0.85)";
    for (const [hx, hy, s] of [[60, 160, 1], [452, 44, -1]] as const) {
      c.beginPath();
      c.ellipse(hx, hy, 22, 26, 0, 0, TAU);
      c.fill();
      for (let f = 0; f < 4; f++) {
        c.beginPath();
        c.ellipse(hx - 18 + f * 12, hy - 34 * s, 5, 14, (f - 1.5) * 0.15, 0, TAU);
        c.fill();
      }
    }
    c.fillRect(300, 168, 120, 9);
  });
  const boardMat = kit.toon({ color: 0xffffff, map: boardTex, emissive: 0x2a1c10, emissiveIntensity: 0.6 }, false);
  const warning = new THREE.Group();
  put(warning, [
    colored(new THREE.BoxGeometry(0.11, 1.5, 0.11).translate(0, 0.75, -0.06), 0x4b3522, rnd),
    colored(new THREE.BoxGeometry(1.14, 0.46, 0.05).translate(0, 1.28, -0.04), 0x4b3522),
  ]);
  const board = new THREE.Mesh(new THREE.PlaneGeometry(1.1, 0.42), boardMat);
  geos.push(board.geometry);
  board.position.set(0, 1.28, -0.012);
  warning.add(board);
  const foot = new THREE.Group();
  foot.position.set(0.45, 0, 0.25);
  put(foot, stones(0.7));
  warning.add(foot);
  return { branch, rocks, warning, boardTex, boardMat };
}

// ------------------------------------------------------------------------------------------------ the world

export function createSasquatchWorld(h: SqHost): KgwSasquatchWorld {
  const model: KgwSasquatchModel = buildSasquatch(h.kit, { tier: h.tier, seed: 19 });
  model.group.visible = false;
  h.scene.add(model.group);
  const geos: THREE.BufferGeometry[] = [];
  const mats: THREE.Material[] = [];

  // prints
  const printGeo = footprintGeometry(h.kit);
  const fade = new THREE.InstancedBufferAttribute(new Float32Array(PRINT_MAX), 1);
  fade.setUsage(THREE.DynamicDrawUsage);
  printGeo.setAttribute("aFade", fade);
  geos.push(printGeo);
  const printMat = new THREE.ShaderMaterial({
    vertexShader: PRINT_VS, fragmentShader: PRINT_FS, transparent: true, depthWrite: false, fog: true, side: THREE.DoubleSide,
    polygonOffset: true, polygonOffsetFactor: -2, polygonOffsetUnits: -2,
    uniforms: THREE.UniformsUtils.merge([THREE.UniformsLib.fog, {
      uMud: { value: new THREE.Color(0x0c0907) }, uRim: { value: new THREE.Color(0xc4aa82) }, uOpacity: { value: 0.95 }, uSheen: { value: 0.06 },
    }]),
  });
  mats.push(printMat);
  const prints = new THREE.InstancedMesh(printGeo, printMat, PRINT_MAX);
  prints.instanceMatrix.setUsage(THREE.DynamicDrawUsage);
  prints.frustumCulled = false;
  prints.renderOrder = 1;
  prints.name = "kgw-sasquatch-prints";
  const zero = new THREE.Matrix4().makeScale(0, 0, 0);
  for (let i = 0; i < PRINT_MAX; i++) prints.setMatrixAt(i, zero);
  h.scene.add(prints);

  // signs
  const signMat = h.kit.toon({ color: 0xffffff }, false);
  signMat.vertexColors = true;
  mats.push(signMat);
  const S = signsOf(h.kit, signMat, geos);
  mats.push(S.boardMat);
  S.branch.visible = S.rocks.visible = S.warning.visible = false;
  h.scene.add(S.branch, S.rocks, S.warning);

  // state
  let sim: SqSim | null = null;
  let onSave: ((s: SasquatchSave) => void) | null = null;
  let onEvent: ((kind: SqNotice, loot: readonly SqLoot[] | null) => void) | null = null;
  let roamFor: RoamWorld | null = null;
  let seeded = false;
  let lastHead = -1, lastN = -1, fadeT = 1;
  let shakeOn = false;
  const shakeOff = new THREE.Vector3();
  let houseShook = false;
  let steps = 0, carrying = false, humT = 0, rumbleT = 8, sipPrev = 0;
  /** Where the seeded trail turns past the house (the demo walks there to see it). */
  let trailMid: SqPoint | null = null;
  /** What the last forced beat aimed at (the probe's). */
  let staged: SqProbe["staged"] = null;
  const lastNear = { id: -1 };
  const av = { x: 0, z: 0 };
  const w: { -readonly [K in keyof SqWorld]: SqWorld[K] } = {
    ax: 0, az: 0, inCabin: false, hunting: false, avatarRun: 0, camX: 0, camZ: 0, fwdX: 0, fwdZ: 1, fireLit: false, spitFood: false,
  };
  const pin: SqPoseIn = { mode: "hidden", speed: 0, phase: 0, t: 0, peek: 0, side: 1, react: null, face: "wary", carry: false, wave: false, hum: 0 };
  const m4 = new THREE.Matrix4(), qY = new THREE.Quaternion(), pV = new THREE.Vector3(), sV = new THREE.Vector3(), camDir = new THREE.Vector3();
  const heard: SqHeard = { gain: 0, pan: 0 };

  /** The world's spots, from the scene now. */
  function placeOf(): SqPlace {
    const roam = h.roam();
    const H = h.house, m = 0.5;
    const house: SqBox = { minX: H.minX - m, maxX: H.maxX + m, minZ: H.minZ - m, maxZ: H.maxZ + m };
    const inHouse = (x: number, z: number): boolean => x > house.minX && x < house.maxX && z > house.minZ && z < house.maxZ;
    const cover: SqCover[] = [];
    for (const c of h.trunks()) cover.push({ x: c.x, z: c.z, r: c.r });
    for (const [x, z] of [[house.minX - 0.3, house.minZ - 0.3], [house.maxX + 0.3, house.minZ - 0.3], [house.minX - 0.3, house.maxZ - 1.5], [house.maxX + 0.3, house.maxZ - 1.5]] as const) cover.push({ x, z, r: 0 });
    const ring = h.island ? { cx: ISLAND.cx, cz: ISLAND.cz, r: ISLAND.radius - 16 } : { cx: 0, cz: h.grove.cz, r: h.grove.r - 4 };
    const edges: SqPoint[] = [];
    for (let i = 0; i < EDGE_N; i++) {
      const a = (i / EDGE_N) * TAU;
      for (const k of [1, 0.85, 0.7]) {
        const x = ring.cx + Math.sin(a) * ring.r * k, z = ring.cz + Math.cos(a) * ring.r * k;
        if (roam.land(x, z) && !inHouse(x, z)) { edges.push({ x, z }); break; }
      }
    }
    const water = h.island ? { cx: ISLAND.bay.cx, cz: ISLAND.bay.cz, rx: ISLAND.bay.r, rz: ISLAND.bay.r } : { cx: LAKE.cx, cz: LAKE.cz, rx: LAKE.rx, rz: LAKE.rz };
    const shore: SqSpot[] = [];
    for (let i = 0; i < SHORE_N; i++) {
      const a = (i / SHORE_N) * TAU;
      const x = water.cx + Math.sin(a) * water.rx * 1.07, z = water.cz + Math.cos(a) * water.rz * 1.07;
      if (Math.abs(x) < 2.8 || !roam.land(x, z) || inHouse(x, z)) continue; // clear of the dock or the pier
      shore.push({ x, z, yaw: Math.atan2(water.cx - x, water.cz - z) });
    }
    const midZ = (H.minZ + H.maxZ) / 2 - 1.5;
    const walls: SqSpot[] = [
      { x: (H.minX + H.maxX) / 2 - 1, z: H.minZ - 0.85, yaw: 0 },
      { x: H.minX - 0.85, z: midZ, yaw: Math.PI / 2 },
      { x: H.maxX + 0.85, z: midZ, yaw: -Math.PI / 2 },
    ];
    const door: SqSpot = { x: 0, z: H.maxZ + 0.9, yaw: Math.PI };
    const sign: SqSpot = { x: 1.9, z: H.maxZ + 0.6, yaw: 0 };
    const seat = benchSeat();
    return { cover, edges, shore, house, walls, door, sign, seat, water, land: (x, z) => roam.land(x, z) };
  }

  /** Its bench at the fire: the pit's seats come in pairs, one pair per log bench; the avatar sits at the lake-side seat
   *  (the one with the greatest z: kgw_scene fireSeat), so it takes the middle of the other lake-side bench, across the
   *  flames from the avatar and both in the fire seat's view, facing the fire. */
  function benchSeat(): SqSpot & { y: number } {
    const S = h.seats(), F = h.fireAt;
    let mine = 0;
    for (let i = 1; i < S.length; i++) if (S[i]!.z > S[mine]!.z) mine = i;
    let best = -1;
    for (let b = 0; b + 1 < S.length; b += 2) {
      if (b === mine - (mine % 2)) continue;
      if (best < 0 || S[b]!.z + S[b + 1]!.z > S[best]!.z + S[best + 1]!.z) best = b;
    }
    if (best < 0) return { x: F.x, z: F.z - 2.1, y: 0.45, yaw: 0 };
    const x = F.x + (S[best]!.x + S[best + 1]!.x) / 2, z = F.z + (S[best]!.z + S[best + 1]!.z) / 2;
    return { x, z, y: S[best]!.y, yaw: Math.atan2(F.x - x, F.z - z) };
  }

  /** The listener's view of (x, z): its level by distance and its pan. */
  function hear(x: number, z: number, y = 1.2): SqHeard {
    const c = h.camera.position;
    const dx = x - c.x, dy = y - c.y, dz = z - c.z;
    const d = Math.hypot(dx, dy, dz);
    heard.gain = Math.min(1, 1.3 / (1 + (d / 10) ** 2));
    h.camera.getWorldDirection(camDir);
    // the camera's right on the ground: (-fwd.z, fwd.x)
    const rx = -camDir.z, rz = camDir.x, rl = Math.hypot(rx, rz) || 1;
    heard.pan = d > 0.5 ? ((dx * rx + dz * rz) / rl / d) * 0.9 : 0;
    return heard;
  }

  function seedSigns(s: SqSim): void {
    seeded = true;
    // the old trail: out of the woods behind the house, past its workshop side (away from the fire pit) and down to a
    // drinking spot on the shore
    const e = s.place.edges, sh = s.place.shore, H = s.place.house;
    if (!e.length || !sh.length) return;
    const mx = H.maxX + 4, mz = (H.minZ + H.maxZ) / 2;
    const near = <T extends SqPoint>(list: readonly T[], x: number, z: number): T => {
      let best = list[0]!;
      for (const p of list) if (Math.hypot(p.x - x, p.z - z) < Math.hypot(best.x - x, best.z - z)) best = p;
      return best;
    };
    const from = near(e, mx + 4, H.minZ - 24);
    const to = near(sh.filter((p) => p.x > 3).length ? sh.filter((p) => p.x > 3) : sh, mx, mz);
    seedTrail(s, from.x, from.z, mx, mz, 90);
    seedTrail(s, mx, mz, to.x, to.z, 60);
    trailMid = { x: mx, z: mz };
    const sg = s.signs;
    const [b, r] = [sg[0], sg[3] ?? sg[1]];
    if (b) { S.branch.position.set(b.x, h.ground(b.x, b.z), b.z); S.branch.rotation.y = b.yaw; S.branch.visible = true; }
    if (r) { S.rocks.position.set(r.x, h.ground(r.x, r.z), r.z); S.rocks.rotation.y = r.yaw; S.rocks.visible = true; }
  }

  function paintWarning(s: SqSim): void {
    const wn = s.save.warn;
    S.warning.visible = !!wn;
    if (wn) { S.warning.position.set(wn.x, h.ground(wn.x, wn.z), wn.z); S.warning.rotation.y = wn.yaw; }
  }

  function save(s: SqSim): void {
    if (!s.dirty) return;
    s.dirty = false;
    paintWarning(s);
    onSave?.(s.save);
  }

  function handle(s: SqSim, e: SqEvent): void {
    switch (e.kind) {
      case "step": {
        const run = s.state === "run";
        const at = hear(e.x, e.z, 0.2);
        playSqStep(at, e.power);
        if (run) { steps++; playSqHuff(hear(e.x, e.z, 2), 0.9, steps % 4 === 0); }
        break;
      }
      case "thud": {
        playSqThud(e.power);
        if (h.motion) h.cabin().ringBell();
        if (e.power >= 1 || s.thuds === 1) h.startle();
        break;
      }
      case "whoop": playSqWhoop(hear(e.x, e.z, 2)); break;
      case "react": {
        const at = hear(e.x, e.z, 2);
        if (e.react === "catch") { playSqSnap(at); window.setTimeout(() => playSqRoar(hear(s.x, s.z, 2)), 650); } else if (e.react === "glance") playSqRoar(at);
        else playSqHuff(at, 1, true);
        onEvent?.("react", null);
        break;
      }
      case "steal": carrying = true; onEvent?.("steal", null); break;
      case "warn": onEvent?.("warn", null); break;
      case "hide": carrying = false; steps = 0; break;
      case "appear": onEvent?.("appear", null); break;
      case "sit": playSqRumble(hear(e.x, e.z, 1.5)); rumbleT = 10; onEvent?.("sit", null); break;
      case "return": onEvent?.("return", e.loot); break;
    }
  }

  function poseNow(s: SqSim): void {
    const st = s.state;
    pin.mode = st === "hidden" ? "hidden" : st === "run" || st === "walk" ? "stand" : st;
    pin.speed = s.speed;
    pin.phase = s.phase;
    pin.t = s.t;
    pin.peek = peekOut(s);
    pin.side = s.side;
    pin.react = s.react;
    pin.face = faceOf(s);
    pin.carry = carrying;
    pin.wave = st === "sit" && (s.t < 3 || s.t % 9 < 2.2);
    pin.hum = humT > 0 ? Math.min(1, humT / 0.3) : 0;
  }

  function writePrints(s: SqSim): void {
    if (s.printHead !== lastHead || s.printN !== lastN) {
      lastHead = s.printHead; lastN = s.printN;
      const p = s.prints;
      for (let i = 0; i < s.printN; i++) {
        const o = i * PRINT_F;
        const x = p[o]!, z = p[o + 1]!;
        pV.set(x, h.ground(x, z) + 0.012, z);
        qY.setFromAxisAngle(THREE.Object3D.DEFAULT_UP, p[o + 2]!);
        sV.set(p[o + 3]! < 0 ? -1 : 1, 1, 1);
        prints.setMatrixAt(i, m4.compose(pV, qY, sV));
      }
      prints.instanceMatrix.needsUpdate = true;
      fadeT = 1;
    }
    if (fadeT < 0.5) return;
    fadeT = 0;
    const p = s.prints, a = fade.array as Float32Array;
    for (let i = 0; i < PRINT_MAX; i++) {
      if (i >= s.printN) { a[i] = 0; continue; }
      const age = s.clock - p[i * PRINT_F + 4]!;
      const u = Math.min(1, Math.max(0, (age - PRINT_LIFE * 0.55) / (PRINT_LIFE * 0.45)));
      a[i] = age < 0 ? 1 : 1 - u * u * (3 - 2 * u);
    }
    fade.needsUpdate = true;
  }

  function world(): SqWorld {
    const has = h.avatarAt(av);
    w.ax = has ? av.x : 1e4;
    w.az = has ? av.z : 1e4;
    w.inCabin = h.inCabin();
    w.hunting = h.hunting();
    w.avatarRun = h.avatarRun();
    const c = h.camera.position;
    w.camX = c.x; w.camZ = c.z;
    h.camera.getWorldDirection(camDir);
    const l = Math.hypot(camDir.x, camDir.z) || 1;
    w.fwdX = camDir.x / l; w.fwdZ = camDir.z / l;
    w.fireLit = h.fireLit();
    w.spitFood = h.spitFood();
    return w;
  }

  function ready(): SqSim | null {
    const s = sim;
    if (!s) return null;
    const r = h.roam();
    if (r !== roamFor) {
      roamFor = r;
      s.place = placeOf();
      if (!seeded) seedSigns(s);
    }
    return s;
  }

  return {
    connect(o) {
      onSave = o.onSave;
      onEvent = o.onEvent;
      roamFor = h.roam();
      sim = newSasquatch(placeOf(), o.save, sqRand(o.seed));
      seeded = false;
      lastHead = lastN = -1;
      carrying = false;
      seedSigns(sim);
      paintWarning(sim);
    },
    befriend(speciesId) {
      const s = sim;
      if (!s) return false;
      const next = befriend(s.save, speciesId);
      if (next === s.save) return false;
      s.save = next;
      s.grudge = -1;
      s.dirty = true;
      save(s);
      return true;
    },
    keep(loot) {
      const s = sim;
      if (!s || !loot.length) return;
      const next = stashLoot(s.save, loot);
      if (next === s.save) return;
      s.save = next;
      s.dirty = true;
      save(s);
    },
    update(t, dt) {
      const s = ready();
      if (!s) return;
      const n = stepSasquatch(s, dt, world());
      for (let i = 0; i < n; i++) handle(s, s.ev[i]!);
      save(s);
      if (humT > 0) humT = Math.max(0, humT - dt);
      if (s.state === "sit" && (rumbleT -= dt) <= 0) { rumbleT = 12 + 8 * Math.random(); playSqRumble(hear(s.x, s.z, 1.5)); }
      if (s.state === "drink") {
        const c = (s.t / 3.2) % 1;
        if (sipPrev < 0.5 && c >= 0.5) playSqSip(hear(s.x, s.z, 0.5));
        sipPrev = c;
      }
      poseNow(s);
      if (s.state !== "hidden") {
        model.group.position.set(s.x, s.state === "sit" ? 0 : h.ground(s.x, s.z), s.z);
        model.group.rotation.y = s.yaw;
      }
      // by a lit fire its warm light is enough: no night lift on the coat there (it read as a red rim)
      const nearFire = w.fireLit && Math.hypot(s.x - h.fireAt.x, s.z - h.fireAt.z) < 7;
      model.setGlow(h.day?.() ? 0.6 : 1, nearFire ? 0 : 1);
      model.pose(pin, t, dt, h.motion);
      writePrints(s);
      fadeT += dt;
      // the house shakes a little after a thud (motion only), then stands still again
      const cab = h.cabin().group;
      const amp = shakeOf(s, h.motion);
      if (amp > 0) {
        cab.position.set(Math.sin(t * 71) * amp * 0.25, 0, Math.sin(t * 53 + 1) * amp * 0.2);
        houseShook = true;
      } else if (houseShook) {
        cab.position.set(0, 0, 0);
        houseShook = false;
      }
    },
    afterAvatar() {
      const s = sim;
      const g = h.avatarGroup();
      if (!s || !g) return;
      const k = startleOf(s);
      if (k <= 0) return;
      // a jump on its feet, a smaller jolt seated; a slight flinch only with motion off
      const hop = !h.motion ? 0.03 : h.seated() ? 0.06 : 0.2;
      g.position.y += hop * k;
    },
    preRender() {
      const s = sim;
      const amp = s ? shakeOf(s, h.motion) : 0;
      if (amp <= 0) return;
      const t = s!.clock;
      shakeOff.set(Math.sin(t * 63) * amp, Math.sin(t * 79 + 2) * amp * 0.7, Math.sin(t * 57 + 4) * amp);
      h.camera.position.add(shakeOff);
      shakeOn = true;
    },
    postRender() {
      if (!shakeOn) return;
      h.camera.position.sub(shakeOff);
      shakeOn = false;
    },
    arrow(id, x0, y0, z0, x1, y1, z1) {
      const s = sim;
      if (!s) return null;
      const hit = arrowTest(s, x0, y0, z0, x1, y1, z1);
      if (hit === 0 || (hit === 1 && lastNear.id === id)) return null;
      if (hit === 1) lastNear.id = id;
      const r = shotAt(s, hit === 2 ? "body" : "near", world());
      if (!r) return null;
      const n = s.evN;
      for (let i = 0; i < n; i++) handle(s, s.ev[i]!);
      s.evN = 0;
      save(s);
      const cue = r === "catch" ? "It caught your arrow and snapped it in two!" : r === "glance" ? "The arrow bounced off its shaggy hide!" : "It ducked your arrow!";
      return { cue, stop: hit === 2 };
    },
    share() {
      const s = sim;
      if (!s || !shareMeal(s)) return false;
      save(s);
      playSqRumble(hear(s.x, s.z, 1.5));
      return true;
    },
    harp(nt) {
      const s = sim;
      if (!s || !nt || s.state !== "sit") return;
      humT = 0.6;
      playSqHum(hear(s.x, s.z, 1.5), 440 * 2 ** ((midiOf(nt) - 69) / 12));
    },
    force(kind) {
      const s = ready();
      if (!s) return false;
      const wv = world();
      const ok = forceSasquatch(s, kind, wv);
      const cv = ok && s.cover >= 0 ? s.place.cover[s.cover] : undefined;
      staged = {
        kind, ok, at: [s.x, s.z], path: Array.from(s.path.subarray(s.pathAt * 2, s.pathN * 2)),
        cover: cv ? { x: cv.x, z: cv.z, r: cv.r } : null, camera: [wv.camX, wv.camZ, wv.fwdX, wv.fwdZ],
      };
      for (let i = 0; i < s.evN; i++) handle(s, s.ev[i]!);
      s.evN = 0;
      if (kind === "hide") carrying = false;
      save(s);
      return ok;
    },
    probe() {
      const s = sim;
      if (!s) return null;
      const mp = model.probe();
      let vis = 0;
      const a = fade.array as Float32Array;
      for (let i = 0; i < s.printN; i++) if (a[i]! > 0.05) vis++;
      model.group.updateMatrixWorld(true);
      const b = new THREE.Box3().setFromObject(model.group);
      world(); // the camera's forward and the avatar now
      const c = h.camera.position, has = h.avatarAt(av);
      return {
        state: s.state, x: s.x, z: s.z, y: model.group.position.y, yaw: s.yaw, speed: s.speed, face: mp.face, blueEyes: mp.blueEyes, carry: mp.carry, arrow: mp.arrow,
        prints: s.printN, visiblePrints: vis, signs: (S.branch.visible ? 1 : 0) + (S.rocks.visible ? 1 : 0), warnSign: S.warning.visible,
        shake: shakeOf(s, h.motion), startle: startleOf(s), grudge: s.grudge, save: s.save, tris: model.tris, peek: peekOut(s), phase: s.phase,
        t: s.t, avatarRun: h.avatarRun(), runSpeed: sqRunSpeed(h.avatarRun()), printAt: trailMid ? [trailMid.x, trailMid.z] : null,
        visible: model.group.visible, box: { min: [b.min.x, b.min.y, b.min.z], max: [b.max.x, b.max.y, b.max.z] }, height: b.isEmpty() ? 0 : b.max.y - b.min.y,
        camera: { pos: [c.x, c.y, c.z], fwd: [w.fwdX, w.fwdZ] }, avatar: has ? [av.x, av.z] : null, staged,
      };
    },
    dispose() {
      model.dispose();
      prints.removeFromParent();
      prints.dispose();
      h.scene.remove(S.branch, S.rocks, S.warning);
      S.boardTex.dispose();
      for (const g of geos) g.dispose();
      for (const m of mats) m.dispose();
      if (houseShook) h.cabin().group.position.set(0, 0, 0);
      sim = null;
    },
  };
}
