// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_fishing_model.ts - P-WORLDS.KG7 (ADR-0713): the pure half of fishing in the Knowledge World.
// No DOM, no three; every roll comes from an injected `rand` so a scripted rand replays a whole trip.
//
// A trip: cast (a 0..1 charge sets the distance), wait for the bite (3..12 s, sometimes a nibble first), strike within
// BITE_WINDOW of the bite, then the fight: the fish rests and bursts by its fight; reeling while it bursts drives the
// tension up, and over the top for SNAP_HOLD seconds snaps the line; not reeling for SLACK_MAX seconds lets the fish
// shake loose; the fish lands when its distance reaches LAND_AT. While a fish is hooked, the style's predator may come
// for it (a warning, then CUT_WINDOW seconds to cut the line; too late and it takes the fish). Every call returns a new
// state whose `ev` lists what happened in that call (the HUD plays sounds and cues from them).
//
// The catch log ({ species id: { count, best lb, first ms } }) lives in the world's save; parseCatchLog is tolerant like
// parseSave in kgw_model.ts (junk is dropped, never thrown).
//
// P-WORLDS.KG10 (ADR-0715): the tackle. A cast carries a FishTackle (the lure kind, its mods, the rod's mods; BARE is
// exactly the KG7 rules): the lure kind weighs the species by lureAffinity and its mods scale the wait, the strike
// window, the weight skew and the snap hold; the rod scales the cast, the tension rate and the reel, and a monster
// heavier than the rod's maxLb pulls much harder (an "overpowered" event; maxLb never limits a normal fish, so the
// starter rod lands every normal species). The Leviathan lure turns MONSTER_CHANCE of the
// bites into one of the style's MONSTERS, which never draw a predator and fight longer (half the rest, 1.3x the swim).
// On a rod whose maxLb holds it, a monster tires: each run its pull and swim fall 0.6% (to a floor of 0.4), so a
// patient angler lands it in a minute or two; on a weaker rod it never tires and runs the line out. A cut, snap or
// taken line costs the lure (lostLure).

import type { KgwRarity } from "./kgw_parts.ts";
import { lureAffinity, NEUTRAL_LURE, type LureKind, type LureMods, type RodMods } from "./kgw_tackle.ts";

export type FishStyle = "florida" | "ozarks" | "island";
export type PredatorKind = "alligator" | "otter" | "shark";
export type Rand = () => number;

export interface FishSpecies {
  readonly id: string;
  readonly name: string;
  readonly rarity: KgwRarity;
  /** Weight range in pounds. */
  readonly min: number;
  readonly max: number;
  /** How hard it pulls, 0..1. */
  readonly fight: number;
  /** Its body color (the fish lifted out of the water, the catch book). */
  readonly color: number;
  /** One line a kid would enjoy. */
  readonly note: string;
  /** The body plan the 3D fish is built from. */
  readonly family: FishFamily;
  /** Only the Leviathan lure hooks it (MONSTERS). */
  readonly monster?: true;
  /** Length range in meters (min, max), matching the weight range. */
  readonly lengthM: [number, number];
}

export type FishFamily = "bass" | "sunfish" | "crappie" | "catfish" | "gar" | "trout" | "walleye" | "snapper" | "parrotfish"
  | "grouper" | "mahi" | "bonefish" | "tarpon" | "marlin" | "gator" | "shark" | "nessie";

const fish = (
  id: string, name: string, rarity: KgwRarity, min: number, max: number, fight: number, color: number, note: string,
  family: FishFamily, lengthM: [number, number],
): FishSpecies => Object.freeze({ id, name, rarity, min, max, fight, color, note, family, lengthM });

const monster = (id: string, name: string, min: number, max: number, fight: number, color: number, note: string, family: FishFamily, lengthM: [number, number]): FishSpecies =>
  Object.freeze({ id, name, rarity: "legendary" as const, min, max, fight, color, note, family, monster: true as const, lengthM });

