// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_points.ts - P-WORLDS.KG11 (ADR-0716): the pure points model of the Knowledge World: what each
// deed is worth, the six player tiers with their perks and reward lures and rods, and the tolerant save.
// No DOM, no three; `now` comes from the caller so the same inputs always give the same save.
//
// Points (pointsFor):
//   catch          common 5, uncommon 10, rare 25, legendary 60, a monster 250; the first of a species +10
//   forge-lure     15, +5 at quality >= 0.8
//   craft-rod      20
//   note           30 (one of the five old notes)
//   secret         100 (all five notes: the Leviathan lure)
//   treasure       common 10, uncommon 20, rare 40, legendary 80
//   cache          40 (a tackle cache found up a tree)
//   crown          25 (the caller keys it per tree, so only the first top of each tree counts)
//   groom-done     20
//   groom-accepted 5 per accepted find, at most 100 per award
//   harmonica      P-WORLDS.KG12 (ADR-0717): 40 for a song's first mastery, 10 for a later run at acc >= 0.9, else 0
//   sasquatch-friend P-WORLDS.KG19 (ADR-0734): 150, a meal shared with the Sasquatch at the fire (keyed once)
// award() is idempotent by key: a key already in `seen` adds nothing. `seen` keeps the newest SEEN_MAX keys and `log`
// the newest LOG_MAX awards, both newest last. Points never go down, so a reached tier stays reached and perks are
// cumulative (a tier keeps every lower tier's perks). A tier's reward is claimed once (claimed ids in TIERS order); the
// reward ids are fixed (lure:tier-<id>, rod:tier-<id>) so the tackle grants each one only once.

import type { KgwRarity } from "./kgw_parts.ts";
import type { LureBuild, LureDesign, RodBuild, RodDesign } from "./kgw_tackle.ts";

// ------------------------------------------------------------------------------------------------ types

export type PointsEvent =
  | { kind: "catch"; rarity: KgwRarity; monster: boolean; first: boolean }
  | { kind: "forge-lure"; quality: number } | { kind: "craft-rod" }
  | { kind: "note" } | { kind: "secret" }
  | { kind: "treasure"; rarity: KgwRarity } | { kind: "cache" } | { kind: "crown"; tree: string }
  | { kind: "groom-done" } | { kind: "groom-accepted"; count: number }
  | { kind: "harmonica"; acc: number; first: boolean }
  // P-WORLDS.KG16 (ADR-0721): a meal off the spit (by how well it was cooked), a find inside it, an animal bagged
  | { kind: "cook"; grade: "raw" | "rare" | "done" | "perfect" | "charred" }
  | { kind: "find"; rarity: KgwRarity }
  | { kind: "hunt"; rarity: KgwRarity; first: boolean }
  // an Advanced fishing catch's bonus over its catch points (a perfect hook set adds to it)
  | { kind: "catch-pro"; rarity: KgwRarity; perfect: boolean }
  // P-WORLDS.KG19 (ADR-0734): the Sasquatch shared a meal at the fire as a friend (the caller keys it once)
  | { kind: "sasquatch-friend" };
export type TierId = "deckhand" | "angler" | "guide" | "captain" | "legend" | "leviathan-master";
export type PerkId = "pack-plus-one" | "bite-sense" | "climb-sense" | "deep-groom" | "leviathan-pair";
export type TierReward = { kind: "lure"; design: LureDesign; count: number } | { kind: "rod"; design: RodDesign };
export interface TierDef { id: TierId; label: string; min: number; perks: readonly PerkId[]; reward: TierReward | null; blurb: string }
export interface PointsSave { v: 1; points: number; seen: string[]; log: { at: number; label: string; pts: number }[]; claimed: TierId[] }

export const POINTS_KEY = "lucid.kgw.points.v1";
export const DEFAULT_POINTS: PointsSave = { v: 1, points: 0, seen: [], log: [], claimed: [] };

/** The newest award keys kept for idempotency, the newest awards kept in the log, the points ceiling. */
export const SEEN_MAX = 4000, LOG_MAX = 50, POINTS_MAX = 1_000_000_000;
const KEY_MAX = 256, LABEL_MAX = 80, GROOM_ACCEPT_MAX = 100;

