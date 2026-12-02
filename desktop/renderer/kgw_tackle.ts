// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_tackle.ts - P-WORLDS.KG10 (ADR-0715): the pure tackle model of the Knowledge World: the lure
// designs and their packs, the rods on the rack, the five old notes (clues) and the secret Leviathan lure.
// No DOM, no three; `now` comes from the caller so the same inputs always give the same save.
//
// Lures: a design (kind, paint, size, hooks, finish, a forge quality) and a pack count. Forging makes a design and a
// pack of packSize(quality) (3..6; the Leviathan lure always 1); a cut, snapped or taken line costs one lure from the
// equipped pack (loseLure). At 0 the design stays for a restock at the workbench and fishing falls back to a bare hook.
//
// Lure mods (lureMods; every value finite):
//   waitK        the wait for a bite x: small 0.8, medium 1, large 1.25 (a glow finish shortens it x0.85 at night)
//   biteWindowK  the strike window x: treble 1.3 (else 1), then x (0.9 + 0.3 q) for the forge quality q in 0..1
//   sizeBias     the weight skew: small -0.25, medium 0, large +0.3
//   rareBias     rare and legendary weights x (1 + rareBias): large +0.15, metal finish +0.05
//   snapK        how long the line may stay over the top x: weedless 1.15 (more forgiving), else 1
//   glow         a glow finish
// Rod mods (rodMods): castK 0.85..1.3 from the length (fast +0.05, slow -0.05, bamboo -0.05); tensionK by power
// (light 1.15, medium 1, heavy 0.85, x-heavy 0.72; lower is more forgiving); reelK by reel (spincast 0.9, spinning 1,
// baitcast 1.1, fly 0.85, big-game 1.25; carbon +0.05); maxLb by power (25, 80, 400, 5000 with a baitcast or
// big-game reel else 400; driftwood x0.8), the biggest monster the rod holds (it never limits a normal fish).
//
// The save (TACKLE_KEY) is parsed tolerantly like parseSave in kgw_model.ts: junk is dropped, never thrown; the starter
// lure is always present and the equipped ids always point at something real.
//
// P-WORLDS.KG11 (ADR-0716): rewards. grantLure / grantRod add ready-made designs (tier rewards, treasure caches) with
// slug ids like `lure:tier-angler` or `rod:cache-1a2b3c4d`, idempotent by id; forgeLure and restockLure take ForgeOpts
// (a perk's bonus lures per pack, a bigger Leviathan pack).

import type { FishTackle } from "./kgw_fishing_model.ts";

// ------------------------------------------------------------------------------------------------ lures

export type LureKind = "spinner" | "crankbait" | "spoon" | "jig" | "popper" | "soft-worm" | "fly" | "leviathan";
export type LurePattern = "solid" | "stripe" | "spots" | "scale" | "tiger" | "glitter";
export type LureSize = "small" | "medium" | "large";
export type LureHooks = "single" | "treble" | "weedless";
export type LureFinish = "matte" | "metal" | "glow";
export interface LureBuild { kind: LureKind; body: number; accent: number; pattern: LurePattern; size: LureSize; hooks: LureHooks; finish: LureFinish }
export interface LureDesign { id: string; name: string; build: LureBuild; quality: number; made: number }
export interface LureKindDef { kind: LureKind; label: string; blurb: string; depth: "top" | "mid" | "deep"; secret: boolean; likes: readonly string[] }

const kindDef = (kind: LureKind, label: string, blurb: string, depth: LureKindDef["depth"], likes: readonly string[], secret = false): LureKindDef =>
  Object.freeze({ kind, label, blurb, depth, secret, likes: Object.freeze([...likes]) });

/** The eight lure kinds and the species each one likes (the Leviathan lure last, the secret). */
export const LURE_KINDS: readonly LureKindDef[] = Object.freeze([
  kindDef("spinner", "Spinner", "A shiny blade that twirls and flashes as it swims.", "mid", ["largemouth-bass", "smallmouth-bass", "rainbow-trout", "brown-trout", "walleye", "black-crappie"]),
  kindDef("crankbait", "Crankbait", "A wobbly plastic minnow whose lip makes it dive.", "deep", ["largemouth-bass", "smallmouth-bass", "walleye", "red-snapper", "grouper"]),
  kindDef("spoon", "Spoon", "A curved metal flutter that looks like a hurt fish.", "mid", ["rainbow-trout", "brown-trout", "mahi-mahi", "tarpon", "red-snapper"]),
  kindDef("jig", "Jig", "A heavy head with a skirt that hops along the bottom.", "deep", ["black-crappie", "channel-catfish", "grouper", "walleye", "bonefish"]),
  kindDef("popper", "Popper", "It pops and splashes on top of the water.", "top", ["largemouth-bass", "bluegill", "redear-sunfish", "mahi-mahi", "florida-gar"]),
  kindDef("soft-worm", "Soft worm", "A squishy worm that wiggles slowly near the bottom.", "mid", ["largemouth-bass", "smallmouth-bass", "bluegill", "channel-catfish", "redear-sunfish", "goggle-eye"]),
  kindDef("fly", "Fly", "A tiny tuft of feather that lands softly like a bug.", "top", ["rainbow-trout", "brown-trout", "bluegill", "goggle-eye", "bonefish", "parrotfish"]),
  kindDef("leviathan", "Leviathan", "A carved bone lure with moonstone eyes. It wakes the deep.", "deep", [], true),
]);