/** The fish of each style, the legendary last. */
export const SPECIES: Readonly<Record<FishStyle, readonly FishSpecies[]>> = Object.freeze({
  florida: Object.freeze([
    fish("largemouth-bass", "Largemouth bass", "common", 1, 10, 0.6, 0x5c7a3a, "Its mouth is so big it can gulp down a whole frog.", "bass", [0.3, 0.65]),
    fish("bluegill", "Bluegill", "common", 0.2, 1.5, 0.3, 0x4f6f8f, "Small but scrappy: it turns its flat side to the pull.", "sunfish", [0.14, 0.3]),
    fish("redear-sunfish", "Redear sunfish", "common", 0.3, 2, 0.35, 0x8a7a3e, "Folks call it a shellcracker: it crunches snails with teeth in its throat.", "sunfish", [0.17, 0.35]),
    fish("black-crappie", "Black crappie", "uncommon", 0.3, 2.5, 0.35, 0x6b6f5a, "Crappies gather around sunken trees and feed most at dusk.", "crappie", [0.18, 0.4]),
    fish("channel-catfish", "Channel catfish", "uncommon", 2, 20, 0.65, 0x7d8088, "It tastes with its whiskers, and with its whole skin too.", "catfish", [0.4, 0.95]),
    fish("florida-gar", "Florida gar", "rare", 1, 7, 0.7, 0x6e6640, "A fish from the dinosaur days that can gulp air at the surface.", "gar", [0.4, 0.9]),
    fish("old-moss", "Old Moss", "legendary", 12, 18, 0.95, 0x3f5a2c, "A giant old bass with moss on its back. It has dodged every hook for fifty years.", "bass", [0.72, 0.82]),
  ]),
  ozarks: Object.freeze([
    fish("smallmouth-bass", "Smallmouth bass", "common", 0.8, 6, 0.75, 0x7a6440, "Pound for pound one of the hardest fighting fish in fresh water.", "bass", [0.28, 0.55]),
    fish("rainbow-trout", "Rainbow trout", "common", 0.5, 8, 0.6, 0x9aa7a0, "It leaps clear of the water, shining pink and silver.", "trout", [0.3, 0.72]),
    fish("goggle-eye", "Goggle-eye", "common", 0.2, 1.5, 0.35, 0x6a6a44, "A rock bass with bright red eyes, an Ozarks favorite.", "sunfish", [0.15, 0.3]),
    fish("walleye", "Walleye", "uncommon", 1, 10, 0.45, 0xa08a4a, "Its glassy eyes see in the dark, so it hunts at night.", "walleye", [0.38, 0.8]),
    fish("channel-catfish", "Channel catfish", "uncommon", 2, 20, 0.65, 0x7d8088, "It tastes with its whiskers, and with its whole skin too.", "catfish", [0.4, 0.95]),
    fish("brown-trout", "Brown trout", "rare", 1, 12, 0.7, 0x8a6a3a, "Shy and clever: the big ones mostly hunt by moonlight.", "trout", [0.35, 0.8]),
    fish("spring-ghost", "Spring Ghost", "legendary", 10, 16, 0.9, 0xd8e6ee, "A pale trout that rises from the cold spring. Some say it glows.", "trout", [0.78, 0.92]),
  ]),
  island: Object.freeze([
    fish("red-snapper", "Red snapper", "common", 2, 20, 0.55, 0xc0463a, "Bright red, and it loves rocky reefs.", "snapper", [0.4, 0.9]),
    fish("parrotfish", "Parrotfish", "common", 1, 8, 0.3, 0x3fa58f, "It nibbles coral, and a lot of white beach sand comes out of parrotfish!", "parrotfish", [0.3, 0.7]),
    fish("grouper", "Grouper", "uncommon", 5, 50, 0.8, 0x6a5a48, "It opens its huge mouth so fast it sucks its dinner right in.", "grouper", [0.5, 1.2]),
    fish("mahi-mahi", "Mahi-mahi", "uncommon", 5, 40, 0.8, 0x3f9a6a, "It shines blue, green and gold, and changes color when excited.", "mahi", [0.7, 1.4]),
    fish("bonefish", "Bonefish", "rare", 2, 10, 0.85, 0xb8c2c8, "The gray ghost of the flats: its first run can empty a reel.", "bonefish", [0.4, 0.78]),
    fish("tarpon", "Tarpon", "rare", 30, 150, 0.95, 0xc8d2da, "The silver king leaps high into the air when it is hooked.", "tarpon", [1.2, 2.2]),
    fish("moon-marlin", "Moon Marlin", "legendary", 200, 600, 1, 0x7f9ad8, "A silver marlin that only comes when the moon is high.", "marlin", [2.6, 3.9]),
  ]),
});

