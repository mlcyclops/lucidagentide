// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_sasquatch_model.ts - P-WORLDS.KG19 (ADR-0734): the pure half of the Sasquatch of the Knowledge
// World. No DOM, no three; every roll comes from an injected `rand`, so a seeded rand replays the same woods.
//
// It is rare: hidden most of the time, a sighting every SIGHT_MIN..SIGHT_MAX seconds (sooner while the avatar hunts:
// HUNT_FIRST_* into a trip, then HUNT_SIGHT_*). A sighting is one of:
//   peek   behind a trunk or a corner of the house, out of the camera's sight line, it leans out to look and ducks back
//          (peekOut), then runs to another cover once or twice and away to the forest edge;
//   run    it runs past in front of the avatar, edge to edge, at sqRunSpeed: SQ_RUN_K times the avatar's run, measured
//          against the fastest run the scene allows (AVATAR_RUN_MAX, kgw_gait's 2.4 x 1.9 m/s), so it outruns every
//          avatar and a small figure's slow run never makes it jog (heavy breathing and foot thumps are the graphics'
//          and the sound's);
//   drink  it comes to the water's edge, kneels and cups water to its mouth, then leaves;
//   stomp  only when the avatar is at or in the house: it pounds a wall from outside, STOMP_THUDS (each a "thud" event:
//          the house shakes, the avatar startles), and leaves its prints by the wall.
// It flees (to the farthest edge) when the avatar comes within FLEE_R while it peeks, drinks or stomps. It never goes
// into the house (paths go around a keep-out box, and around the lake), and it is never a collider, so it blocks no
// path. Every step on the ground leaves a print (a ring of PRINT_MAX prints that fade over PRINT_LIFE); a seeded old
// trail from the woods to the water greets the user (seedTrail).
//
// Arrows never hurt it (there is no hit state at all): an arrow into its body is caught and snapped or glances off its
// hide (the arrow is used up), a near miss makes it dodge. Being shot at sets a grudge: STEAL_DELAY seconds of the
// avatar being away from the door later it walks to the porch steps, "borrows" one or two things from the house
// (pickLoot: placed finds or larder food, only what exists, at most LOOT_MAX) and leaves a warning by the door. The
// borrowed things stay in the save's stash, never destroyed, until it is a friend.
//
// Friendship: landing a Leviathan-class monster (a fish with `monster`) unlocks it (befriend). A friend never pounds
// the house nor steals; when the fire is lit and food turns on the spit it walks in to the far bench and sits; sitting
// down it hands back everything in the stash (a "return" event), and the meal shared (shareMeal) makes it beam.
//
// The state is mutated in place: stepSasquatch fills the state's own event pool (evN events, reused every call) and
// the print ring, so a frame allocates nothing.

import type { LarderItem } from "./kgw_camp_types.ts";
import { parseLarder } from "./kgw_cook.ts";
import { speciesById, type Rand } from "./kgw_fishing_model.ts";
import { EGG_RE } from "./kgw_model.ts";

export type { Rand };

// ------------------------------------------------------------------------------------------------ the numbers

/** How tall it stands (m). */
export const SQ_HEIGHT = 2.4;
/** Its run against the avatar's run (kgw_gait: run = 2.4 x walk, the walk at most 1.9 m/s). */
export const SQ_RUN_K = 1.1;
/** The fastest run an avatar has (kgw_gait: 2.4 x the walk, the walk at most 1.9 m/s). */
export const AVATAR_RUN_MAX = 2.4 * 1.9;
/** Its run (m/s) against the avatar's (`avatarRun`, the scene's gait speed): SQ_RUN_K times the faster of it and
 *  AVATAR_RUN_MAX. */
export const sqRunSpeed = (avatarRun: number): number => SQ_RUN_K * Math.max(Number.isFinite(avatarRun) ? avatarRun : 0, AVATAR_RUN_MAX);
/** Walking in to the fire as a friend (m/s). */
export const SQ_WALK = 1.5;
/** Seconds hidden between sightings, and while the avatar hunts (the first of a trip comes sooner). */
export const SIGHT_MIN = 150, SIGHT_MAX = 330;
export const HUNT_SIGHT_MIN = 35, HUNT_SIGHT_MAX = 80;
export const HUNT_FIRST_MIN = 15, HUNT_FIRST_MAX = 30;
/** It flees when the avatar comes this close (m) while it peeks, drinks or stomps. */
export const FLEE_R = 8;
/** Seconds of a peek and a drink. */
export const PEEK_MIN = 6, PEEK_MAX = 10;
export const DRINK_MIN = 9, DRINK_MAX = 13;
/** A stomp: the thuds (seconds into it) and its length. */
export const STOMP_THUDS: readonly number[] = [0.7, 1.6, 2.5];
export const STOMP_S = 3.6;
/** A reaction to an arrow lasts this long, then it runs. */
export const REACT_S = 1.4;
/** At the door: the warning goes up at WARN_AT, it leaves at STEAL_S. */
export const STEAL_S = 3.4, WARN_AT = 2.2;
/** Seconds (counted only while the avatar is away from the door) from a shot to the theft. */
export const STEAL_DELAY_MIN = 20, STEAL_DELAY_MAX = 45;
/** The avatar is "away" farther than this from the door (and outside the cabin). */
export const AWAY_R = 12;
/** It borrows at most this many things at once, and keeps at most STASH_MAX. */
export const LOOT_MAX = 2;
export const STASH_MAX = 12;
/** The camera shake after a thud: its amplitude (m) and decay (1/s); the avatar's startle lasts STARTLE_S. */
export const SHAKE_AMP = 0.07, SHAKE_DECAY = 5;
export const STARTLE_S = 0.7;
/** Prints kept and their life (s). */
export const PRINT_MAX = 160, PRINT_LIFE = 300;
/** Meters per gait cycle (two steps) running and walking. */
export const STRIDE_RUN = 2.8, STRIDE_WALK = 1.8;
/** An arrow within BODY_HIT of its axis (and below its head) is caught or glances off; within NEAR_R it dodges. */
export const BODY_HIT = 0.55, NEAR_R = 3.5;
/** Staged beats (the demo probe): cover in the camera's view cone (cos of the angle off its axis; the loose second
 *  try), and the run past: its depth in front of the avatar and its start and end either side of the view (m). */
export const STAGE_COS = Math.cos((26 * Math.PI) / 180), STAGE_COS_LOOSE = Math.cos((40 * Math.PI) / 180);
export const STAGE_RUN_DEPTH = 13, STAGE_RUN_SIDE = 15;
/** A staged drink: the shore spot's distance from the avatar (m). */
export const STAGE_DRINK_LO = 9, STAGE_DRINK_HI = 15;
/** A run or a walk that has not arrived after this long (s) ends where it was going. */
export const MOVE_GIVE_UP_S = 45;
/** After the shared meal it stays by the fire at least this long (s), beaming. */
export const SHARE_STAY_S = 30;
/** After a visit to the fire it stays away this long (s). */
export const FIRE_COOL = 60;
/** A peek's cycle (s): it leans out, holds, ducks back. */
export const PEEK_CYCLE = 3.4;
/** How far the prints sit either side of its path (m). */
const FOOT_W = 0.24;
/** It keeps this far from a trunk's middle beyond the trunk (m). */
const TRUNK_CLEAR = 0.45;
const TAU = Math.PI * 2;