const KIND_IDS: readonly LureKind[] = LURE_KINDS.map((k) => k.kind);
const LIKES: ReadonlyMap<LureKind, ReadonlySet<string>> = new Map(LURE_KINDS.map((k) => [k.kind, new Set(k.likes)] as const));

/** The monsters (kgw_fishing_model.ts MONSTERS): only the Leviathan lure can hook them. */
export const MONSTER_IDS: readonly string[] = Object.freeze(["king-gator", "goliath-grouper", "tiger-shark", "loch-ness"]);
/** The legendary fish of each style: every non-secret lure has a fair chance at them. */
const LEGENDARY_IDS: ReadonlySet<string> = new Set(["old-moss", "spring-ghost", "moon-marlin"]);
const MONSTER_SET: ReadonlySet<string> = new Set(MONSTER_IDS);

/** The twelve paint colors of the lure workshop. */
export const LURE_SWATCHES: readonly { id: string; label: string; hex: number }[] = Object.freeze([
  { id: "silver", label: "Silver", hex: 0xc0c6cc },
  { id: "gold", label: "Gold", hex: 0xd4a83a },
  { id: "copper", label: "Copper", hex: 0xb8703a },
  { id: "red", label: "Red", hex: 0xc0392b },
  { id: "orange", label: "Orange", hex: 0xe67e22 },
  { id: "chartreuse", label: "Chartreuse", hex: 0xb5d33d },
  { id: "green", label: "Green", hex: 0x3c8d40 },
  { id: "blue", label: "Blue", hex: 0x2e6db4 },
  { id: "purple", label: "Purple", hex: 0x7d4fa0 },
  { id: "pink", label: "Pink", hex: 0xe58fb0 },
  { id: "white", label: "White", hex: 0xf2f2ee },
  { id: "black", label: "Black", hex: 0x23252a },
].map((s) => Object.freeze(s)));

export interface LureMods { waitK: number; biteWindowK: number; sizeBias: number; rareBias: number; snapK: number; glow: boolean }
export const NEUTRAL_LURE: LureMods = Object.freeze({ waitK: 1, biteWindowK: 1, sizeBias: 0, rareBias: 0, snapK: 1, glow: false });

const clamp01 = (x: number): number => (x < 0 ? 0 : x > 1 ? 1 : Number.isFinite(x) ? x : 0);

/** What a lure does to the bite, the strike window, the size and the line (NEUTRAL_LURE for a bare hook). */
export function lureMods(b: LureBuild | null, quality: number): LureMods {
  if (!b) return { ...NEUTRAL_LURE };
  const q = clamp01(quality);
  const m: LureMods = { ...NEUTRAL_LURE };
  if (b.size === "small") { m.waitK = 0.8; m.sizeBias = -0.25; }
  else if (b.size === "large") { m.waitK = 1.25; m.sizeBias = 0.3; m.rareBias = 0.15; }
  if (b.hooks === "treble") m.biteWindowK = 1.3;
  if (b.hooks === "weedless") m.snapK = 1.15;
  if (b.finish === "metal") m.rareBias += 0.05;
  if (b.finish === "glow") m.glow = true;
  m.biteWindowK *= 0.9 + 0.3 * q;
  return m;
}

/** How much a lure kind draws a species: 3 liked, 1 otherwise, 1.5 for a legendary, 0 for a monster unless leviathan. */
export function lureAffinity(kind: LureKind | null, speciesId: string): number {
  if (MONSTER_SET.has(speciesId)) return kind === "leviathan" ? 1 : 0;
  if (kind === null || kind === "leviathan") return 1;
  if (LEGENDARY_IDS.has(speciesId)) return 1.5;
  return LIKES.get(kind)?.has(speciesId) ? 3 : 1;
}

// ------------------------------------------------------------------------------------------------ rods

export type RodBlank = "bamboo" | "fiberglass" | "graphite" | "carbon" | "driftwood";
export type RodPower = "light" | "medium" | "heavy" | "x-heavy";
export type RodAction = "slow" | "moderate" | "fast";
export type RodHandle = "cork" | "foam" | "wood" | "wrap";
export type RodReel = "spincast" | "spinning" | "baitcast" | "fly" | "big-game";
export interface RodBuild { blank: RodBlank; lengthM: number; power: RodPower; action: RodAction; handle: RodHandle; reel: RodReel; color: number; wrap: number }
export interface RodDesign { id: string; name: string; build: RodBuild; made: number }
export interface RodMods { castK: number; tensionK: number; reelK: number; maxLb: number }

