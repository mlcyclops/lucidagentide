// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_hunt_model.ts - P-WORLDS.KG16 (ADR-0721): the pure half of bow hunting in the Knowledge World.
// No DOM, no three; every roll comes from an injected `rand` so a seeded rand replays a whole hunt.
//
// The woods (a HuntArea behind the cabin) hold three to five animals of the place's species (GAME). They graze, walk
// between points in the area, turn alert when the hunter comes within their alert radius while moving (half of it
// standing still) or an arrow lands within LAND_SPOOK meters, freeze a moment, then flee away from the hunter for 4 to
// 6 s and settle. A hit puts an animal down for DOWN_S seconds, then it is "gone" (the graphics fade it for GONE_S) and
// a new one walks in 6 to 12 s later, at least RESPAWN_FAR meters from the hunter.
//
// The bow: startDraw begins a draw that grows to 1 over DRAW_T seconds while stepHunt runs; loose() shoots at
// 18 + 20 x draw m/s (nothing under MIN_DRAW) and the arrow falls under gravity. Easy aim (HuntOptions.easy) snaps the
// aim two thirds of the way to an animal within ASSIST_CONE (aimAssist), nudges a loosed arrow toward the locked
// target (at most HOMING_MAX in all) and widens the hit shapes (EASY_MULT). Hits test the arrow's step segment against
// each animal's capsule and head sphere (GAME_BODY times the animal's scale); the first along the step wins.
//
// The state is mutated in place: stepHunt returns the state's own event list (cleared each call), aimAssist and
// huntView return buffers the state owns, and pathOf fills a caller's array, so a frame allocates nothing.

import type { AnimalState, ArrowState, ArrowView, AnimalView, GameSpecies, HuntArea, HuntView, Vec3 } from "./kgw_camp_types.ts";
import { GAME_BODY } from "./kgw_camp_types.ts";
import type { FishStyle, Rand } from "./kgw_fishing_model.ts";
import type { KgwRarity } from "./kgw_parts.ts";

export type { Rand } from "./kgw_fishing_model.ts";

// ------------------------------------------------------------------------------------------------ the species

export interface GameDef {
  readonly id: GameSpecies;
  /** What the player reads: "Wild turkey". */
  readonly name: string;
  readonly rarity: KgwRarity;
  /** Weight range in pounds (min, max). */
  readonly lb: readonly [number, number];
  /** Walking speed (m/s). */
  readonly walk: number;
  /** Fleeing speed (m/s). */
  readonly flee: number;
  /** It notices a moving hunter this close (m); a still one at half of it. */
  readonly alertR: number;
  /** The places it lives. */
  readonly styles: readonly FishStyle[];
  /** Its share of the spawns among the place's species. */
  readonly spawnWeight: number;
}

const game = (
  id: GameSpecies, name: string, rarity: KgwRarity, lb: [number, number], walk: number, flee: number, alertR: number,
  styles: FishStyle[], spawnWeight: number,
): GameDef => Object.freeze({ id, name, rarity, lb: Object.freeze(lb), walk, flee, alertR, styles: Object.freeze(styles), spawnWeight });

export const GAME: readonly GameDef[] = Object.freeze([
  game("deer", "White-tailed deer", "uncommon", [90, 180], 1.1, 7.5, 18, ["florida", "ozarks"], 3),
  game("turkey", "Wild turkey", "common", [10, 24], 0.8, 4.5, 14, ["florida", "ozarks"], 4),
  game("rabbit", "Cottontail rabbit", "common", [2, 4], 0.9, 6, 9, ["florida", "ozarks", "island"], 4),
  game("boar", "Wild boar", "rare", [90, 220], 1.0, 5.5, 13, ["florida", "ozarks", "island"], 1.5),
  game("fowl", "Jungle fowl", "common", [2, 4], 0.7, 4, 10, ["island"], 5),
]);

const BY_ID: ReadonlyMap<GameSpecies, GameDef> = new Map(GAME.map((g) => [g.id, g]));

export function gameDef(id: GameSpecies): GameDef {
  return BY_ID.get(id) ?? GAME[0]!;
}

// ------------------------------------------------------------------------------------------------ the rules' numbers