/** The monsters of each style: only the Leviathan lure hooks them (MONSTER_CHANCE of its bites). */
export const MONSTERS: Readonly<Record<FishStyle, readonly FishSpecies[]>> = Object.freeze({
  florida: Object.freeze([
    monster("king-gator", "Old Bonesnap", 400, 1100, 1, 0x3d4a2e, "A giant alligator as long as a canoe. When its jaws snap shut, the whole swamp hears it.", "gator", [3.6, 5.2]),
  ]),
  ozarks: Object.freeze([
    monster("loch-ness", "The Loch Ness Monster", 2000, 4800, 1, 0x4a6a4a, "Nessie moved into the deep cold spring here. She loves riddles, moonlight and shiny lures.", "nessie", [8, 14]),
  ]),
  island: Object.freeze([
    monster("goliath-grouper", "Goliath grouper", 150, 700, 1, 0x6a5a3e, "As heavy as a piano, it gulps its dinner with a BOOM you can hear underwater.", "grouper", [1.6, 2.5]),
    monster("tiger-shark", "Tiger shark", 300, 1200, 1, 0x7a7f86, "Its stripes fade as it grows up, and it will taste almost anything, even old tires!", "shark", [3, 5]),
  ]),
});

export const STYLES: readonly FishStyle[] = ["florida", "ozarks", "island"];

/** The predator that comes for a hooked fish, per style. */
export const PREDATOR: Readonly<Record<FishStyle, PredatorKind>> = Object.freeze({ florida: "alligator", ozarks: "otter", island: "shark" });
export const PREDATOR_NAME: Readonly<Record<PredatorKind, string>> = Object.freeze({ alligator: "alligator", otter: "river otter", shark: "shark" });

const BY_ID: ReadonlyMap<string, FishSpecies> = new Map(STYLES.flatMap((s) => [...SPECIES[s], ...MONSTERS[s]].map((f) => [f.id, f] as const)));

/** A species or monster of any style by id (a species found in two styles is the same fish). */
export function speciesById(id: string): FishSpecies | null {
  return BY_ID.get(id) ?? null;
}

// ------------------------------------------------------------------------------------------------ tuning

/** Cast distance (m) at no charge and at a full one. */
export const CAST_MIN = 3;
export const CAST_MAX = 14;
/** Seconds a full charge takes (the HUD fills its bar at this pace). */
export const CHARGE_T = 1.1;
export const WAIT_MIN = 3;
export const WAIT_MAX = 12;
export const NIBBLE_CHANCE = 0.6;
/** How long the bobber twitches for a nibble. */
export const NIBBLE_T = 0.7;
/** Seconds after the bite the strike still hooks the fish. */
export const BITE_WINDOW = 1.5;
/** Meters a second reeled in while the fish rests. */
export const REEL_SPEED = 2.6;
/** The tension meter's safe band. */
export const SAFE_LO = 0.2;
export const SAFE_HI = 0.8;
/** Seconds the tension may stay over the top before the line snaps. */
export const SNAP_HOLD = 0.3;
/** Seconds without reeling before the fish shakes loose, and when the HUD starts to warn. */
export const SLACK_MAX = 5;
export const SLACK_WARN = 2.5;
/** The fish lands this near; the line runs out this far. */
export const LAND_AT = 0.5;
export const LINE_MAX = 30;
/** A predator's warning, then the window to cut the line. */
export const PRED_WARN = 2.5;
export const CUT_WINDOW = 3;
/** Seconds a leaving or striking predator is kept in the state (the gfx plays it out). */
export const PRED_AFTER = 4;
const TENSION_RATE = 1.2;
const RARITY_W: Readonly<Record<KgwRarity, number>> = { common: 56, uncommon: 28, rare: 12.5, legendary: 3.5 };