// ------------------------------------------------------------------------------------------------ perks and tiers

/** Each perk in plain words. */
export const PERK_TEXT: Readonly<Record<PerkId, string>> = Object.freeze({
  "pack-plus-one": "Every lure pack you forge has 1 extra lure.",
  "bite-sense": "When a fish bites, you can tell how big it is.",
  "climb-sense": "Treasures and tackle caches sparkle on the tree you climb.",
  "deep-groom": "Grooming can read up to 120 documents instead of 40.",
  "leviathan-pair": "Leviathan lures are forged two at a time.",
});

const lureDesign = (id: TierId, name: string, build: LureBuild, quality: number): LureDesign =>
  Object.freeze({ id: `lure:tier-${id}`, name, build: Object.freeze(build), quality, made: 0 }) as LureDesign;
const rodDesign = (id: TierId, name: string, build: RodBuild): RodDesign =>
  Object.freeze({ id: `rod:tier-${id}`, name, build: Object.freeze(build), made: 0 }) as RodDesign;
const tier = (id: TierId, label: string, min: number, perkList: readonly PerkId[], reward: TierReward | null, blurb: string): TierDef =>
  Object.freeze({ id, label, min, perks: Object.freeze([...perkList]), reward: reward ? Object.freeze(reward) : null, blurb });

/** The six tiers, lowest first; each one's min is the points needed to reach it. */
export const TIERS: readonly TierDef[] = Object.freeze([
  tier("deckhand", "Deckhand", 0, [], null, "Everyone starts on deck. Catch, forge and explore to earn points."),
  tier("angler", "Angler", 150, ["pack-plus-one"], {
    kind: "lure", count: 6,
    design: lureDesign("angler", "Angler's Copper Spinner",
      { kind: "spinner", body: 0xb8703a, accent: 0xd4a83a, pattern: "stripe", size: "medium", hooks: "treble", finish: "metal" }, 0.9),
  }, "You know your way around a tackle box now."),
  tier("guide", "Guide", 400, ["bite-sense"], {
    kind: "rod",
    design: rodDesign("guide", "Guide's Ash Fly Rod",
      { blank: "graphite", lengthM: 2.7, power: "light", action: "fast", handle: "wood", reel: "fly", color: 0xcdbf9e, wrap: 0xb5d33d }),
  }, "Other anglers ask you where the fish are biting."),
  tier("captain", "Captain", 900, ["climb-sense"], {
    kind: "lure", count: 5,
    design: lureDesign("captain", "Captain's Deep Diver",
      { kind: "crankbait", body: 0x2e6db4, accent: 0xe67e22, pattern: "scale", size: "large", hooks: "treble", finish: "metal" }, 0.95),
  }, "The whole island knows your boat. Time to climb higher."),
  tier("legend", "Legend", 1800, ["deep-groom"], {
    kind: "rod",
    design: rodDesign("legend", "Legend's Carbon Big-Game",
      { blank: "carbon", lengthM: 3, power: "x-heavy", action: "fast", handle: "wrap", reel: "big-game", color: 0x23252a, wrap: 0xd4a83a }),
  }, "They tell stories about you around the fire."),
  tier("leviathan-master", "Leviathan Master", 3500, ["leviathan-pair"], {
    kind: "lure", count: 3,
    design: lureDesign("leviathan-master", "Moonbone Leviathan",
      { kind: "leviathan", body: 0xf2f2ee, accent: 0x2e6db4, pattern: "glitter", size: "large", hooks: "single", finish: "glow" }, 1),
  }, "The deep itself knows your name."),
]);

const TIER_IDS: readonly TierId[] = TIERS.map((t) => t.id);
const TIER_BY_ID: ReadonlyMap<TierId, TierDef> = new Map(TIERS.map((t) => [t.id, t] as const));

// ------------------------------------------------------------------------------------------------ points

const CATCH_PTS: Readonly<Record<KgwRarity, number>> = { common: 5, uncommon: 10, rare: 25, legendary: 60 };
const TREASURE_PTS: Readonly<Record<KgwRarity, number>> = { common: 10, uncommon: 20, rare: 40, legendary: 80 };
const RARITY_LABEL: Readonly<Record<KgwRarity, string>> = { common: "Common", uncommon: "Uncommon", rare: "Rare", legendary: "Legendary" };