// ------------------------------------------------------------------------------------------------ the save

export const SASQUATCH_KEY = "lucid.kgw.sasquatch.v1";

/** Something borrowed from the house: a placed find (its owned id) or larder food (the whole item, to give back). */
export type SqLoot = { readonly kind: "find"; readonly id: string } | { readonly kind: "food"; readonly item: LarderItem };
/** The warning left by the door. */
export interface SqSign { readonly x: number; readonly z: number; readonly yaw: number }

export interface SasquatchSave {
  readonly v: 1;
  /** Sightings. */
  readonly seen: number;
  /** Print trails the avatar came upon. */
  readonly prints: number;
  /** Times it was shot at. */
  readonly shots: number;
  /** What it borrowed and still keeps. */
  readonly stash: readonly SqLoot[];
  /** A Leviathan-class monster was landed. */
  readonly friend: boolean;
  /** Meals shared at the fire. */
  readonly meals: number;
  /** The warning by the door (until it is a friend). */
  readonly warn: SqSign | null;
}

export const DEFAULT_SASQUATCH: SasquatchSave = Object.freeze({
  v: 1 as const, seen: 0, prints: 0, shots: 0, stash: Object.freeze([]) as readonly SqLoot[], friend: false, meals: 0, warn: null,
});

const count = (x: unknown): number => (typeof x === "number" && Number.isInteger(x) && x >= 0 && x < 1e9 ? x : 0);
const fin = (x: unknown, lim: number): x is number => typeof x === "number" && Number.isFinite(x) && Math.abs(x) <= lim;

function parseLoot(v: unknown): SqLoot | null {
  if (!v || typeof v !== "object") return null;
  const o = v as Record<string, unknown>;
  if (o.kind === "find") return typeof o.id === "string" && EGG_RE.test(o.id) ? { kind: "find", id: o.id } : null;
  if (o.kind === "food") {
    const it = parseLarder({ items: [o.item] }).items[0];
    return it ? { kind: "food", item: it } : null;
  }
  return null;
}

const lootKey = (l: SqLoot): string => (l.kind === "find" ? `f:${l.id}` : `k:${l.item.id}`);

/** A stored Sasquatch save (an object or its JSON); anything missing or malformed falls back field by field (never
 *  throws). The stash keeps good, distinct entries only, at most STASH_MAX. */
export function parseSasquatch(raw: unknown): SasquatchSave {
  let v: unknown = raw;
  if (typeof v === "string") {
    try { v = JSON.parse(v); } catch { return DEFAULT_SASQUATCH; }
  }
  if (!v || typeof v !== "object" || Array.isArray(v)) return DEFAULT_SASQUATCH;
  const o = v as Record<string, unknown>;
  const stash: SqLoot[] = [];
  const seen = new Set<string>();
  if (Array.isArray(o.stash)) {
    for (const x of o.stash) {
      if (stash.length >= STASH_MAX) break;
      const l = parseLoot(x);
      if (!l || seen.has(lootKey(l))) continue;
      seen.add(lootKey(l));
      stash.push(l);
    }
  }
  const w = o.warn as Record<string, unknown> | null | undefined;
  const warn = w && typeof w === "object" && fin(w.x, 500) && fin(w.z, 500) && fin(w.yaw, 7) ? { x: w.x, z: w.z, yaw: w.yaw } : null;
  const friend = o.friend === true;
  return {
    v: 1, seen: count(o.seen), prints: count(o.prints), shots: count(o.shots), stash, friend, meals: count(o.meals),
    warn: friend ? null : warn,
  };
}

/** A landed fish of `speciesId`: a Leviathan-class monster makes it a friend (the warning comes down); anything else
 *  changes nothing (the same save back). */
export function befriend(s: SasquatchSave, speciesId: string): SasquatchSave {
  if (s.friend || speciesById(speciesId)?.monster !== true) return s;
  return { ...s, friend: true, warn: null };
}

/** Up to LOOT_MAX distinct things to borrow, drawn from what the house holds now (`cands`), never anything else. */
export function pickLoot(cands: readonly SqLoot[], rand: Rand): SqLoot[] {
  const pool: SqLoot[] = [];
  const keys = new Set<string>();
  for (const c of cands) if (!keys.has(lootKey(c))) { keys.add(lootKey(c)); pool.push(c); }
  if (!pool.length) return [];
  const n = Math.min(pool.length, rand() < 0.5 ? 1 : LOOT_MAX);
  const out: SqLoot[] = [];
  for (let i = 0; i < n; i++) {
    const k = Math.min(pool.length - 1, Math.floor(rand() * pool.length));
    out.push(pool[k]!);
    pool.splice(k, 1);
  }
  return out;
}

/** The borrowed things go into the stash (no repeats, at most STASH_MAX: past that it borrows nothing more). */
export function stashLoot(s: SasquatchSave, loot: readonly SqLoot[]): SasquatchSave {
  const have = new Set(s.stash.map(lootKey));
  const add: SqLoot[] = [];
  for (const l of loot) {
    if (s.stash.length + add.length >= STASH_MAX) break;
    if (have.has(lootKey(l))) continue;
    have.add(lootKey(l));
    add.push(l);
  }
  return add.length ? { ...s, stash: [...s.stash, ...add] } : s;
}

// ------------------------------------------------------------------------------------------------ the place

export interface SqPoint { readonly x: number; readonly z: number }
/** A spot to stand at, facing `yaw` (yaw 0 faces +Z). */
export interface SqSpot extends SqPoint { readonly yaw: number }
/** A cover: a trunk (r its radius) or a corner of the house (r 0). */
export interface SqCover extends SqPoint { readonly r: number }
export interface SqBox { readonly minX: number; readonly maxX: number; readonly minZ: number; readonly maxZ: number }

/** Where it lives, from the scene (world x/z). */
export interface SqPlace {
  readonly cover: readonly SqCover[];
  /** The forest's edge: where it comes from and where it goes. */
  readonly edges: readonly SqPoint[];
  /** Drinking spots at the water's edge, facing the water. */
  readonly shore: readonly SqSpot[];
  /** The house's keep-out box (the cabin, its wing and porch, with a margin). */
  readonly house: SqBox;
  /** Spots outside the walls, facing the wall it pounds. */
  readonly walls: readonly SqSpot[];
  /** By the porch steps, facing the door. */
  readonly door: SqSpot;
  /** Where the warning stands. */
  readonly sign: SqSpot;
  /** The far bench at the fire, facing the flames; `y` the seat's height. */
  readonly seat: SqSpot & { readonly y: number };
  /** The lake to go around (null: none, the island's sea is outside the land). */
  readonly water: { readonly cx: number; readonly cz: number; readonly rx: number; readonly rz: number } | null;
  /** Open land at (x, z). */
  land(x: number, z: number): boolean;
}