/** With the Leviathan lure, a bite is a monster this often. */
export const MONSTER_CHANCE = 0.4;
/** A glow finish shortens the wait this much at night. */
const GLOW_NIGHT = 0.85;
/** How much harder a monster heavier than the rod's maxLb pulls (maxLb applies to monsters only). */
const OVER_PULL_MONSTER = 0.35;
/** A monster's stamina falls this much per run on a rod strong enough for it (pull and swim x stamina), to a floor. */
const MONSTER_TIRE = 0.994;
const MONSTER_STAMINA_MIN = 0.4;

const clamp01 = (x: number): number => (x < 0 ? 0 : x > 1 ? 1 : Number.isFinite(x) ? x : 0);
/** A positive finite multiplier, else 1. */
const mul = (x: number): number => (Number.isFinite(x) && x > 0 ? x : 1);

// ------------------------------------------------------------------------------------------------ the tackle

/** What a cast carries: the lure kind (null: a bare hook), its mods and the rod's mods (kgw_tackle.ts tackleFor). */
export interface FishTackle { lure: LureKind | null; mods: LureMods; rod: RodMods }

/** No lure, a neutral rod: exactly the KG7 rules. */
export const BARE: FishTackle = Object.freeze({ lure: null, mods: NEUTRAL_LURE, rod: Object.freeze({ castK: 1, tensionK: 1, reelK: 1, maxLb: Infinity }) });

/** A cut, a snap or a predator takes the lure with the line. */
export function lostLure(loss: FishLoss | null): boolean {
  return loss === "cut" || loss === "snap" || loss === "taken";
}

// ------------------------------------------------------------------------------------------------ the state

export type FishPhase = "idle" | "waiting" | "nibble" | "bite" | "hooked" | "landed" | "lost";
export type FishLoss = "missed" | "snap" | "slack" | "cut" | "taken";
export type FishEvent = "cast" | "reel-in" | "nibble" | "bite" | "early" | "hook" | "missed" | "burst" | "warn" | "near" | "snap" | "slack" | "cut" | "taken" | "land" | "overpowered";
export type PredatorPhase = "warn" | "near" | "leave" | "strike";

export interface PredatorState { readonly kind: PredatorKind; readonly phase: PredatorPhase; readonly t: number }

export interface FishState {
  readonly style: FishStyle;
  readonly phase: FishPhase;
  /** Seconds in this phase (the nibble's twitch, the bite window). */
  readonly t: number;
  /** The cast's charge and distance (m). */
  readonly charge: number;
  readonly cast: number;
  /** Waiting: seconds left until the bite; the nibble comes when `wait` falls to `nibbleAt`. */
  readonly wait: number;
  readonly nibbleAt: number | null;
  readonly species: FishSpecies | null;
  readonly lb: number;
  /** The fish's distance from the rod (m). */
  readonly dist: number;
  /** Line tension, 0 slack .. 1 the top (it may run a little over). */
  readonly tension: number;
  /** Seconds over the top, seconds without reeling. */
  readonly over: number;
  readonly slack: number;
  /** Whether the fish is bursting, and the seconds left in this burst or rest. */
  readonly burst: boolean;
  readonly left: number;
  readonly fightT: number;
  /** The fish's strength left, 1 fresh (a normal fish stays at 1; a monster tires on a strong enough rod). */
  readonly stamina: number;
  /** The fight second a predator shows up (null: none will). */
  readonly predatorAt: number | null;
  readonly predator: PredatorState | null;
  readonly loss: FishLoss | null;
  /** The tackle of the last cast (BARE until a cast carries one). */
  readonly tackle: FishTackle;
  /** Seconds after the bite the strike still hooks (BITE_WINDOW x the lure's biteWindowK). */
  readonly biteWindow: number;
  /** What happened in the call that made this state. */
  readonly ev: readonly FishEvent[];
}

