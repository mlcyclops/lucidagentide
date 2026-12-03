// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_hunt_gfx.ts - P-WORLDS.KG16 (ADR-0721): the hunting graphics in the Knowledge World. The rules
// (kgw_hunt_model.ts) hand a HuntView each frame; this draws it: one animal model per animal id (kgw_animals.ts, made
// on first sight, freed once it has faded out), a pool of arrows (a wood shaft, a steel broadhead, red and white
// fletching and a nock, laid along the flight, trailing a few fading dots while they fly; a stuck arrow stands where
// it landed and fades out before ARROW_FADE_S), a burst of gold stars and green leaves at the body of an animal an
// arrow hits (no blood: the animal just lies down), the predicted path as camera-facing dots that fade along it and a
// gently pulsing gold ring on the ground under the locked target.
//
// The bow is its own group (`bow`), not in `group`: the scene parents it to the avatar's hand. A recurve about 1.1
// tall: grip at the origin, limbs along +Y and -Y with the tips curled toward +Z, the string on the -Z side
// (BOW_REST_Z behind the grip line at rest). setDraw(d) pulls the nock back to BOW_DRAW_Z at full draw (the string
// turns into a V), bends the limbs and shows the nocked arrow.
//
// Every effect dot (path, trails, bursts) is one Points draw in an additive shader; arrows and the bow wear the kit's
// toon materials and ink hulls. update() allocates nothing.

import * as THREE from "three";
import { buildAnimal, type KgwAnimal } from "./kgw_animals.ts";
import { GAME_BODY, type AnimalView, type ArrowState, type ArrowView, type HuntView } from "./kgw_camp_types.ts";
import type { FishStyle } from "./kgw_fishing_model.ts";
import { ARROW_FADE_S, GONE_S, GRAVITY } from "./kgw_hunt_model.ts";
import type { KgwPart } from "./kgw_parts.ts";
import type { PerfTier } from "./perf_tier.ts";
import type { WorldKit } from "./viz_world_api.ts";

export interface KgwHuntGfx extends KgwPart {
  /** The latest view (or null: the hunt is closed); update() draws it. */
  sync(v: HuntView | null): void;
  /** The bow (grip at the origin), for the scene to parent to the avatar; not a child of `group`. */
  readonly bow: THREE.Group;
  /** 0..1 how far the string is drawn. */
  setDraw(d: number): void;
  /** The grip's world position (into out). */
  bowGrip(out: THREE.Vector3): THREE.Vector3;
  /** The nock point's world position on the string (into out). */
  bowNock(out: THREE.Vector3): THREE.Vector3;
  probe(): { animals: number; arrows: number; path: boolean };
}

/** The hunting effects (arrows, bursts, dots, ring, bow) stay under this many triangles, beyond the animals. */
export const HUNT_FX_TRI_BUDGET = 3000;
/** An arrow's length (tip at its origin, nock ARROW_L behind along -Z). */
export const ARROW_L = 0.72;
/** The nock point's local z at rest and at full draw. */
export const BOW_REST_Z = -0.12;
export const BOW_DRAW_Z = -0.45;
/** The nock point's height on the string (the arrow rides just above the hand). */
export const BOW_NOCK_Y = 0.045;

// The limbs hinge at the riser's ends; each limb curve runs LIMB_Y up from its pivot and the string ties on at
// (ANCHOR_Y, BOW_REST_Z) in the pivot's frame, just behind the curl.
const PIVOT_Y = 0.09;
const LIMB_Y = 0.468;
const ANCHOR_Y = 0.425;
/** How far each limb bends at full draw (rad). */
const BEND = 0.14;
/** The nocked arrow passes the riser this far to its side. */
const ARROW_SIDE = 0.03;

const ARROW_POOL = 24;
const TRAIL_N = 5;
/** Seconds of flight between trail dots. */
const TRAIL_GAP = 0.03;
const PATH_DOTS = 40;
const BURSTS = 4;
const BURST_LIFE = 0.8;
/** A stuck arrow fades over its last this many seconds. */
const FADE_LAST = 1;
/** A stuck arrow's tip sinks this far into the ground along its flight. */
const BURY = 0.08;
const TAU = Math.PI * 2;

