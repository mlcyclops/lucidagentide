// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_cook.ts - P-WORLDS.KG16 (ADR-0721): the pure half of the campfire roast. No DOM, no three;
// every roll comes from an injected `rand` so a seeded rand replays a whole meal.
//
// The larder: what the player kept for the fire (a landed fish, a bagged animal), at most LARDER_MAX items, saved
// under LARDER_KEY; parseLarder is tolerant like parseCatchLog (junk is dropped, never thrown).
//
// The roast: the food turns on a spit over the coals. Its doneness is tracked in COOK_SECTORS sectors around the
// spit's axis; the sector facing the coals takes the most heat, its neighbors less, the far side a little (the
// fire's glow). With "Turn it for me" (auto) the spit turns one turn per AUTO_TURN_S seconds and nothing flares;
// by hand it turns only while Turn is held, and fat dripping on the coals flares up every 8 to 14 s (FLARE_S seconds
// of triple heat unless the spit is raised). Raised, the spit takes half the heat. A 1 lb fish turned evenly is done
// (mean 1) in about DONE_S seconds, scaled by the cube root of its weight; game takes GAME_K times as long.
// Grades: charred when any sector passes 1.6, raw when any is under 0.5, rare under 0.85, perfect when every sector
// is in 0.9..1.3, done otherwise.
//
// The finds: a meal can hold a curio (FIND_TABLE) that goes to the Chest of Wonders. eatFind rolls the chance by the
// food and the grade, then a rarity, then an item (the species' own items first, then those not owned yet).
//
// stepCook and spitView run every frame: they change the state in place and allocate nothing.

import { COOK_SECTORS, type CookGrade, type FoodKind, type GameSpecies, type LarderItem, type SpitView } from "./kgw_camp_types.ts";
import { speciesById, STYLES, type FishCatch, type FishStyle, type Rand } from "./kgw_fishing_model.ts";
import type { KgwRarity } from "./kgw_parts.ts";

// ------------------------------------------------------------------------------------------------ the larder

export const LARDER_KEY = "lucid.kgw.larder.v1";
export const LARDER_MAX = 12;

export interface LarderSave { readonly v: 1; readonly items: readonly LarderItem[] }

export const EMPTY_LARDER: LarderSave = Object.freeze({ v: 1 as const, items: Object.freeze([]) as readonly LarderItem[] });

const RARITIES: readonly KgwRarity[] = ["common", "uncommon", "rare", "legendary"];
const GAME_IDS: readonly GameSpecies[] = ["deer", "turkey", "rabbit", "boar", "fowl"];

/** What the player reads for each kind of game. */
export const GAME_NAME: Readonly<Record<GameSpecies, string>> = Object.freeze({
  deer: "White-tailed deer", turkey: "Wild turkey", rabbit: "Cottontail rabbit", boar: "Wild boar", fowl: "Jungle fowl",
});

/** Each kind of game's usual rarity (a trophy is legendary; the hunt passes its own). */
export const GAME_RARITY: Readonly<Record<GameSpecies, KgwRarity>> = Object.freeze({
  deer: "uncommon", turkey: "common", rabbit: "common", boar: "rare", fowl: "common",
});

/** The heaviest food the larder keeps (lb). */
const MAX_LB = 10000;
const NAME_MAX = 60;
const ID_RE = /^k[0-9a-z]{1,12}$/;

const isRarity = (x: unknown): x is KgwRarity => typeof x === "string" && (RARITIES as readonly string[]).includes(x);
const isStyle = (x: unknown): x is FishStyle => typeof x === "string" && (STYLES as readonly string[]).includes(x);
const isGame = (x: unknown): x is GameSpecies => typeof x === "string" && (GAME_IDS as readonly string[]).includes(x);
const fin = (x: unknown, lo: number, hi: number): x is number => typeof x === "number" && Number.isFinite(x) && x >= lo && x <= hi;