export function newFishing(style: FishStyle): FishState {
  return {
    style, phase: "idle", t: 0, charge: 0, cast: 0, wait: 0, nibbleAt: null, species: null, lb: 0, dist: 0, tension: 0, over: 0, slack: 0,
    burst: false, left: 0, fightT: 0, stamina: 1, predatorAt: null, predator: null, loss: null, tackle: BARE, biteWindow: BITE_WINDOW, ev: [],
  };
}

const quiet = (s: FishState): FishState => (s.ev.length ? { ...s, ev: [] } : s);

export const canCast = (s: FishState): boolean => s.phase === "idle" || s.phase === "landed" || s.phase === "lost";
/** The bobber is in the water (waiting, a nibble or the bite). */
export const isOut = (s: FishState): boolean => s.phase === "waiting" || s.phase === "nibble" || s.phase === "bite";

export const castDistance = (charge: number): number => CAST_MIN + clamp01(charge) * (CAST_MAX - CAST_MIN);

/**
 * Cast from the idle rod (or after a catch or a loss). `dusk`: the fish bite sooner; `night`: a glow finish shortens
 * the wait; `tackle`: the lure and rod for this cast (default: the last cast's, BARE at first).
 */
export function cast(s: FishState, charge: number, rand: Rand, o: { dusk?: boolean; night?: boolean; tackle?: FishTackle } = {}): FishState {
  if (!canCast(s)) return quiet(s);
  const tackle = o.tackle ?? s.tackle;
  const c = clamp01(charge);
  const wait = (o.dusk ? 2 + rand() * 6 : WAIT_MIN + rand() * (WAIT_MAX - WAIT_MIN)) * mul(tackle.mods.waitK) * (tackle.mods.glow && o.night ? GLOW_NIGHT : 1);
  const nibbleAt = rand() < NIBBLE_CHANCE ? Math.max(1.2, wait * (0.25 + rand() * 0.45)) : null;
  const d = Math.min(LINE_MAX - 2, castDistance(c) * mul(tackle.rod.castK));
  // a leaving predator plays out under the new cast
  const p = s.predator && (s.predator.phase === "leave" || s.predator.phase === "strike") ? s.predator : null;
  return {
    ...newFishing(s.style), phase: "waiting", charge: c, cast: d, dist: d, wait, nibbleAt: nibbleAt !== null && nibbleAt < wait ? nibbleAt : null, predator: p,
    tackle, biteWindow: BITE_WINDOW * mul(tackle.mods.biteWindowK), ev: ["cast"],
  };
}

/** Reel the bobber back in before anything bites. */
export function reelIn(s: FishState): FishState {
  if (!isOut(s)) return quiet(s);
  return { ...newFishing(s.style), predator: s.predator, tackle: s.tackle, ev: ["reel-in"] };
}

/**
 * A species for a bite: by rarity weight (a far cast makes rare and legendary fish likelier), x the lure's affinity,
 * rare and legendary x (1 + rareBias). With the Leviathan lure a first roll under MONSTER_CHANCE is a monster.
 */