const INK_BOW = 0.006;
const INK_ARROW = 0.003;

const COL_WOOD = 0x9a6334; // a honey-colored recurve: the darker wood was lost against the night grass
const COL_LEATHER = 0x7a4526;
const COL_STRING = 0xece4cc;
const COL_SHAFT = 0xc89d62;
const COL_STEEL = 0xb9c3cc;
const COL_NOCK = 0xf0c419;
const COL_FLETCH = 0xd63a2f;
const COL_COCK = 0xf4f1ea;
const COL_RING = 0xffc83a;

// The effect dots, in linear rgb (additive: black is invisible).
const STAR_R = 1.0, STAR_G = 0.8, STAR_B = 0.28;
const LEAF_R = 0.3, LEAF_G = 0.8, LEAF_B = 0.25;
const LEAF2_R = 0.62, LEAF2_G = 0.88, LEAF2_B = 0.2;
const PATH_R = 1.0, PATH_G = 0.92, PATH_B = 0.6;
const TRAIL_R = 1.0, TRAIL_G = 0.95, TRAIL_B = 0.82;

const SHAPE_STAR = 0, SHAPE_LEAF = 1, SHAPE_DOT = 2;

const SPARK_VS = /* glsl */`
attribute float aSize; attribute vec3 aColor; attribute float aShape; attribute float aSpin;
uniform float scale;
varying vec3 vColor; varying float vShape; varying float vSpin;
void main() {
  vec4 mv = modelViewMatrix * vec4(position, 1.0);
  vColor = aColor; vShape = aShape; vSpin = aSpin;
  gl_PointSize = aSize * scale / max(0.5, -mv.z);
  gl_Position = projectionMatrix * mv;
}`;
const SPARK_FS = /* glsl */`
varying vec3 vColor; varying float vShape; varying float vSpin;
void main() {
  if (vColor.r + vColor.g + vColor.b < 0.004) discard;
  vec2 p = (gl_PointCoord - 0.5) * 2.0;
  float c = cos(vSpin), s = sin(vSpin);
  p = vec2(c * p.x - s * p.y, s * p.x + c * p.y);
  float r = length(p);
  float a;
  if (vShape < 0.5) {
    float edge = 0.55 + 0.35 * cos(5.0 * atan(p.y, p.x));
    a = max(1.0 - smoothstep(edge - 0.1, edge, r), 0.3 * max(0.0, 1.0 - r));
  } else if (vShape < 1.5) {
    float w = 0.42 * max(0.0, 1.0 - p.y * p.y);
    a = (1.0 - smoothstep(w - 0.08, w, abs(p.x))) * (0.55 + 0.45 * smoothstep(0.0, 0.06, abs(p.x)));
  } else {
    a = pow(max(0.0, 1.0 - r), 1.5);
  }
  if (a < 0.01) discard;
  gl_FragColor = vec4(vColor * a, 1.0);
}`;

interface ArrowSlot {
  readonly idx: number;
  readonly mesh: THREE.Mesh<THREE.BufferGeometry, THREE.Material>;
  readonly hull: THREE.Mesh;
  /** Its own see-through copy, worn while it fades. */
  readonly fade: THREE.MeshToonMaterial;
  /** The arrow id it draws, or -1 (free). */
  id: number;
  /** The update stamp it was last seen at. */
  seen: number;
  /** Its state last frame (null: just assigned). */
  state: ArrowState | null;
  fly: boolean;
}

interface HerdEntry { readonly id: number; readonly anim: KgwAnimal }

const NO_ANIMALS: readonly AnimalView[] = [];
const NO_ARROWS: readonly ArrowView[] = [];
const NO_PATH: readonly number[] = [];

const _col = new THREE.Color();
const _v = new THREE.Vector3();
const _top = new THREE.Vector3();
const _bot = new THREE.Vector3();
const _nock = new THREE.Vector3();
const _Y = new THREE.Vector3(0, 1, 0);
const _Z = new THREE.Vector3(0, 0, 1);