/** What a deed is worth and its short label ("Rare catch"). Unknown or junk input is worth 0. */
export function pointsFor(e: PointsEvent): { pts: number; label: string } {
  switch (e.kind) {
    case "catch": {
      const base = e.monster ? 250 : CATCH_PTS[e.rarity] ?? 0;
      const label = e.monster ? "Monster catch" : `${RARITY_LABEL[e.rarity] ?? "A"} catch`;
      return e.first ? { pts: base + 10, label: `${label}, a new species` } : { pts: base, label };
    }
    case "forge-lure":
      return Number.isFinite(e.quality) && e.quality >= 0.8 ? { pts: 20, label: "Forged a fine lure" } : { pts: 15, label: "Forged a lure" };
    case "craft-rod": return { pts: 20, label: "Crafted a rod" };
    case "note": return { pts: 30, label: "Found an old note" };
    case "secret": return { pts: 100, label: "Unlocked the secret lure" };
    case "treasure": return { pts: TREASURE_PTS[e.rarity] ?? 0, label: `${RARITY_LABEL[e.rarity] ?? "A"} treasure` };
    case "cache": return { pts: 40, label: "Tackle cache" };
    case "crown": return { pts: 25, label: "Top of the tree" };
    case "groom-done": return { pts: 20, label: "Groomed your knowledge" };
    case "groom-accepted": {
      const n = Number.isFinite(e.count) ? Math.max(0, Math.floor(e.count)) : 0;
      return { pts: Math.min(GROOM_ACCEPT_MAX, 5 * n), label: n === 1 ? "Accepted 1 find" : `Accepted ${n} finds` };
    }
    case "harmonica": {
      if (e.first === true) return { pts: 40, label: "Mastered a song" };
      return Number.isFinite(e.acc) && e.acc >= 0.9 ? { pts: 10, label: "Played a song well" } : { pts: 0, label: "" };
    }
    case "cook": {
      const pts = e.grade === "perfect" ? 15 : e.grade === "done" ? 8 : e.grade === "charred" || e.grade === "rare" ? 3 : 0;
      return { pts, label: e.grade === "perfect" ? "A perfect roast" : pts ? "A meal by the fire" : "" };
    }
    case "find": return { pts: TREASURE_PTS[e.rarity] ?? 0, label: `${RARITY_LABEL[e.rarity] ?? "A"} find in a meal` };
    case "hunt": {
      const base = CATCH_PTS[e.rarity] ?? 0;
      return e.first ? { pts: base + 10, label: "A new animal bagged" } : { pts: base, label: "An animal bagged" };
    }
    case "catch-pro": {
      const half = Math.round((CATCH_PTS[e.rarity] ?? 0) / 2);
      return { pts: half + (e.perfect ? 5 : 0), label: e.perfect ? "Advanced catch, a perfect hook set" : "Advanced catch" };
    }
    case "sasquatch-friend": return { pts: 150, label: "A meal shared with the Sasquatch" };
    default: return { pts: 0, label: "" };
  }
}

/** The highest tier reached with these points. */
export function tierOf(points: number): TierDef {
  const p = Number.isFinite(points) ? points : 0;
  let best = TIERS[0] as TierDef;
  for (const t of TIERS) if (p >= t.min) best = t;
  return best;
}

/** The next tier to reach, or null at the top. */
export function nextTier(points: number): TierDef | null {
  const p = Number.isFinite(points) ? points : 0;
  return TIERS.find((t) => t.min > p) ?? null;
}

/** Every perk of every tier reached (cumulative). */
export function perks(points: number): ReadonlySet<PerkId> {
  const p = Number.isFinite(points) ? points : 0;
  const out = new Set<PerkId>();
  for (const t of TIERS) if (p >= t.min) for (const k of t.perks) out.add(k);
  return out;
}

/**
 * Adds the points of a deed once per key. A key already seen (or a deed worth 0) returns the save unchanged with
 * pts 0. tierUp is the highest new tier when this award crosses a tier's min, else null.
 */