export function pickSpecies(style: FishStyle, rand: Rand, charge = 0.5, tackle: FishTackle = BARE): FishSpecies {
  if (tackle.lure === "leviathan") {
    const roll = clamp01(rand());
    const monsters = MONSTERS[style];
    if (roll < MONSTER_CHANCE && monsters.length) return monsters[Math.min(monsters.length - 1, Math.floor((roll / MONSTER_CHANCE) * monsters.length))]!;
  }
  const list = SPECIES[style];
  const c = clamp01(charge);
  const rareK = 1 + (Number.isFinite(tackle.mods.rareBias) ? Math.max(-0.9, tackle.mods.rareBias) : 0);
  const per: Record<KgwRarity, number> = { common: 0, uncommon: 0, rare: 0, legendary: 0 };
  for (const f of list) per[f.rarity]++;
  const w = (f: FishSpecies): number => {
    const k = f.rarity === "legendary" ? (0.5 + c) * rareK : f.rarity === "rare" ? (0.75 + 0.5 * c) * rareK : 1;
    return (RARITY_W[f.rarity] * k * lureAffinity(tackle.lure, f.id)) / Math.max(1, per[f.rarity]);
  };
  let total = 0;
  for (const f of list) total += w(f);
  let roll = clamp01(rand()) * total;
  for (const f of list) {
    roll -= w(f);
    if (roll < 0) return f;
  }
  return list[list.length - 1]!;
}

/** A weight for a species, skewed toward the small end (less with a positive sizeBias), to 0.1 lb. */
export function weighFish(f: FishSpecies, rand: Rand, sizeBias = 0): number {
  const skew = Math.min(2.4, Math.max(0.6, 1.7 - 0.8 * (Number.isFinite(sizeBias) ? sizeBias : 0)));
  const lb = f.min + (f.max - f.min) * Math.pow(clamp01(rand()), skew);
  return Math.max(f.min, Math.min(f.max, Math.round(lb * 10) / 10));
}

/** Where a weight sits in its species' range, 0..1. */
export const size01 = (f: FishSpecies, lb: number): number => clamp01((lb - f.min) / Math.max(1e-6, f.max - f.min));

/** The chance a predator comes for this fish (it still has to come before the fight ends): bigger fish draw more. */
export const predatorChance = (f: FishSpecies, lb: number): number => 0.16 + 0.12 * size01(f, lb);

const burstLen = (f: FishSpecies, rand: Rand): number => 0.6 + rand() * 0.8 + f.fight * 0.6;
/** A monster rests half as long. */
const restLen = (f: FishSpecies, rand: Rand): number => (1 + rand() * 1.6) * (1.3 - 0.5 * f.fight) * (f.monster ? 0.5 : 1);

/** Hook a fish (the strike landed in the window). The fish runs first; a monster never draws a predator. */
export function hook(s: FishState, f: FishSpecies, lb: number, rand: Rand): FishState {
  const predatorAt = !f.monster && rand() < predatorChance(f, lb) ? 2.5 + rand() * 5 : null;
  const ev: FishEvent[] = f.monster && lb > s.tackle.rod.maxLb ? ["hook", "overpowered"] : ["hook"];
  return {
    ...s, phase: "hooked", t: 0, wait: 0, nibbleAt: null, species: f, lb, dist: s.cast > 0 ? s.cast : castDistance(s.charge),
    tension: 0.35, over: 0, slack: 0, burst: true, left: burstLen(f, rand), fightT: 0, stamina: 1, predatorAt, predator: null, loss: null, ev,
  };
}

/** The strike (a click or Space): hooks the fish during the bite; too early and the fish gets shy (a longer wait). */
export function strike(s: FishState, rand: Rand): FishState {
  if (s.phase === "bite") {
    const f = pickSpecies(s.style, rand, s.charge, s.tackle);
    return hook(s, f, weighFish(f, rand, s.tackle.mods.sizeBias), rand);
  }
  if (s.phase === "waiting" || s.phase === "nibble") return { ...s, phase: "waiting", t: 0, wait: s.wait + 1.5 + rand() * 1.5, nibbleAt: null, ev: ["early"] };
  return quiet(s);
}

/** Cut the line while a fish is hooked: it swims free, a predator leaves, the rod keeps its lure. */
export function cut(s: FishState): FishState {
  if (s.phase !== "hooked") return quiet(s);
  return { ...s, phase: "lost", t: 0, loss: "cut", tension: 0, burst: false, predator: s.predator ? { ...s.predator, phase: "leave", t: 0 } : null, ev: ["cut"] };
}