/** Paint a whole geometry one vertex color. */
function tint(g: THREE.BufferGeometry, hex: number): THREE.BufferGeometry {
  const n = g.getAttribute("position").count, a = new Float32Array(n * 3);
  _col.set(hex);
  for (let i = 0; i < n; i++) { a[i * 3] = _col.r; a[i * 3 + 1] = _col.g; a[i * 3 + 2] = _col.b; }
  g.setAttribute("color", new THREE.BufferAttribute(a, 3));
  return g;
}

/** One flat fletching vane in the plane of the shaft at angle phi about +Z, from zb (back) to zf (front). */
function vane(phi: number, zb: number, zf: number, hex: number): THREE.BufferGeometry {
  const cx = Math.cos(phi), cy = Math.sin(phi);
  const P: readonly (readonly [number, number])[] = [[0.005, zb], [0.03, zb + 0.02], [0.027, zf - 0.05], [0.005, zf]];
  const order = [0, 1, 2, 0, 2, 3];
  const pos = new Float32Array(18), nor = new Float32Array(18);
  for (let k = 0; k < 6; k++) {
    const [r, z] = P[order[k]!]!;
    pos[k * 3] = cx * r; pos[k * 3 + 1] = cy * r; pos[k * 3 + 2] = z;
    nor[k * 3] = -cy; nor[k * 3 + 1] = cx; nor[k * 3 + 2] = 0;
  }
  const g = new THREE.BufferGeometry();
  g.setAttribute("position", new THREE.BufferAttribute(pos, 3));
  g.setAttribute("normal", new THREE.BufferAttribute(nor, 3));
  return tint(g, hex);
}

/** Lay a unit stick (a cylinder spanning y 0..1) from a to b. */
function span(m: THREE.Object3D, a: THREE.Vector3, b: THREE.Vector3): void {
  m.position.copy(a);
  _v.subVectors(b, a);
  const len = _v.length();
  if (len < 1e-6) { m.scale.set(1, 1e-6, 1); return; }
  m.quaternion.setFromUnitVectors(_Y, _v.multiplyScalar(1 / len));
  m.scale.set(1, len, 1);
}

function findAnimal(list: readonly AnimalView[], id: number): AnimalView | null {
  for (let i = 0; i < list.length; i++) if (list[i]!.id === id) return list[i]!;
  return null;
}

function findArrow(list: readonly ArrowView[], id: number): ArrowView | null {
  for (let i = 0; i < list.length; i++) if (list[i]!.id === id) return list[i]!;
  return null;
}