export function award(s: PointsSave, e: PointsEvent, key: string, now: number): { save: PointsSave; pts: number; label: string; tierUp: TierDef | null } {
  const { pts, label } = pointsFor(e);
  const k = String(key).slice(0, KEY_MAX);
  if (pts <= 0 || s.seen.includes(k)) return { save: s, pts: 0, label, tierUp: null };
  const points = Math.min(POINTS_MAX, s.points + pts);
  const seen = [...s.seen, k];
  const log = [...s.log, { at: Number.isFinite(now) && now >= 0 ? now : 0, label: label.slice(0, LABEL_MAX), pts }];
  const before = tierOf(s.points), after = tierOf(points);
  return {
    save: { ...s, points, seen: seen.slice(Math.max(0, seen.length - SEEN_MAX)), log: log.slice(Math.max(0, log.length - LOG_MAX)), claimed: [...s.claimed] },
    pts,
    label,
    tierUp: after.min > before.min ? after : null,
  };
}

/** Tiers reached whose reward is not yet claimed, lowest first. */
export function unclaimed(s: PointsSave): TierDef[] {
  return TIERS.filter((t) => t.reward !== null && s.points >= t.min && !s.claimed.includes(t.id));
}

/** Marks a reached tier's reward as claimed; an unknown, unreached, rewardless or already claimed tier changes nothing. */
export function claim(s: PointsSave, id: TierId): PointsSave {
  const t = TIER_BY_ID.get(id);
  if (!t || t.reward === null || s.points < t.min || s.claimed.includes(id)) return s;
  const set = new Set<TierId>([...s.claimed, id]);
  return { ...s, claimed: TIER_IDS.filter((x) => set.has(x)) };
}

// ------------------------------------------------------------------------------------------------ the save

const isObj = (x: unknown): x is Record<string, unknown> => !!x && typeof x === "object" && !Array.isArray(x);

/** A stored points save (an object or its JSON): junk dropped, points clamped, lists capped and deduped, never throws. */
export function parsePoints(v: unknown): PointsSave {
  let o: unknown = v;
  if (typeof o === "string") {
    try { o = JSON.parse(o); } catch { o = null; }
  }
  if (!isObj(o)) return { v: 1, points: 0, seen: [], log: [], claimed: [] };

  const points = typeof o.points === "number" && Number.isFinite(o.points) ? Math.max(0, Math.min(POINTS_MAX, Math.floor(o.points))) : 0;

  // seen: newest last; dedupe keeping the last occurrence, then keep the newest SEEN_MAX
  const rawSeen = Array.isArray(o.seen) ? o.seen.filter((k): k is string => typeof k === "string" && k.length > 0 && k.length <= KEY_MAX) : [];
  const seenSet = new Set<string>();
  const seenRev: string[] = [];
  for (let i = rawSeen.length - 1; i >= 0 && seenRev.length < SEEN_MAX; i--) {
    const k = rawSeen[i];
    if (k === undefined || seenSet.has(k)) continue;
    seenSet.add(k);
    seenRev.push(k);
  }
  const seen = seenRev.reverse();

  const log: PointsSave["log"] = [];
  for (const e of Array.isArray(o.log) ? o.log : []) {
    if (!isObj(e) || typeof e.label !== "string" || e.label.length === 0) continue;
    const at = typeof e.at === "number" && Number.isFinite(e.at) && e.at >= 0 && e.at <= 1e15 ? e.at : 0;
    const pts = typeof e.pts === "number" && Number.isFinite(e.pts) ? Math.max(0, Math.min(POINTS_MAX, Math.floor(e.pts))) : 0;
    log.push({ at, label: e.label.slice(0, LABEL_MAX), pts });
  }

  const claimedSet = new Set(Array.isArray(o.claimed) ? o.claimed.filter((c): c is TierId => TIER_IDS.includes(c as TierId)) : []);
  const claimed = TIERS.filter((t) => t.reward !== null && claimedSet.has(t.id)).map((t) => t.id);

  return { v: 1, points, seen, log: log.slice(Math.max(0, log.length - LOG_MAX)), claimed };
}