/** The world around it this frame. */
export interface SqWorld {
  /** The avatar. */
  readonly ax: number;
  readonly az: number;
  readonly inCabin: boolean;
  readonly hunting: boolean;
  /** The avatar's run (m/s): it runs at SQ_RUN_K times this. */
  readonly avatarRun: number;
  /** The camera and its forward on the ground (unit). */
  readonly camX: number;
  readonly camZ: number;
  readonly fwdX: number;
  readonly fwdZ: number;
  readonly fireLit: boolean;
  /** Food turns on the spit. */
  readonly spitFood: boolean;
}

// ------------------------------------------------------------------------------------------------ the state

export type SqState = "hidden" | "run" | "walk" | "peek" | "drink" | "stomp" | "react" | "steal" | "sit";
/** What a run or a walk ends in. */
export type SqAfter = "peek" | "drink" | "stomp" | "steal" | "sit" | "hide";
export type SqReact = "catch" | "glance" | "dodge";
export type SqFace = "wary" | "friend" | "beam";
export type SqEventKind = "appear" | "hide" | "step" | "thud" | "steal" | "warn" | "react" | "sit" | "return" | "whoop";

/** One event (pooled: read it before the next step). `power` 0..1 (a step's weight, a thud's force); `loot` only on
 *  "return" (what it hands back). */
export interface SqEvent { kind: SqEventKind; x: number; z: number; power: number; react: SqReact | null; loot: readonly SqLoot[] | null }

export type SqForce = "peek" | "drink" | "run" | "thud" | "steal" | "campfire" | "hide";

/** Floats per print in the ring: x, z, yaw, side, born (the clock), trail. */
export const PRINT_F = 6;
const PATH_MAX = 16;
const EV_MAX = 16;

export interface SqSim {
  save: SasquatchSave;
  /** The save changed since the owner last stored it. */
  dirty: boolean;
  readonly rand: Rand;
  place: SqPlace;
  state: SqState;
  /** Seconds in this state, and the clock since it began. */
  t: number;
  clock: number;
  /** How long this state lasts (peek, drink). */
  dur: number;
  x: number;
  z: number;
  yaw: number;
  /** Ground speed now (m/s). */
  speed: number;
  /** The gait's phase 0..1 (by distance over the stride). */
  phase: number;
  /** The side it leans out to (peek) or carries on. */
  side: 1 | -1;
  after: SqAfter;
  /** Peeks left in this sighting. */
  plan: number;
  react: SqReact | null;
  /** Seconds hidden until the next sighting. */
  next: number;
  hunting: boolean;
  /** Seconds (while the avatar is away) until it borrows from the house; -1 none. */
  grudge: number;
  /** The clock of the last thud. */
  thudAt: number;
  thuds: number;
  /** The meal was shared this visit. */
  fed: boolean;
  warned: boolean;
  /** Seconds before it may walk to the fire again. */
  fireCool: number;
  /** A beat forced by the demo probe: it holds its ground (no flight from the avatar) until it next hides. */
  staged: boolean;
  /** The cover it peeks from (index into place.cover), -1 none. */
  cover: number;
  readonly path: Float32Array;
  pathN: number;
  pathAt: number;
  readonly prints: Float32Array;
  printN: number;
  printHead: number;
  trail: number;
  trailSeen: number;
  /** Old signs along the seeded trail: a broken branch and a rock stack. */
  readonly signs: { kind: "branch" | "rocks"; x: number; z: number; yaw: number }[];
  readonly ev: SqEvent[];
  evN: number;
}