/** One stored item, or null when anything about it is off. A fish must be a known species (never a monster). */
function parseItem(v: unknown): LarderItem | null {
  if (!v || typeof v !== "object") return null;
  const o = v as Record<string, unknown>;
  const { id, kind, species, name, lb, rarity, style, at } = o;
  if (typeof id !== "string" || !ID_RE.test(id)) return null;
  if (kind !== "fish" && kind !== "game") return null;
  if (typeof species !== "string") return null;
  if (kind === "fish") {
    const f = speciesById(species);
    if (!f || f.monster) return null;
  } else if (!isGame(species)) return null;
  if (typeof name !== "string" || !name.trim() || name.length > NAME_MAX) return null;
  if (!fin(lb, 0, MAX_LB) || lb <= 0) return null;
  if (!isRarity(rarity) || !isStyle(style) || !fin(at, 0, Number.MAX_SAFE_INTEGER)) return null;
  return { id, kind, species, name, lb, rarity, style, at };
}

/** A stored larder (an object or its JSON): good items only, no repeated ids, at most LARDER_MAX (never throws). */
export function parseLarder(raw: unknown): LarderSave {
  let v: unknown = raw;
  if (typeof v === "string") {
    try { v = JSON.parse(v); } catch { return EMPTY_LARDER; }
  }
  if (!v || typeof v !== "object") return EMPTY_LARDER;
  const list = (v as Record<string, unknown>).items;
  if (!Array.isArray(list)) return EMPTY_LARDER;
  const items: LarderItem[] = [];
  const seen = new Set<string>();
  for (const x of list) {
    if (items.length >= LARDER_MAX) break;
    const it = parseItem(x);
    if (!it || seen.has(it.id)) continue;
    seen.add(it.id);
    items.push(it);
  }
  return { v: 1, items };
}

/** Put food in the larder under a new id ("k" + base36, unique within it); item null (the save unchanged) when full. */
export function addFood(s: LarderSave, f: Omit<LarderItem, "id">, rand: Rand): { save: LarderSave; item: LarderItem | null } {
  if (s.items.length >= LARDER_MAX) return { save: s, item: null };
  const taken = new Set(s.items.map((i) => i.id));
  let id = "";
  for (let n = 0; n < 32 && (!id || taken.has(id)); n++) id = `k${Math.floor(rand() * 2176782336).toString(36)}`;
  // a stuck rand: count up from the larder's size until an id is free
  for (let n = s.items.length; !id || taken.has(id); n++) id = `k${n.toString(36)}`;
  const item: LarderItem = { ...f, id };
  return { save: { v: 1, items: [...s.items, item] }, item };
}

/** Take an item out of the larder (to eat it); item null (the save unchanged) when no item has that id. */
export function takeFood(s: LarderSave, id: string): { save: LarderSave; item: LarderItem | null } {
  const item = s.items.find((i) => i.id === id) ?? null;
  if (!item) return { save: s, item: null };
  return { save: { v: 1, items: s.items.filter((i) => i !== item) }, item };
}

/** A landed fish as food: its name and rarity from the species tables; null for a monster or an unknown species. */
export function fishFood(c: FishCatch, style: FishStyle, now: number): Omit<LarderItem, "id"> | null {
  const f = speciesById(c.species);
  if (!f || f.monster || !fin(c.lb, 0, MAX_LB) || c.lb <= 0) return null;
  return { kind: "fish", species: f.id, name: f.name, lb: c.lb, rarity: f.rarity, style, at: now };
}

/** A bagged animal as food. `rarity`: the hunt's roll (a trophy is legendary), else the species' usual rarity. */
export function gameFood(species: GameSpecies, lb: number, style: FishStyle, now: number, rarity: KgwRarity = GAME_RARITY[species]): Omit<LarderItem, "id"> {
  return { kind: "game", species, name: GAME_NAME[species], lb: lb > 0 && Number.isFinite(lb) ? Math.min(lb, MAX_LB) : 1, rarity, style, at: now };
}

// ------------------------------------------------------------------------------------------------ the roast