const leave = (p: PredatorState | null): PredatorState | null => (p ? { ...p, phase: "leave", t: 0 } : null);

/** Advance the trip by dt seconds (clamped to 0.25). `reeling`: the reel is held. */
export function step(s: FishState, dt: number, reeling: boolean, rand: Rand = Math.random): FishState {
  const h = Math.min(Math.max(Number.isFinite(dt) ? dt : 0, 0), 0.25);
  const aged = s.predator ? { ...s.predator, t: s.predator.t + h } : null;
  switch (s.phase) {
    case "waiting":
    case "nibble": {
      const ev: FishEvent[] = [];
      const wait = s.wait - h;
      let phase: FishPhase = s.phase, t = s.t + h, nibbleAt = s.nibbleAt;
      if (phase === "nibble" && t >= NIBBLE_T) { phase = "waiting"; t = 0; }
      if (nibbleAt !== null && wait <= nibbleAt) { phase = "nibble"; t = 0; nibbleAt = null; ev.push("nibble"); }
      if (wait <= 0) { ev.push("bite"); return { ...s, phase: "bite", t: 0, wait: 0, nibbleAt: null, predator: afterAnim(aged), ev }; }
      return { ...s, phase, t, wait, nibbleAt, predator: afterAnim(aged), ev };
    }
    case "bite": {
      const t = s.t + h;
      if (t >= s.biteWindow) return { ...s, phase: "lost", t: 0, loss: "missed", predator: afterAnim(aged), ev: ["missed"] };
      return { ...s, t, predator: afterAnim(aged), ev: [] };
    }
    case "hooked":
      return fight(s, h, reeling, rand, aged);
    default:
      return { ...s, t: s.t + h, predator: afterAnim(aged), ev: [] };
  }
}

/** A leaving or striking predator is dropped once it has played out. */
function afterAnim(p: PredatorState | null): PredatorState | null {
  return p && (p.phase === "leave" || p.phase === "strike") && p.t > PRED_AFTER ? null : p;
}