/** A seeded 0..1 stream (mulberry32). */
export function sqRand(seed: number): Rand {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

const between = (r: Rand, lo: number, hi: number): number => lo + (hi - lo) * r();
const wrap = (a: number): number => Math.atan2(Math.sin(a), Math.cos(a));

export function newSasquatch(place: SqPlace, save: SasquatchSave, rand: Rand): SqSim {
  const ev: SqEvent[] = [];
  for (let i = 0; i < EV_MAX; i++) ev.push({ kind: "step", x: 0, z: 0, power: 0, react: null, loot: null });
  const e0 = place.edges[0] ?? { x: 0, z: -30 };
  const s: SqSim = {
    save, dirty: false, rand, place, state: "hidden", t: 0, clock: 0, dur: 0, x: e0.x, z: e0.z, yaw: 0, speed: 0, phase: 0, side: 1,
    after: "hide", plan: 0, react: null, next: between(rand, SIGHT_MIN * 0.5, SIGHT_MAX * 0.5), hunting: false,
    grudge: save.friend ? -1 : save.shots > 0 && save.stash.length === 0 ? between(rand, STEAL_DELAY_MIN, STEAL_DELAY_MAX) : -1,
    thudAt: -1e9, thuds: 0, fed: false, warned: false, fireCool: 0, staged: false, cover: -1,
    path: new Float32Array(PATH_MAX * 2), pathN: 0, pathAt: 0,
    prints: new Float32Array(PRINT_MAX * PRINT_F), printN: 0, printHead: 0, trail: 0, trailSeen: 0, signs: [], ev, evN: 0,
  };
  return s;
}

// ------------------------------------------------------------------------------------------------ small helpers

function push(s: SqSim, kind: SqEventKind, power = 0, react: SqReact | null = null, loot: readonly SqLoot[] | null = null): void {
  if (s.evN >= s.ev.length) return;
  const e = s.ev[s.evN++]!;
  e.kind = kind; e.x = s.x; e.z = s.z; e.power = power; e.react = react; e.loot = loot;
}

function setState(s: SqSim, st: SqState, dur = 0): void {
  s.state = st;
  s.t = 0;
  s.dur = dur;
}

const dist = (ax: number, az: number, bx: number, bz: number): number => Math.hypot(ax - bx, az - bz);
const avatarNear = (s: SqSim, w: SqWorld, r: number): boolean => !s.staged && !w.inCabin && dist(w.ax, w.az, s.x, s.z) < r;
const away = (s: SqSim, w: SqWorld): boolean => !w.inCabin && dist(w.ax, w.az, s.place.door.x, s.place.door.z) > AWAY_R;
const faceTo = (s: SqSim, x: number, z: number): void => { s.yaw = Math.atan2(x - s.x, z - s.z); };

/** Add a print to the ring. */
export function addPrint(s: SqSim, x: number, z: number, yaw: number, side: number, born: number): void {
  const o = s.printHead * PRINT_F;
  const p = s.prints;
  p[o] = x; p[o + 1] = z; p[o + 2] = yaw; p[o + 3] = side; p[o + 4] = born; p[o + 5] = s.trail;
  s.printHead = (s.printHead + 1) % PRINT_MAX;
  if (s.printN < PRINT_MAX) s.printN++;
}

/** A foot's print beside the body at (x, z) heading `yaw`. */
function footPrint(s: SqSim, side: number): void {
  const px = Math.cos(s.yaw) * side * FOOT_W, pz = -Math.sin(s.yaw) * side * FOOT_W;
  addPrint(s, s.x + px, s.z + pz, s.yaw, side, s.clock);
}

/** An old trail of prints from (ax, az) to (bx, bz), the last print `age` seconds old (older back along it), with a
 *  broken branch and a rock stack beside it. */
export function seedTrail(s: SqSim, ax: number, az: number, bx: number, bz: number, age: number): void {
  s.trail++;
  const len = dist(ax, az, bx, bz);
  const n = Math.min(PRINT_MAX - s.printN, Math.floor(len / (STRIDE_WALK / 2)));
  const yaw = Math.atan2(bx - ax, bz - az);
  const lx = Math.cos(yaw), lz = -Math.sin(yaw);
  for (let i = 0; i < n; i++) {
    const u = (i + 0.5) / n, side = i % 2 ? 1 : -1;
    const wob = 0.25 * Math.sin(i * 0.7);
    addPrint(s, ax + (bx - ax) * u + lx * (side * FOOT_W + wob), az + (bz - az) * u + lz * (side * FOOT_W + wob), yaw + 0.1 * Math.sin(i * 1.3), side, s.clock - age - (1 - u) * 40);
  }
  const r = s.rand;
  const at = (u: number, off: number): [number, number] => [ax + (bx - ax) * u + lx * off, az + (bz - az) * u + lz * off];
  const [qx, qz] = at(0.35 + 0.1 * r(), 1.1 + 0.4 * r());
  s.signs.push({ kind: "branch", x: qx, z: qz, yaw: r() * TAU });
  const [kx, kz] = at(0.65 + 0.1 * r(), -(1.2 + 0.4 * r()));
  s.signs.push({ kind: "rocks", x: kx, z: kz, yaw: r() * TAU });
}

/** The print's age now (s), and whether it still shows. */
export const printAge = (s: SqSim, i: number): number => s.clock - s.prints[i * PRINT_F + 4]!;

// ------------------------------------------------------------------------------------------------ paths

const H_MARGIN = 0.4;

/** Does segment a-b cross the box (slab test)? */
function segBox(ax: number, az: number, bx: number, bz: number, b: SqBox): boolean {
  let t0 = 0, t1 = 1;
  const dx = bx - ax, dz = bz - az;
  const clip = (p: number, q: number): boolean => {
    if (Math.abs(p) < 1e-9) return q >= 0;
    const r = q / p;
    if (p < 0) { if (r > t1) return false; if (r > t0) t0 = r; } else { if (r < t0) return false; if (r < t1) t1 = r; }
    return true;
  };
  return clip(-dx, ax - b.minX) && clip(dx, b.maxX - ax) && clip(-dz, az - b.minZ) && clip(dz, b.maxZ - az) && t0 <= t1;
}

function pathPush(s: SqSim, x: number, z: number): void {
  if (s.pathN >= PATH_MAX) return;
  // never a waypoint inside a trunk's clearance (it could not be reached): out to its edge
  const C = s.place.cover;
  for (let i = 0; i < C.length; i++) {
    const c = C[i]!;
    if (c.r <= 0) continue;
    const dx = x - c.x, dz = z - c.z, d = Math.hypot(dx, dz), min = c.r + TRUNK_CLEAR + 0.05;
    if (d < min) {
      const k = d > 1e-4 ? min / d : 0;
      x = d > 1e-4 ? c.x + dx * k : c.x + min;
      z = d > 1e-4 ? c.z + dz * k : c.z;
    }
  }
  s.path[s.pathN * 2] = x;
  s.path[s.pathN * 2 + 1] = z;
  s.pathN++;
}

/** Segment a-b around the lake: a waypoint pushed out past the shore where it would cross the water (twice at most). */
function lakeLeg(s: SqSim, ax: number, az: number, bx: number, bz: number, depth: number): void {
  const L = s.place.water;
  if (L && depth < 3) {
    // closest point of the segment to the lake's middle, in the ellipse's unit space
    const ux = (ax - L.cx) / L.rx, uz = (az - L.cz) / L.rz, vx = (bx - L.cx) / L.rx, vz = (bz - L.cz) / L.rz;
    const dx = vx - ux, dz = vz - uz, dd = dx * dx + dz * dz;
    const k = dd > 1e-9 ? Math.max(0, Math.min(1, -(ux * dx + uz * dz) / dd)) : 0;
    let cx = ux + dx * k, cz = uz + dz * k;
    const r = Math.hypot(cx, cz);
    if (r < 1.12) {
      if (r < 1e-4) { cx = -dz; cz = dx; } // straight through the middle: round the side
      const n = Math.hypot(cx, cz) || 1;
      const wx = L.cx + (cx / n) * 1.3 * L.rx, wz = L.cz + (cz / n) * 1.3 * L.rz;
      lakeLeg(s, ax, az, wx, wz, depth + 1);
      lakeLeg(s, wx, wz, bx, bz, depth + 1);
      return;
    }
  }
  pathPush(s, bx, bz);
}

/** Plan a path from where it stands to (tx, tz): around the house (by one or two of its corners) and the lake. */
export function planTo(s: SqSim, tx: number, tz: number): void {
  s.pathN = 0;
  s.pathAt = 0;
  planLeg(s, s.x, s.z, tx, tz);
}

/** Append the way from (ax, az) to (tx, tz) to the path. */
function planLeg(s: SqSim, ax: number, az: number, tx: number, tz: number): void {
  const H = s.place.house, m = H_MARGIN;
  if (!segBox(ax, az, tx, tz, H)) { lakeLeg(s, ax, az, tx, tz, 0); return; }
  const cs = [H.minX - m, H.minZ - m, H.maxX + m, H.minZ - m, H.maxX + m, H.maxZ + m, H.minX - m, H.maxZ + m];
  const clear = (px: number, pz: number, qx: number, qz: number): boolean => !segBox(px, pz, qx, qz, H);
  let best = Infinity, b1 = -1, b2 = -1;
  for (let i = 0; i < 4; i++) {
    const x1 = cs[i * 2]!, z1 = cs[i * 2 + 1]!;
    if (clear(ax, az, x1, z1) && clear(x1, z1, tx, tz)) {
      const d = dist(ax, az, x1, z1) + dist(x1, z1, tx, tz);
      if (d < best) { best = d; b1 = i; b2 = -1; }
    }
  }
  if (b1 < 0) {
    for (let i = 0; i < 4; i++) for (let j = 0; j < 4; j++) {
      if (i === j) continue;
      const x1 = cs[i * 2]!, z1 = cs[i * 2 + 1]!, x2 = cs[j * 2]!, z2 = cs[j * 2 + 1]!;
      if (!clear(ax, az, x1, z1) || !clear(x1, z1, x2, z2) || !clear(x2, z2, tx, tz)) continue;
      const d = dist(ax, az, x1, z1) + dist(x1, z1, x2, z2) + dist(x2, z2, tx, tz);
      if (d < best) { best = d; b1 = i; b2 = j; }
    }
  }
  if (b1 < 0) { lakeLeg(s, ax, az, tx, tz, 0); return; } // starts inside the margin: straight out
  let px = ax, pz = az;
  for (const c of b2 < 0 ? [b1] : [b1, b2]) {
    const x = cs[c * 2]!, z = cs[c * 2 + 1]!;
    lakeLeg(s, px, pz, x, z, 0);
    px = x; pz = z;
  }
  lakeLeg(s, px, pz, tx, tz, 0);
}

/** The path's end (where it is going). */
export function pathEnd(s: SqSim): SqPoint | null {
  return s.pathN ? { x: s.path[s.pathN * 2 - 2]!, z: s.path[s.pathN * 2 - 1]! } : null;
}

// ------------------------------------------------------------------------------------------------ choosing spots

/** The edge farthest from the avatar (one of the three farthest, at random). */
function farEdge(s: SqSim, w: SqWorld): SqPoint {
  const E = s.place.edges;
  let a = -1, b = -1, c = -1, da = -1, db = -1, dc = -1;
  for (let i = 0; i < E.length; i++) {
    const d = dist(E[i]!.x, E[i]!.z, w.ax, w.az);
    if (d > da) { c = b; dc = db; b = a; db = da; a = i; da = d; } else if (d > db) { c = b; dc = db; b = i; db = d; } else if (d > dc) { c = i; dc = d; }
  }
  const k = s.rand();
  const pick = k < 0.5 || b < 0 ? a : k < 0.8 || c < 0 ? b : c;
  return E[pick] ?? { x: s.x, z: s.z - 30 };
}

/** The edge nearest to (x, z), at least `far` m from the avatar when one is. */
function edgeNear(s: SqSim, w: SqWorld, x: number, z: number, far: number): SqPoint {
  const E = s.place.edges;
  let best = -1, bd = Infinity, any = -1, ad = Infinity;
  for (let i = 0; i < E.length; i++) {
    const d = dist(E[i]!.x, E[i]!.z, x, z);
    if (d < ad) { ad = d; any = i; }
    if (dist(E[i]!.x, E[i]!.z, w.ax, w.az) >= far && d < bd) { bd = d; best = i; }
  }
  return E[best >= 0 ? best : any] ?? { x, z };
}

/** A cover 8..24 m from the avatar, in front of the camera when one is (not `not`); -1 when none. `staged` (a forced
 *  beat): only cover whose hiding spot is 8..14 m from the avatar well inside the camera's view (cos > STAGE_COS),
 *  else within STAGE_COS_LOOSE and 6..18 m; -1 when even that has none. */
function pickCover(s: SqSim, w: SqWorld, not: number, staged = false): number {
  const C = s.place.cover;
  let best = -1, bs = -Infinity;
  for (let pass = 0; pass < (staged ? 2 : 1); pass++) {
    const lo = staged ? (pass ? 6 : 8) : 8, hi = staged ? (pass ? 18 : 14) : 24, cone = pass ? STAGE_COS_LOOSE : STAGE_COS;
    for (let i = 0; i < C.length; i++) {
      if (i === not) continue;
      const c = C[i]!;
      const b1 = behind(s, w, i, 1), b2 = behind(s, w, i, -1), H = s.place.house;
      const d = staged ? dist(b1.x, b1.z, w.ax, w.az) : dist(c.x, c.z, w.ax, w.az);
      if (d < lo || d > hi || (w.inCabin && c.r === 0)) continue;
      if (segBox(b1.x, b1.z, b1.x, b1.z, H) || segBox(b2.x, b2.z, b2.x, b2.z, H)) continue; // hiding there would be in the house
      const vx = (staged ? b1.x : c.x) - w.camX, vz = (staged ? b1.z : c.z) - w.camZ, vl = Math.hypot(vx, vz) || 1;
      const front = (vx * w.fwdX + vz * w.fwdZ) / vl;
      if (staged && front < cone) continue;
      const score = staged
        ? front - Math.abs(d - 11) * 0.03 + s.rand() * 0.05
        : (front > 0.75 ? 2 : front > 0.3 ? 1 : 0) + (c.r > 0 ? 0.5 : 0) + s.rand() * 0.9;
      if (score > bs) { bs = score; best = i; }
    }
    if (best >= 0) break;
  }
  return best;
}

/** The spot behind cover i, out of the camera's line of sight, toward `side` so that leaning out that way clears a
 *  wide trunk (its body's edge at the trunk's edge). */
function behind(s: SqSim, w: SqWorld, i: number, side: number): SqPoint {
  const c = s.place.cover[i]!;
  let nx = c.x - w.camX, nz = c.z - w.camZ;
  const l = Math.hypot(nx, nz) || 1;
  nx /= l; nz /= l;
  const d = c.r + 0.6, lat = side * Math.max(0, c.r - 0.25); // its shoulder just at the trunk's edge
  return { x: c.x + nx * d - nz * lat, z: c.z + nz * d + nx * lat };
}

// ------------------------------------------------------------------------------------------------ starting things

function goTo(s: SqSim, x: number, z: number, after: SqAfter, walk = false): void {
  planTo(s, x, z);
  s.after = after;
  setState(s, walk ? "walk" : "run");
}

function leave(s: SqSim, w: SqWorld): void {
  const e = farEdge(s, w);
  s.cover = -1;
  goTo(s, e.x, e.z, "hide");
}

function appear(s: SqSim, x: number, z: number): void {
  s.x = x; s.z = z;
  s.save = { ...s.save, seen: s.save.seen + 1 };
  s.dirty = true;
  s.fed = false;
  push(s, "appear");
}

function startPeek(s: SqSim, w: SqWorld, i: number, plan: number): void {
  s.side = s.rand() < 0.5 ? 1 : -1;
  const p = behind(s, w, i, s.side);
  s.x = p.x; s.z = p.z;
  s.cover = i;
  faceTo(s, w.ax, w.az);
  s.plan = plan;
  setState(s, "peek", between(s.rand, PEEK_MIN, PEEK_MAX));
}

/** A staged run past: from just out of the view on one side, across it STAGE_RUN_DEPTH m in front of the avatar, out
 *  of the view on the other side, then on to the forest's edge. False when neither way across is open land. */
function startStagedRun(s: SqSim, w: SqWorld): boolean {
  const px = w.ax + w.fwdX * STAGE_RUN_DEPTH, pz = w.az + w.fwdZ * STAGE_RUN_DEPTH;
  const qx = -w.fwdZ, qz = w.fwdX, H = s.place.house;
  const open = (x: number, z: number): boolean => s.place.land(x, z) && !segBox(x, z, x, z, H);
  if (!open(px, pz)) return false;
  const first = s.rand() < 0.5 ? 1 : -1;
  for (const dir of [first, -first]) {
    const sx = px + qx * STAGE_RUN_SIDE * dir, sz = pz + qz * STAGE_RUN_SIDE * dir;
    const ex = px - qx * STAGE_RUN_SIDE * dir, ez = pz - qz * STAGE_RUN_SIDE * dir;
    if (!open(sx, sz) || !open(ex, ez) || segBox(sx, sz, ex, ez, H)) continue;
    appear(s, sx, sz);
    s.cover = -1;
    s.yaw = Math.atan2(-qx * dir, -qz * dir);
    s.pathN = 0;
    s.pathAt = 0;
    pathPush(s, px, pz);
    pathPush(s, ex, ez);
    const e = edgeNear(s, w, ex - qx * 20 * dir, ez - qz * 20 * dir, 14);
    planLeg(s, ex, ez, e.x, e.z);
    s.after = "hide";
    setState(s, "run");
    return true;
  }
  return false;
}

function startRunPast(s: SqSim, w: SqWorld): void {
  const px = w.ax + w.fwdX * 13, pz = w.az + w.fwdZ * 13;
  const qx = -w.fwdZ, qz = w.fwdX, dir = s.rand() < 0.5 ? 1 : -1;
  let sx = px + qx * 26 * dir, sz = pz + qz * 26 * dir;
  if (!s.place.land(sx, sz) || segBox(sx, sz, sx, sz, s.place.house)) { const e = edgeNear(s, w, sx, sz, 18); sx = e.x; sz = e.z; }
  const end = edgeNear(s, w, px - qx * 30 * dir, pz - qz * 30 * dir, 14);
  appear(s, sx, sz);
  s.cover = -1;
  // through the pass point in front of the avatar (or halfway when that is water), on to the far edge
  const open = s.place.land(px, pz) && !segBox(px, pz, px, pz, s.place.house);
  const mx = open ? px : (sx + end.x) / 2, mz = open ? pz : (sz + end.z) / 2;
  planTo(s, mx, mz);
  planLeg(s, mx, mz, end.x, end.z);
  s.after = "hide";
  setState(s, "run");
}

function startDrink(s: SqSim, w: SqWorld, now: boolean): boolean {
  const S = s.place.shore;
  if (!S.length) return false;
  // staged (`now`): a spot in the camera's view STAGE_DRINK_LO..HI m from the avatar (nearer to the low end), else the
  // one nearest that band in front of the camera, else any; a sighting: one well away from the avatar, at random
  let best = -1, bd = Infinity;
  for (let i = 0; i < S.length; i++) {
    const d = dist(S[i]!.x, S[i]!.z, w.ax, w.az);
    const vx = S[i]!.x - w.camX, vz = S[i]!.z - w.camZ, front = (vx * w.fwdX + vz * w.fwdZ) / (Math.hypot(vx, vz) || 1);
    const band = d < STAGE_DRINK_LO ? STAGE_DRINK_LO - d : d > STAGE_DRINK_HI ? d - STAGE_DRINK_HI : 0;
    const score = now ? band * 3 + (d - STAGE_DRINK_LO) * 0.1 + (front > STAGE_COS_LOOSE ? 0 : front > 0 ? 40 : 80) : d < 14 ? Infinity : s.rand() * 30 + d * 0.2;
    if (score < bd) { bd = score; best = i; }
  }
  if (best < 0) return false;
  const sp = S[best]!;
  if (now) {
    appear(s, sp.x, sp.z);
    s.yaw = sp.yaw;
    setState(s, "drink", DRINK_MAX + 4);
    return true;
  }
  const e = edgeNear(s, w, sp.x, sp.z, 18);
  appear(s, e.x, e.z);
  goTo(s, sp.x, sp.z, "drink");
  return true;
}

/** At a wall of the house: the one farthest from the avatar (out of its sight), or (`seen`, a staged beat) the one
 *  most in front of the camera. */
function startStomp(s: SqSim, w: SqWorld, seen = false): boolean {
  const W = s.place.walls;
  if (!W.length) return false;
  let best = 0, bd = -Infinity;
  for (let i = 0; i < W.length; i++) {
    const p = W[i]!;
    const vx = p.x - w.camX, vz = p.z - w.camZ, vl = Math.hypot(vx, vz) || 1;
    const d = seen ? (vx * w.fwdX + vz * w.fwdZ) / vl - vl * 0.01 : dist(p.x, p.z, w.ax, w.az) + s.rand() * 4;
    if (d > bd) { bd = d; best = i; }
  }
  const sp = W[best]!;
  appear(s, sp.x, sp.z);
  s.cover = -1;
  s.yaw = sp.yaw;
  s.thuds = 0;
  setState(s, "stomp", STOMP_S);
  return true;
}

function startSteal(s: SqSim, w: SqWorld, now: boolean): void {
  const d = s.place.door;
  s.grudge = -1;
  s.warned = false;
  s.cover = -1;
  if (now) {
    appear(s, d.x, d.z);
    s.yaw = d.yaw;
    beginSteal(s);
    return;
  }
  const e = edgeNear(s, w, d.x, d.z, 16);
  appear(s, e.x, e.z);
  goTo(s, d.x, d.z, "steal");
}

function beginSteal(s: SqSim): void {
  setState(s, "steal", STEAL_S);
  s.yaw = s.place.door.yaw;
  s.trail++;
  // big muddy prints all over by the door
  for (let i = 0; i < 8; i++) {
    const a = s.rand() * TAU, r = 0.4 + s.rand() * 1.3;
    addPrint(s, s.x + Math.sin(a) * r, s.z + Math.cos(a) * r, s.rand() * TAU, i % 2 ? 1 : -1, s.clock);
  }
  push(s, "steal");
}

function startCampfire(s: SqSim, w: SqWorld, now: boolean): void {
  const seat = s.place.seat;
  s.cover = -1;
  if (now) {
    appear(s, seat.x, seat.z);
    sitDown(s);
    return;
  }
  // out of the dark 14 m behind its bench (straight behind it, else turned a little at a time toward open land: the
  // lake may lie behind it), else from the nearest forest edge
  let from: SqPoint | null = null;
  for (let k = 0; k < 7 && !from; k++) {
    const a = seat.yaw + Math.PI + (k % 2 ? 1 : -1) * Math.ceil(k / 2) * 0.45;
    const bx = seat.x + Math.sin(a) * 14, bz = seat.z + Math.cos(a) * 14;
    if (s.place.land(bx, bz) && !segBox(bx, bz, bx, bz, s.place.house) && dist(bx, bz, w.ax, w.az) > 8) from = { x: bx, z: bz };
  }
  from ??= edgeNear(s, w, seat.x, seat.z, 10);
  appear(s, from.x, from.z);
  goTo(s, seat.x, seat.z, "sit", true);
}

function sitDown(s: SqSim): void {
  const seat = s.place.seat;
  s.x = seat.x; s.z = seat.z; s.yaw = seat.yaw;
  setState(s, "sit");
  push(s, "sit");
  if (s.save.stash.length) {
    const loot = s.save.stash;
    s.save = { ...s.save, stash: [] };
    s.dirty = true;
    push(s, "return", 0, null, loot);
  }
}

function startSighting(s: SqSim, w: SqWorld): void {
  const r = s.rand();
  const atHouse = w.inCabin || dist(w.ax, w.az, (s.place.house.minX + s.place.house.maxX) / 2, (s.place.house.minZ + s.place.house.maxZ) / 2) < 16;
  let kind: "peek" | "run" | "drink" | "stomp" = r < 0.45 ? "peek" : r < 0.7 ? "run" : r < 0.85 ? "drink" : "stomp";
  if (kind === "stomp" && (!atHouse || w.hunting || s.save.friend)) kind = "peek";
  if (kind === "run" && w.inCabin) kind = "peek";
  if (s.rand() < 0.25) push(s, "whoop", 0.4 + 0.4 * s.rand());
  if (kind === "drink" && startDrink(s, w, false)) return;
  if (kind === "stomp" && startStomp(s, w)) return;
  if (kind === "peek" || kind === "drink" || kind === "stomp") {
    const i = pickCover(s, w, -1);
    if (i >= 0) {
      startPeek(s, w, i, s.rand() < 0.6 ? 1 : 0);
      appear(s, s.x, s.z);
      return;
    }
  }
  startRunPast(s, w);
}

function schedule(s: SqSim): void {
  s.next = s.hunting ? between(s.rand, HUNT_SIGHT_MIN, HUNT_SIGHT_MAX) : between(s.rand, SIGHT_MIN, SIGHT_MAX);
}

// ------------------------------------------------------------------------------------------------ moving

/** Run or walk along the path; true on arrival. Steps leave prints and "step" events. */
function move(s: SqSim, h: number, speed: number, stride: number, power: number): boolean {
  let left = speed * h, moved = 0;
  while (left > 1e-6 && s.pathAt < s.pathN) {
    const tx = s.path[s.pathAt * 2]!, tz = s.path[s.pathAt * 2 + 1]!;
    const d = dist(s.x, s.z, tx, tz);
    if (d > 1e-4) {
      const want = Math.atan2(tx - s.x, tz - s.z);
      const turn = wrap(want - s.yaw);
      s.yaw = wrap(s.yaw + Math.max(-7 * h, Math.min(7 * h, turn)));
    }
    if (d <= left) { s.x = tx; s.z = tz; left -= d; moved += d; s.pathAt++; continue; }
    s.x += ((tx - s.x) / d) * left;
    s.z += ((tz - s.z) / d) * left;
    moved += left;
    left = 0;
  }
  // around the trunks: out to the trunk's clearance and on round it toward the waypoint (so a trunk straight ahead
  // is skirted, never a wall it pushes against)
  const C = s.place.cover;
  for (let i = 0; i < C.length; i++) {
    const c = C[i]!;
    if (c.r <= 0) continue;
    const dx = s.x - c.x, dz = s.z - c.z, d = Math.hypot(dx, dz), min = c.r + TRUNK_CLEAR;
    if (d >= min || d < 1e-4) continue;
    let a = Math.atan2(dx, dz);
    if (s.pathAt < s.pathN) {
      const tx = s.path[s.pathAt * 2]! - c.x, tz = s.path[s.pathAt * 2 + 1]! - c.z;
      const turn = wrap(Math.atan2(tx, tz) - a);
      a += Math.max(-1, Math.min(1, turn / 0.05)) * Math.min(Math.abs(turn), (moved > 0 ? moved : 0.05) / min);
    }
    s.x = c.x + Math.sin(a) * min;
    s.z = c.z + Math.cos(a) * min;
  }
  s.speed = h > 0 ? moved / h : 0;
  const before = s.phase;
  s.phase = (s.phase + moved / stride) % 1;
  if (moved > 0 && (s.phase < before || (before < 0.5 && s.phase >= 0.5))) {
    const side = s.phase < 0.5 ? 1 : -1;
    footPrint(s, side);
    push(s, "step", power);
  }
  return s.pathAt >= s.pathN;
}

// ------------------------------------------------------------------------------------------------ a step

/** One step of its life. Fills s.ev (s.evN events) and returns the count. */
export function stepSasquatch(s: SqSim, dt: number, w: SqWorld): number {
  s.evN = 0;
  const h = Math.max(0, Math.min(0.25, Number.isFinite(dt) ? dt : 0));
  if (h <= 0) return 0;
  s.clock += h;
  s.t += h;
  if (w.hunting && !s.hunting && s.state === "hidden") s.next = Math.min(s.next, between(s.rand, HUNT_FIRST_MIN, HUNT_FIRST_MAX));
  s.hunting = w.hunting;
  if (s.fireCool > 0) s.fireCool = Math.max(0, s.fireCool - h);
  if (s.grudge > 0 && !s.save.friend && away(s, w)) s.grudge = Math.max(0, s.grudge - h);
  if (s.state !== "run" && s.state !== "walk") s.speed = 0;
  seePrints(s, w);
  switch (s.state) {
    case "hidden": {
      if (s.save.friend && w.fireLit && w.spitFood && s.fireCool <= 0) { startCampfire(s, w, false); break; }
      if (s.grudge === 0 && !s.save.friend && away(s, w)) { startSteal(s, w, false); break; }
      s.next -= h;
      if (s.next <= 0) startSighting(s, w);
      break;
    }
    case "run":
    case "walk": {
      const run = s.state === "run";
      const sp = run ? sqRunSpeed(w.avatarRun) : SQ_WALK;
      if (!move(s, h, sp, run ? STRIDE_RUN : STRIDE_WALK, run ? 1 : 0.55)) {
        // a way it cannot finish (something in the way it cannot get round): at the end of it, out of sight
        if (s.t < MOVE_GIVE_UP_S) break;
        const end = pathEnd(s);
        if (end) { s.x = end.x; s.z = end.z; }
        s.pathAt = s.pathN;
      }
      s.speed = 0;
      arrive(s, w);
      break;
    }
    case "peek": {
      faceTo(s, w.ax, w.az);
      if (avatarNear(s, w, FLEE_R * 0.9)) { leave(s, w); break; }
      if (s.t < s.dur) break;
      if (s.plan > 0) {
        const i = pickCover(s, w, s.cover);
        if (i >= 0) {
          s.side = s.rand() < 0.5 ? 1 : -1;
          const p = behind(s, w, i, s.side);
          s.plan--;
          s.cover = i;
          goTo(s, p.x, p.z, "peek");
          break;
        }
      }
      leave(s, w);
      break;
    }
    case "drink": {
      if (avatarNear(s, w, FLEE_R * 1.25)) { push(s, "whoop", 0.7); leave(s, w); break; }
      if (s.t >= s.dur) leave(s, w);
      break;
    }
    case "stomp": {
      if (avatarNear(s, w, FLEE_R * 0.75)) { leave(s, w); break; }
      while (s.thuds < STOMP_THUDS.length && s.t >= STOMP_THUDS[s.thuds]!) {
        s.thuds++;
        s.thudAt = s.clock;
        s.trail++;
        footPrint(s, s.thuds % 2 ? 1 : -1);
        push(s, "thud", s.thuds === STOMP_THUDS.length ? 1 : 0.8);
      }
      if (s.t >= s.dur) leave(s, w);
      break;
    }
    case "react": {
      if (s.t >= REACT_S) { if (!s.save.friend) push(s, "whoop", 0.8); leave(s, w); }
      break;
    }
    case "steal": {
      if (!s.warned && s.t >= WARN_AT) {
        s.warned = true;
        const sg = s.place.sign;
        if (!s.save.friend) { s.save = { ...s.save, warn: { x: sg.x, z: sg.z, yaw: sg.yaw } }; s.dirty = true; }
        push(s, "warn");
      }
      if (s.t >= s.dur) leave(s, w);
      break;
    }
    case "sit": {
      faceTo(s, s.place.seat.x + Math.sin(s.place.seat.yaw), s.place.seat.z + Math.cos(s.place.seat.yaw));
      // it stays while the fire burns: after the shared meal (dur: until when) once the spit is empty, at most 10 min
      if (!w.fireLit || (!w.spitFood && s.fed && s.t > s.dur) || s.t > 600) { s.fireCool = FIRE_COOL; leave(s, w); s.state = "walk"; }
      break;
    }
  }
  return s.evN;
}

function arrive(s: SqSim, w: SqWorld): void {
  switch (s.after) {
    case "peek": {
      if (s.cover >= 0) { faceTo(s, w.ax, w.az); setState(s, "peek", between(s.rand, PEEK_MIN, PEEK_MAX)); return; }
      leave(s, w);
      return;
    }
    case "drink": {
      let yaw = s.yaw;
      for (const sp of s.place.shore) if (dist(sp.x, sp.z, s.x, s.z) < 0.5) yaw = sp.yaw;
      s.yaw = yaw;
      setState(s, "drink", between(s.rand, DRINK_MIN, DRINK_MAX));
      return;
    }
    case "stomp": startStomp(s, w); return;
    case "steal": beginSteal(s); return;
    case "sit": sitDown(s); return;
    default: {
      setState(s, "hidden");
      s.cover = -1;
      s.staged = false;
      schedule(s);
      push(s, "hide");
    }
  }
}

/** The avatar came within 2 m of a print of a trail it had not come upon yet: one more trail seen. */
function seePrints(s: SqSim, w: SqWorld): void {
  if (w.inCabin) return;
  const p = s.prints;
  for (let i = 0; i < s.printN; i++) {
    const o = i * PRINT_F;
    if (p[o + 5]! <= s.trailSeen || s.clock - p[o + 4]! > PRINT_LIFE) continue;
    const dx = p[o]! - w.ax, dz = p[o + 1]! - w.az;
    if (dx * dx + dz * dz < 4) {
      s.trailSeen = p[o + 5]!;
      s.save = { ...s.save, prints: s.save.prints + 1 };
      s.dirty = true;
      return;
    }
  }
}

// ------------------------------------------------------------------------------------------------ the bow, the fire

/** An arrow's step p0-p1 against it: 2 into its body (caught or glancing off), 1 a near miss, 0 nothing (also while
 *  hidden or sitting by the fire). */
export function arrowTest(s: SqSim, x0: number, y0: number, z0: number, x1: number, y1: number, z1: number): 0 | 1 | 2 {
  if (s.state === "hidden" || s.state === "sit") return 0;
  const dx = x1 - x0, dz = z1 - z0, dd = dx * dx + dz * dz;
  const k = dd > 1e-12 ? Math.max(0, Math.min(1, ((s.x - x0) * dx + (s.z - z0) * dz) / dd)) : 0;
  const d = dist(x0 + dx * k, z0 + dz * k, s.x, s.z);
  const y = y0 + (y1 - y0) * k;
  if (d < BODY_HIT && y > 0.1 && y < SQ_HEIGHT + 0.1) return 2;
  return d < NEAR_R && y < SQ_HEIGHT + 2 ? 1 : 0;
}

/** It was shot at (an arrow into it, or a near miss): it catches and snaps the arrow or it glances off (into it), or
 *  it dodges (a near miss); never hurt. A first shot from a stranger sets the grudge (the theft later). Null while it
 *  is hidden or sitting by the fire. */
export function shotAt(s: SqSim, hit: "body" | "near", w: SqWorld): SqReact | null {
  if (s.state === "hidden" || s.state === "sit") return null;
  const react: SqReact = hit === "near" ? "dodge" : s.rand() < 0.6 ? "catch" : "glance";
  s.react = react;
  faceTo(s, w.ax, w.az);
  setState(s, "react", REACT_S);
  s.cover = -1;
  s.save = { ...s.save, shots: s.save.shots + 1 };
  s.dirty = true;
  if (!s.save.friend && s.grudge < 0) s.grudge = between(s.rand, STEAL_DELAY_MIN, STEAL_DELAY_MAX);
  push(s, "react", 1, react);
  return react;
}

/** The meal off the spit was eaten while it sits by the fire: its share; true when it was there to share it. */
export function shareMeal(s: SqSim): boolean {
  if (s.state !== "sit") return false;
  s.fed = true;
  s.dur = s.t + SHARE_STAY_S;
  s.save = { ...s.save, meals: s.save.meals + 1 };
  s.dirty = true;
  return true;
}

/** The face it shows: wary (a stranger), friend (soft smile, blue eyes) or beam (the shared meal: the biggest smile). */
export function faceOf(s: SqSim): SqFace {
  if (!s.save.friend) return "wary";
  return s.state === "sit" && s.fed ? "beam" : "friend";
}

/** The camera shake now (m): after a thud, decaying; always 0 with motion off. */
export function shakeOf(s: SqSim, motion: boolean): number {
  if (!motion) return 0;
  const u = s.clock - s.thudAt;
  return u < 0 || u > 1.2 ? 0 : SHAKE_AMP * Math.exp(-u * SHAKE_DECAY);
}

/** The avatar's startle 0..1 after a thud (a quick rise and fall over STARTLE_S). */
export function startleOf(s: SqSim): number {
  const u = s.clock - s.thudAt;
  return u < 0 || u > STARTLE_S ? 0 : Math.sin((Math.PI * u) / STARTLE_S);
}

/** How far it leans out of cover 0..1 while peeking (ducked back at the start of each PEEK_CYCLE). */
export function peekOut(s: SqSim): number {
  if (s.state !== "peek") return 0;
  const u = (s.t % PEEK_CYCLE) / PEEK_CYCLE;
  if (u < 0.12) return 0;
  if (u < 0.25) { const k = (u - 0.12) / 0.13; return k * k * (3 - 2 * k); }
  if (u < 0.62) return 1;
  if (u < 0.74) { const k = 1 - (u - 0.62) / 0.12; return k * k * (3 - 2 * k); }
  return 0;
}

/** The world's probe forcing a beat (the sample grove's demo): false when it cannot be done here. */
export function forceSasquatch(s: SqSim, kind: SqForce, w: SqWorld): boolean {
  s.evN = 0;
  s.staged = kind !== "hide";
  switch (kind) {
    case "hide":
      setState(s, "hidden");
      schedule(s);
      return true;
    case "peek": {
      const i = pickCover(s, w, -1, true);
      if (i < 0) return false;
      startPeek(s, w, i, 0);
      s.dur = PEEK_MAX * 2;
      appear(s, s.x, s.z);
      return true;
    }
    case "drink": return startDrink(s, w, true);
    case "run":
      if (!startStagedRun(s, w)) startRunPast(s, w);
      return true;
    case "thud": return startStomp(s, w, true);
    case "steal": startSteal(s, w, true); return true;
    case "campfire":
      if (!s.save.friend) return false;
      startCampfire(s, w, true);
      return true;
  }
}