/** A 1 lb fish turned evenly is done (mean dose 1) in this many seconds. */
export const DONE_S = 18;
/** Game takes this much longer than fish of the same weight. */
export const GAME_K = 1.4;
/** Seconds per turn with "Turn it for me", and while Turn is held. */
export const AUTO_TURN_S = 6;
export const HAND_TURN_S = 4;
/** A flare-up comes every FLARE_MIN..FLARE_MAX seconds (by hand only), lasts FLARE_S and triples the heat. */
export const FLARE_MIN = 8;
export const FLARE_MAX = 14;
export const FLARE_S = 1.5;
const FLARE_HEAT = 3;
const RAISED_HEAT = 0.5;
/** The far side's share of the heat (the coals' glow), added to cos^2 of the angle to the coals. */
const GLOW = 0.1;
/** The mean of GLOW + max(0, cos)^2 over a turn: normalizes the heat so an even turn hits mean 1 on time. */
const MEAN_W = GLOW + 0.25;
/** Grade thresholds. */
export const RAW_UNDER = 0.5;
export const RARE_UNDER = 0.85;
export const PERFECT_LO = 0.9;
export const PERFECT_HI = 1.3;
export const CHAR_OVER = 1.6;
/** A sector past this is about to char: the cue warns (and, left alone, the world nudges: kgw_roast.ts). */
export const BURN_WARN = 1.45;
/** The longest step taken at once, and the sub-step it is cut into. */
export const DT_MAX = 0.25;
const SUB = 0.05;
const TAU = Math.PI * 2;
const SECTOR = TAU / COOK_SECTORS;

/** A spit view the cook state fills in place (SpitView's fields, writable here). */
interface SpitOut { food: LarderItem | null; angle: number; sectors: readonly number[]; raised: boolean; sizzle: number; flare: number; lit: boolean }

export interface CookState {
  readonly food: LarderItem;
  /** Turned by hand (flare-ups happen); false: "Turn it for me". The panel may flip it mid-roast. */
  manual: boolean;
  /** Seconds on the spit. */
  t: number;
  /** The spit's turn (rad), increasing. */
  angle: number;
  /** COOK_SECTORS doses (0 raw, 1 done). */
  readonly sectors: number[];
  /** Dose per second at full heat on the sector facing the coals (normalized by MEAN_W). */
  readonly rate: number;
  raised: boolean;
  lit: boolean;
  /** Seconds left of the flare-up now burning (0: none). */
  flare: number;
  /** Seconds until the next flare-up (by hand, over a lit fire). */
  nextFlare: number;
  /** Flare-ups so far (the panel plays a whoosh when it goes up). */
  flares: number;
  /** 0..1, eased. */
  sizzle: number;
  /** The view spitView fills (one object per roast). */
  readonly view: SpitOut;
}

export interface CookInput { readonly lit: boolean; readonly turn: boolean; readonly raised: boolean }

/** Seconds a food takes to be done when turned evenly. */
export const cookSeconds = (food: Pick<LarderItem, "kind" | "lb">): number =>
  DONE_S * Math.cbrt(Math.max(0.05, food.lb)) * (food.kind === "game" ? GAME_K : 1);

export function newCook(food: LarderItem, o: { manual: boolean }): CookState {
  const sectors = new Array<number>(COOK_SECTORS).fill(0);
  return {
    food, manual: o.manual, t: 0, angle: 0, sectors, rate: 1 / (MEAN_W * cookSeconds(food)),
    raised: false, lit: false, flare: 0, nextFlare: (FLARE_MIN + FLARE_MAX) / 2, flares: 0, sizzle: 0,
    view: { food, angle: 0, sectors, raised: false, sizzle: 0, flare: 0, lit: false },
  };
}

/** The heat share of sector k with the spit at `angle`: its world angle is k * SECTOR + angle from the top; the coals
 *  are straight down (pi), so it is GLOW + max(0, -cos)^2. */
function share(k: number, angle: number): number {
  const c = -Math.cos(k * SECTOR + angle);
  return GLOW + (c > 0 ? c * c : 0);
}