/** Rod length in meters, 0.1 steps. */
export const ROD_LENGTH_MIN = 1.8, ROD_LENGTH_MAX = 3.6;

const BLANKS: readonly RodBlank[] = ["bamboo", "fiberglass", "graphite", "carbon", "driftwood"];
const POWERS: readonly RodPower[] = ["light", "medium", "heavy", "x-heavy"];
const ACTIONS: readonly RodAction[] = ["slow", "moderate", "fast"];
const HANDLES: readonly RodHandle[] = ["cork", "foam", "wood", "wrap"];
const REELS: readonly RodReel[] = ["spincast", "spinning", "baitcast", "fly", "big-game"];
const TENSION_K: Readonly<Record<RodPower, number>> = { light: 1.15, medium: 1, heavy: 0.85, "x-heavy": 0.72 };
const MAX_LB: Readonly<Record<RodPower, number>> = { light: 25, medium: 80, heavy: 400, "x-heavy": 5000 };
const REEL_K: Readonly<Record<RodReel, number>> = { spincast: 0.9, spinning: 1, baitcast: 1.1, fly: 0.85, "big-game": 1.25 };

const rodLength = (x: number): number =>
  Number.isFinite(x) ? Math.round(Math.min(ROD_LENGTH_MAX, Math.max(ROD_LENGTH_MIN, x)) * 10) / 10 : 2.4;

/** What a rod does to the cast, the tension, the reel and the biggest fish it can hold. */
export function rodMods(b: RodBuild): RodMods {
  const t = (rodLength(b.lengthM) - ROD_LENGTH_MIN) / (ROD_LENGTH_MAX - ROD_LENGTH_MIN);
  let castK = 0.85 + 0.45 * t;
  if (b.action === "fast") castK += 0.05;
  else if (b.action === "slow") castK -= 0.05;
  if (b.blank === "bamboo") castK -= 0.05;
  let maxLb = MAX_LB[b.power] ?? 80;
  if (b.power === "x-heavy" && b.reel !== "baitcast" && b.reel !== "big-game") maxLb = 400;
  if (b.blank === "driftwood") maxLb *= 0.8;
  const reelK = (REEL_K[b.reel] ?? 1) + (b.blank === "carbon" ? 0.05 : 0);
  return { castK: Math.round(castK * 1000) / 1000, tensionK: TENSION_K[b.power] ?? 1, reelK: Math.round(reelK * 1000) / 1000, maxLb };
}

// ------------------------------------------------------------------------------------------------ starters and limits

export const STARTER_ROD: RodDesign = Object.freeze({
  id: "rod:starter", name: "Grandpa's cane pole", made: 0,
  build: Object.freeze({ blank: "bamboo", lengthM: 2.4, power: "medium", action: "slow", handle: "cork", reel: "spincast", color: 0xc8a96a, wrap: 0x7a2e22 }),
}) as RodDesign;
export const STARTER_LURE: LureDesign = Object.freeze({
  id: "lure:starter", name: "Old silver spinner", quality: 0.5, made: 0,
  build: Object.freeze({ kind: "spinner", body: 0xc0c6cc, accent: 0xd4a83a, pattern: "solid", size: "medium", hooks: "treble", finish: "metal" }),
}) as LureDesign;
export const STARTER_PACK = 5;

export const TACKLE_KEY = "lucid.kgw.tackle.v1";
export const RACK_MAX = 12, LURES_MAX = 40, PACK_MAX = 99, NAME_MAX = 32;

// ------------------------------------------------------------------------------------------------ clues

export type ClueId = "dock-carving" | "fire-story" | "bell-echo" | "book-scrap" | "bench-drawer";
export interface ClueDef { id: ClueId; title: string; text: string }

/** The five old notes, in the order a player tends to meet them; each riddle points at another note's place. */
export const CLUES: readonly ClueDef[] = Object.freeze([
  { id: "bell-echo", title: "The bell's echo", text: "Three rings, and the old bell hums: \"Sit by a crackling fire when the stars come out, and listen close.\"" },
  { id: "fire-story", title: "A story in the fire", text: "The fire pops and tells an old tale: \"Land a fish by lantern light, then read the letters carved in the dock post.\"" },
  { id: "dock-carving", title: "Letters in the dock post", text: "Carved deep in the wood: \"The biggest fish swallow the oldest secrets. Land a legend and see what it ate.\"" },
  { id: "book-scrap", title: "A scrap of old map", text: "A soggy map scrap, folded tight: \"Forge three packs of lures, and the workbench drawer will open for you.\"" },
  { id: "bench-drawer", title: "The sketch in the drawer", text: "An old sketch of a bone lure, and a note: \"Ring the cabin bell three times, quick, and the deep will answer.\"" },
].map((c) => Object.freeze(c as ClueDef)));