/** Seconds to a full draw. */
export const DRAW_T = 0.9;
/** No shot below this draw. */
export const MIN_DRAW = 0.15;
export const GRAVITY = 9.8;
/** Arrow speed (m/s) is ARROW_SPEED0 + ARROW_SPEED_K x draw. */
export const ARROW_SPEED0 = 18;
export const ARROW_SPEED_K = 20;
/** Easy aim: an animal's center within this angle of the aim (rad) locks on... */
export const ASSIST_CONE = (7 * Math.PI) / 180;
/** ...and the aim turns this share of the way to it. */
export const ASSIST_SNAP = 2 / 3;
/** Easy aim: the most a loosed arrow is turned toward its target in all (rad). */
export const HOMING_MAX = (6 * Math.PI) / 180;
/** How fast the homing turns the arrow (rad/s). */
const HOMING_RATE = (14 * Math.PI) / 180;
/** Homing gives up when the target is farther off the arrow's line than this (rad). */
const HOMING_GIVE_UP = (30 * Math.PI) / 180;
/** Easy aim widens the hit shapes by this much. */
export const EASY_MULT: Readonly<Record<GameSpecies, number>> = Object.freeze({ deer: 1.5, turkey: 1.5, rabbit: 1.8, boar: 1.5, fowl: 1.8 });
/** A flying arrow past this distance from where it was loosed is removed (m). */
export const ARROW_MAX_DIST = 60;
/** A stuck or hit arrow fades out after this many seconds. */
export const ARROW_FADE_S = 6;
/** At most this many arrows are kept (the oldest landed one goes first). */
const ARROW_KEEP = 16;
/** The predicted path stops this far from the bow (m). */
export const PATH_MAX = 40;
/** A downed animal lies this long, then it is gone... */
export const DOWN_S = 2.5;
/** ...and fades this long before it leaves the list. */
export const GONE_S = 1;
/** A new animal comes this many seconds after one left. */
export const RESPAWN_MIN = 6;
export const RESPAWN_MAX = 12;
/** ...at least this far from the hunter (m). */
export const RESPAWN_FAR = 14;
/** An arrow landing this close startles an animal (m). */
export const LAND_SPOOK = 3;
/** A flight lasts this long (s). */
export const FLEE_MIN = 4;
export const FLEE_MAX = 6;
/** After settling an animal ignores the hunter this long (s). */
const CALM_S = 2;
/** Deer and boar: the chance of a trophy (legendary, the top weight, this scale). */
export const TROPHY_CHANCE = 0.05;
export const TROPHY_SCALE = 1.2;
const TAU = Math.PI * 2;
const SPAWN_TRIES = 40;
const RESPAWN_TRIES = 12;

// ------------------------------------------------------------------------------------------------ the state

export interface HuntAnimal {
  readonly id: number;
  readonly species: GameSpecies;
  x: number;
  z: number;
  yaw: number;
  state: AnimalState;
  /** Ground speed now (m/s). */
  speed: number;
  /** Seconds in this state. */
  t: number;
  readonly lb: number;
  readonly scale: number;
  readonly rarity: KgwRarity;
  readonly trophy: boolean;
  /** Where a walk is headed. */
  tx: number;
  tz: number;
  /** How long this state lasts (graze, walk, alert, flee). */
  dur: number;
  /** Seconds left in which a settled animal ignores the hunter. */
  calm: number;
}

export interface HuntArrow {
  readonly id: number;
  x: number; y: number; z: number;
  vx: number; vy: number; vz: number;
  state: ArrowState;
  t: number;
  animal: number | null;
  /** Where it was loosed. */
  readonly ox: number; readonly oy: number; readonly oz: number;
  /** Easy aim's locked target, else null. */
  readonly target: number | null;
  /** Loosed with easy aim (the wider hit shapes, EASY_MULT). */
  readonly easy: boolean;
  /** How far homing has turned it so far (rad). */
  turned: number;
  /** Marked for removal this step. */
  dead: boolean;
}

export type HuntEventKind = "spawn" | "alert" | "flee" | "hit" | "miss" | "gone";
export interface HuntEvent { readonly kind: HuntEventKind; readonly animal?: number; readonly arrow?: number }

export interface HuntOptions { readonly v: 1; readonly easy: boolean; readonly path: boolean; readonly slow: boolean }

/** aimAssist's answer (a buffer the state owns: read it before the next call). */
export interface HuntAssist { dir: Vec3; target: number | null }

/** The HuntView buffer a state owns (huntView fills it). */
export interface HuntViewBuf {
  animals: readonly AnimalView[];
  arrows: readonly ArrowView[];
  draw: number;
  aim: { readonly origin: Vec3; readonly dir: Vec3 } | null;
  target: number | null;
  path: readonly number[];
}