/** Advance the roast by dt seconds (clamped to DT_MAX), in place; returns the same state. */
export function stepCook(s: CookState, dt: number, i: CookInput, rand: Rand): CookState {
  const h = Math.min(Math.max(Number.isFinite(dt) ? dt : 0, 0), DT_MAX);
  s.lit = i.lit;
  s.raised = i.raised;
  if (!i.lit) s.flare = 0;
  let left = h;
  while (left > 1e-9) {
    const d = left > SUB ? SUB : left;
    left -= d;
    s.t += d;
    // the turn
    if (!s.manual) s.angle += (TAU / AUTO_TURN_S) * d;
    else if (i.turn) s.angle += (TAU / HAND_TURN_S) * d;
    // flare-ups: by hand over a lit fire only
    if (s.flare > 0) s.flare = Math.max(0, s.flare - d);
    if (s.manual && i.lit) {
      s.nextFlare -= d;
      if (s.nextFlare <= 0) {
        s.flare = FLARE_S;
        s.flares++;
        s.nextFlare = FLARE_MIN + rand() * (FLARE_MAX - FLARE_MIN);
      }
    }
    if (!i.lit) continue;
    const k = heatK(s);
    const q = s.rate * k * d;
    for (let j = 0; j < COOK_SECTORS; j++) s.sectors[j] = s.sectors[j]! + q * share(j, s.angle);
  }
  s.angle %= TAU * 1000; // keeps it finite over a very long roast; the spit draws it modulo a turn
  // the sizzle follows the heat and how far along it is
  let mean = 0;
  for (let j = 0; j < COOK_SECTORS; j++) mean += s.sectors[j]!;
  mean /= COOK_SECTORS;
  const target = i.lit ? Math.min(1, heatK(s) * 0.6 * (0.6 + 0.4 * Math.min(1, mean))) : 0;
  s.sizzle += (target - s.sizzle) * Math.min(1, h * 3);
  if (s.sizzle < 1e-4) s.sizzle = 0;
  return s;
}

/** The heat multiplier now: raised halves it; a flare-up triples it unless the spit is raised. */
function heatK(s: CookState): number {
  if (s.raised) return RAISED_HEAT;
  return s.flare > 0 ? FLARE_HEAT : 1;
}

export interface Doneness { min: number; max: number; mean: number; grade: CookGrade }

/** The grade of a set of sector doses (see the header). */
export function gradeOf(min: number, max: number): CookGrade {
  if (max > CHAR_OVER) return "charred";
  if (min < RAW_UNDER) return "raw";
  if (min < RARE_UNDER) return "rare";
  if (min >= PERFECT_LO && max <= PERFECT_HI) return "perfect";
  return "done";
}

/** How done it is; `out` (optional) is filled and returned so a per-frame caller allocates nothing. */
export function doneness(s: CookState, out?: Doneness): Doneness {
  let min = Infinity, max = -Infinity, sum = 0;
  for (let j = 0; j < COOK_SECTORS; j++) {
    const v = s.sectors[j]!;
    if (v < min) min = v;
    if (v > max) max = v;
    sum += v;
  }
  const o: Doneness = out ?? { min: 0, max: 0, mean: 0, grade: "raw" };
  o.min = min;
  o.max = max;
  o.mean = sum / COOK_SECTORS;
  o.grade = gradeOf(min, max);
  return o;
}

/** The sector now facing the coals (it takes the most heat). */
export function facingSector(s: CookState): number {
  const k = Math.round((Math.PI - s.angle) / SECTOR) % COOK_SECTORS;
  return k < 0 ? k + COOK_SECTORS : k;
}

/** What the spit draws (one object per roast, filled in place). */
export function spitView(s: CookState, lit: boolean): SpitView {
  const v = s.view;
  v.angle = s.angle;
  v.raised = s.raised;
  v.lit = lit;
  v.sizzle = lit ? s.sizzle : 0;
  v.flare = lit && s.flare > 0 ? Math.min(1, s.flare / 0.4) * (s.raised ? 0.5 : 1) : 0;
  return v;
}

/** Take it off the fire: its grade. */
export function takeOff(s: CookState): CookGrade {
  return doneness(s).grade;
}

// ------------------------------------------------------------------------------------------------ the finds

export interface FindEntry { readonly item: string; readonly rarity: KgwRarity; readonly species?: readonly string[] }

const find = (item: string, rarity: KgwRarity, species?: readonly string[]): FindEntry =>
  Object.freeze(species ? { item, rarity, species: Object.freeze([...species]) } : { item, rarity });