/** Shown with the last of the five notes found (whichever it is). */
export const SECRET_UNLOCKED_TEXT = "All five old notes found! Now you can forge the Leviathan lure at the workbench.";

const CLUE_IDS: readonly ClueId[] = CLUES.map((c) => c.id);

// ------------------------------------------------------------------------------------------------ the save

export interface TackleSave {
  v: 1;
  /** Designs, newest last, <= LURES_MAX; the starter is always present. */
  lures: LureDesign[];
  /** Lure id -> lures left, 0..PACK_MAX. */
  packs: Record<string, number>;
  /** Crafted rods, <= RACK_MAX - 1 (the starter takes one slot and is implicit). */
  rods: RodDesign[];
  /** The equipped lure id (null: a bare hook by choice). */
  lure: string | null;
  /** The equipped rod id. */
  rod: string;
  /** Found clues, no duplicates, in CLUES order. */
  clues: ClueId[];
  /** All five clues found: the Leviathan lure can be forged. */
  secret: boolean;
  /** Lure forgings done (restocks included). */
  forged: number;
}

export const DEFAULT_TACKLE: TackleSave = {
  v: 1, lures: [STARTER_LURE], packs: { [STARTER_LURE.id]: STARTER_PACK }, rods: [], lure: STARTER_LURE.id, rod: STARTER_ROD.id, clues: [], secret: false, forged: 0,
};

const freshDefault = (): TackleSave => ({ ...DEFAULT_TACKLE, lures: [STARTER_LURE], packs: { ...DEFAULT_TACKLE.packs }, rods: [], clues: [] });

const isObj = (x: unknown): x is Record<string, unknown> => !!x && typeof x === "object" && !Array.isArray(x);
const pickOf = <T extends string>(list: readonly T[], x: unknown, dflt: T): T => (list.includes(x as T) ? (x as T) : dflt);
const color = (x: unknown, dflt: number): number => (typeof x === "number" && Number.isInteger(x) && x >= 0 && x <= 0xffffff ? x : dflt);
const count = (x: unknown, hi: number): number | null => (typeof x === "number" && Number.isFinite(x) ? Math.max(0, Math.min(hi, Math.floor(x))) : null);
const when = (x: unknown): number => (typeof x === "number" && Number.isFinite(x) && x >= 0 && x <= 1e15 ? x : 0);
/** Forged ids are `<8 hex>`; granted ones are slugs like `tier-angler` or `cache-1a2b3c4d` (KG11). */
const LURE_ID = /^lure:[a-z0-9][a-z0-9-]{0,47}$/;
const ROD_ID = /^rod:[a-z0-9][a-z0-9-]{0,47}$/;

/** A clean lure build, or null when the kind is unknown (other fields fall back to plain choices). */
function parseLureBuild(v: unknown): LureBuild | null {
  if (!isObj(v) || !KIND_IDS.includes(v.kind as LureKind)) return null;
  return {
    kind: v.kind as LureKind,
    body: color(v.body, STARTER_LURE.build.body),
    accent: color(v.accent, STARTER_LURE.build.accent),
    pattern: pickOf<LurePattern>(["solid", "stripe", "spots", "scale", "tiger", "glitter"], v.pattern, "solid"),
    size: pickOf<LureSize>(["small", "medium", "large"], v.size, "medium"),
    hooks: pickOf<LureHooks>(["single", "treble", "weedless"], v.hooks, "single"),
    finish: pickOf<LureFinish>(["matte", "metal", "glow"], v.finish, "matte"),
  };
}

/** A clean rod build, or null when the blank is unknown (other fields fall back to plain choices). */
function parseRodBuild(v: unknown): RodBuild | null {
  if (!isObj(v) || !BLANKS.includes(v.blank as RodBlank)) return null;
  return {
    blank: v.blank as RodBlank,
    lengthM: rodLength(typeof v.lengthM === "number" ? v.lengthM : Number.NaN),
    power: pickOf(POWERS, v.power, "medium"),
    action: pickOf(ACTIONS, v.action, "moderate"),
    handle: pickOf(HANDLES, v.handle, "cork"),
    reel: pickOf(REELS, v.reel, "spinning"),
    color: color(v.color, STARTER_ROD.build.color),
    wrap: color(v.wrap, STARTER_ROD.build.wrap),
  };
}