export interface HuntState {
  readonly style: FishStyle;
  readonly area: HuntArea;
  readonly animals: HuntAnimal[];
  readonly arrows: HuntArrow[];
  /** How many animals the woods hold (3..5): the live ones plus the pending respawns. */
  readonly count: number;
  /** Seconds until each missing animal comes back. */
  readonly pending: number[];
  /** 0..1 how far the bow is drawn. */
  draw: number;
  drawing: boolean;
  /** The hunter as last seen by stepHunt. */
  hx: number;
  hz: number;
  nextAnimal: number;
  nextArrow: number;
  /** What the last stepHunt did (cleared each call). */
  readonly ev: HuntEvent[];
  readonly assist: HuntAssist;
  readonly assistDir: [number, number, number];
  readonly view: HuntViewBuf;
}

/** A seeded 0..1 stream (mulberry32). */
export function seededRand(seed: number): Rand {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

// ------------------------------------------------------------------------------------------------ small math

const clamp = (x: number, lo: number, hi: number): number => (x < lo ? lo : x > hi ? hi : x);
const wrap = (a: number): number => {
  let r = (a + Math.PI) % TAU;
  if (r < 0) r += TAU;
  return r - Math.PI;
};
const turnTo = (yaw: number, want: number, max: number): number => wrap(yaw + clamp(wrap(want - yaw), -max, max));
const approach = (v: number, to: number, step: number): number => (v < to ? Math.min(to, v + step) : Math.max(to, v - step));

/** Scratch: rotateToward's answer and segSeg2's parameter along the first segment. */
const tmp: [number, number, number] = [0, 0, 0];
let segS = 0;

/** Turn unit vector u toward unit vector c by `ang` rad (into tmp). */
function rotateToward(ux: number, uy: number, uz: number, cx: number, cy: number, cz: number, ang: number): void {
  const d = ux * cx + uy * cy + uz * cz;
  let px = cx - ux * d, py = cy - uy * d, pz = cz - uz * d;
  const pl = Math.hypot(px, py, pz);
  if (pl < 1e-9) { tmp[0] = ux; tmp[1] = uy; tmp[2] = uz; return; }
  px /= pl; py /= pl; pz /= pl;
  const c = Math.cos(ang), s = Math.sin(ang);
  tmp[0] = ux * c + px * s;
  tmp[1] = uy * c + py * s;
  tmp[2] = uz * c + pz * s;
}

/** Squared distance between segments p1-q1 and p2-q2 (Ericson); the parameter along p1-q1 goes to segS. */
function segSeg2(
  p1x: number, p1y: number, p1z: number, q1x: number, q1y: number, q1z: number,
  p2x: number, p2y: number, p2z: number, q2x: number, q2y: number, q2z: number,
): number {
  const d1x = q1x - p1x, d1y = q1y - p1y, d1z = q1z - p1z;
  const d2x = q2x - p2x, d2y = q2y - p2y, d2z = q2z - p2z;
  const rx = p1x - p2x, ry = p1y - p2y, rz = p1z - p2z;
  const a = d1x * d1x + d1y * d1y + d1z * d1z;
  const e = d2x * d2x + d2y * d2y + d2z * d2z;
  const f = d2x * rx + d2y * ry + d2z * rz;
  const EPS = 1e-12;
  let s = 0, t = 0;
  if (a <= EPS && e <= EPS) { s = 0; t = 0; }
  else if (a <= EPS) { s = 0; t = clamp(f / e, 0, 1); }
  else {
    const c = d1x * rx + d1y * ry + d1z * rz;
    if (e <= EPS) { t = 0; s = clamp(-c / a, 0, 1); }
    else {
      const b = d1x * d2x + d1y * d2y + d1z * d2z;
      const denom = a * e - b * b;
      s = denom > EPS ? clamp((b * f - c * e) / denom, 0, 1) : 0;
      t = (b * s + f) / e;
      if (t < 0) { t = 0; s = clamp(-c / a, 0, 1); }
      else if (t > 1) { t = 1; s = clamp((b - c) / a, 0, 1); }
    }
  }
  segS = s;
  const dx = p1x + d1x * s - (p2x + d2x * t);
  const dy = p1y + d1y * s - (p2y + d2y * t);
  const dz = p1z + d1z * s - (p2z + d2z * t);
  return dx * dx + dy * dy + dz * dz;
}

// ------------------------------------------------------------------------------------------------ hits

/** How much easy aim (or not) widens a species' hit shapes. */
export function hitMult(species: GameSpecies, easy: boolean): number {
  return easy ? EASY_MULT[species] : 1;
}

/** The arrow step p0-p1 against an animal's capsule and head sphere (GAME_BODY x scale, radii x mult): the parameter
 *  0..1 along the step of the first hit, or -1 for a miss. */
export function hitParam(a: AnimalView, x0: number, y0: number, z0: number, x1: number, y1: number, z1: number, mult: number): number {
  const b = GAME_BODY[a.species];
  const sc = a.scale;
  const fx = Math.sin(a.yaw), fz = Math.cos(a.yaw);
  let best = -1;
  const cy = b.cy * sc, half = b.half * sc, r = b.r * sc * mult;
  const d2 = segSeg2(x0, y0, z0, x1, y1, z1, a.x - fx * half, cy, a.z - fz * half, a.x + fx * half, cy, a.z + fz * half);
  if (d2 <= r * r) best = segS;
  // the head sphere: the closest point of the step to its center
  const hx = a.x + fx * b.hz * sc, hy = b.hy * sc, hz = a.z + fz * b.hz * sc, hr = b.hr * sc * mult;
  const sx = x1 - x0, sy = y1 - y0, sz = z1 - z0;
  const ll = sx * sx + sy * sy + sz * sz;
  const t = ll > 1e-12 ? clamp(((hx - x0) * sx + (hy - y0) * sy + (hz - z0) * sz) / ll, 0, 1) : 0;
  const ex = x0 + sx * t - hx, ey = y0 + sy * t - hy, ez = z0 + sz * t - hz;
  if (ex * ex + ey * ey + ez * ez <= hr * hr && (best < 0 || t < best)) best = t;
  return best;
}

const alive = (a: HuntAnimal): boolean => a.state !== "down" && a.state !== "gone";

export function animalById(s: HuntState, id: number | null | undefined): HuntAnimal | null {
  if (id === null || id === undefined) return null;
  for (let i = 0; i < s.animals.length; i++) {
    const a = s.animals[i]!;
    if (a.id === id) return a;
  }
  return null;
}

/** The nearest live animal whose body center lies within ASSIST_CONE of the ray (o, unit d), within range. */
function inCone(s: HuntState, ox: number, oy: number, oz: number, dx: number, dy: number, dz: number): HuntAnimal | null {
  const cosMax = Math.cos(ASSIST_CONE);
  let best: HuntAnimal | null = null, bestD = ARROW_MAX_DIST;
  for (let i = 0; i < s.animals.length; i++) {
    const a = s.animals[i]!;
    if (!alive(a)) continue;
    const cx = a.x - ox, cy = GAME_BODY[a.species].cy * a.scale - oy, cz = a.z - oz;
    const dist = Math.hypot(cx, cy, cz);
    if (dist < 1e-6 || dist > bestD) continue;
    if ((cx * dx + cy * dy + cz * dz) / dist >= cosMax) { best = a; bestD = dist; }
  }
  return best;
}

// ------------------------------------------------------------------------------------------------ a new hunt

const footOf = (species: GameSpecies, scale: number): number => {
  const b = GAME_BODY[species];
  return (b.half + b.r) * scale * 0.8;
};

/** Open ground inside the area for a body of radius r. */
function free(s: HuntState, x: number, z: number, r: number): boolean {
  const ar = s.area;
  const dx = x - ar.cx, dz = z - ar.cz;
  const lim = Math.max(0, ar.r - r);
  return dx * dx + dz * dz <= lim * lim && ar.canStand(x, z, r);
}

function rollSpecies(style: FishStyle, rand: Rand): GameDef {
  let total = 0;
  let last: GameDef = GAME[0]!;
  for (const g of GAME) if (g.styles.includes(style)) { total += g.spawnWeight; last = g; }
  let x = rand() * total;
  for (const g of GAME) {
    if (!g.styles.includes(style)) continue;
    x -= g.spawnWeight;
    if (x < 0) return g;
  }
  return last;
}

/** A new animal somewhere open in the area (at least `far` m from the hunter when far > 0), or null. */
function spawn(s: HuntState, rand: Rand, far: number, tries: number): HuntAnimal | null {
  const g = rollSpecies(s.style, rand);
  const trophy = (g.id === "deer" || g.id === "boar") && rand() < TROPHY_CHANCE;
  const u = rand();
  const lb = Math.round((trophy ? g.lb[1] : g.lb[0] + (g.lb[1] - g.lb[0]) * u) * 10) / 10;
  const scale = trophy ? TROPHY_SCALE : 0.8 + 0.3 * u;
  const foot = footOf(g.id, scale);
  const ar = s.area;
  for (let i = 0; i < tries; i++) {
    const ang = rand() * TAU, rr = ar.r * Math.sqrt(rand());
    const x = ar.cx + Math.sin(ang) * rr, z = ar.cz + Math.cos(ang) * rr;
    if (far > 0) {
      const dx = x - s.hx, dz = z - s.hz;
      if (dx * dx + dz * dz < far * far) continue;
    }
    if (!free(s, x, z, foot)) continue;
    const a: HuntAnimal = {
      id: s.nextAnimal++, species: g.id, x, z, yaw: rand() * TAU - Math.PI, state: "graze", speed: 0, t: 0, lb, scale,
      rarity: trophy ? "legendary" : g.rarity, trophy, tx: x, tz: z, dur: 1 + rand() * 5, calm: 0,
    };
    s.animals.push(a);
    return a;
  }
  return null;
}

export function newHunt(style: FishStyle, area: HuntArea, seed: number): HuntState {
  const rand = seededRand(seed);
  const count = 3 + Math.min(2, Math.floor(rand() * 3));
  const s: HuntState = {
    style, area, animals: [], arrows: [], count, pending: [], draw: 0, drawing: false, hx: area.cx, hz: area.cz,
    nextAnimal: 1, nextArrow: 1, ev: [],
    assist: { dir: [0, 0, 1], target: null }, assistDir: [0, 0, 1],
    view: { animals: [], arrows: [], draw: 0, aim: null, target: null, path: [] },
  };
  s.view.animals = s.animals;
  s.view.arrows = s.arrows;
  for (let i = 0; i < count; i++) if (!spawn(s, rand, 0, SPAWN_TRIES)) s.pending.push(rand() * 2);
  return s;
}

// ------------------------------------------------------------------------------------------------ the bow

/** Begin drawing the bow (from 0). */
export function startDraw(s: HuntState): void {
  if (s.drawing) return;
  s.drawing = true;
  s.draw = 0;
}

/** Let the string down without shooting. */
export function stopDraw(s: HuntState): void {
  s.drawing = false;
  s.draw = 0;
}

/** Shoot along the aim (origin at the bow, direction): the new arrow, or null when not drawn to MIN_DRAW (the draw is
 *  let down either way). Easy aim locks the arrow onto the animal in the cone for the homing nudge. */
export function loose(s: HuntState, aim: { readonly origin: Vec3; readonly dir: Vec3 }, o: HuntOptions): ArrowView | null {
  if (!s.drawing) return null;
  const d = s.draw;
  stopDraw(s);
  if (d < MIN_DRAW) return null;
  const [dx0, dy0, dz0] = aim.dir;
  const l = Math.hypot(dx0, dy0, dz0);
  if (!(l > 1e-9)) return null;
  const dx = dx0 / l, dy = dy0 / l, dz = dz0 / l;
  const [ox, oy, oz] = aim.origin;
  const speed = ARROW_SPEED0 + ARROW_SPEED_K * Math.min(1, d);
  const target = o.easy ? inCone(s, ox, oy, oz, dx, dy, dz)?.id ?? null : null;
  const r: HuntArrow = {
    id: s.nextArrow++, x: ox, y: oy, z: oz, vx: dx * speed, vy: dy * speed, vz: dz * speed, state: "fly", t: 0, animal: null,
    ox, oy, oz, target, easy: o.easy, turned: 0, dead: false,
  };
  // keep the list short: the oldest landed arrow goes first
  if (s.arrows.length >= ARROW_KEEP) {
    let k = -1;
    for (let i = 0; i < s.arrows.length; i++) if (s.arrows[i]!.state !== "fly") { k = i; break; }
    s.arrows.splice(k < 0 ? 0 : k, 1);
  }
  s.arrows.push(r);
  return r;
}

/** Easy aim: a dir within ASSIST_CONE of a live animal's center turns ASSIST_SNAP of the way to it, and the nearest such
 *  animal is the target. Otherwise the dir as given and no target. Returns a buffer the state owns. */
export function aimAssist(s: HuntState, aim: { readonly origin: Vec3; readonly dir: Vec3 }, o: HuntOptions): HuntAssist {
  const out = s.assist;
  out.dir = aim.dir;
  out.target = null;
  if (!o.easy) return out;
  const [dx0, dy0, dz0] = aim.dir;
  const l = Math.hypot(dx0, dy0, dz0);
  if (!(l > 1e-9)) return out;
  const dx = dx0 / l, dy = dy0 / l, dz = dz0 / l;
  const [ox, oy, oz] = aim.origin;
  const a = inCone(s, ox, oy, oz, dx, dy, dz);
  if (!a) return out;
  let cx = a.x - ox, cy = GAME_BODY[a.species].cy * a.scale - oy, cz = a.z - oz;
  const cl = Math.hypot(cx, cy, cz);
  cx /= cl; cy /= cl; cz /= cl;
  const ang = Math.acos(clamp(dx * cx + dy * cy + dz * cz, -1, 1));
  rotateToward(dx, dy, dz, cx, cy, cz, ang * ASSIST_SNAP);
  const b = s.assistDir;
  b[0] = tmp[0]; b[1] = tmp[1]; b[2] = tmp[2];
  out.dir = b;
  out.target = a.id;
  return out;
}

/** The arrow's predicted path for this aim and draw as x, y, z triples (at most n points), until it falls under y 0
 *  (the last point on the ground) or PATH_MAX from the bow. Fills `out` (cleared first) and returns it. */
export function pathOf(aim: { readonly origin: Vec3; readonly dir: Vec3 }, draw: number, n: number, out: number[] = []): number[] {
  out.length = 0;
  const [dx0, dy0, dz0] = aim.dir;
  const l = Math.hypot(dx0, dy0, dz0);
  if (!(l > 1e-9) || n < 1) return out;
  const speed = ARROW_SPEED0 + ARROW_SPEED_K * clamp(draw, 0, 1);
  const [ox, oy, oz] = aim.origin;
  let x = ox, y = oy, z = oz;
  const vx = (dx0 / l) * speed, vz = (dz0 / l) * speed;
  let vy = (dy0 / l) * speed;
  const h = PATH_MAX / speed / Math.max(1, n - 1);
  out.push(x, y, z);
  for (let i = 1; i < n; i++) {
    const nx = x + vx * h, ny = y + vy * h - 0.5 * GRAVITY * h * h, nz = z + vz * h;
    vy -= GRAVITY * h;
    if (ny < 0) {
      const k = y > 0 ? y / (y - ny) : 0;
      out.push(x + (nx - x) * k, 0, z + (nz - z) * k);
      break;
    }
    const ex = nx - ox, ey = ny - oy, ez = nz - oz;
    if (ex * ex + ey * ey + ez * ez > PATH_MAX * PATH_MAX) break;
    out.push(nx, ny, nz);
    x = nx; y = ny; z = nz;
  }
  return out;
}

// ------------------------------------------------------------------------------------------------ a step

function setState(a: HuntAnimal, st: AnimalState, dur: number): void {
  a.state = st;
  a.t = 0;
  a.dur = dur;
}

function startle(s: HuntState, a: HuntAnimal, dur: number): void {
  setState(a, "alert", dur);
  s.ev.push({ kind: "alert", animal: a.id });
}

/** Every grazing or walking animal within LAND_SPOOK of (x, z) is startled (a short freeze, then it flees). */
function spook(s: HuntState, x: number, z: number, rand: Rand): void {
  for (let i = 0; i < s.animals.length; i++) {
    const a = s.animals[i]!;
    if (a.state !== "graze" && a.state !== "walk") continue;
    const dx = a.x - x, dz = a.z - z;
    if (dx * dx + dz * dz <= LAND_SPOOK * LAND_SPOOK) startle(s, a, 0.25 + 0.2 * rand());
  }
}

function pickWalk(s: HuntState, a: HuntAnimal, rand: Rand): void {
  const g = gameDef(a.species);
  const foot = footOf(a.species, a.scale);
  for (let i = 0; i < 6; i++) {
    const ang = rand() * TAU, dist = 3 + 7 * rand();
    const tx = a.x + Math.sin(ang) * dist, tz = a.z + Math.cos(ang) * dist;
    if (!free(s, tx, tz, foot)) continue;
    setState(a, "walk", (dist / g.walk) * 2 + 2);
    a.tx = tx;
    a.tz = tz;
    return;
  }
  setState(a, "graze", 1 + 2 * rand());
}

function stepAnimal(s: HuntState, a: HuntAnimal, h: number, moving: boolean, rand: Rand): void {
  a.t += h;
  if (a.calm > 0) a.calm = Math.max(0, a.calm - h);
  const g = gameDef(a.species);
  const foot = footOf(a.species, a.scale);
  switch (a.state) {
    case "down":
      a.speed = 0;
      if (a.t >= DOWN_S) {
        setState(a, "gone", GONE_S);
        s.ev.push({ kind: "gone", animal: a.id });
      }
      return;
    case "gone":
      a.speed = 0;
      return;
    case "alert": {
      a.speed = approach(a.speed, 0, 8 * h);
      a.yaw = turnTo(a.yaw, Math.atan2(s.hx - a.x, s.hz - a.z), 4 * h);
      if (a.t >= a.dur) {
        setState(a, "flee", FLEE_MIN + (FLEE_MAX - FLEE_MIN) * rand());
        s.ev.push({ kind: "flee", animal: a.id });
      }
      return;
    }
    case "flee": {
      if (a.t >= a.dur) {
        setState(a, "graze", 2 + 3 * rand());
        a.calm = CALM_S;
        a.speed = approach(a.speed, 0, 10 * h);
        return;
      }
      // away from the hunter, bending around what blocks the way (the side nearer the current heading first)
      const away = Math.atan2(a.x - s.hx, a.z - s.hz);
      const side = wrap(a.yaw - away) >= 0 ? 1 : -1;
      const look = 1.5 + a.speed * 0.3;
      let want = a.yaw;
      let open = false;
      for (let k = 0; k <= 8 && !open; k++) {
        const off = k === 0 ? 0 : (k & 1 ? side : -side) * Math.ceil(k / 2) * 0.45;
        const y = away + off;
        if (free(s, a.x + Math.sin(y) * look, a.z + Math.cos(y) * look, foot)) { want = y; open = true; }
      }
      a.yaw = turnTo(a.yaw, want, 7 * h);
      a.speed = approach(a.speed, open ? g.flee : 0, 14 * h);
      break;
    }
    case "graze":
    case "walk": {
      const dx = a.x - s.hx, dz = a.z - s.hz;
      const r = moving ? g.alertR : g.alertR / 2;
      if (a.calm <= 0 && dx * dx + dz * dz < r * r) {
        startle(s, a, 0.6 + 0.5 * rand());
        return;
      }
      if (a.state === "graze") {
        a.speed = approach(a.speed, 0, 3 * h);
        if (a.t >= a.dur) pickWalk(s, a, rand);
        if (a.speed <= 0) return;
        break;
      }
      const ex = a.tx - a.x, ez = a.tz - a.z;
      if (ex * ex + ez * ez < 0.16 || a.t >= a.dur) {
        setState(a, "graze", 3 + 5 * rand());
        return;
      }
      const want = Math.atan2(ex, ez);
      a.yaw = turnTo(a.yaw, want, 2.5 * h);
      a.speed = approach(a.speed, g.walk * Math.max(0, Math.cos(wrap(want - a.yaw))), 2 * h);
      break;
    }
  }
  // move along the heading if the ground ahead is open
  if (a.speed <= 0) return;
  const nx = a.x + Math.sin(a.yaw) * a.speed * h, nz = a.z + Math.cos(a.yaw) * a.speed * h;
  if (free(s, nx, nz, foot)) {
    a.x = nx;
    a.z = nz;
  } else {
    a.speed = 0;
    if (a.state === "walk") setState(a, "graze", 1 + 2 * rand());
  }
}

function stepArrow(s: HuntState, r: HuntArrow, h: number, rand: Rand): void {
  r.t += h;
  if (r.state !== "fly") {
    if (r.t >= ARROW_FADE_S) r.dead = true;
    else if (r.state === "hit" && !animalById(s, r.animal)) r.dead = true;
    return;
  }
  // easy aim: nudge toward the locked target, HOMING_MAX in all
  if (r.target !== null && r.turned < HOMING_MAX) {
    const a = animalById(s, r.target);
    if (a && alive(a)) {
      let cx = a.x - r.x, cy = GAME_BODY[a.species].cy * a.scale - r.y, cz = a.z - r.z;
      const cl = Math.hypot(cx, cy, cz);
      const sp = Math.hypot(r.vx, r.vy, r.vz);
      if (cl > 1e-6 && sp > 1e-6) {
        cx /= cl; cy /= cl; cz /= cl;
        const ux = r.vx / sp, uy = r.vy / sp, uz = r.vz / sp;
        const ang = Math.acos(clamp(ux * cx + uy * cy + uz * cz, -1, 1));
        if (ang > 1e-5 && ang < HOMING_GIVE_UP) {
          const turn = Math.min(ang, HOMING_RATE * h, HOMING_MAX - r.turned);
          rotateToward(ux, uy, uz, cx, cy, cz, turn);
          r.vx = tmp[0] * sp; r.vy = tmp[1] * sp; r.vz = tmp[2] * sp;
          r.turned += turn;
        }
      }
    }
  }
  const x0 = r.x, y0 = r.y, z0 = r.z;
  const x1 = x0 + r.vx * h, y1 = y0 + r.vy * h - 0.5 * GRAVITY * h * h, z1 = z0 + r.vz * h;
  r.vy -= GRAVITY * h;
  // the first animal along the step
  let best = 2;
  let who: HuntAnimal | null = null;
  for (let i = 0; i < s.animals.length; i++) {
    const a = s.animals[i]!;
    if (!alive(a)) continue;
    const p = hitParam(a, x0, y0, z0, x1, y1, z1, hitMult(a.species, r.easy));
    if (p >= 0 && p < best) { best = p; who = a; }
  }
  const gp = y1 < 0 ? (y0 > 0 ? y0 / (y0 - y1) : 0) : 2;
  if (who && best <= gp) {
    r.x = x0 + (x1 - x0) * best; r.y = y0 + (y1 - y0) * best; r.z = z0 + (z1 - z0) * best;
    r.state = "hit";
    r.t = 0;
    r.animal = who.id;
    setState(who, "down", DOWN_S);
    who.speed = 0;
    s.ev.push({ kind: "hit", animal: who.id, arrow: r.id });
    spook(s, r.x, r.z, rand);
    return;
  }
  if (gp <= 1) {
    r.x = x0 + (x1 - x0) * gp; r.y = 0; r.z = z0 + (z1 - z0) * gp;
    r.state = "stuck";
    r.t = 0;
    s.ev.push({ kind: "miss", arrow: r.id });
    spook(s, r.x, r.z, rand);
    return;
  }
  r.x = x1; r.y = y1; r.z = z1;
  const ex = x1 - r.ox, ey = y1 - r.oy, ez = z1 - r.oz;
  if (ex * ex + ey * ey + ez * ez > ARROW_MAX_DIST * ARROW_MAX_DIST) {
    r.dead = true;
    s.ev.push({ kind: "miss", arrow: r.id });
  }
}

/** One step of the hunt: the draw, the animals, the arrows, the respawns. Returns the state's event list (cleared each
 *  call). */
export function stepHunt(s: HuntState, dt: number, hunter: { readonly x: number; readonly z: number; readonly moving: boolean }, rand: Rand): HuntEvent[] {
  s.ev.length = 0;
  const h = clamp(Number.isFinite(dt) ? dt : 0, 0, 0.25);
  if (h <= 0) return s.ev;
  s.hx = hunter.x;
  s.hz = hunter.z;
  if (s.drawing) s.draw = Math.min(1, s.draw + h / DRAW_T);
  for (let i = 0; i < s.animals.length; i++) stepAnimal(s, s.animals[i]!, h, hunter.moving, rand);
  for (let i = 0; i < s.arrows.length; i++) stepArrow(s, s.arrows[i]!, h, rand);
  // drop spent arrows (in place)
  let w = 0;
  for (let i = 0; i < s.arrows.length; i++) {
    const r = s.arrows[i]!;
    if (!r.dead) s.arrows[w++] = r;
  }
  s.arrows.length = w;
  // the faded animals leave; each one comes back later
  w = 0;
  for (let i = 0; i < s.animals.length; i++) {
    const a = s.animals[i]!;
    if (a.state === "gone" && a.t >= GONE_S) s.pending.push(RESPAWN_MIN + (RESPAWN_MAX - RESPAWN_MIN) * rand());
    else s.animals[w++] = a;
  }
  s.animals.length = w;
  // respawns, far from the hunter (a failed try waits for the next step)
  for (let i = 0; i < s.pending.length; i++) {
    const left = s.pending[i]! - h;
    s.pending[i] = left;
    if (left > 0) continue;
    const a = spawn(s, rand, RESPAWN_FAR, RESPAWN_TRIES);
    if (!a) continue;
    s.ev.push({ kind: "spawn", animal: a.id });
    s.pending[i] = s.pending[s.pending.length - 1]!;
    s.pending.length--;
    i--;
  }
  return s.ev;
}

/** What the graphics draw this frame (a buffer the state owns). */
export function huntView(
  s: HuntState, aim: { readonly origin: Vec3; readonly dir: Vec3 } | null, target: number | null, path: readonly number[],
): HuntView {
  const v = s.view;
  v.animals = s.animals;
  v.arrows = s.arrows;
  v.draw = s.draw;
  v.aim = aim;
  v.target = target;
  v.path = path;
  return v;
}

// ------------------------------------------------------------------------------------------------ options

export const HUNT_PREFS_KEY = "lucid.kgw.huntpro.v1";
export const DEFAULT_HUNT_OPTIONS: HuntOptions = Object.freeze<HuntOptions>({ v: 1, easy: true, path: true, slow: true });

/** Stored hunting options (an object or its JSON); junk falls back to the defaults field by field (never throws). */
export function parseHuntOptions(raw: unknown): HuntOptions {
  let o: unknown = raw;
  if (typeof o === "string") {
    try { o = JSON.parse(o); } catch { o = null; }
  }
  if (!o || typeof o !== "object" || Array.isArray(o)) return DEFAULT_HUNT_OPTIONS;
  const r = o as Record<string, unknown>;
  if (r.v !== undefined && r.v !== 1) return DEFAULT_HUNT_OPTIONS;
  const flag = (k: "easy" | "path" | "slow"): boolean => {
    const x = r[k];
    return typeof x === "boolean" ? x : DEFAULT_HUNT_OPTIONS[k];
  };
  return { v: 1, easy: flag("easy"), path: flag("path"), slow: flag("slow") };
}