/** What a meal can hold, by the kind of food. Items are "p:<prop id>" (kgw_props.ts). */
export const FIND_TABLE: Readonly<Record<FoodKind, readonly FindEntry[]>> = Object.freeze({
  fish: Object.freeze([
    find("p:old-key", "common"), find("p:red-bobber", "common"),
    find("p:silver-dollar", "uncommon"), find("p:fishing-lure", "uncommon"), find("p:brass-compass", "uncommon"),
    find("p:gold-ring", "rare"), find("p:message-bottle", "rare"), find("p:moon-pearl-oyster", "rare"), find("p:pocket-watch", "rare"),
    find("p:golden-scale", "legendary"),
  ]),
  game: Object.freeze([
    find("p:lucky-wishbone", "common"), find("p:acorn", "common"), find("p:pinecone", "common"),
    find("p:flint-arrowhead", "uncommon"), find("p:turkey-fan", "uncommon", ["turkey"]), find("p:deer-antler", "uncommon", ["deer"]),
    find("p:boar-tusk", "rare", ["boar"]), find("p:geode", "rare"),
    find("p:golden-arrow", "legendary"), find("p:golden-acorn", "legendary"),
  ]),
});

/** The base chance a meal holds a find, by kind; a rare food adds RARE_BONUS, a legendary food always holds one. */
export const FIND_CHANCE: Readonly<Record<FoodKind, number>> = Object.freeze({ fish: 0.22, game: 0.3 });
export const RARE_BONUS = 0.15;
export const PERFECT_K = 1.5;
export const CHARRED_K = 0.5;
/** The rarity roll's cumulative odds: 55 / 30 / 12 / 3 percent. */
const RARITY_CUM: readonly number[] = [0.55, 0.85, 0.97, 1];

/** The chance a meal of this food at this grade holds a find (raw never; a legendary food always, cooked). */
export function findChance(food: Pick<LarderItem, "kind" | "rarity">, grade: CookGrade): number {
  if (grade === "raw") return 0;
  if (food.rarity === "legendary") return 1;
  let p = FIND_CHANCE[food.kind] + (food.rarity === "rare" ? RARE_BONUS : 0);
  if (grade === "perfect") p *= PERFECT_K;
  else if (grade === "charred") p *= CHARRED_K;
  return Math.min(1, p);
}

/** Eat it: maybe a find. The rarity is rolled (one step up for a legendary food), then within that rarity the
 *  species' own items come first, then the items not owned yet; ties are picked at random. */
export function eatFind(food: LarderItem, grade: CookGrade, owned: ReadonlySet<string>, rand: Rand): { item: string; rarity: KgwRarity } | null {
  if (rand() >= findChance(food, grade)) return null;
  const r = rand();
  let ri = 0;
  while (ri < RARITY_CUM.length - 1 && r >= RARITY_CUM[ri]!) ri++;
  if (food.rarity === "legendary") ri = Math.min(ri + 1, RARITIES.length - 1);
  const table = FIND_TABLE[food.kind];
  // the rolled rarity, or the nearest lower one with items (every rarity has items today)
  for (let k = ri; k >= 0; k--) {
    const rarity = RARITIES[k]!;
    let best = Infinity;
    for (const e of table) if (e.rarity === rarity) best = Math.min(best, rank(e, food.species, owned));
    if (best === Infinity) continue;
    const pool = table.filter((e) => e.rarity === rarity && rank(e, food.species, owned) === best);
    const pick = pool[Math.min(pool.length - 1, Math.floor(rand() * pool.length))]!;
    return { item: pick.item, rarity };
  }
  return null;
}

/** Lower is preferred: the species' own items first, then the items not owned yet. */
const rank = (e: FindEntry, species: string, owned: ReadonlySet<string>): number =>
  (e.species?.includes(species) ? 0 : 2) + (owned.has(e.item) ? 1 : 0);

// ------------------------------------------------------------------------------------------------ the panel's prefs

export const COOK_PREFS_KEY = "lucid.kgw.cookpro.v1";

export interface CookPrefs { readonly v: 1; readonly auto: boolean }

export const DEFAULT_COOK_PREFS: CookPrefs = Object.freeze({ v: 1 as const, auto: true });

/** Stored cook prefs (an object or its JSON); anything off gives the defaults (never throws). */
export function parseCookPrefs(raw: unknown): CookPrefs {
  let v: unknown = raw;
  if (typeof v === "string") {
    try { v = JSON.parse(v); } catch { return DEFAULT_COOK_PREFS; }
  }
  if (!v || typeof v !== "object") return DEFAULT_COOK_PREFS;
  const auto = (v as Record<string, unknown>).auto;
  return typeof auto === "boolean" ? { v: 1, auto } : DEFAULT_COOK_PREFS;
}