/** A stored tackle save (an object or its JSON): junk dropped, lists clamped and deduped, never throws. */
export function parseTackle(v: unknown): TackleSave {
  let o: unknown = v;
  if (typeof o === "string") {
    try { o = JSON.parse(o); } catch { o = null; }
  }
  if (!isObj(o)) return freshDefault();

  const clueSet = new Set(Array.isArray(o.clues) ? o.clues.filter((c): c is ClueId => CLUE_IDS.includes(c as ClueId)) : []);
  const clues = CLUE_IDS.filter((c) => clueSet.has(c));
  const secret = o.secret === true || clues.length === CLUE_IDS.length;

  // lures: the starter first (its name may have been changed), then the newest valid designs
  let starter: LureDesign = STARTER_LURE;
  const seen = new Set<string>([STARTER_LURE.id]);
  const others: LureDesign[] = [];
  for (const e of Array.isArray(o.lures) ? o.lures : []) {
    if (!isObj(e) || typeof e.id !== "string") continue;
    const name = typeof e.name === "string" ? cleanName(e.name) : null;
    if (e.id === STARTER_LURE.id) {
      if (name && starter === STARTER_LURE) starter = { ...STARTER_LURE, name };
      continue;
    }
    if (!LURE_ID.test(e.id) || seen.has(e.id) || !name) continue;
    const build = parseLureBuild(e.build);
    if (!build || (build.kind === "leviathan" && !secret)) continue;
    seen.add(e.id);
    others.push({ id: e.id, name, build, quality: typeof e.quality === "number" ? clamp01(e.quality) : 0.5, made: when(e.made) });
  }
  const lures = [starter, ...others.slice(Math.max(0, others.length - (LURES_MAX - 1)))];

  const rawPacks: Record<string, unknown> = isObj(o.packs) ? o.packs : {};
  const packs: Record<string, number> = {};
  for (const l of lures) packs[l.id] = count(rawPacks[l.id], PACK_MAX) ?? (l.id === STARTER_LURE.id ? STARTER_PACK : 0);

  const rodSeen = new Set<string>();
  const rodList: RodDesign[] = [];
  for (const e of Array.isArray(o.rods) ? o.rods : []) {
    if (!isObj(e) || typeof e.id !== "string" || !ROD_ID.test(e.id) || e.id === STARTER_ROD.id || rodSeen.has(e.id)) continue;
    const name = typeof e.name === "string" ? cleanName(e.name) : null;
    const build = parseRodBuild(e.build);
    if (!name || !build) continue;
    rodSeen.add(e.id);
    rodList.push({ id: e.id, name, build, made: when(e.made) });
  }
  const rods = rodList.slice(Math.max(0, rodList.length - (RACK_MAX - 1)));

  const lureId = o.lure, rodId = o.rod;
  const lure = lureId === null ? null : lures.some((l) => l.id === lureId) ? (lureId as string) : STARTER_LURE.id;
  const rod = rods.some((r) => r.id === rodId) ? (rodId as string) : STARTER_ROD.id;
  const forged = count(o.forged, 1e6) ?? 0;
  return { v: 1, lures, packs, rods, lure, rod, clues, secret, forged };
}

/** A name: trimmed, control characters stripped, spaces collapsed, 1..NAME_MAX characters; else null. */
export function cleanName(raw: string): string | null {
  if (typeof raw !== "string") return null;
  const s = raw.replace(/[\u0000-\u001f\u007f-\u009f]/g, " ").replace(/\s+/g, " ").trim();
  return s.length >= 1 && s.length <= NAME_MAX ? s : null;
}

// ------------------------------------------------------------------------------------------------ auto names

/** FNV-1a 32-bit over a string, unsigned. */
function fnv(s: string): number {
  let h = 0x811c9dc5;
  for (let i = 0; i < s.length; i++) {
    h ^= s.charCodeAt(i);
    h = Math.imul(h, 0x01000193) >>> 0;
  }
  return h >>> 0;
}

const LURE_ADJ = ["Lucky", "Sly", "Jolly", "Sneaky", "Brave", "Wily", "Zippy", "Moonlit", "Dancing", "Wiggly", "Bold", "Sparkly"] as const;
const COLOR_WORDS: Readonly<Record<string, readonly string[]>> = {
  silver: ["Silver", "Moon", "Frost"], gold: ["Gold", "Sun", "Honey"], copper: ["Copper", "Penny", "Rust"],
  red: ["Red", "Ruby", "Ember"], orange: ["Orange", "Tiger", "Flame"], chartreuse: ["Lime", "Firefly", "Zest"],
  green: ["Green", "Moss", "Frog"], blue: ["Blue", "River", "Storm"], purple: ["Purple", "Plum", "Dusk"],
  pink: ["Pink", "Rose", "Candy"], white: ["White", "Pearl", "Cloud"], black: ["Black", "Night", "Shadow"],
};
const KIND_NOUNS: Readonly<Record<LureKind, readonly string[]>> = {
  spinner: ["Spinner", "Twirler", "Whirligig"], crankbait: ["Crank", "Diver", "Wobbler"], spoon: ["Spoon", "Flash", "Flutter"],
  jig: ["Jig", "Hopper", "Bouncer"], popper: ["Popper", "Chugger", "Splash"], "soft-worm": ["Worm", "Wiggler", "Noodle"],
  fly: ["Fly", "Midge", "Feather"], leviathan: ["Leviathan", "Deepcaller", "Tidewaker"],
};
const ROD_ADJ = ["Swift", "Steady", "Trusty", "Lucky", "Mighty", "Quiet", "Bold", "Nimble", "Brave", "Clever", "Sturdy", "Happy"] as const;
const BLANK_WORDS: Readonly<Record<RodBlank, readonly string[]>> = {
  bamboo: ["Bamboo", "Cane", "Reed"], fiberglass: ["Glass", "Amber", "Sunny"], graphite: ["Graphite", "Slate", "Shadow"],
  carbon: ["Carbon", "Raven", "Comet"], driftwood: ["Driftwood", "Cedar", "Willow"],
};
const POWER_NOUNS: Readonly<Record<RodPower, readonly string[]>> = {
  light: ["Wand", "Whisker", "Feather"], medium: ["Caster", "Pole", "Stick"], heavy: ["Hauler", "Lifter", "Bender"],
  "x-heavy": ["Titan", "Deep Hauler", "Giant Pole"],
};