export function createHuntGfx(kit: WorldKit, o: { tier: PerfTier; style: FishStyle }): KgwHuntGfx {
  const low = o.tier === "minimal" || o.tier === "reduced";
  const geos: THREE.BufferGeometry[] = [];
  const mats: THREE.Material[] = [];
  const keepG = <G extends THREE.BufferGeometry>(g: G): G => { geos.push(g); return g; };
  const keepM = <M extends THREE.Material>(m: M): M => { mats.push(m); return m; };
  const merge = (parts: THREE.BufferGeometry[]): THREE.BufferGeometry => {
    const g = kit.merge(parts);
    if (!g) throw new Error("kgw_hunt_gfx: geometry merge failed");
    return keepG(g);
  };

  const group = new THREE.Group();
  group.name = "kgw-hunt";
  const bow = new THREE.Group();
  bow.name = "kgw-bow";

  // ---- the arrow: tip at the origin pointing +Z, nock ARROW_L behind; the ink hull skips the flat vanes
  const rs = low ? 4 : 5;
  const head = tint(new THREE.ConeGeometry(0.014, 0.065, rs, 1, true).rotateX(Math.PI / 2).translate(0, 0, -0.0325), COL_STEEL);
  const shaft = tint(new THREE.CylinderGeometry(0.0055, 0.0055, ARROW_L - 0.06, rs, 1, true)
    .rotateX(Math.PI / 2).translate(0, 0, -(0.06 + (ARROW_L - 0.06) / 2)), COL_SHAFT);
  const nock = tint(new THREE.CylinderGeometry(0.0075, 0.0065, 0.024, rs, 1, true).rotateX(Math.PI / 2).translate(0, 0, -ARROW_L + 0.012), COL_NOCK);
  const zb = -ARROW_L + 0.035, zf = -ARROW_L + 0.16;
  const vanes = [0, 1, 2].map((k) => vane(Math.PI / 2 + (k * TAU) / 3, zb, zf, k === 0 ? COL_COCK : COL_FLETCH));
  const arrowGeo = merge([head, shaft, nock, ...vanes]);
  const arrowInkGeo = merge([head, shaft, nock]);
  for (const g of [head, shaft, nock, ...vanes]) g.dispose();
  const arrowMat = keepM(kit.toon({ color: 0xffffff, side: THREE.DoubleSide }, false));
  arrowMat.vertexColors = true;
  const arrowInk = kit.ink(INK_ARROW);
  const makeArrow = (): { mesh: THREE.Mesh<THREE.BufferGeometry, THREE.Material>; hull: THREE.Mesh } => {
    const mesh = new THREE.Mesh<THREE.BufferGeometry, THREE.Material>(arrowGeo, arrowMat);
    const hull = new THREE.Mesh(arrowInkGeo, arrowInk);
    hull.name = "ink";
    mesh.add(hull);
    return { mesh, hull };
  };

  const slots: ArrowSlot[] = [];
  for (let i = 0; i < ARROW_POOL; i++) {
    const { mesh, hull } = makeArrow();
    mesh.visible = false;
    const fade = keepM(kit.toon({ color: 0xffffff, side: THREE.DoubleSide, transparent: true, opacity: 1 }, false));
    fade.vertexColors = true;
    fade.depthWrite = false;
    group.add(mesh);
    slots.push({ idx: i, mesh, hull, fade, id: -1, seen: 0, state: null, fly: false });
  }

  // ---- the effect dots: path, then the trails, then the bursts, in one additive Points
  const BURST_P = low ? 10 : 16;
  const TRAIL0 = PATH_DOTS, BURST0 = TRAIL0 + ARROW_POOL * TRAIL_N;
  const SPARKS = BURST0 + BURSTS * BURST_P;
  const sPos = new Float32Array(SPARKS * 3), sSize = new Float32Array(SPARKS), sCol = new Float32Array(SPARKS * 3);
  const sShape = new Float32Array(SPARKS), sSpin = new Float32Array(SPARKS);
  const sparkGeo = keepG(new THREE.BufferGeometry());
  const posAttr = new THREE.BufferAttribute(sPos, 3).setUsage(THREE.DynamicDrawUsage);
  const sizeAttr = new THREE.BufferAttribute(sSize, 1).setUsage(THREE.DynamicDrawUsage);
  const colAttr = new THREE.BufferAttribute(sCol, 3).setUsage(THREE.DynamicDrawUsage);
  const shapeAttr = new THREE.BufferAttribute(sShape, 1).setUsage(THREE.DynamicDrawUsage);
  const spinAttr = new THREE.BufferAttribute(sSpin, 1).setUsage(THREE.DynamicDrawUsage);
  sparkGeo.setAttribute("position", posAttr);
  sparkGeo.setAttribute("aSize", sizeAttr);
  sparkGeo.setAttribute("aColor", colAttr);
  sparkGeo.setAttribute("aShape", shapeAttr);
  sparkGeo.setAttribute("aSpin", spinAttr);
  const sparkMat = keepM(new THREE.ShaderMaterial({
    vertexShader: SPARK_VS, fragmentShader: SPARK_FS, transparent: true, depthWrite: false, blending: THREE.AdditiveBlending,
    uniforms: { scale: { value: 600 } },
  }));
  const sparks = new THREE.Points(sparkGeo, sparkMat);
  sparks.frustumCulled = false;
  sparks.visible = false;
  sparks.renderOrder = 3;
  group.add(sparks);
  const dot = (i: number, x: number, y: number, z: number, size: number, r: number, g: number, b: number, shape: number, spin: number): void => {
    sPos[i * 3] = x; sPos[i * 3 + 1] = y; sPos[i * 3 + 2] = z;
    sSize[i] = size;
    sCol[i * 3] = r; sCol[i * 3 + 1] = g; sCol[i * 3 + 2] = b;
    sShape[i] = shape;
    sSpin[i] = spin;
  };
  const off = (i: number): void => { sSize[i] = 0; sCol[i * 3] = sCol[i * 3 + 1] = sCol[i * 3 + 2] = 0; };
  for (let i = 0; i < SPARKS; i++) off(i);

  // the bursts' particles: start velocity, spin, size and tone each, rolled when the burst starts
  const bAge = new Float32Array(BURSTS).fill(-1), bX = new Float32Array(BURSTS), bY = new Float32Array(BURSTS);
  const bZ = new Float32Array(BURSTS), bS = new Float32Array(BURSTS);
  const pVx = new Float32Array(BURSTS * BURST_P), pVy = new Float32Array(BURSTS * BURST_P), pVz = new Float32Array(BURSTS * BURST_P);
  const pSpin = new Float32Array(BURSTS * BURST_P), pSpinR = new Float32Array(BURSTS * BURST_P);
  const pSize = new Float32Array(BURSTS * BURST_P), pTone = new Float32Array(BURSTS * BURST_P);
  const rnd = kit.random(0x4b6716);
  let burstNext = 0;
  const startBurst = (x: number, y: number, z: number, size: number): void => {
    const b = burstNext;
    burstNext = (burstNext + 1) % BURSTS;
    bAge[b] = 0; bX[b] = x; bY[b] = y; bZ[b] = z; bS[b] = size;
    for (let p = 0; p < BURST_P; p++) {
      const j = b * BURST_P + p, star = (p & 1) === 0;
      const az = rnd() * TAU, el = star ? 0.25 + rnd() * 1.1 : rnd() * 0.9, sp = (star ? 1.4 : 0.9) + rnd();
      pVx[j] = Math.cos(el) * Math.sin(az) * sp;
      pVy[j] = Math.sin(el) * sp;
      pVz[j] = Math.cos(el) * Math.cos(az) * sp;
      pSpin[j] = rnd() * TAU;
      pSpinR[j] = (rnd() - 0.5) * (star ? 4 : 8);
      pSize[j] = (star ? 0.13 : 0.11) * (0.8 + rnd() * 0.5);
      pTone[j] = rnd();
    }
  };

  // ---- the target ring
  const ringMat = keepM(new THREE.MeshBasicMaterial({
    color: COL_RING, transparent: true, opacity: 0.75, depthWrite: false, side: THREE.DoubleSide, toneMapped: false,
    polygonOffset: true, polygonOffsetFactor: -2, polygonOffsetUnits: -2,
  }));
  const ring = new THREE.Mesh(keepG(new THREE.RingGeometry(0.84, 1, low ? 28 : 40, 1).rotateX(-Math.PI / 2)), ringMat);
  ring.visible = false;
  ring.renderOrder = 2;
  group.add(ring);

  // ---- the bow
  const woodMat = keepM(kit.toon({ color: COL_WOOD }, false));
  const leatherMat = keepM(kit.toon({ color: COL_LEATHER }, false));
  const stringMat = keepM(kit.toon({ color: COL_STRING }, false));
  // One limb in its pivot's frame: back toward the string, then the tip curls forward (+Z). Wide across X, tapering.
  const limbPts: readonly (readonly [number, number])[] = [
    [0, 0], [0.12, -0.035], [0.24, -0.07], [0.34, -0.095], [0.405, -0.106], [0.44, -0.1], [0.458, -0.078], [LIMB_Y, -0.05],
  ];
  const limbCurve = new THREE.CatmullRomCurve3(limbPts.map(([y, z]) => new THREE.Vector3(0, y, z)));
  const upperGeo = keepG(new THREE.TubeGeometry(limbCurve, low ? 10 : 14, 0.012, low ? 5 : 6, false));
  const lp = upperGeo.getAttribute("position");
  for (let i = 0; i < lp.count; i++) {
    const u = Math.min(1, Math.max(0, lp.getY(i) / LIMB_Y));
    lp.setX(i, lp.getX(i) * (1.6 - 0.75 * u));
  }
  lp.needsUpdate = true;
  // A half turn about Z mirrors the limb downward and keeps the winding.
  const lowerGeo = keepG(upperGeo.clone().rotateZ(Math.PI));
  const upper = new THREE.Group();
  upper.position.y = PIVOT_Y;
  const upperMesh = new THREE.Mesh(upperGeo, woodMat);
  kit.outline(upperMesh, INK_BOW);
  upper.add(upperMesh);
  const lower = new THREE.Group();
  lower.position.y = -PIVOT_Y;
  const lowerMesh = new THREE.Mesh(lowerGeo, woodMat);
  kit.outline(lowerMesh, INK_BOW);
  lower.add(lowerMesh);
  const riserCurve = new THREE.CatmullRomCurve3([
    new THREE.Vector3(0, -0.12, 0), new THREE.Vector3(0, -0.05, 0.012), new THREE.Vector3(0, 0.05, 0.012), new THREE.Vector3(0, 0.12, 0),
  ]);
  const riser = new THREE.Mesh(keepG(new THREE.TubeGeometry(riserCurve, low ? 4 : 5, 0.02, low ? 5 : 6, false)), woodMat);
  kit.outline(riser, INK_BOW);
  const wrap = new THREE.Mesh(keepG(new THREE.CylinderGeometry(0.027, 0.027, 0.1, low ? 6 : 8, 1, true).translate(0, -0.02, 0.009)), leatherMat);
  kit.outline(wrap, INK_BOW);
  const stringGeo = keepG(new THREE.CylinderGeometry(0.0035, 0.0035, 1, 4, 1, true).translate(0, 0.5, 0));
  const stringTop = new THREE.Mesh(stringGeo, stringMat);
  const stringBot = new THREE.Mesh(stringGeo, stringMat);
  const nocked = makeArrow().mesh;
  bow.add(upper, lower, riser, wrap, stringTop, stringBot, nocked);

  let draw = 0, nockZ = BOW_REST_Z;
  const setDraw = (d: number): void => {
    draw = d > 0 ? (d < 1 ? d : 1) : 0;
    const th = BEND * draw, c = Math.cos(th), s = Math.sin(th);
    upper.rotation.x = -th;
    lower.rotation.x = th;
    // The string's ends follow the bent limbs (each anchor turned about its pivot).
    _top.set(0, PIVOT_Y + ANCHOR_Y * c + BOW_REST_Z * s, -ANCHOR_Y * s + BOW_REST_Z * c);
    _bot.set(0, -PIVOT_Y - ANCHOR_Y * c - BOW_REST_Z * s, -ANCHOR_Y * s + BOW_REST_Z * c);
    nockZ = BOW_REST_Z + (BOW_DRAW_Z - BOW_REST_Z) * draw;
    _nock.set(0, BOW_NOCK_Y, nockZ);
    span(stringTop, _nock, _top);
    span(stringBot, _nock, _bot);
    nocked.visible = draw > 0.05;
    const yaw = Math.atan2(ARROW_SIDE, -nockZ);
    nocked.rotation.set(0, yaw, 0);
    nocked.position.set(Math.sin(yaw) * ARROW_L, BOW_NOCK_Y, nockZ + Math.cos(yaw) * ARROW_L);
  };
  setDraw(0);

  // ---- the animals and the frame
  const herd: HerdEntry[] = [];
  let view: HuntView | null = null;
  let stamp = 0, shown = 0, pathOn = false;

  const herdOf = (id: number): HerdEntry | null => {
    for (let i = 0; i < herd.length; i++) if (herd[i]!.id === id) return herd[i]!;
    return null;
  };
  const slotOf = (id: number): ArrowSlot | null => {
    for (let i = 0; i < ARROW_POOL; i++) if (slots[i]!.id === id) return slots[i]!;
    return null;
  };

  const update = (t: number, dt: number, motion: boolean): void => {
    const h = dt > 0 ? (dt < 0.1 ? dt : 0.1) : 0;
    const animals = view ? view.animals : NO_ANIMALS;
    const arrows = view ? view.arrows : NO_ARROWS;
    const path = view ? view.path : NO_PATH;

    // Animals: free the ones that left or have faded out, then make the new ones and pose them all.
    for (let i = herd.length - 1; i >= 0; i--) {
      const e = herd[i]!, a = findAnimal(animals, e.id);
      if (a && !(a.state === "gone" && a.t > GONE_S)) continue;
      group.remove(e.anim.group);
      e.anim.dispose();
      herd[i] = herd[herd.length - 1]!;
      herd.length--;
    }
    for (let i = 0; i < animals.length; i++) {
      const a = animals[i]!;
      if (a.state === "gone" && a.t > GONE_S) continue;
      let e = herdOf(a.id);
      if (!e) {
        e = { id: a.id, anim: buildAnimal(kit, a.species, { tier: o.tier, style: o.style, seed: a.id }) };
        group.add(e.anim.group);
        herd.push(e);
      }
      e.anim.group.position.set(a.x, 0, a.z);
      e.anim.group.rotation.y = a.yaw;
      e.anim.pose(a, t, dt, motion);
    }

    // Arrows: keep each id in its slot; a new one takes a free slot (none free: it waits a frame).
    stamp++;
    shown = 0;
    let busy = false;
    for (let i = 0; i < arrows.length; i++) {
      const a = arrows[i]!;
      let s = slotOf(a.id);
      if (!s) {
        s = slotOf(-1);
        if (!s) continue;
        s.id = a.id;
        s.state = null;
      }
      s.seen = stamp;
      if (a.state === "hit" && s.state !== "hit" && motion) {
        const an = a.animal !== null ? findAnimal(animals, a.animal) : null;
        if (an) {
          const b = GAME_BODY[an.species];
          const k = Math.min(1.4, Math.max(0.6, (b.len * an.scale) / 1.2));
          startBurst(an.x, b.cy * an.scale, an.z, k);
        } else startBurst(a.x, a.y, a.z, 1);
      }
      s.state = a.state;
      s.fly = a.state === "fly";
      const m = s.mesh;
      if (a.state === "hit" || (a.state === "stuck" && a.t >= ARROW_FADE_S)) { m.visible = false; continue; }
      const sp2 = a.vx * a.vx + a.vy * a.vy + a.vz * a.vz;
      if (sp2 > 1e-8) m.quaternion.setFromUnitVectors(_Z, _v.set(a.vx, a.vy, a.vz).multiplyScalar(1 / Math.sqrt(sp2)));
      if (a.state === "stuck") {
        _v.set(0, 0, BURY).applyQuaternion(m.quaternion);
        m.position.set(a.x + _v.x, a.y + _v.y, a.z + _v.z);
        const f = (ARROW_FADE_S - a.t) / FADE_LAST;
        if (f < 1) {
          m.material = s.fade;
          s.fade.opacity = f;
          s.hull.visible = false;
        } else {
          m.material = arrowMat;
          s.hull.visible = true;
        }
      } else {
        m.position.set(a.x, a.y, a.z);
        m.material = arrowMat;
        s.hull.visible = true;
      }
      m.visible = true;
      shown++;
    }
    for (let i = 0; i < ARROW_POOL; i++) {
      const s = slots[i]!;
      if (s.seen !== stamp) { s.id = -1; s.state = null; s.fly = false; s.mesh.visible = false; }
      const base = TRAIL0 + i * TRAIL_N;
      if (!s.fly) { for (let k = 0; k < TRAIL_N; k++) off(base + k); continue; }
      const a = findArrow(arrows, s.id);
      for (let k = 0; k < TRAIL_N; k++) {
        const back = (k + 1) * TRAIL_GAP;
        if (!a || back > a.t) { off(base + k); continue; }
        // Where the arrow was `back` seconds ago (the same ballistic arc run backward).
        const f = 1 - (k + 1) / (TRAIL_N + 1), lum = 0.32 * f;
        dot(base + k, a.x - a.vx * back, a.y - a.vy * back - 0.5 * GRAVITY * back * back, a.z - a.vz * back,
          0.05 * (0.5 + 0.5 * f), TRAIL_R * lum, TRAIL_G * lum, TRAIL_B * lum, SHAPE_DOT, 0);
        busy = true;
      }
    }

    // The predicted path: up to PATH_DOTS dots (thinned evenly), dimmer and smaller toward its end.
    const n = (path.length / 3) | 0;
    const stride = n > PATH_DOTS + 1 ? Math.ceil((n - 1) / PATH_DOTS) : 1;
    let dots = 0;
    for (let i = 1; i < n && dots < PATH_DOTS; i += stride, dots++) {
      const u = i / (n - 1), lum = 0.75 * (1 - 0.8 * u);
      dot(dots, path[i * 3]!, path[i * 3 + 1]!, path[i * 3 + 2]!, 0.06 * (1 - 0.35 * u), PATH_R * lum, PATH_G * lum, PATH_B * lum, SHAPE_DOT, 0);
    }
    pathOn = dots > 0;
    for (; dots < PATH_DOTS; dots++) off(dots);

    // Bursts: stars float up and out, leaves flutter down; both ease out against drag and fade.
    for (let b = 0; b < BURSTS; b++) {
      let age = bAge[b]!;
      if (age < 0) continue;
      age += h;
      const base = BURST0 + b * BURST_P;
      if (age >= BURST_LIFE) {
        bAge[b] = -1;
        for (let p = 0; p < BURST_P; p++) off(base + p);
        continue;
      }
      bAge[b] = age;
      busy = true;
      const u = age / BURST_LIFE, k = bS[b]!, drag = (1 - Math.exp(-3 * age)) / 3;
      const fin = Math.min(1, age / 0.06) * Math.pow(1 - u, 1.4);
      for (let p = 0; p < BURST_P; p++) {
        const j = b * BURST_P + p, star = (p & 1) === 0, tone = pTone[j]!;
        const x = bX[b]! + pVx[j]! * drag * k;
        const y = bY[b]! + pVy[j]! * drag * k + (star ? 0.25 * age : -0.7 * age * age) * k;
        const z = bZ[b]! + pVz[j]! * drag * k;
        const spin = pSpin[j]! + pSpinR[j]! * age;
        if (star) {
          const lum = fin * (0.9 + 0.3 * tone);
          dot(base + p, x, y, z, pSize[j]! * k * (1 - 0.4 * u), STAR_R * lum, STAR_G * lum, STAR_B * lum, SHAPE_STAR, spin);
        } else {
          const lum = fin * 0.85;
          dot(base + p, x, y, z, pSize[j]! * k, (LEAF_R + (LEAF2_R - LEAF_R) * tone) * lum, (LEAF_G + (LEAF2_G - LEAF_G) * tone) * lum,
            (LEAF_B + (LEAF2_B - LEAF_B) * tone) * lum, SHAPE_LEAF, spin);
        }
      }
    }
    busy = busy || pathOn;
    sparks.visible = busy;
    if (busy) {
      posAttr.needsUpdate = true;
      sizeAttr.needsUpdate = true;
      colAttr.needsUpdate = true;
      shapeAttr.needsUpdate = true;
      spinAttr.needsUpdate = true;
    }

    // The ring under the locked target, breathing gently.
    const tgt = view && view.target !== null ? findAnimal(animals, view.target) : null;
    if (tgt && tgt.state !== "down" && tgt.state !== "gone") {
      const r = Math.max(0.35, GAME_BODY[tgt.species].len * tgt.scale * 0.55);
      const pulse = motion ? Math.sin(t * 4) : 0;
      ring.position.set(tgt.x, 0.03, tgt.z);
      ring.scale.setScalar(r * (1 + 0.06 * pulse));
      ringMat.opacity = 0.7 + 0.18 * pulse;
      ring.visible = true;
    } else ring.visible = false;
  };

  return {
    group,
    bow,
    update,
    sync(v: HuntView | null): void { view = v; },
    setDraw,
    bowGrip(out: THREE.Vector3): THREE.Vector3 {
      bow.updateWorldMatrix(true, false);
      return out.set(0, 0, 0).applyMatrix4(bow.matrixWorld);
    },
    bowNock(out: THREE.Vector3): THREE.Vector3 {
      bow.updateWorldMatrix(true, false);
      return out.set(0, BOW_NOCK_Y, nockZ).applyMatrix4(bow.matrixWorld);
    },
    probe() { return { animals: herd.length, arrows: shown, path: pathOn }; },
    dispose(): void {
      for (const e of herd) { group.remove(e.anim.group); e.anim.dispose(); }
      herd.length = 0;
      view = null;
      group.clear();
      bow.removeFromParent();
      bow.clear();
      for (const g of geos) g.dispose();
      // The ink materials are the kit's shared cache; only our own are freed.
      for (const m of mats) m.dispose();
      geos.length = mats.length = 0;
    },
  };
}