function fight(s: FishState, h: number, reeling: boolean, rand: Rand, aged: PredatorState | null): FishState {
  const f = s.species;
  if (!f) return { ...s, phase: "lost", t: 0, loss: "slack", ev: ["slack"] };
  const ev: FishEvent[] = [];
  let { dist, tension, over, slack, burst, left, predatorAt, stamina } = s;
  let pred = aged;
  const fightT = s.fightT + h;
  const { rod, mods } = s.tackle;
  const overpowered = !!f.monster && s.lb > rod.maxLb;
  left -= h;
  if (left <= 0) {
    burst = !burst;
    left = burst ? burstLen(f, rand) : restLen(f, rand);
    if (burst) {
      ev.push("burst");
      // a monster on a rod strong enough for it tires a little with every run; on a weaker rod it never does
      if (f.monster && !overpowered) stamina = Math.max(MONSTER_STAMINA_MIN, stamina * MONSTER_TIRE);
    }
  }
  // the burst's pull on the line and the fish's swim (m/s) grow with its fight; a monster too heavy for the rod pulls
  // much harder (a normal fish never does, so the starter rod lands them all); a monster also swims 1.3x, and both
  // fade with its stamina (always 1 for a normal fish)
  const pull = (0.5 + 0.5 * f.fight) * stamina + (overpowered ? OVER_PULL_MONSTER : 0);
  const swim = (0.4 + 0.9 * f.fight) * (f.monster ? 1.3 : 1) * stamina;
  const reel = REEL_SPEED * mul(rod.reelK);
  // reeling against a burst climbs past the top; letting go hands line to the drag and the tension settles mid-band
  const target = reeling ? (burst ? 0.42 + pull : 0.42) : (burst ? 0.2 + 0.4 * pull : 0);
  tension += (target - tension) * (1 - Math.exp(-TENSION_RATE * mul(rod.tensionK) * h));
  dist += (reeling ? (burst ? swim * 0.5 - reel * 0.35 : -reel) : (burst ? swim : 0.15)) * h;
  dist = Math.max(0, dist);
  over = tension >= 1 ? over + h : 0;
  slack = reeling ? 0 : slack + h;

  if (!pred && predatorAt !== null && fightT >= predatorAt) {
    pred = { kind: PREDATOR[s.style], phase: "warn", t: 0 };
    predatorAt = null;
    ev.push("warn");
  } else if (pred?.phase === "warn" && pred.t >= PRED_WARN) {
    pred = { ...pred, phase: "near", t: 0 };
    ev.push("near");
  }

  const base = { ...s, dist, tension: Math.min(1.25, tension), over, slack, burst, left, fightT, predatorAt, stamina };
  if (dist <= LAND_AT) {
    ev.push("land");
    return { ...base, phase: "landed", t: 0, dist: 0, tension: 0, burst: false, predator: leave(pred), ev };
  }
  if (pred?.phase === "near" && pred.t >= CUT_WINDOW) {
    ev.push("taken");
    return { ...base, phase: "lost", t: 0, loss: "taken", tension: 0, burst: false, predator: { ...pred, phase: "strike", t: 0 }, ev };
  }
  if (over >= SNAP_HOLD * mul(mods.snapK) || dist >= LINE_MAX) {
    ev.push("snap");
    return { ...base, phase: "lost", t: 0, loss: "snap", tension: 0, burst: false, predator: leave(pred), ev };
  }
  if (slack >= SLACK_MAX) {
    ev.push("slack");
    return { ...base, phase: "lost", t: 0, loss: "slack", tension: 0, burst: false, predator: leave(pred), ev };
  }
  return { ...base, t: s.t + h, predator: pred, ev };
}

// ------------------------------------------------------------------------------------------------ the catch log

export interface CatchEntry { readonly count: number; readonly best: number; readonly first: number }
export type CatchLog = Readonly<Record<string, CatchEntry>>;
export interface FishCatch { readonly species: string; readonly lb: number }

/** The heaviest catch a log keeps (the monsters included). */
const MAX_LB = 10000;

const fin = (x: unknown, lo: number, hi: number): x is number => typeof x === "number" && Number.isFinite(x) && x >= lo && x <= hi;

/** A stored catch log (an object or its JSON), keeping known species with sane entries only (never throws). */
export function parseCatchLog(v: unknown): CatchLog {
  let o: unknown = v;
  if (typeof o === "string") {
    try { o = JSON.parse(o); } catch { o = null; }
  }
  const out: Record<string, CatchEntry> = {};
  if (!o || typeof o !== "object" || Array.isArray(o)) return out;
  for (const [k, e] of Object.entries(o as Record<string, unknown>)) {
    if (!BY_ID.has(k) || !e || typeof e !== "object" || Array.isArray(e)) continue;
    const r = e as Record<string, unknown>;
    if (!fin(r.count, 1, 1e6) || !Number.isInteger(r.count) || !fin(r.best, 0.01, MAX_LB) || !fin(r.first, 0, 1e15)) continue;
    out[k] = { count: r.count, best: r.best, first: r.first };
  }
  return out;
}

/** Log a catch: one more of the species, its best weight, when it was first caught. Junk leaves the log as it was. */
export function recordCatch(log: CatchLog, c: FishCatch, now: number): CatchLog {
  if (!BY_ID.has(c.species) || !fin(c.lb, 0.01, MAX_LB) || !Number.isFinite(now)) return log;
  const was = log[c.species];
  const entry: CatchEntry = was
    ? { count: Math.min(1e6, was.count + 1), best: Math.max(was.best, c.lb), first: was.first }
    : { count: 1, best: c.lb, first: Math.max(0, now) };
  return { ...log, [c.species]: entry };
}