/** The swatch id nearest to a color. */
function nearestSwatch(hex: number): string {
  let best = "silver", bd = Infinity;
  for (const s of LURE_SWATCHES) {
    const dr = ((hex >> 16) & 255) - ((s.hex >> 16) & 255), dg = ((hex >> 8) & 255) - ((s.hex >> 8) & 255), db = (hex & 255) - (s.hex & 255);
    const d = dr * dr + dg * dg + db * db;
    if (d < bd) { bd = d; best = s.id; }
  }
  return best;
}

const at = <T>(list: readonly T[], i: number): T => list[((i % list.length) + list.length) % list.length]!;
const reroll = (n: number | undefined): number => (n !== undefined && Number.isFinite(n) ? Math.max(0, Math.floor(n)) : 0);

/** Adjective + word + noun, at most NAME_MAX (the adjective goes first when too long). */
function threeWords(h: number, n: number, adj: readonly string[], words: readonly string[], nouns: readonly string[]): string {
  const a = at(adj, h + n);
  const w = at(words, (h >>> 8) + Math.floor(n / adj.length));
  const k = at(nouns, (h >>> 16) + Math.floor(n / (adj.length * words.length)));
  const full = `${a} ${w} ${k}`;
  return full.length <= NAME_MAX ? full : `${w} ${k}`.slice(0, NAME_MAX);
}

/** A name for a lure build, the same for the same build; `n` rerolls (each step changes the name). */
export function autoLureName(b: LureBuild, n?: number): string {
  const h = fnv(`${b.kind}|${b.body}|${b.accent}|${b.pattern}|${b.size}|${b.hooks}|${b.finish}`);
  return threeWords(h, reroll(n), LURE_ADJ, COLOR_WORDS[nearestSwatch(b.body)] ?? ["Silver"], KIND_NOUNS[b.kind] ?? ["Lure"]);
}

/** A name for a rod build, the same for the same build; `n` rerolls (each step changes the name). */
export function autoRodName(b: RodBuild, n?: number): string {
  const h = fnv(`${b.blank}|${b.lengthM}|${b.power}|${b.action}|${b.handle}|${b.reel}|${b.color}|${b.wrap}`);
  return threeWords(h, reroll(n), ROD_ADJ, BLANK_WORDS[b.blank] ?? ["Cane"], POWER_NOUNS[b.power] ?? ["Pole"]);
}

// ------------------------------------------------------------------------------------------------ forging lures

/** The forge quality from the hammer strikes (each 0..1, 1 dead center): their mean, 0 for none. */
export function forgeQuality(strikes: readonly number[]): number {
  if (!strikes.length) return 0;
  let sum = 0;
  for (const s of strikes) sum += clamp01(s);
  return Math.round((sum / strikes.length) * 1000) / 1000;
}

/** Lures in a forged pack: 3 at quality 0 up to 6 at quality 1. */
export function packSize(quality: number): number {
  return 3 + Math.round(clamp01(quality) * 3);
}

function freshId(prefix: "lure" | "rod", seed: string, taken: (id: string) => boolean): string {
  for (let i = 0; ; i++) {
    const id = `${prefix}:${fnv(i ? `${seed}|${i}` : seed).toString(16).padStart(8, "0")}`;
    if (!taken(id)) return id;
  }
}

const findLure = (s: TackleSave, id: string): LureDesign | undefined => s.lures.find((l) => l.id === id);

/** Forge perks (KG11): `bonus` lures added to a normal pack, `leviathanPack` replaces the Leviathan lure's pack of 1. */
export interface ForgeOpts { bonus?: number; leviathanPack?: number }

/** An integer in lo..hi, or `dflt` for a missing or non-finite value. */
const intIn = (x: number | undefined, lo: number, hi: number, dflt: number): number =>
  x !== undefined && Number.isFinite(x) ? Math.max(lo, Math.min(hi, Math.floor(x))) : dflt;

/** The lures one forging makes, at most PACK_MAX. */
function forgedPack(kind: LureKind, quality: number, o: ForgeOpts | undefined): number {
  if (kind === "leviathan") return intIn(o?.leviathanPack, 1, PACK_MAX, 1);
  return Math.min(PACK_MAX, packSize(quality) + intIn(o?.bonus, 0, PACK_MAX, 0));
}

/** Forge a new lure design and its first pack. Refuses a bad name, a locked Leviathan lure and a full lure box. */
export function forgeLure(
  s: TackleSave, b: LureBuild, name: string, quality: number, now: number, o?: ForgeOpts,
): { save: TackleSave; id: string } | { error: string } {
  const nm = cleanName(name);
  if (!nm) return { error: `Give your lure a name (1 to ${NAME_MAX} letters).` };
  const build = parseLureBuild(b);
  if (!build) return { error: "Pick a kind of lure first." };
  if (build.kind === "leviathan" && !s.secret) return { error: "The Leviathan lure is still a secret." };
  if (s.lures.length >= LURES_MAX) return { error: "Your lure box is full. Discard a lure first." };
  const q = clamp01(quality);
  const made = Number.isFinite(now) ? now : 0;
  const id = freshId("lure", `${JSON.stringify(build)}|${nm}|${made}`, (x) => x === STARTER_LURE.id || !!findLure(s, x));
  const design: LureDesign = { id, name: nm, build, quality: q, made };
  const pack = forgedPack(build.kind, q, o);
  const save: TackleSave = { ...s, lures: [...s.lures, design], packs: { ...s.packs, [id]: pack }, forged: s.forged + 1 };
  return { save: equippedLure(s) ? save : { ...save, lure: id }, id };
}

/** Forge more of a design: adds a pack (1 for the Leviathan lure; ForgeOpts as in forgeLure), up to PACK_MAX. */
export function restockLure(s: TackleSave, id: string, quality: number, o?: ForgeOpts): { save: TackleSave; added: number } | { error: string } {
  const d = findLure(s, id);
  if (!d) return { error: "That lure is not in your box." };
  if (d.build.kind === "leviathan" && !s.secret) return { error: "The Leviathan lure is still a secret." };
  const was = s.packs[id] ?? 0;
  const next = Math.min(PACK_MAX, was + forgedPack(d.build.kind, quality, o));
  if (next <= was) return { error: "That pack is already full." };
  return { save: { ...s, packs: { ...s.packs, [id]: next }, forged: s.forged + 1 }, added: next - was };
}

export function renameLure(s: TackleSave, id: string, name: string): TackleSave | { error: string } {
  if (!findLure(s, id)) return { error: "That lure is not in your box." };
  const nm = cleanName(name);
  if (!nm) return { error: `Names are 1 to ${NAME_MAX} letters.` };
  return { ...s, lures: s.lures.map((l) => (l.id === id ? { ...l, name: nm } : l)) };
}

/** Throw a design and its pack away (never the starter); the starter is equipped if it was the equipped one. */
export function discardLure(s: TackleSave, id: string): TackleSave {
  if (id === STARTER_LURE.id || !findLure(s, id)) return s;
  const packs = { ...s.packs };
  delete packs[id];
  return { ...s, lures: s.lures.filter((l) => l.id !== id), packs, lure: s.lure === id ? STARTER_LURE.id : s.lure };
}

/** Equip a lure by id, or null for a bare hook; an unknown id changes nothing. */
export function equipLure(s: TackleSave, id: string | null): TackleSave {
  if (id !== null && !findLure(s, id)) return s;
  return s.lure === id ? s : { ...s, lure: id };
}

/** The equipped lure and how many are left; null when none is equipped or its pack is empty. */
export function equippedLure(s: TackleSave): { design: LureDesign; count: number } | null {
  if (s.lure === null) return null;
  const design = findLure(s, s.lure);
  const n = s.packs[s.lure] ?? 0;
  return design && n > 0 ? { design, count: n } : null;
}

/** The line went (cut, snapped or taken): one lure of the equipped pack is gone. */
export function loseLure(s: TackleSave): { save: TackleSave; lost: LureDesign | null; left: number } {
  const e = equippedLure(s);
  if (!e) return { save: s, lost: null, left: 0 };
  const left = e.count - 1;
  return { save: { ...s, packs: { ...s.packs, [e.design.id]: left } }, lost: e.design, left };
}

/**
 * Give a ready-made lure design (a tier reward or a treasure cache, KG11) with a pack of `count` (1..PACK_MAX).
 * Idempotent by id: a known id adds nothing. A full box, a bad design or a locked Leviathan lure also add nothing
 * (`fresh` false). The new lure is equipped when nothing usable is.
 */
export function grantLure(s: TackleSave, d: LureDesign, count: number): { save: TackleSave; fresh: boolean } {
  const id = typeof d?.id === "string" ? d.id : "";
  if (id === STARTER_LURE.id || findLure(s, id) || !LURE_ID.test(id) || s.lures.length >= LURES_MAX) return { save: s, fresh: false };
  const name = cleanName(d.name);
  const build = parseLureBuild(d.build);
  if (!name || !build || (build.kind === "leviathan" && !s.secret)) return { save: s, fresh: false };
  const design: LureDesign = { id, name, build, quality: clamp01(d.quality), made: when(d.made) };
  const save: TackleSave = { ...s, lures: [...s.lures, design], packs: { ...s.packs, [id]: intIn(count, 1, PACK_MAX, 1) } };
  return { save: equippedLure(s) ? save : { ...save, lure: id }, fresh: true };
}

// ------------------------------------------------------------------------------------------------ rods

const findRod = (s: TackleSave, id: string): RodDesign | undefined => s.rods.find((r) => r.id === id);

/** Craft a rod for the rack. Refuses a bad name and a full rack (RACK_MAX with the starter). */
export function craftRod(s: TackleSave, b: RodBuild, name: string, now: number): { save: TackleSave; id: string } | { error: string } {
  const nm = cleanName(name);
  if (!nm) return { error: `Give your rod a name (1 to ${NAME_MAX} letters).` };
  const build = parseRodBuild(b);
  if (!build) return { error: "Pick a blank for the rod first." };
  if (s.rods.length >= RACK_MAX - 1) return { error: "The rod rack is full. Retire a rod first." };
  const made = Number.isFinite(now) ? now : 0;
  const id = freshId("rod", `${JSON.stringify(build)}|${nm}|${made}`, (x) => x === STARTER_ROD.id || !!findRod(s, x));
  return { save: { ...s, rods: [...s.rods, { id, name: nm, build, made }] }, id };
}

/**
 * Give a ready-made rod (a tier reward or a treasure cache, KG11). Idempotent by id: a known id adds nothing
 * (`fresh` false). Refuses a bad design and a full rack. The rod is not equipped.
 */
export function grantRod(s: TackleSave, d: RodDesign): { save: TackleSave; fresh: boolean } | { error: string } {
  const id = typeof d?.id === "string" ? d.id : "";
  if (id === STARTER_ROD.id || findRod(s, id)) return { save: s, fresh: false };
  const name = cleanName(d.name);
  const build = parseRodBuild(d.build);
  if (!ROD_ID.test(id) || !name || !build) return { error: "That rod could not be added." };
  if (s.rods.length >= RACK_MAX - 1) return { error: "The rod rack is full. Retire a rod first." };
  return { save: { ...s, rods: [...s.rods, { id, name, build, made: when(d.made) }] }, fresh: true };
}

export function renameRod(s: TackleSave, id: string, name: string): TackleSave | { error: string } {
  if (id === STARTER_ROD.id) return { error: "Grandpa's cane pole keeps its name." };
  if (!findRod(s, id)) return { error: "That rod is not on the rack." };
  const nm = cleanName(name);
  if (!nm) return { error: `Names are 1 to ${NAME_MAX} letters.` };
  return { ...s, rods: s.rods.map((r) => (r.id === id ? { ...r, name: nm } : r)) };
}

/** Take a rod off the rack (never the starter); the starter is equipped if it was the equipped one. */
export function retireRod(s: TackleSave, id: string): TackleSave {
  if (id === STARTER_ROD.id || !findRod(s, id)) return s;
  return { ...s, rods: s.rods.filter((r) => r.id !== id), rod: s.rod === id ? STARTER_ROD.id : s.rod };
}

/** Equip a rod by id; an unknown id changes nothing. */
export function equipRod(s: TackleSave, id: string): TackleSave {
  if (id !== STARTER_ROD.id && !findRod(s, id)) return s;
  return s.rod === id ? s : { ...s, rod: id };
}

export function equippedRod(s: TackleSave): RodDesign {
  return findRod(s, s.rod) ?? STARTER_ROD;
}

// ------------------------------------------------------------------------------------------------ clues and fishing

/** Find a clue: `fresh` the first time, `unlocked` when it is the fifth (the Leviathan lure can be forged now). */
export function findClue(s: TackleSave, id: ClueId): { save: TackleSave; fresh: boolean; unlocked: boolean } {
  if (!CLUE_IDS.includes(id) || s.clues.includes(id)) return { save: s, fresh: false, unlocked: false };
  const clues = CLUE_IDS.filter((c) => c === id || s.clues.includes(c));
  const all = clues.length === CLUE_IDS.length;
  return { save: { ...s, clues, secret: s.secret || all }, fresh: true, unlocked: all && !s.secret };
}

/** What the fishing model needs from the save: the lure kind (null: a bare hook), its mods, the rod's mods. */
export function tackleFor(s: TackleSave): FishTackle {
  const e = equippedLure(s);
  return {
    lure: e ? e.design.build.kind : null,
    mods: e ? lureMods(e.design.build, e.design.quality) : { ...NEUTRAL_LURE },
    rod: rodMods(equippedRod(s).build),
  };
}
