// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_view.ts - P-WORLDS.KG1 (ADR-0705): the Knowledge World overlay, opened from the Knowledge
// graph's World button.
//
// The graph the Knowledge panel shows grows as banyan trees around the agent's cabin (kgw_scene). Grove: orbit the
// trees and walk among them (KG15: WASD, arrows or a click on the ground, Shift runs; the porch door leads into the
// cabin), click a leaf to review it (name, kind, trust, connections and its facts, all as escaped text); a leaf that
// hides a treasure shows it between the limbs, and a click collects it into the Chest of Wonders. Cabin: the roof
// cuts away and the user's avatar walks the room (WASD, arrows or a click on the floor); items come out of the chest
// and stand wherever the user sets them. The avatar is the mini Lucid or any lead, crew, sidekick or helper of an
// installed Lucid Agent World (each world's own figure and moves, built through the same WorldDefinition.createFigure
// Visualize uses); the treasures are built-in props (kgw_props) plus the throwables of installed worlds. Options,
// finds and placements persist as one engine-kept preference (kgw_model.SAVE_KEY).

import type { PersonalGraphData } from "./bridge.ts";
import { bridge } from "./bridge.ts";
import { cssZoom } from "./dom.ts";
import { esc } from "./format.ts";
import { icon } from "./icons.ts";
import { kindLabel } from "./graph.ts";
import { getMarketProvider } from "./market_gate.ts";
import type { PerfTier, PerfTierWatcher } from "./perf_tier.ts";
import { popover, showToast } from "./ui.ts";
import { tipValue } from "./tip_text.ts";
import { uiPrefs } from "./ui_prefs.ts";
import { createAnimeFigure } from "./viz_anime.ts";
import { CastBook, castGroupOf, HAIR_STYLES, HAIR_SWATCHES, hairStylesFor, nodeSeed, SKIN_NAMES, SKIN_RAMP, skinTone, worldSeed } from "./viz_cast.ts";
import { loadCastPrefs, PRESENTATIONS, type CastPin } from "./viz_cast_prefs.ts";
import { lookFor } from "./viz_mini_look.ts";
import { castRowHead, chipRow, repaintKeepingFocus, swatchGrid } from "./viz_view.ts";
import type { WorldDefinition } from "./viz_world_api.ts";
import { createWorldHost } from "./viz_world_kit.ts";
import { engineReceipts, loadOptions, loadWorlds, worldUsable, type WorldEntry } from "./viz_worlds.ts";
import {
  avatarRoster, collect, DEFAULT_SAVE, demoGraph, eggsFor, FRAME_IDS, grant, growForest, hang, HUES, inChest, palmForest, parseSave, place, placed, SAVE_KEY,
  type KgwAvatar, type KgwEgg, type KgwForest, type KgwOwned, type KgwPoolItem, type KgwSave,
} from "./kgw_model.ts";
import type { KgwPart, KgwRarity } from "./kgw_parts.ts";
import { isKgwTime } from "./kgw_daylight.ts"; // P-WORLDS.KG17 (ADR-0732)
import { buildProp, KGW_FIND_PROPS, KGW_PROPS } from "./kgw_props.ts";
import { mountKgwScene, type KgwFigure, type KgwItemSource, type KgwOutdoorSpot, type KgwSceneHandle } from "./kgw_scene.ts";
// P-WORLDS.KG3 (ADR-0709): the workshop wing's stations, the Mini Lucid guide, its voice and the world's sounds
import { mountGuide, type KgwGuideHandle } from "./kgw_guide.ts";
import { stationDef, type KgwStationId } from "./kgw_interact.ts";
import { closeSound, playAsk, playBell, playChime, playForge } from "./kgw_sound.ts";
import { createKgwVoice } from "./kgw_voice.ts";
import { createFrames, type KgwFrames } from "./kgw_frames.ts"; // P-WORLDS.KG5 (ADR-0711)
import { createMusic, type KgwMusic } from "./kgw_music.ts"; // P-WORLDS.KG7 (ADR-0713)
import { createFishing, type KgwFishing } from "./kgw_fishing.ts";
import { FISH_PREFS_KEY, MONSTERS, parseCatchLog, parseFishPrefs, recordCatch, type FishCatch } from "./kgw_fishing_model.ts";
// P-WORLDS.KG16 (ADR-0721): the larder, the spit roast and its finds, bow hunting
import type { CookGrade, GameSpecies, LarderItem } from "./kgw_camp_types.ts";
import { addFood, COOK_PREFS_KEY, eatFind, EMPTY_LARDER, fishFood, gameFood, LARDER_KEY, LARDER_MAX, parseCookPrefs, parseLarder, takeFood, type LarderSave } from "./kgw_cook.ts";
import { createCookPanel, type KgwCookPanel } from "./kgw_cook_ui.ts";
import { parseRoast, ROAST_KEY } from "./kgw_roast.ts"; // P-WORLDS.KG18 (ADR-0733): the roast left on the spit
import { createRoastHud, type KgwRoastHud } from "./kgw_roast_hud.ts";
import { createHunt, type KgwHunt } from "./kgw_hunt.ts";
import { HUNT_PREFS_KEY, parseHuntOptions } from "./kgw_hunt_model.ts";
import { createBench, showVisualize, type KgwBench } from "./kgw_bench.ts"; // P-WORLDS.KG8 (ADR-0714)
import { forge } from "./kgw_forge.ts";
import { LOAD_START, nextLoad, type KgwLoadState } from "./kgw_load.ts";
// P-WORLDS.KG4 (ADR-0710): the crafting table turns documents and ideas into new branches through a reviewed draft
import { createCraft, type KgwCraft } from "./kgw_craft.ts";
import { kbToGraphData } from "./kb_graph_data.ts";
// P-WORLDS.KG10 (ADR-0715): lures forged at the workbench, rods crafted at the crafting table, the rod rack, the old notes
import { CLUES, DEFAULT_TACKLE, equippedLure, equippedRod, findClue, parseTackle, SECRET_UNLOCKED_TEXT, STARTER_ROD, TACKLE_KEY, type ClueId, type TackleSave } from "./kgw_tackle.ts";
import { createLureBench, type KgwLureBench } from "./kgw_lure_bench.ts";
import { createRodCraft, type KgwRodCraft } from "./kgw_rod_craft.ts";
import { createRack, type KgwRack } from "./kgw_rack.ts";
// P-WORLDS.KG11 (ADR-0716): grooming while you forge, points and tiers, climbing the trees
import { grantLure, grantRod } from "./kgw_tackle.ts";
import { lureSvg, rodSvg } from "./kgw_tackle_meshes.ts";
import { speciesById } from "./kgw_fishing_model.ts";
import { award, claim, DEFAULT_POINTS, parsePoints, perks, pointsFor, POINTS_KEY, TIERS, type PerkId, type PointsEvent, type PointsSave, type TierDef, type TierId } from "./kgw_points.ts";
import { createTiers, type KgwTiers } from "./kgw_tiers.ts";
import { openGroomOffer, type KgwForged, type KgwGroomOffer } from "./kgw_groom_offer.ts";
import { createGroomHud, type KgwGroomHud } from "./kgw_groom_hud.ts";
import { openGroomReview, type KgwGroomReview } from "./kgw_groom_review.ts";
import { showReveal, type KgwReveal } from "./kgw_reveal.ts";
import { tackleCaches, type ClimbEvent, type ClimbInput } from "./kgw_climb.ts";
import type { KgwGroomProposals, KgwGroomSource, KgwGroomStatusView } from "./bridge.ts";
// P-WORLDS.KG12 (ADR-0717): the harmonica by the campfire
import { claimReward, DEFAULT_HARMONICA, dueRewards, HARMONICA_KEY, parseHarmonica, type HarmonicaSave, type Song } from "./kgw_harmonica.ts";
import { createHarmonica, type KgwHarmonica } from "./kgw_harmonica_ui.ts";
// P-WORLDS.KG14 (ADR-0719): the agents' approval asks, answered without leaving the world
import { createKgwAsks, type KgwAsks, type KgwAsksDeps } from "./kgw_asks.ts";
// P-WORLDS.KG19 (ADR-0734): the Sasquatch (its save; the scene holds it, kgw_sasquatch_world)
import { DEFAULT_SASQUATCH, parseSasquatch, pickLoot, SASQUATCH_KEY, type SasquatchSave, type SqForce, type SqLoot } from "./kgw_sasquatch_model.ts";
import type { SqNotice } from "./kgw_sasquatch_world.ts";
// P-WORLDS.KG20 (ADR-0735): the picture tour
import { createTour, type KgwTour } from "./kgw_tour.ts";
import { TOUR_KEY } from "./kgw_tour_model.ts";

export interface KgwDeps {
  /** The app-wide Performance mode (the Knowledge graph's chip cycles the same one). */
  perf: PerfTierWatcher;
  /** The graph the Knowledge panel shows now (personal, compiled KB or code), and what to call it. */
  graph(): { data: PersonalGraphData | null; source: string };
  /** The Plugins drawer on its premium store ("Get more worlds"). */
  openStore(): void;
  /** P-WORLDS.KG8 (ADR-0714): close the world and show a knowledge graph in the Knowledge panel, flat or in orbit. */
  openGraph(kgId: string, engine: "flat" | "orbit"): void;
  /** P-WORLDS.KG14 (ADR-0719): the agents' approval asks and how to answer them (the world's top-left stack). */
  asks?: Omit<KgwAsksDeps, "stage" | "onArrive" | "now">;
}

const AV_ID = "kgw-avatar";
const RARITY_LABEL: Record<KgwRarity, string> = { common: "Common", uncommon: "Uncommon", rare: "Rare", legendary: "Legendary" };
const WORLD_RARITY: readonly KgwRarity[] = ["uncommon", "rare", "rare"];
const tipAttr = (title: string, desc: string): string => esc(tipValue(title, desc));

let deps: KgwDeps | null = null;
let view: HTMLElement | null = null;
let scene: KgwSceneHandle | null = null;
let opened = false;
let opener: HTMLElement | null = null;
let save: KgwSave = DEFAULT_SAVE;
let worlds: WorldEntry[] = [];
let forest: KgwForest | null = null;
let eggs: KgwEgg[] = [];
let graph: PersonalGraphData | null = null;
let source = "";
let demo = false;
let selected: string | null = null;
let chestOpen = false;
let chestFilter: "all" | "chest" | "cabin" = "all";
type Pop = { node: HTMLElement; close: () => void; reposition: () => void };
let avatarPop: Pop | null = null;
let viewPop: Pop | null = null;
let saveTimer = 0;
let thumbJob = 0;
const keys = new Set<string>();
/** P-WORLDS.KG15: Shift held (the walk keys run). */
let runKey = false;
/** P-WORLDS.KG3: the guide card, the station the avatar stands at, and the guide's voice. */
let guide: KgwGuideHandle | null = null;
let near: KgwStationId | null = null;
const voice = createKgwVoice();
/** P-WORLDS.KG4: the crafting flow (built with the view, it drives the guide and the draft popup). */
let craft: KgwCraft | null = null;
let frames: KgwFrames | null = null; // P-WORLDS.KG5
let framesRaf = 0;
/** P-WORLDS.KG7: the music player (it keeps playing while the world is open) and where the avatar is outside. */
let music: KgwMusic | null = null;
let outside: KgwOutdoorSpot | null = null;
/** P-WORLDS.KG7: fishing off the dock (made per scene: it draws with the scene's line and bobber) and its catch log. */
let fishing: KgwFishing | null = null;
// P-WORLDS.KG16 (ADR-0721): the cook panel by the fire, the hunt HUD, what is kept for the fire, the animals bagged
let cook: KgwCookPanel | null = null;
/** P-WORLDS.KG18 (ADR-0733): the roast left on the spit, its label over the spit and its chip. */
let roastHud: KgwRoastHud | null = null;
let huntHud: KgwHunt | null = null;
let larder: LarderSave = EMPTY_LARDER;
/** Animals bagged per species (first of a species, and the hunter's horn at HORN_AT). */
const HUNT_LOG_KEY = "lucid.kgw.huntlog.v1";
const HORN_AT = 10;
let huntLog: Record<string, number> = {};
const FISH_KEY = "lucid.kgw.fish.v1";
/** P-WORLDS.KG19 (ADR-0734): the Sasquatch's save (sightings, the stash of what it borrowed, friendship). */
let sqSave: SasquatchSave = DEFAULT_SASQUATCH;
/** P-WORLDS.KG8: the workbench (forge, chat-history import) and the world's load level while the machine is busy. */
let bench: KgwBench | null = null;
let load: KgwLoadState = LOAD_START;
let loadTimer = 0;
/** P-WORLDS.KG10 (ADR-0715): the tackle (lure designs and packs, rods, the equipped pair, the old notes found), the lure
 *  workshop at the workbench, the rod maker at the crafting table, the rod rack, and the bell rings that wake a note. */
let tackle: TackleSave = DEFAULT_TACKLE;
let lureBench: KgwLureBench | null = null;
let rodCraft: KgwRodCraft | null = null;
let rack: KgwRack | null = null;
let bellRings: number[] = [];
let fireTimer = 0;
/** The bell rung this many times within BELL_ECHO_MS wakes the bell's note. */
const BELL_ECHO_N = 3;
const BELL_ECHO_MS = 4000;
/** Seconds by the lit fire before its story is told. */
const FIRE_STORY_MS = 12000;
/** The dock's carving shows once this many fish are in the catch log. */
const DOCK_CARVING_CATCHES = 5;
/** P-WORLDS.KG11 (ADR-0716): the points and tiers, the header chip, the groom pill, the item each groom is finishing,
 *  the open groom dialogs, and the climb's held keys. */
let points: PointsSave = DEFAULT_POINTS;
let tiers: KgwTiers | null = null;
let groomHud: KgwGroomHud | null = null;
let groomOffer: KgwGroomOffer | null = null;
let groomReview: KgwGroomReview | null = null;
let reveal: KgwReveal | null = null;
const groomItems = new Map<string, KgwForged>();
const GROOM_KEY = "lucid.kgw.groom.v1";
const GROOM_SEEN_MAX = 20;
/** The groom's remembered source and the jobs whose review was already shown (a reopen does not show them again). */
interface GroomPrefs { source: KgwGroomSource | null; seen: string[] }
function groomPrefs(): GroomPrefs {
  try {
    const v = JSON.parse(uiPrefs.getItem(GROOM_KEY) ?? "null") as Partial<GroomPrefs> | null;
    return { source: v?.source ?? null, seen: Array.isArray(v?.seen) ? v.seen.filter((x): x is string => typeof x === "string").slice(-GROOM_SEEN_MAX) : [] };
  } catch { return { source: null, seen: [] }; }
}
function setGroomPrefs(p: GroomPrefs): void {
  uiPrefs.setItem(GROOM_KEY, JSON.stringify({ source: p.source, seen: p.seen.slice(-GROOM_SEEN_MAX) }));
}
const climbKeys = { up: false, down: false };
/** P-WORLDS.KG12 (ADR-0717): the harmonica panel, its save (best runs, mastered songs, the user's own songs), and a song
 *  reward waiting to be revealed once the panel is closed. */
let harp: KgwHarmonica | null = null;
/** P-WORLDS.KG14 (ADR-0719): the agents' asks in the world's top-left corner (started while the world is open). */
let asks: KgwAsks | null = null;
/** P-WORLDS.KG20 (ADR-0735): the picture tour (the Tour button, the View menu, once by itself for a new user). */
let tour: KgwTour | null = null;
let harpSave: HarmonicaSave = DEFAULT_HARMONICA;
let pendingForged: KgwForged | null = null;
const LOAD_POLL_MS = 5000;
const worldHost = createWorldHost();
const receipts = engineReceipts(bridge, typeof localStorage === "undefined" ? undefined : localStorage);

const $v = <T extends HTMLElement = HTMLElement>(sel: string): T | null => view?.querySelector<T>(sel) ?? null;

export function initKgw(d: KgwDeps): void {
  deps = d;
  d.perf.onChange(() => { if (opened) remount(); });
}

export const kgwIsOpen = (): boolean => opened;

// ------------------------------------------------------------------------------------------------ items

const PROPS = new Map([...KGW_PROPS, ...KGW_FIND_PROPS].map((p) => [p.id, p])); // KG16: the camp's finds too
const usable = (): (WorldEntry & { def: WorldDefinition })[] => worlds.filter(worldUsable);

interface ItemInfo { label: string; blurb: string; rarity: KgwRarity; from: string }

/** What a saved item is: a built-in prop, a throwable of an installed world, or one whose world is gone. */
function itemInfo(item: string): ItemInfo {
  if (item.startsWith("p:")) {
    const p = PROPS.get(item.slice(2));
    return p ? { label: p.label, blurb: p.blurb, rarity: p.rarity, from: "Grove find" } : { label: "Lost treasure", blurb: "This keepsake came from a newer LUCID.", rarity: "common", from: "Unknown" };
  }
  const [, key = "", kind = ""] = item.split(":");
  const w = usable().find((e) => e.key === key);
  const i = w ? w.def.throws.findIndex((t) => t.kind === kind) : -1;
  if (w && i >= 0) return { label: w.def.throws[i]!.label, blurb: w.def.throws[i]!.tip, rarity: WORLD_RARITY[i] ?? "rare", from: `From ${w.label}` };
  return { label: "Sealed keepsake", blurb: "It belongs to an Agent World that is not installed here. Install it again to see it.", rarity: "rare", from: key };
}

/** Builds an item's model: a built-in prop, or an installed world's throwable posed mid flight. */
function itemSource(tier: PerfTier): KgwItemSource {
  return {
    build(item) {
      if (item.startsWith("p:")) return buildProp(worldHost.kit, item.slice(2), { tier });
      const [, key = "", kind = ""] = item.split(":");
      const w = usable().find((e) => e.key === key);
      if (!w || !w.def.throws.some((t) => t.kind === kind)) return buildProp(worldHost.kit, "ornate-egg", { tier }) ?? buildProp(worldHost.kit, KGW_PROPS[0]!.id, { tier });
      try {
        const proj = w.def.createProjectile(kind, false);
        proj.update(0.5, 0);
        const group = new worldHost.THREE.Group();
        group.add(proj.object);
        const part: KgwPart = { group, update() { /* a world's projectile only animates in flight */ }, dispose() { proj.dispose(); } };
        return part;
      } catch {
        return null; // a world module that throws draws nothing here; the chest still lists the item
      }
    },
  };
}

function pools(): { builtin: KgwPoolItem[]; world: KgwPoolItem[] } {
  return {
    builtin: KGW_PROPS.map((p) => ({ id: `p:${p.id}`, rarity: p.rarity })),
    world: usable().flatMap((w) => w.def.throws.map((t, i) => ({ id: `w:${w.key}:${t.kind}`, rarity: WORLD_RARITY[i] ?? "rare" }))),
  };
}

// ------------------------------------------------------------------------------------------------ avatar

function roster(): KgwAvatar[] {
  return avatarRoster(usable().map((w) => ({ key: w.key, label: w.label })));
}

const currentAvatar = (): KgwAvatar => roster().find((a) => a.id === save.avatar) ?? roster()[0]!;

/** True when the current avatar is drawn from the user's cast (a world's human role), so its look is configurable. */
function avatarIsHuman(): boolean {
  const a = currentAvatar();
  const w = a.world ? usable().find((e) => e.key === a.world) : null;
  return !!w && castGroupOf(w.def.castRoles, a.role) === "human";
}

function makeAvatar(tier: PerfTier): KgwFigure | null {
  const a = currentAvatar();
  const detail = tier === "minimal" ? "minimal" : tier === "reduced" ? "reduced" : "full";
  const look = lookFor(save.hue);
  const seed = nodeSeed(AV_ID);
  const lucid = (): KgwFigure => createAnimeFigure({ look, detail, flat: false, seed });
  const w = a.world ? usable().find((e) => e.key === a.world) : null;
  if (!w) return lucid();
  const book = new CastBook();
  book.setPrefs({ fleet: loadCastPrefs(uiPrefs).fleet, pinned: { [AV_ID]: save.look } });
  const appearance = book.appearanceFor(AV_ID, castGroupOf(w.def.castRoles, a.role));
  try {
    return w.def.createFigure({
      role: a.role, parentRole: a.parentRole, look, detail, tier, flat: false, seed: worldSeed(seed), brand: null,
      options: loadOptions(uiPrefs, w.def), ...(appearance ? { appearance } : {}),
    });
  } catch {
    showToast({ tone: "warn", title: `${a.label} could not walk in`, desc: "That world's figure failed to build here, so the mini Lucid is home instead.", timeout: 4200 });
    return lucid();
  }
}

// ------------------------------------------------------------------------------------------------ save

function setSave(next: KgwSave): void {
  if (next === save) return;
  save = next;
  scene?.setSave(sceneSave(next)); // P-WORLDS.KG19: without what the Sasquatch borrowed
  window.clearTimeout(saveTimer);
  saveTimer = window.setTimeout(() => { uiPrefs.setItem(SAVE_KEY, JSON.stringify(save)); }, 250);
  paintCensus();
  if (chestOpen) paintChest();
}

// ------------------------------------------------------------------------------------------------ the Sasquatch (KG19)

/** The save the scene draws: a placed find the Sasquatch borrowed is not in the cabin. It stays placed in the save (so
 *  it is neither lost nor back in the chest) and stands where it was once it is handed back. */
function sceneSave(s: KgwSave): KgwSave {
  let owned: Record<string, KgwOwned> | null = null;
  for (const l of sqSave.stash) {
    const o = l.kind === "find" ? s.owned[l.id] : undefined;
    if (!o?.place || l.kind !== "find") continue;
    owned ??= { ...s.owned };
    owned[l.id] = { ...o, place: null };
  }
  return owned ? { ...s, owned } : s;
}

function setSqSave(next: SasquatchSave): void {
  const moved = next.stash !== sqSave.stash;
  sqSave = next;
  uiPrefs.setItem(SASQUATCH_KEY, JSON.stringify(next));
  if (moved) scene?.setSave(sceneSave(save));
}

function connectSasquatch(): void {
  scene?.sasquatch().connect({ save: sqSave, seed: demo ? 19 : Date.now() >>> 0, onSave: setSqSave, onEvent: sasquatchEvent });
}

/** What it may borrow now: finds standing in the cabin and food in the larder (not what it keeps already). */
function lootNow(): SqLoot[] {
  const kept = new Set(sqSave.stash.map((l) => (l.kind === "find" ? l.id : l.item.id)));
  const out: SqLoot[] = [];
  for (const id of placed(save)) if (!kept.has(id)) out.push({ kind: "find", id });
  for (const item of larder.items) if (!kept.has(item.id)) out.push({ kind: "food", item });
  return out;
}

/** The sample grove's probe of the Sasquatch: its state and diagnostics, where it stands on the stage, the hint line. */
function sasquatchProbe(): Record<string, unknown> | null {
  const p = scene?.sasquatch().probe();
  if (!p || !scene) return null;
  const cr = $v(".kgw-canvas")?.getBoundingClientRect() ?? null;
  let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity, allOn = true;
  for (let i = 0; i < 8; i++) {
    const q = scene.project3([(i & 1 ? p.box.max : p.box.min)[0], (i & 2 ? p.box.max : p.box.min)[1], (i & 4 ? p.box.max : p.box.min)[2]]);
    allOn &&= q.on;
    x0 = Math.min(x0, q.x); y0 = Math.min(y0, q.y); x1 = Math.max(x1, q.x); y1 = Math.max(y1, q.y);
  }
  const area = Math.max(0, x1 - x0) * Math.max(0, y1 - y0);
  const inside = cr ? Math.max(0, Math.min(x1, cr.right) - Math.max(x0, cr.left)) * Math.max(0, Math.min(y1, cr.bottom) - Math.max(y0, cr.top)) : 0;
  return {
    ...p, screen: scene.project3([p.x, 1.4, p.z]), head: scene.project3([p.x, 2.2, p.z]),
    bbox: { x0, y0, x1, y1 }, onScreen: area > 0 && p.visible ? inside / area : 0, allOn,
    hint: $v("[data-kgw-hint]")?.textContent ?? "", larder: larder.items.map((i) => i.id),
  };
}

const lootName = (l: SqLoot): string => (l.kind === "food" ? `the ${l.item.name.toLowerCase()}` : `the ${itemInfo(save.owned[l.id]?.item ?? "").label}`);

/** What it took last (named in the warning's notice). */
let sqTaken: SqLoot[] = [];

function sasquatchEvent(kind: SqNotice, loot: readonly SqLoot[] | null): void {
  const sq = scene?.sasquatch();
  if (!sq) return;
  if (kind === "steal") {
    // one or two things out of the house into its stash (never destroyed: they come back when it is a friend)
    sqTaken = pickLoot(lootNow(), Math.random);
    let l = larder;
    for (const t of sqTaken) if (t.kind === "food") l = takeFood(l, t.item.id).save;
    if (l !== larder) setLarder(l);
    sq.keep(sqTaken);
  } else if (kind === "warn") {
    const what = sqTaken.length ? ` Missing from the house: ${sqTaken.map(lootName).join(" and ")}.` : "";
    showNotice(`Something huge came to your door: muddy prints everywhere and a sign that says LEAVE ME BE.${what}`, 10000);
  } else if (kind === "sit") {
    showNotice("The Sasquatch stepped out of the woods and sat down across the fire. It looks hungry.", 8000);
  } else if (kind === "return") {
    // food back into the larder while there is room (the rest it keeps a little longer); finds stand in the cabin again
    const back = loot ?? [];
    const later: SqLoot[] = [];
    let l = larder;
    for (const t of back) {
      if (t.kind !== "food") continue;
      if (l.items.length >= LARDER_MAX || l.items.some((i) => i.id === t.item.id)) later.push(t);
      else l = { v: 1, items: [...l.items, t.item] };
    }
    if (l !== larder) setLarder(l);
    if (later.length) sq.keep(later);
    const given = back.filter((t) => !later.includes(t));
    if (given.length) showNotice(`The Sasquatch sat down by the fire and gave back what it borrowed: ${given.map(lootName).join(" and ")}.`, 10000);
  }
}

// ------------------------------------------------------------------------------------------------ chrome

function buildView(): HTMLElement {
  const v = document.createElement("div");
  v.id = "kgwView";
  v.className = "viz-view kgw-view";
  v.setAttribute("role", "dialog");
  v.setAttribute("aria-modal", "true");
  v.setAttribute("aria-label", "Knowledge World: your knowledge graph as a grove around your agent's cabin");
  v.hidden = true;
  v.innerHTML = `
    <header class="orbit-head viz-head kgw-head">
      <div class="orbit-title">${icon("grove", 17)}<b>Knowledge World</b><span class="orbit-sub" data-kgw-source></span><span class="viz-demo" data-kgw-demo hidden>DEMO</span></div>
      <div class="viz-census" data-kgw-census aria-live="polite"></div>
      <span class="orbit-headgap"></span>
      <div class="viz-seg" role="group" aria-label="Where">
        <button type="button" data-kgw-mode="grove" data-tip="${tipAttr("Grove", "Walk your knowledge grove (WASD, arrows, or click the ground; Shift runs). Click a glowing leaf to review it; some hide a treasure between the limbs.")}">${icon("grove", 14)}<span>Grove</span></button>
        <button type="button" data-kgw-mode="cabin" data-tip="${tipAttr("Cabin", "Step inside and walk around (WASD, arrows, or click the floor). Set your finds anywhere, or keep them in the Chest of Wonders.")}">${icon("cabin", 14)}<span>Cabin</span></button>
      </div>
      <button type="button" class="btn-mini orbit-btn kgw-av-btn" data-kgw-avatar aria-haspopup="true" data-tip="${tipAttr("Avatar", "Who walks your grove and cabin: the mini Lucid, or any figure from your installed Agent Worlds.")}">${icon("user", 13)}<span data-kgw-avatar-label>Mini Lucid</span></button>
      <button type="button" class="btn-mini orbit-btn" data-kgw-chest aria-haspopup="true" data-tip="${tipAttr("Chest of Wonders", "Everything you found in your grove. Set any of it in the cabin, or keep it here.")}">${icon("chest", 13)}<span>Chest</span><b class="orbit-ghost-n" data-kgw-chest-n hidden></b></button>
      <button type="button" class="btn-mini orbit-btn kgw-tour-btn" data-kgw-tour aria-haspopup="dialog" data-tip="${tipAttr("Tour", "Pictures of what you can do here: the ultimate catches, the avatars, camp life. A dot means new pictures.")}">${icon("play", 13)}<span>Tour</span><i class="kgw-tour-new" data-kgw-tour-new aria-hidden="true" hidden></i></button>
      <button type="button" class="btn-mini orbit-btn" data-kgw-viewmenu aria-haspopup="true">${icon("gauge", 13)}<span>View</span></button>
      <button type="button" class="btn-mini orbit-btn orbit-x" data-kgw-close aria-label="Close Knowledge World" data-tip="${tipAttr("Close (Esc)", "Back to the Knowledge graph.")}">${icon("close", 13)}</button>
    </header>
    <div class="viz-stage kgw-stage" data-kgw-stage>
      <div class="viz-state" data-kgw-loading><span class="viz-spin" aria-hidden="true"></span><p>Growing your grove</p></div>
      <div class="viz-state viz-error" data-kgw-error hidden role="alert"><p data-kgw-error-msg></p><button type="button" class="btn-mini" data-kgw-retry>Try again</button></div>
      <p class="viz-caption kgw-caption" data-kgw-empty hidden></p>
      <div class="kgw-labels" data-kgw-labels hidden></div>
      <div class="kgw-tip" data-kgw-tip hidden role="status"></div>
      <section class="kgw-leaf" data-kgw-leaf hidden aria-label="Leaf"></section>
      <section class="kgw-found" data-kgw-found hidden role="status" aria-live="polite"></section>
      <aside class="kgw-chest" data-kgw-chestpanel hidden aria-label="Chest of Wonders"></aside>
      <p class="kgw-prompt" data-kgw-prompt hidden role="status"></p>
      <p class="kgw-hint" data-kgw-hint></p>
    </div>`;
  v.addEventListener("click", onClick);
  // P-WORLDS.KG20 (ADR-0735): the picture tour over the stage; made first so its key listener comes before the world's
  // and every activity's (while it is open no other listener sees a key)
  tour = createTour({
    stage: v.querySelector<HTMLElement>("[data-kgw-stage]")!, motion: () => !matchMedia("(prefers-reduced-motion: reduce)").matches,
    load: () => uiPrefs.getItem(TOUR_KEY), store: (json) => uiPrefs.setItem(TOUR_KEY, json),
    dot: paintTourDot,
    onOpen: () => { avatarPop?.close(); avatarPop = null; viewPop?.close(); viewPop = null; onBlur(); },
  });
  guide = mountGuide(v.querySelector<HTMLElement>("[data-kgw-stage]")!, {
    name: () => currentAvatar().label, speak: (t) => voice.say(t, save.look.presentation ?? null),
    onClose: () => { voice.stop(); scene?.focusStation(null); paintPrompt(); },
  });
  craft = createCraft({
    guide, stage: v.querySelector<HTMLElement>("[data-kgw-stage]")!, avatarName: () => currentAvatar().label,
    onCommitted: (r) => { void crafted(r); },
    rods: () => { closeGuide(); focusTackle("craft"); rodCraft?.open(); }, // P-WORLDS.KG10
  });
  // P-WORLDS.KG5 (ADR-0711): pictures for the frames, opened or painted, cropped to each frame's own size
  frames = createFrames({
    stage: v.querySelector<HTMLElement>("[data-kgw-stage]")!,
    slots: () => scene?.frameSlots() ?? [],
    screenPoint: (id) => scene?.stationPoint(id) ?? null,
    pictures: (id) => save.frames[id] ?? [],
    setPictures: (id, ids) => { setSave(hang(save, id, ids)); applyFrame(id); },
    interval: () => save.digitalSec,
    setInterval: (sec) => { setSave({ ...save, digitalSec: sec }); applyFrame("digital"); },
    onClose: () => { scene?.focusStation(null); paintPrompt(); },
  });
  const stage = v.querySelector<HTMLElement>("[data-kgw-stage]")!;
  // P-WORLDS.KG7 (ADR-0713): music to play by (ElevenLabs or your own files); it keeps playing after its dialog closes
  music = createMusic({ stage, onClose: () => paintPrompt() });
  // P-WORLDS.KG8 (ADR-0714): the workbench forges finds and brings chat history in while the world stays playable
  bench = createBench({
    guide, stage, avatarName: () => currentAvatar().label,
    chest: () => inChest(save).map((id) => {
      const o = save.owned[id]!, info = itemInfo(o.item);
      return { id, item: o.item, label: info.label, rarity: info.rarity, thumb: scene?.thumbnail(o.item) ?? null };
    }),
    forge: (ids) => {
      const { builtin, world } = pools();
      const all = [...builtin, ...world];
      const r = forge(save, ids, all, (item) => all.find((p) => p.id === item)?.rarity ?? null, Date.now());
      if ("error" in r) return r;
      setSave(r.save);
      paintCensus();
      return { id: r.id, item: r.item, label: itemInfo(r.item).label, rarity: r.rarity };
    },
    onForged: (id) => { playForge(); window.setTimeout(() => { if (opened) showFound(id); }, 900); },
    onIngestDone: (job) => {
      // the wall bell rings and shakes, then the choice of how to see it
      scene?.ringBell();
      playBell();
      if (bench?.probe().step !== "imported") showVisualize(stage, job, (engine) => deps?.openGraph(job.kgId, engine));
    },
    openGraph: (kgId, engine) => deps?.openGraph(kgId, engine),
    lures: () => { closeGuide(); focusTackle("bench"); lureBench?.open(); }, // P-WORLDS.KG10
  });
  // P-WORLDS.KG10 (ADR-0715): the lure workshop, the rod maker and the rod rack share the tackle save
  lureBench = createLureBench({
    stage, tackle: () => tackle, setTackle, now: () => Date.now(),
    onForged: (id) => { playForge(); earn({ kind: "forge-lure", quality: tackle.lures.find((l) => l.id === id)?.quality ?? 0 }, `forge:${id}:${tackle.forged}`); },
    onClue: (id) => clue(id),
    offerGroom, perks: playerPerks, // P-WORLDS.KG11
  });
  rodCraft = createRodCraft({
    stage, tackle: () => tackle, setTackle, now: () => Date.now(),
    onCrafted: (id) => { playForge(); earn({ kind: "craft-rod" }, `rod:${id}`); },
    offerGroom, // P-WORLDS.KG11
  });
  // P-WORLDS.KG11 (ADR-0716): the points chip and tiers, and the groom pill that keeps watching while the user plays
  tiers = createTiers({ stage, header: v.querySelector<HTMLElement>(".kgw-head")!, points: () => points, claim: claimTier, motion: !matchMedia("(prefers-reduced-motion: reduce)").matches });
  groomHud = createGroomHud({
    stage, poll: (jobId) => bridge.kgwGroomStatus(jobId), cancel: (jobId) => bridge.kgwGroomCancel(jobId),
    onEnd: (st) => { void groomEnded(st); },
  });
  rack = createRack({ stage, tackle: () => tackle, setTackle, craft: () => { rack?.close(); focusTackle("craft"); rodCraft?.open(); } });
  // P-WORLDS.KG14 (ADR-0719): an agent's ask arrives with a soft ping and a one-line notice; it never takes focus
  if (deps?.asks) asks = createKgwAsks({
    ...deps.asks, stage,
    onArrive: (n, newest) => { playAsk(); showNotice(n > 1 ? `${n} agents need your approval.` : `${newest.agent} needs your approval.`, 4000); },
  });
  // P-WORLDS.KG12 (ADR-0717): the harmonica by the campfire (the scene part follows the current scene)
  harp = createHarmonica({
    stage, save: () => harpSave, setSave: setHarpSave,
    scene: { harpNote: (n, b) => scene?.harpNote(n, b), faceCam: (m) => scene?.faceCam(m) },
    onMastered: harmonicaMastered, onClose: harmonicaClosed,
    motion: !matchMedia("(prefers-reduced-motion: reduce)").matches,
  });
  // P-WORLDS.KG16 (ADR-0721): the spit roast by the fire and the bow in the woods behind the cabin
  cook = createCookPanel({
    stage, larder: () => larder, setLarder,
    lit: () => !!scene?.fireLit(), light: () => { scene?.fire(true); fireStory(); },
    view: (sv) => scene?.spit(sv),
    onEat: () => { const s = scene?.eat() ?? 0; if (s) scene?.faceCam("face"); return Math.max(1, s); }, // the face close-up while it eats
    onEaten: (food, grade) => { scene?.cookCam(true); return mealEaten(food, grade); },
    onClose: cookClosed,
    prefs: () => parseCookPrefs(uiPrefs.getItem(COOK_PREFS_KEY)), setPrefs: (p) => uiPrefs.setItem(COOK_PREFS_KEY, JSON.stringify(p)),
    roast: () => roastHud?.roast() ?? null, setRoast: (c) => { if (c) roastHud?.put(c); else roastHud?.clear(); }, // P-WORLDS.KG18
  });
  // P-WORLDS.KG18 (ADR-0733): the roast keeps going with the panel closed; a label over the spit, a chip elsewhere
  roastHud = createRoastHud({
    stage, panelOpen: () => !!cook?.isOpen(), busy: () => !!(harp?.isOpen() || fishing?.isOpen() || huntHud?.isOpen()),
    lit: () => !!scene?.fireLit(), sight: () => scene?.roastSight() ?? null, view: (sv) => scene?.spit(sv),
    notice: showNotice, check: checkRoast, store: (s) => uiPrefs.setItem(ROAST_KEY, JSON.stringify(s)),
  });
  huntHud = createHunt({
    stage, style: () => save.style,
    area: () => scene!.huntArea(), hunter: () => scene?.hunter() ?? { x: 0, z: 0, moving: false },
    aim: (x, y) => scene?.huntAim(x, y) ?? null,
    project: (p) => scene?.project3(p) ?? { x: 0, y: 0, on: false },
    view: (hv) => scene?.huntView(hv),
    onBag: bagged, onClose: huntClosed,
    options: () => parseHuntOptions(uiPrefs.getItem(HUNT_PREFS_KEY)), setOptions: (o) => uiPrefs.setItem(HUNT_PREFS_KEY, JSON.stringify(o)),
    ward: (id, x0, y0, z0, x1, y1, z1) => scene?.sasquatch().arrow(id, x0, y0, z0, x1, y1, z1) ?? null, // P-WORLDS.KG19
  });
  return v;
}

/** P-WORLDS.KG20: the Tour button's New dot (named for a screen reader too). */
function paintTourDot(on: boolean): void {
  const dot = $v("[data-kgw-tour-new]"), b = $v("[data-kgw-tour]");
  if (dot) dot.hidden = !on;
  if (b) { if (on) b.setAttribute("aria-label", "Tour, new pictures"); else b.removeAttribute("aria-label"); }
}

/** P-WORLDS.KG20: a new user's tour opens by itself once the world drew (after the engine's kept preferences answered),
 *  never over an ask, a card, a panel or a menu. Not on the sample grove (every real-UI demo opens it in a fresh
 *  profile) unless the URL opts in with kgwTour=1 (demo_p_worlds_kg20 proves the first open that way). */
function tourAuto(): void {
  if (demo && new URLSearchParams(location.search).get("kgwTour") !== "1") return;
  void uiPrefs.ready.then(() => { if (opened) tour?.autoOpen(tourBlocked, () => opened); });
}

function tourBlocked(): boolean {
  return !scene || activityOpen() || !!guide?.isOpen() || !!avatarPop || !!viewPop || chestOpen || selected !== null
    || (asks?.probe().count ?? 0) > 0 || !!scene.climbing() || scene.placing() !== null || $v("[data-kgw-found]")?.hidden === false;
}

// ------------------------------------------------------------------------------------------------ camp (KG16)

function setLarder(s: LarderSave): void {
  larder = s;
  uiPrefs.setItem(LARDER_KEY, JSON.stringify(s));
  const r = roastHud?.roast(); // P-WORLDS.KG18: food that left the basket is no longer on the spit
  if (r && !s.items.some((i) => i.id === r.food.id)) { roastHud?.clear(); scene?.spit(null); }
}

/** A landed fish kept for the fire (not a monster): into the larder, or "full". */
function keepFish(c: FishCatch): "kept" | "full" {
  const f = fishFood(c, save.style, Date.now());
  if (!f) return "full";
  const r = addFood(larder, f, Math.random);
  if (!r.item) return "full";
  setLarder(r.save);
  return "kept";
}

/** An animal bagged: into the larder (or "full"), points (more for the first of a species), and at HORN_AT animals the
 *  hunter's horn in the chest. */
function bagged(a: { species: GameSpecies; name: string; lb: number; rarity: KgwRarity }): "kept" | "full" {
  const first = !huntLog[a.species];
  huntLog = { ...huntLog, [a.species]: (huntLog[a.species] ?? 0) + 1 };
  uiPrefs.setItem(HUNT_LOG_KEY, JSON.stringify({ v: 1, bagged: huntLog }));
  earn({ kind: "hunt", rarity: a.rarity, first }, `hunt:${Date.now()}:${a.species}`);
  if (Object.values(huntLog).reduce((n, k) => n + k, 0) === HORN_AT) {
    const g = grant(save, "hunt:hunters-horn", "p:hunters-horn", Date.now());
    if (g.save !== save) { setSave(g.save); showNotice("Ten animals bagged: the Hunter's Horn is in your Chest of Wonders.", 6000); }
  }
  const r = addFood(larder, gameFood(a.species, a.lb, save.style, Date.now(), a.rarity), Math.random);
  if (!r.item) return "full";
  setLarder(r.save);
  return "kept";
}

function parseHuntLog(raw: string | null): Record<string, number> {
  try {
    const o = raw ? (JSON.parse(raw) as { bagged?: unknown }) : null;
    const b = o && o.bagged && typeof o.bagged === "object" ? (o.bagged as Record<string, unknown>) : {};
    const out: Record<string, number> = {};
    for (const [k, n] of Object.entries(b)) if (/^[a-z]{2,12}$/.test(k) && typeof n === "number" && Number.isInteger(n) && n > 0 && n < 1e6) out[k] = n;
    return out;
  } catch { return {}; }
}

/** A landed fish: into the catch log, its points; P-WORLDS.KG19: a Leviathan-class monster befriends the Sasquatch. */
function fishLanded(c: FishCatch): void {
  const log = parseCatchLog(uiPrefs.getItem(FISH_KEY));
  uiPrefs.setItem(FISH_KEY, JSON.stringify(recordCatch(log, c, Date.now())));
  const f = speciesById(c.species); // P-WORLDS.KG11: points for the catch
  const at = Date.now();
  if (f) earn({ kind: "catch", rarity: f.rarity, monster: f.monster === true, first: !log[c.species] }, `catch:${at}:${c.species}`);
  // P-WORLDS.KG16: an Advanced catch earns a bonus on top (more with a perfect hook set)
  if (f && c.mode === "advanced") earn({ kind: "catch-pro", rarity: f.rarity, perfect: c.perfect === true }, `catch-pro:${at}:${c.species}`);
  if (f?.monster && scene?.sasquatch().befriend(c.species)) {
    showNotice("Something big in the woods watched you land that monster. Light the fire and put food on the spit: you may have company.", 10000);
  }
}

/** The meal is eaten: points for the cooking, then the find inside it (if any) granted into the chest. */
function mealEaten(food: LarderItem, grade: CookGrade): { find: { label: string; rarity: KgwRarity; blurb: string } | null; points: number } {
  let pts = pointsFor({ kind: "cook", grade }).pts;
  earn({ kind: "cook", grade }, `cook:${food.id}`);
  // P-WORLDS.KG19 (ADR-0734): a friend sitting across the fire gets its share, and beams
  if (scene?.sasquatch().share()) {
    earn({ kind: "sasquatch-friend" }, "sasquatch-friend");
    showNotice("You shared the meal with the Sasquatch. Look at that smile!", 8000);
  }
  const owned = new Set(Object.values(save.owned).map((o) => o.item));
  const f = eatFind(food, grade, owned, Math.random);
  if (!f) return { find: null, points: pts };
  const g = grant(save, `meal:${food.id}:${food.at}`, f.item, Date.now());
  setSave(g.save);
  earn({ kind: "find", rarity: f.rarity }, `find:${g.id}`);
  pts += pointsFor({ kind: "find", rarity: f.rarity }).pts;
  const info = itemInfo(f.item);
  return { find: { label: info.label, rarity: info.rarity, blurb: info.blurb }, points: pts };
}

/** Cook at the fire: the camera frames the spit and the panel opens with the basket. */
function openCook(): void {
  if (!scene || outside !== "fire" || !cook) return;
  closeGuide();
  scene.cookCam(true);
  cook.open();
}

function cookClosed(): void {
  if (!roastHud?.roast()) scene?.spit(null); // P-WORLDS.KG18: left roasting, it stays on the spit
  scene?.cookCam(false);
  if (outside === "fire") showFireCard();
}

/** P-WORLDS.KG18 (ADR-0733): check the roast left on the spit (its chip, its label, the spit, or E by the fire): seated
 *  at the fire the cook panel opens at it; elsewhere the avatar walks back to the fire first (out of the cabin, off the
 *  dock or the hunt), then sits and the panel opens (goOutside). */
function checkRoast(): void {
  if (!scene || !roastHud?.roast()) return;
  if (harp?.isOpen()) harp.close();
  if (outside === "fire") { openCook(); return; }
  if (huntHud?.isOpen()) huntHud.close();
  if (scene.mode() === "cabin") setMode("grove"); // out on the porch, then the walk
  scene.walkToSpot("fire");
}

/** The hunting stand: its card offers the hunt. */
function showHuntCard(): void {
  if (!scene || !guide) return;
  const n = larder.items.length;
  const game = save.style === "island" ? "Wild boar, jungle fowl and rabbits" : "Deer, turkeys, rabbits and wild boar";
  guide.show("Hunting stand", [{
    id: "hunt",
    text: `${game} roam the woods behind the cabin. Take the bow and bring something back for the fire. Your basket holds ${n} of ${LARDER_MAX}.`,
    actions: [
      { id: "go", label: "Go hunting", primary: true },
      { id: "stand", label: "Not now" },
    ],
  }], (_stepId, actionId) => {
    if (actionId === "go") { startHunt(); return; }
    closeGuide();
  });
}

function startHunt(): void {
  if (!scene || !huntHud) return;
  closeGuide();
  outside = "hunt";
  scene.hunt(true);
  huntHud.open();
}

function huntClosed(): void {
  scene?.hunt(false);
  if (outside === "hunt") outside = null;
}

// ------------------------------------------------------------------------------------------------ tackle (KG10)

/** Frame a station for a tackle dialog; tickFrames lets the camera go home once no tackle dialog is open (they have no
 *  close callback of their own). */
let tackleFocused = false;
function focusTackle(id: KgwStationId): void {
  scene?.focusStation(id);
  tackleFocused = true;
}

/** Keep the tackle, save it, and show it: the rods in the rack, the equipped rod and lure on the dock. */
function setTackle(t: TackleSave): void {
  tackle = t;
  uiPrefs.setItem(TACKLE_KEY, JSON.stringify(t));
  applyTackle();
}

function applyTackle(): void {
  if (!scene) return;
  scene.setRack([STARTER_ROD, ...tackle.rods].map((r) => r.build));
  scene.setTackle(equippedRod(tackle).build, equippedLure(tackle)?.design.build ?? null);
}

/** An old note was earned: keep it and read it out (the last of the five unlocks the Leviathan lure). */
function clue(id: ClueId): void {
  const r = findClue(tackle, id);
  if (!r.fresh) return;
  setTackle(r.save);
  earn({ kind: "note" }, `note:${id}`); // P-WORLDS.KG11
  if (r.unlocked) earn({ kind: "secret" }, "secret");
  const def = CLUES.find((c) => c.id === id);
  if (!def || !guide) return;
  playChime();
  const found = r.save.clues.length;
  guide.show("An old note", [{
    id: `clue-${id}`,
    text: `${def.title}: ${def.text}`,
    note: r.unlocked ? SECRET_UNLOCKED_TEXT : `${found} of ${CLUES.length} old notes found. The workbench keeps them in the lure box.`,
    actions: [{ id: "ok", label: "Keep it", primary: true }],
  }], () => closeGuide());
}

// ------------------------------------------------------------------------------------------------ points (KG11)

/** Award points once per key: the float near the chip, and the tier-up card when a tier is crossed. */
function earn(e: PointsEvent, key: string): void {
  const r = award(points, e, key, Date.now());
  if (!r.pts) return;
  points = r.save;
  uiPrefs.setItem(POINTS_KEY, JSON.stringify(points));
  tiers?.paint();
  tiers?.toast(r.pts, r.label);
  if (r.tierUp) tierUpPending = r.tierUp; // shown by tickFrames once no dialog or card is in the way
}

/** A tier reached while a dialog was open waits for the world to be clear, so its card never covers a choice. */
let tierUpPending: TierDef | null = null;
function dialogOpen(): boolean {
  return !!(lureBench?.isOpen() || rodCraft?.isOpen() || rack?.isOpen() || groomOffer?.isOpen() || groomReview?.isOpen() || reveal?.isOpen()
    || tiers?.isOpen() || frames?.isOpen() || music?.isOpen() || bench?.probe().forge.open || harp?.isOpen() || cook?.isOpen() || huntHud?.isOpen()
    || tour?.isOpen()); // P-WORLDS.KG20: a tier card waits for the tour to close too
}

/** Claim a reached tier's reward into the tackle and show it like a forged item. */
function claimTier(id: TierId): void {
  const t = TIERS.find((x) => x.id === id);
  if (!t || !t.reward || points.claimed.includes(id)) return;
  const rw = t.reward;
  if (rw.kind === "lure") {
    const g = grantLure(tackle, rw.design, rw.count);
    if (!g.fresh && !tackle.lures.some((l) => l.id === rw.design.id)) {
      showNotice(rw.design.build.kind === "leviathan" ? "Find the five old notes first: then this Leviathan lure is yours to claim." : "Your lure box is full. Discard a lure at the workbench, then claim it.", 8000);
      return;
    }
    setTackle(g.save);
  } else {
    const g = grantRod(tackle, rw.design);
    if ("error" in g) { showNotice(g.error, 6000); return; }
    setTackle(g.save);
  }
  points = claim(points, id);
  uiPrefs.setItem(POINTS_KEY, JSON.stringify(points));
  tiers?.close(); // the tier card or dialog makes way for the reward's own reveal
  tiers?.paint();
  showForged({ kind: rw.kind, id: rw.design.id, name: rw.design.name, svg: rw.kind === "lure" ? lureSvg(rw.design.build) : rodSvg(rw.design.build) });
}

const playerPerks = (): ReadonlySet<PerkId> => perks(points.points);

// ------------------------------------------------------------------------------------------------ grooming (KG11)

/** The reveal card for a forged, claimed or found item (with the fanfare); `after` leads on to the groom review. */
function showForged(item: KgwForged, after?: { label: string; onClick(): void }): void {
  const stage = $v<HTMLElement>("[data-kgw-stage]");
  if (!stage) return;
  reveal?.close();
  reveal = showReveal({ stage, motion: !matchMedia("(prefers-reduced-motion: reduce)").matches }, item, after ? { after } : {});
}

/** A lure or rod was just forged: offer a grooming pass while it cools (the forge dialog closes; true). */
function offerGroom(item: KgwForged): boolean {
  const stage = $v<HTMLElement>("[data-kgw-stage]");
  if (!stage) return false;
  groomOffer?.close();
  groomOffer = openGroomOffer({
    stage,
    kgs: async () => ((await bridge.kbList())?.kgs ?? []).map((k) => ({ id: k.kg_id, name: k.name, readOnly: k.read_only })),
    lastSource: () => groomPrefs().source,
    rememberSource: (s) => setGroomPrefs({ ...groomPrefs(), source: s }),
    depth: () => (playerPerks().has("deep-groom") ? "deep" : "standard"),
    start: (req) => bridge.kgwGroomStart(req),
    revealNow: (it) => showForged(it),
    onStarted: (it, jobId) => { groomItems.set(jobId, it); groomHud?.watch(jobId, it); },
  }, item);
  return true;
}

/** A groom ended: the forged item first (fanfare), then what Lucid found. While the avatar climbs, the reveal waits until
 *  it jumps down (a card over a climb would take the arrow keys away mid-branch). */
let groomPending: KgwGroomStatusView | null = null;
async function groomEnded(v: KgwGroomStatusView): Promise<void> {
  if (scene?.climbing()) {
    groomPending = v;
    showNotice("Lucid finished grooming. Jump down (Esc) to see what it made and found.", 9000);
    return;
  }
  const item = groomItems.get(v.jobId) ?? null;
  groomItems.delete(v.jobId);
  if (v.state !== "done") {
    if (item) showForged(item);
    showNotice(v.state === "cancelled" ? "Grooming stopped. Nothing was changed." : `Grooming could not finish: ${v.error ?? "unknown error"}`, 8000);
    return;
  }
  earn({ kind: "groom-done" }, `groom:${v.jobId}`);
  const p = await bridge.kgwGroomResult(v.jobId);
  if (!opened) return;
  const n = p ? p.links.length + p.facts.length + p.pages.length : 0;
  const after = p && n ? { label: `See what Lucid found (${n})`, onClick: () => { reveal?.close(); openReview(p); } } : undefined;
  if (item) showForged(item, after);
  else if (after) after.onClick();
  if (!n) showNotice("Lucid groomed your knowledge and found nothing new this time.", 7000);
}

function openReview(p: KgwGroomProposals): void {
  const stage = $v<HTMLElement>("[data-kgw-stage]");
  if (!stage) return;
  const gp = groomPrefs();
  if (!gp.seen.includes(p.jobId)) setGroomPrefs({ ...gp, seen: [...gp.seen, p.jobId] });
  groomReview?.close();
  groomReview = openGroomReview({
    stage,
    commit: (accept) => bridge.kgwGroomCommit({ jobId: p.jobId, accept }),
    onDone: (r) => {
      const total = r.links + r.facts + r.pages;
      if (total) earn({ kind: "groom-accepted", count: total }, `groom-acc:${p.jobId}`);
      showNotice(total ? `Added ${total} to ${p.kgName}: ${r.links} connections, ${r.pages} pages, ${r.facts} facts about you.` : "Nothing was added.", 8000);
    },
  }, p);
}

// ------------------------------------------------------------------------------------------------ climbing (KG11)

/** The tackle caches already found (their designs are in the tackle). */
function foundCaches(): Set<string> {
  const have = new Set([...tackle.lures.map((l) => l.id), ...tackle.rods.map((r) => r.id)]);
  const out = new Set<string>();
  if (forest) for (const c of tackleCaches(forest).values()) if (have.has(c.design.id)) out.add(c.leaf);
  return out;
}

function startClimb(tree: number): void {
  if (!scene || !guide || !forest) return;
  if (scene.mode() !== "grove") setMode("grove");
  openLeaf(null);
  hideFound();
  climbKeys.up = climbKeys.down = false;
  scene.setCaches(foundCaches());
  scene.climbSense(playerPerks().has("climb-sense"));
  scene.climbStart(tree);
  outside = null;
  guide.show("Climbing", [{
    id: "climb",
    text: "Hold ↑ to climb. At a fork, ← and → pick the branch that glows. ↓ climbs down. Esc jumps down.",
    note: "Treasures and tackle hide out on the branches.",
    actions: [{ id: "ok", label: "Got it", primary: true }, { id: "down", label: "Jump down" }],
  }], (_s, a) => { closeGuide(); if (a === "down") stopClimb(); });
}

function stopClimb(): void {
  climbKeys.up = climbKeys.down = false;
  scene?.climbStop();
  closeGuide();
  const pending = groomPending;
  groomPending = null;
  if (pending) void groomEnded(pending);
}

function climbInput(i: Partial<ClimbInput>): void {
  scene?.climbInput({ up: climbKeys.up, down: climbKeys.down, left: !!i.left, right: !!i.right });
}

function onClimb(ev: ClimbEvent, at: string | null): void {
  const c = scene?.climbing();
  if (!c || !forest) return;
  if (ev === "top") { const t = forest.trees[c.tree]; if (t) earn({ kind: "crown", tree: t.root }, `crown:${t.root}`); playChime(); return; }
  if (ev !== "leaf" || !at) return;
  const egg = eggs.find((e) => e.leaf === at && !Object.prototype.hasOwnProperty.call(save.owned, e.id));
  if (egg) collectEgg(egg.id);
  const cache = tackleCaches(forest).get(at);
  if (!cache || foundCaches().has(at)) return;
  let svg: string;
  if (cache.kind === "lure") {
    const r = grantLure(tackle, cache.design, cache.count);
    if (!r.fresh) return;
    setTackle(r.save);
    svg = lureSvg(cache.design.build);
  } else {
    const r = grantRod(tackle, cache.design);
    if ("error" in r) { showNotice(`${r.error} Retire a rod at the rack to take this one.`, 8000); return; }
    if (!r.fresh) return;
    setTackle(r.save);
    svg = rodSvg(cache.design.build);
  }
  scene?.setCaches(foundCaches());
  earn({ kind: "cache" }, `cache:${at}`);
  showForged({ kind: cache.kind, id: cache.design.id, name: cache.design.name, svg });
}

/** The bell rung three times quickly wakes its note. */
function bellRung(): void {
  const now = Date.now();
  bellRings = [...bellRings.filter((t) => now - t < BELL_ECHO_MS), now];
  if (bellRings.length >= BELL_ECHO_N) { bellRings = []; window.setTimeout(() => { if (opened) clue("bell-echo"); }, 900); }
}

function paintCensus(): void {
  const c = $v("[data-kgw-census]");
  if (!c) return;
  const found = eggs.filter((e) => Object.prototype.hasOwnProperty.call(save.owned, e.id)).length;
  const leaves = forest?.leaves.size ?? 0;
  c.innerHTML = forest
    ? `<span class="viz-chip">${leaves} ${leaves === 1 ? "leaf" : "leaves"}</span><span class="viz-chip">${forest.trees.length} ${forest.trees.length === 1 ? "tree" : "trees"}</span><span class="viz-chip${found ? " hot" : ""}" data-tip="${tipAttr("Treasures", "Found in this grove, of all it hides. Leaves with many connections and leaves with few are the likely hiding places.")}">${found} of ${eggs.length} treasures</span>`
    : "";
  const n = $v("[data-kgw-chest-n]");
  const k = Object.keys(save.owned).length;
  if (n) { n.hidden = !k; n.textContent = String(k); }
  const lbl = $v("[data-kgw-avatar-label]");
  if (lbl) { lbl.textContent = currentAvatar().label; lbl.title = currentAvatar().label; }
  for (const b of view?.querySelectorAll<HTMLElement>("[data-kgw-mode]") ?? []) {
    const on = b.dataset.kgwMode === (scene?.mode() ?? "grove");
    b.classList.toggle("on", on);
    b.setAttribute("aria-pressed", String(on));
  }
  paintHint();
}

/** P-WORLDS.KG8: a line the hint shows for a while instead of its usual guidance (a chat export on its way). It lives in
 *  the world, not in a toast over the world's own header controls. */
let notice: { text: string; until: number } | null = null;
function showNotice(text: string, ms: number): void {
  notice = { text, until: Date.now() + ms };
  paintHint();
  window.setTimeout(() => { if (notice && Date.now() >= notice.until) { notice = null; paintHint(); } }, ms + 50);
}

function paintHint(): void {
  const h = $v("[data-kgw-hint]");
  if (!h) return;
  const carrying = scene?.placing();
  if (notice && !carrying && Date.now() < notice.until) { h.textContent = notice.text; return; }
  h.textContent = carrying
    ? `Click a floor, table, shelf, mantle, sill or the counter to set ${itemInfo(save.owned[carrying]?.item ?? "").label}. Q and E turn it. Esc puts it back.`
    : scene?.mode() === "cabin"
      ? "WASD, the arrow keys or a click on the floor walks you around (Shift runs); drag with either mouse button to turn the camera, scroll to zoom. The front door leads out to the porch. Click the chest to open it, or an item to move it."
      : "WASD, the arrow keys or a click on the ground walks you anywhere (Shift runs); the camera follows you: drag with either mouse button to turn it, scroll to zoom. Click a glowing leaf to review it; gold twinkles mark leaves that hide a treasure.";
}

// ------------------------------------------------------------------------------------------------ the leaf card

function openLeaf(id: string | null): void {
  selected = id;
  const card = $v("[data-kgw-leaf]");
  if (!card) return;
  if (!id || !forest) { card.hidden = true; card.innerHTML = ""; return; }
  const l = forest.leaves.get(id);
  if (!l) { card.hidden = true; return; }
  const facts = (graph?.facts ?? []).filter((f) => f.entity_id === id).slice(0, 3);
  const egg = eggs.find((e) => e.leaf === id);
  const have = egg && Object.prototype.hasOwnProperty.call(save.owned, egg.id);
  const names = new Map([...forest.leaves.values()].map((x) => [x.id, x.name]));
  const near = (graph?.edges ?? []).filter((e) => e.from === id || e.to === id).slice(0, 4).map((e) => names.get(e.from === id ? e.to : e.from) ?? "");
  const treasure = !egg ? "" : have
    ? `<p class="kgw-leaf-egg done">${icon("check", 12)} You found the ${esc(itemInfo(egg.item).label)} here.</p>`
    : `<div class="kgw-leaf-egg"><p>Something glints between the limbs: ${egg.rarity === "uncommon" ? "an" : "a"} ${esc(RARITY_LABEL[egg.rarity].toLowerCase())} treasure.</p><button type="button" class="btn-mini ok" data-kgw-collect="${esc(egg.id)}">${icon("sparkle", 12)} Collect</button></div>`;
  card.innerHTML = `
    <div class="kgw-leaf-h">
      <i class="kgw-dot" aria-hidden="true"></i>
      <div class="kgw-leaf-id"><b title="${esc(l.name)}">${esc(l.name)}</b><span>${esc(kindLabel(l.kind))}</span></div>
      <button type="button" class="viz-panel-btn" data-kgw-leaf-close aria-label="Close this card" data-tip="${tipAttr("Close (Esc)", "Back to the whole grove.")}">${icon("close", 12)}</button>
    </div>
    <div class="kgw-leaf-meta"><span class="pill ${esc(l.trust)}">${esc(l.trust)}</span><span class="viz-chip">${l.degree} ${l.degree === 1 ? "connection" : "connections"}</span></div>
    ${facts.length ? `<ul class="kgw-facts">${facts.map((f) => `<li title="${esc(f.statement)}">${esc(f.statement)}</li>`).join("")}</ul>` : ""}
    ${near.length ? `<p class="kgw-near">Connected to ${near.map((n) => `<b>${esc(n)}</b>`).join(", ")}${l.degree > near.length ? ` and ${l.degree - near.length} more` : ""}.</p>` : ""}
    ${treasure}
    <div class="kgw-leaf-acts"><button type="button" class="btn-mini" data-kgw-climb="${l.tree}" title="Climb this tree with the arrow keys">${icon("grove", 12)}<span>Climb this tree</span></button></div>`;
  card.hidden = false;
}

// ------------------------------------------------------------------------------------------------ found

function showFound(eggId: string): void {
  const box = $v("[data-kgw-found]");
  const own = save.owned[eggId];
  if (!box || !own) return;
  const info = itemInfo(own.item);
  const thumb = scene?.thumbnail(own.item) ?? null;
  box.innerHTML = `
    ${thumb ? `<img class="kgw-thumb" alt="" src="${esc(thumb)}">` : `<span class="kgw-thumb kgw-thumb-none">${icon("chest", 22)}</span>`}
    <div class="kgw-found-t">
      <span class="kgw-found-k">You found</span>
      <b title="${esc(info.label)}">${esc(info.label)}</b>
      <span class="kgw-rar ${info.rarity}">${RARITY_LABEL[info.rarity]}</span>
      <p>${esc(info.blurb)}</p>
      <div class="kgw-found-acts">
        <button type="button" class="btn-mini ok" data-kgw-place="${esc(eggId)}">${icon("cabin", 12)} Set it in the cabin</button>
        <button type="button" class="btn-mini" data-kgw-found-close>Keep it in the chest</button>
      </div>
    </div>`;
  box.hidden = false;
}

function hideFound(): void {
  const box = $v("[data-kgw-found]");
  if (box) { box.hidden = true; box.innerHTML = ""; }
}

function collectEgg(eggId: string): void {
  const egg = eggs.find((e) => e.id === eggId);
  if (!egg || !scene || Object.prototype.hasOwnProperty.call(save.owned, eggId)) return;
  scene.collectEgg(eggId, () => {
    setSave(collect(save, egg, Date.now()));
    earn({ kind: "treasure", rarity: egg.rarity }, `egg:${eggId}`); // P-WORLDS.KG11
    showFound(eggId);
    if (selected) openLeaf(selected);
  });
}

// ------------------------------------------------------------------------------------------------ stations

/** P-WORLDS.KG5: show a frame's saved pictures in the scene (asset URLs; the scene loads and cycles them). */
function applyFrame(id: string): void {
  if (!scene || !FRAME_IDS.includes(id)) return;
  scene.setFrame(id as KgwStationId, (save.frames[id] ?? []).map((a) => bridge.kgwAssetUrl(a)), save.digitalSec);
}

/** P-WORLDS.KG5: the frames' hover buttons follow the camera while the world is open. */
let tickedAt = 0;
function tickFrames(): void {
  framesRaf = 0;
  if (!opened || !frames) return;
  const now = performance.now(), dt = tickedAt ? Math.min(0.1, (now - tickedAt) / 1000) : 0;
  tickedAt = now;
  frames.tick(scene?.mode() === "cabin" ? "cabin" : "grove");
  if (fishing?.isOpen()) fishing.tick(dt); // P-WORLDS.KG7: the fight runs on the view's clock
  if (cook?.isOpen()) cook.tick(dt); // P-WORLDS.KG16: the roast and the hunt run on the view's clock too
  roastHud?.tick(dt); // P-WORLDS.KG18: a roast left on the spit keeps going (the open panel steps it itself)
  if (huntHud?.isOpen()) huntHud.tick(dt);
  paintLabels(); // P-WORLDS.KG16
  if (groomPending && !scene?.climbing()) { const v = groomPending; groomPending = null; void groomEnded(v); } // KG11: a climb ended another way
  if (tierUpPending && !dialogOpen()) { const t = tierUpPending; tierUpPending = null; tiers?.tierUp(t); } // KG11: the tier card, when clear
  if (pendingForged && !dialogOpen()) { const f = pendingForged; pendingForged = null; showForged(f); } // KG12: a song reward, after the panel
  if (tackleFocused && !lureBench?.isOpen() && !rodCraft?.isOpen() && !rack?.isOpen()) { // P-WORLDS.KG10: a tackle dialog closed
    tackleFocused = false;
    if (!guide?.isOpen()) scene?.focusStation(null);
    paintPrompt();
  }
  framesRaf = window.requestAnimationFrame(tickFrames);
}

/** The prompt over the stage while the avatar stands at a station: the key and what it does. */
function paintPrompt(): void {
  const p = $v("[data-kgw-prompt]");
  if (!p) return;
  const def = near && scene?.mode() === "cabin" && !scene.placing() && !guide?.isOpen() && !dialogOpen() ? stationDef(near) : null; // KG10, KG11
  p.hidden = !def;
  p.innerHTML = def ? `<kbd>E</kbd><span>${esc(def.verb)}</span>` : "";
}

/** Use a station: a click walks the avatar there first; E is pressed standing at it. */
function useStation(id: KgwStationId, walk: boolean): void {
  if (!scene || scene.mode() !== "cabin") return;
  if (walk) scene.walkTo(id);
  openLeaf(null);
  hideFound();
  if (id === "bell") { scene.ringBell(); playBell(); bellRung(); return; } // KG10: three quick rings wake a note
  if (id === "rack" && rack) { if (chestOpen) openChest(false); closeGuide(); focusTackle(id); rack.open(); paintPrompt(); return; } // P-WORLDS.KG10
  if (id === "craft" && craft) { if (chestOpen) openChest(false); scene.focusStation(id); craft.open(); paintPrompt(); return; } // P-WORLDS.KG4
  if ((id.startsWith("frame-") || id === "digital") && frames) { if (chestOpen) openChest(false); closeGuide(); scene.focusStation(id); frames.open(id); paintPrompt(); return; } // P-WORLDS.KG5
  if (id === "bench" && bench) { if (chestOpen) openChest(false); scene.focusStation(id); bench.open(); paintPrompt(); } // P-WORLDS.KG8
}

/** P-WORLDS.KG7 (ADR-0713): the fire pit or the dock was clicked: the avatar goes there; the fire pit's card offers to
 *  light it, music and standing up; the dock fishes. */
function goOutside(spot: KgwOutdoorSpot): void {
  if (!scene || !guide) return;
  openLeaf(null);
  hideFound();
  closeGuide();
  // P-WORLDS.KG16: at the hunting stand the avatar stays on its feet (it roams the woods with the bow)
  if (spot === "hunt") { if (!huntHud?.isOpen()) showHuntCard(); return; }
  const at = scene.spot(spot);
  scene.goOut({ ...at, act: spot === "fire" ? "meditate" : "supervise" });
  outside = spot;
  if (spot === "fire") { if (roastHud?.roast()) openCook(); else showFireCard(); fireStory(); return; } // KG18: back at the roast
  // the dock: the rod comes out and the fishing panel opens
  const stage = $v<HTMLElement>("[data-kgw-stage]");
  if (!stage) return;
  fishing ??= createFishing({
    stage, style: () => save.style, gfx: scene.fishGfx(),
    log: () => parseCatchLog(uiPrefs.getItem(FISH_KEY)),
    onCatch: fishLanded,
    // P-WORLDS.KG16 (ADR-0721): Easy or Advanced, the technique and the drag; a landed fish kept for the fire
    prefs: () => parseFishPrefs(uiPrefs.getItem(FISH_PREFS_KEY)),
    setPrefs: (p) => uiPrefs.setItem(FISH_PREFS_KEY, JSON.stringify(p)),
    onKeep: keepFish,
    perks: playerPerks, // P-WORLDS.KG11: bite-sense
    onClose: () => { scene?.setRod(false); comeInside(); },
    // P-WORLDS.KG10: the tackle on the line and the notes found on the dock (the carving shows after a few catches)
    tackle: () => tackle, setTackle, night: () => !scene?.timeOfDay().day, // P-WORLDS.KG17: night unless Day mode shows the day
    onClue: (id) => {
      if (id === "dock-carving" && Object.values(parseCatchLog(uiPrefs.getItem(FISH_KEY))).reduce((n, e) => n + e.count, 0) < DOCK_CARVING_CATCHES) return;
      clue(id);
    },
  });
  applyTackle();
  scene.setRod(true);
  fishing.open();
}

/** P-WORLDS.KG10: sitting by the lit fire for a while, the old angler's story comes back (one of the five notes). */
function fireStory(): void {
  window.clearTimeout(fireTimer);
  fireTimer = 0;
  if (outside !== "fire" || !scene?.fireLit()) return;
  fireTimer = window.setTimeout(() => { fireTimer = 0; if (opened && outside === "fire" && scene?.fireLit()) clue("fire-story"); }, FIRE_STORY_MS);
}

function showFireCard(): void {
  if (!scene || !guide) return;
  const lit = scene.fireLit(), food = larder.items.length; // P-WORLDS.KG16: what waits in the basket for the spit
  const roasting = roastHud?.roast() ?? null; // P-WORLDS.KG18: a roast left on the spit
  guide.show("Fire pit", [{
    id: "fire",
    text: (lit ? "The fire crackles. Stay as long as you like." : "A quiet spot by the fire pit. Shall we light it?")
      + (roasting ? ` The ${roasting.food.name.toLowerCase()} is roasting on the spit.`
        : food ? ` There ${food === 1 ? "is 1 thing" : `are ${food} things`} in your basket to roast on the spit.` : ""),
    actions: [
      { id: lit ? "out" : "light", label: lit ? "Put it out" : "Light the fire", primary: !lit },
      roasting ? { id: "cook", label: "Check the roast", primary: lit } : { id: "cook", label: "Cook", primary: lit && food > 0 }, // P-WORLDS.KG16, KG18
      { id: "harp", label: "Play harmonica" }, // P-WORLDS.KG12
      { id: "music", label: "Music" },
      { id: "stand", label: "Stand up" },
    ],
  }], (_stepId, actionId) => {
    if (actionId === "light" || actionId === "out") { scene?.fire(actionId === "light"); fireStory(); showFireCard(); return; }
    if (actionId === "harp") { openHarmonica(); return; }
    if (actionId === "cook") { openCook(); return; }
    if (actionId === "music") { music?.open(); return; }
    comeInside();
  });
}

/** P-WORLDS.KG12 (ADR-0717): the avatar takes out its harmonica, the camera comes in close to its face, the panel opens. */
function openHarmonica(): void {
  if (!scene || outside !== "fire" || !harp) return;
  closeGuide();
  music?.stop();
  scene.harmonica(true);
  scene.faceCam("face");
  harp.open();
}

/** The harmonica panel closed: the harmonica goes away and the camera returns to the fire seat. */
function harmonicaClosed(): void {
  scene?.harpNote(null);
  scene?.harmonica(false);
  scene?.faceCam("fire");
  if (outside === "fire") showFireCard();
}

/** A song played at 90% or better: points, and a song reward when a milestone of mastered songs is reached. */
function harmonicaMastered(song: Song, acc: number, first: boolean): void {
  earn({ kind: "harmonica", acc, first }, `harp:${song.id}:${Date.now()}`);
  for (const rw of dueRewards(harpSave)) {
    let svg: string;
    if (rw.kind === "lure") {
      const g = grantLure(tackle, rw.design, rw.count);
      if (!g.fresh && !tackle.lures.some((l) => l.id === rw.design.id)) { showNotice("Your lure box is full. Discard a lure at the workbench to receive your song reward.", 8000); continue; }
      setTackle(g.save);
      svg = lureSvg(rw.design.build);
    } else {
      const g = grantRod(tackle, rw.design);
      if ("error" in g) { showNotice(`${g.error} Retire a rod at the rack to receive your song reward.`, 8000); continue; }
      setTackle(g.save);
      svg = rodSvg(rw.design.build);
    }
    setHarpSave(claimReward(harpSave, rw.design.id));
    pendingForged = { kind: rw.kind, id: rw.design.id, name: rw.design.name, svg };
  }
}

function setHarpSave(s: HarmonicaSave): void {
  harpSave = s;
  uiPrefs.setItem(HARMONICA_KEY, JSON.stringify(s));
}

/** Up from the fire pit or the dock: the avatar stands where it is (KG15: no longer back to the porch). */
function comeInside(): void {
  if (!outside) return;
  const was = outside;
  outside = null;
  if (harp?.isOpen()) harp.close(); // P-WORLDS.KG12
  if (cook?.isOpen()) cook.close(); // P-WORLDS.KG16
  if (huntHud?.isOpen()) huntHud.close();
  closeGuide();
  if (was !== "hunt") scene?.goOut(null);
}

/** P-WORLDS.KG15: the avatar walks off from what it was doing: down from a tree, up from the fire, the rod put away. */
function standUp(): void {
  if (scene?.climbing()) { stopClimb(); return; }
  if (outside === "fish") { fishing?.close(); scene?.setRod(false); }
  comeInside();
}

/** P-WORLDS.KG15: the avatar walked through the front door by itself: the mode's chrome follows. */
function modeChanged(mode: "grove" | "cabin"): void {
  if (mode === "cabin" && huntHud?.isOpen()) huntHud.close(); // P-WORLDS.KG16: the bow stays outside
  openLeaf(null);
  hideFound();
  closeGuide(); // P-WORLDS.KG3: the guide belongs to the cabin's stations
  if (chestOpen) scene?.setChestOpen(mode === "cabin");
  paintCensus();
}

/** P-WORLDS.KG4 (ADR-0710): a crafting commit landed. The world now shows the graph the ideas joined (the header names
 *  it), the new pages grow in with a burst while the camera flies to them, and the crafter earns a find for the chest. */
async function crafted(r: { kgId: string; kgName: string; pageIds: string[]; links: number; quarantined: string[] }): Promise<void> {
  const g = await bridge.kbGraph(r.kgId).catch(() => null);
  if (!opened) return;
  if (g) {
    graph = kbToGraphData(g);
    source = r.kgName;
    const src = $v("[data-kgw-source]");
    if (src) src.textContent = source;
  }
  grow();
  if (forest) scene?.setWorld(forest, eggs);
  scene?.celebrate(r.pageIds);
  // the reward: a find the crafter does not own yet, the rarer the more ideas were added
  const have = new Set(Object.values(save.owned).map((o) => o.item));
  const want: KgwRarity[] = r.pageIds.length >= 8 ? ["legendary", "rare"] : r.pageIds.length >= 3 ? ["rare", "uncommon"] : ["uncommon", "rare"];
  const pool = KGW_PROPS.filter((p) => want.includes(p.rarity) && !have.has(`p:${p.id}`));
  const pick = (pool.length ? pool : KGW_PROPS)[[...r.pageIds.join("|")].reduce((h, ch) => (h * 31 + ch.charCodeAt(0)) >>> 0, 7) % (pool.length || KGW_PROPS.length)];
  if (pick) {
    const g = grant(save, `craft:${r.kgId}:${r.pageIds.join(",")}`, `p:${pick.id}`, Date.now());
    setSave(g.save);
    playChime();
    window.setTimeout(() => { if (opened) showFound(g.id); }, 2600); // after the camera has reached the new branches
  }
  paintCensus();
}

/** Close the guide card (its onClose stops the voice, eases the camera back and repaints the prompt). */
function closeGuide(): void {
  if (guide?.isOpen()) guide.close();
}

// ------------------------------------------------------------------------------------------------ the chest

function openChest(open: boolean): void {
  chestOpen = open;
  const p = $v("[data-kgw-chestpanel]");
  if (!p) return;
  p.hidden = !open;
  scene?.setChestOpen(open && scene.mode() === "cabin");
  $v("[data-kgw-chest]")?.setAttribute("aria-expanded", String(open));
  if (open) paintChest(); else { p.innerHTML = ""; window.cancelAnimationFrame(thumbJob); }
}

function paintChest(): void {
  const p = $v("[data-kgw-chestpanel]");
  if (!p) return;
  const ids = Object.keys(save.owned).sort((a, b) => save.owned[b]!.at - save.owned[a]!.at);
  const rows = ids.filter((id) => chestFilter === "all" || (chestFilter === "chest" ? !save.owned[id]!.place : !!save.owned[id]!.place));
  const left = eggs.filter((e) => !Object.prototype.hasOwnProperty.call(save.owned, e.id)).length;
  const card = (id: string): string => {
    const o = save.owned[id]!;
    const info = itemInfo(o.item);
    return `<div class="kgw-card" data-kgw-card="${esc(id)}">
      <span class="kgw-thumb" data-kgw-thumb="${esc(o.item)}">${icon("chest", 18)}</span>
      <div class="kgw-card-t"><b title="${esc(info.label)}">${esc(info.label)}</b><span class="kgw-card-s"><span class="kgw-rar ${info.rarity}">${RARITY_LABEL[info.rarity]}</span><span title="${esc(info.from)}">${esc(info.from)}</span></span></div>
      ${o.place
        ? `<span class="kgw-card-acts"><button type="button" class="btn-mini" data-kgw-place="${esc(id)}" data-tip="${tipAttr("Move", "Pick it up and set it somewhere else in the cabin.")}">Move</button><button type="button" class="btn-mini" data-kgw-stow="${esc(id)}" data-tip="${tipAttr("Put away", "Back into the Chest of Wonders.")}">Put away</button></span>`
        : `<span class="kgw-card-acts"><button type="button" class="btn-mini ok" data-kgw-place="${esc(id)}" data-tip="${tipAttr("Set in the cabin", "Carry it into the cabin and click where it goes.")}">Set in cabin</button></span>`}
    </div>`;
  };
  p.innerHTML = `
    <div class="kgw-chest-h"><b>${icon("chest", 15)} Chest of Wonders</b><button type="button" class="viz-panel-btn" data-kgw-chest-close aria-label="Close the chest" data-tip="${tipAttr("Close (Esc)", "Your finds stay where they are.")}">${icon("close", 12)}</button></div>
    <p class="kgw-chest-sum">${ids.length ? `${ids.length} ${ids.length === 1 ? "treasure" : "treasures"} found, ${inChest(save).length} in the chest.` : "Nothing yet."} ${left ? `${left} still hide in this grove: leaves with many connections, and leaves with few.` : forest && eggs.length ? "You found everything this grove hides. It grows more as your graph grows." : ""}</p>
    ${chipRow("Show", "kgw-filter", `data-kgw-filter`, [{ value: "all", label: "All" }, { value: "chest", label: "In the chest" }, { value: "cabin", label: "In the cabin" }], chestFilter, "viz-seg")}
    <div class="kgw-grid">${rows.map(card).join("") || `<p class="kgw-chest-empty">${chestFilter === "cabin" ? "Nothing set in the cabin yet." : "Review the glowing leaves of your grove to find treasures."}</p>`}</div>`;
  // thumbnails a few per frame, so a full chest opens at once and fills in
  window.cancelAnimationFrame(thumbJob);
  const pending = [...p.querySelectorAll<HTMLElement>("[data-kgw-thumb]")];
  const step = (): void => {
    for (let i = 0; i < 6 && pending.length; i++) {
      const slot = pending.shift()!;
      const url = scene?.thumbnail(slot.dataset.kgwThumb!) ?? null;
      if (url) { const img = document.createElement("img"); img.alt = ""; img.src = url; slot.replaceChildren(img); }
    }
    if (pending.length) thumbJob = window.requestAnimationFrame(step);
  };
  thumbJob = window.requestAnimationFrame(step);
}

function beginPlace(id: string): void {
  const own = save.owned[id];
  if (!own || !scene) return;
  hideFound();
  openLeaf(null);
  openChest(false);
  scene.beginPlace(id, own.item);
  paintCensus();
}

// ------------------------------------------------------------------------------------------------ menus

function openAvatarMenu(anchor: HTMLElement): void {
  if (avatarPop) { avatarPop.close(); avatarPop = null; return; }
  const p = popover(anchor, `<div class="viz-vmenu kgw-avmenu" data-kgw-avroot></div>`, () => { avatarPop = null; });
  avatarPop = p;
  paintAvatarMenu();
  p.node.addEventListener("click", (e) => {
    const t = e.target as HTMLElement;
    const pick = t.closest<HTMLElement>("[data-kgw-av]");
    if (pick) { setAvatar(pick.dataset.kgwAv!); return; }
    const lk = t.closest<HTMLElement>("[data-kgw-look]");
    if (lk) { setLook(lk.dataset.kgwLook!, lk.dataset.value!); return; }
    if (t.closest("[data-kgw-store]")) { closeKgw(); deps?.openStore(); }
  });
  p.reposition();
}

function paintAvatarMenu(): void {
  const root = avatarPop?.node.querySelector<HTMLElement>("[data-kgw-avroot]");
  if (!root) return;
  const list = roster();
  const cur = currentAvatar().id;
  const row = (a: KgwAvatar): string => `<button type="button" class="kgw-av-row${a.id === cur ? " on" : ""}" data-kgw-av="${esc(a.id)}" data-k="av:${esc(a.id)}" aria-pressed="${a.id === cur}"><span title="${esc(a.label)}">${esc(a.label)}</span>${a.id === cur ? icon("check", 12) : ""}</button>`;
  const groups = new Map<string, KgwAvatar[]>();
  for (const a of list) { const k = a.world ?? ""; groups.set(k, [...(groups.get(k) ?? []), a]); }
  const worldLabel = (k: string): string => usable().find((w) => w.key === k)?.label ?? k;
  const look = avatarIsHuman() ? lookHtml() : `<p class="viz-cast-note">${cur === "lucid" ? "The mini Lucid keeps its own look." : "This figure is a creature of its world, so it keeps the world's own look."}</p>`;
  repaintKeepingFocus(root, `
    <div class="viz-vmenu-h">Walk as</div>
    <div class="kgw-av-list">${(groups.get("") ?? []).map(row).join("")}
      ${[...groups.entries()].filter(([k]) => k).map(([k, as]) => `<div class="kgw-av-group" title="${esc(worldLabel(k))}">${esc(worldLabel(k))}</div>${as.map(row).join("")}`).join("")}
    </div>
    ${usable().length ? "" : `<p class="viz-cast-note">Install Lucid Agent Worlds to walk as their leads, crews, sidekicks and helpers, and to find their treasures in your grove.</p>`}
    <button type="button" class="btn-mini orbit-btn" data-kgw-store>${icon("plugins", 12)} Get more worlds</button>
    <div class="viz-vmenu-h">Look</div>
    ${look}`);
}

function lookHtml(): string {
  const pin: CastPin = save.look;
  const skin = pin.skin ?? null;
  const pres = pin.presentation ?? null;
  const hairs = pres ? hairStylesFor(pres) : HAIR_STYLES.map((h) => h.id);
  const skinItems = SKIN_RAMP.map((_, i) => ({ value: String(i), label: SKIN_NAMES[i]!, color: skinTone(i, pin.undertone ?? "neutral") }));
  return `<div class="viz-cast kgw-look">
    ${castRowHead("Presentation", PRESENTATIONS.find((p) => p.id === pres)?.label ?? "Balanced")}
    ${chipRow("Presentation", "kgw-pres", `data-kgw-look="presentation"`, PRESENTATIONS.map((p) => ({ value: p.id, label: p.label })), pres, "viz-seg")}
    ${castRowHead("Skin", skin === null ? "Balanced" : SKIN_NAMES[skin]!)}
    ${swatchGrid("Skin shade", "kgw-skin", `data-kgw-look="skin"`, skinItems, skin === null ? null : String(skin), 10)}
    ${castRowHead("Hair color", HAIR_SWATCHES.find((s) => s.value === pin.hairColor)?.label ?? "Balanced")}
    ${swatchGrid("Hair color", "kgw-hc", `data-kgw-look="hairColor"`, HAIR_SWATCHES.map((s) => ({ value: s.value, label: s.label, color: s.value })), pin.hairColor ?? null, 8)}
    ${castRowHead("Hair style", HAIR_STYLES.find((h) => h.id === pin.hair)?.label ?? "Balanced")}
    ${chipRow("Hair style", "kgw-hair", `data-kgw-look="hair"`, HAIR_STYLES.filter((h) => hairs.includes(h.id)).map((h) => ({ value: h.id, label: h.label })), pin.hair ?? null, "viz-chips")}
    <div class="viz-vmenu-row"><button type="button" class="btn-mini orbit-btn" data-kgw-look="reset" data-value="" data-k="kgw-look-reset"${Object.keys(pin).length ? "" : " disabled"}>Reset to balanced</button></div>
  </div>`;
}

function setAvatar(id: string): void {
  if (id === save.avatar) return;
  setSave({ ...save, avatar: id });
  scene?.setAvatar(makeAvatar(tierNow()));
  paintAvatarMenu();
}

function setLook(field: string, value: string): void {
  const pin: { -readonly [K in keyof CastPin]: CastPin[K] } = { ...save.look };
  if (field === "reset") { setSave({ ...save, look: {} }); }
  else {
    if (field === "presentation" && (value === "feminine" || value === "masculine" || value === "neutral")) pin.presentation = value;
    if (field === "skin" && /^\d$/.test(value)) pin.skin = Number(value);
    if (field === "hairColor" && /^#[0-9a-f]{6}$/i.test(value)) pin.hairColor = value.toLowerCase();
    if (field === "hair" && HAIR_STYLES.some((h) => h.id === value)) pin.hair = value as CastPin["hair"];
    setSave({ ...save, look: pin });
  }
  scene?.setAvatar(makeAvatar(tierNow()));
  paintAvatarMenu();
}

function openViewMenu(anchor: HTMLElement): void {
  if (viewPop) { viewPop.close(); viewPop = null; return; }
  const p = popover(anchor, `<div class="viz-vmenu kgw-vmenu" data-kgw-vroot></div>`, () => { viewPop = null; });
  viewPop = p;
  paintViewMenu();
  p.node.addEventListener("click", (e) => {
    // P-WORLDS.KG20 (ADR-0735): the tour (the menu closes as it opens; focus comes back to View after it)
    if ((e.target as HTMLElement).closest("[data-kgw-tour-open]")) { anchor.focus({ preventScroll: true }); tour?.open(); return; }
    const b = (e.target as HTMLElement).closest<HTMLElement>("[data-kgw-opt]");
    if (!b || b.tagName === "INPUT") return;
    const k = b.dataset.kgwOpt!, v = b.dataset.value!;
    if (k === "hue") setSave({ ...save, hue: v });
    if (k === "style" && (v === "florida" || v === "ozarks" || v === "island") && v !== save.style) {
      // P-WORLDS.KG6 (ADR-0712): the island has its own ground, sea and palms, so a change to or from it rebuilds the world
      const rebuild = v === "island" || save.style === "island";
      setSave({ ...save, style: v });
      if (rebuild) { grow(); remount(); }
    }
    if (k === "flow" && (v === "gentle" || v === "lively" || v === "still")) setSave({ ...save, flow: v });
    if (k === "time" && isKgwTime(v)) setSave({ ...save, time: v }); // P-WORLDS.KG17 (ADR-0732): live, no remount
    paintViewMenu();
  });
  p.node.addEventListener("input", (e) => {
    const t = e.target as HTMLInputElement;
    if (t.matches("input[type=color][data-kgw-opt=hue]") && /^#[0-9a-f]{6}$/i.test(t.value)) setSave({ ...save, hue: t.value.toLowerCase() });
  });
  p.node.addEventListener("change", (e) => {
    const t = e.target as HTMLInputElement;
    if (t.type !== "checkbox") return;
    const k = t.dataset.kgwOpt;
    if (k === "byKind" || k === "fireflies" || k === "gators" || k === "hints" || k === "labels") setSave({ ...save, [k]: t.checked });
  });
  p.reposition();
}

function paintViewMenu(): void {
  const root = viewPop?.node.querySelector<HTMLElement>("[data-kgw-vroot]");
  if (!root) return;
  const hue = HUES.find((h) => h.value === save.hue);
  const check = (k: keyof KgwSave, label: string, tip: string): string =>
    `<label class="viz-wopt" data-tip="${tipAttr(label, tip)}"><span>${esc(label)}</span><input type="checkbox" data-kgw-opt="${k}" data-k="opt-${k}"${save[k] ? " checked" : ""}></label>`;
  repaintKeepingFocus(root, `
    <div class="viz-vmenu-h">Leaf glow</div>
    <div class="viz-wopt-sw">
      ${castRowHead("Color", hue?.label ?? "Custom", `<input type="color" class="kgw-hue-in" data-kgw-opt="hue" data-k="opt-hue-in" value="${esc(save.hue)}" aria-label="Custom leaf color" data-tip="${tipAttr("Custom color", "Any color for the leaves and veins.")}">`)}
      ${swatchGrid("Leaf glow", "kgw-hue", `data-kgw-opt="hue"`, HUES.map((h) => ({ value: h.value, label: h.label, color: h.value })), hue?.value ?? null, HUES.length)}
    </div>
    ${check("byKind", "Tint leaves by kind", "Each kind of knowledge (decisions, tools, people...) glows a slightly different shade of your color.")}
    ${check("labels", "Show labels", "Name the leaves in view, each tree's topic larger. Click a name to open its leaf.")}
    <div class="viz-vmenu-h">Veins</div>
    ${chipRow("Vein flow", "kgw-flow", `data-kgw-opt="flow"`, [{ value: "gentle", label: "Gentle" }, { value: "lively", label: "Lively" }, { value: "still", label: "Still" }], save.flow, "viz-seg")}
    <div class="viz-vmenu-h">Cabin</div>
    ${chipRow("Cabin", "kgw-style", `data-kgw-opt="style"`, [{ value: "florida", label: "Florida cracker" }, { value: "ozarks", label: "Ozarks log" }, { value: "island", label: "Island beach house" }], save.style, "viz-seg")}
    <div class="viz-vmenu-h">Time of day</div>
    ${chipRow("Time of day", "kgw-time", `data-kgw-opt="time"`, [{ value: "night", label: "Night" }, { value: "day", label: "Day" }, { value: "auto", label: "Auto" }], save.time, "viz-seg")}
    <div class="viz-vmenu-h">Night</div>
    ${check("fireflies", "Fireflies", "Lightning bugs over the shore, mirrored in the lake, after dark.")}
    ${save.style === "island" ? "" : check("gators", "Alligators", "A few gators wading the lake, and one sunning on the far bank.")}
    ${check("hints", "Treasure twinkles", "A faint gold twinkle over leaves that still hide something.")}
    <div class="viz-vmenu-h">Tour</div>
    <div class="viz-vmenu-row"><button type="button" class="btn-mini orbit-btn kgw-vmenu-tour" data-kgw-tour-open data-k="kgw-tour-open" data-tip="${tipAttr("Tour", "Pictures of what you can do here, newest first when there are new ones.")}">${icon("play", 12)}<span>Take the picture tour</span></button></div>`);
}

// ------------------------------------------------------------------------------------------------ events

function onClick(e: MouseEvent): void {
  const t = e.target as HTMLElement;
  const q = <T extends HTMLElement = HTMLElement>(sel: string): T | null => t.closest<T>(sel);
  // P-WORLDS.KG20 (ADR-0735): the Tour button opens the tour or closes it; another header control closes it, then acts
  if (tour?.isOpen() && !q(".kgw-tour")) { tour.close(); if (q("[data-kgw-tour]")) return; }
  else if (q("[data-kgw-tour]")) { tour?.open(); return; }
  if (q("[data-kgw-close]")) { closeKgw(); return; }
  const m = q("[data-kgw-mode]");
  if (m) { setMode(m.dataset.kgwMode === "cabin" ? "cabin" : "grove"); return; }
  const av = q("[data-kgw-avatar]");
  if (av) { openAvatarMenu(av); return; }
  if (q("[data-kgw-chest]")) { openChest(!chestOpen); return; }
  const lab = q("[data-kgw-label]"); // P-WORLDS.KG16: a leaf's name opens the leaf
  if (lab) { const id = lab.dataset.kgwLabel!; if (forest?.leaves.has(id)) { openLeaf(id); scene?.focusLeaf(id); } return; }
  if (q("[data-kgw-chest-close]")) { openChest(false); return; }
  const vm = q("[data-kgw-viewmenu]");
  if (vm) { openViewMenu(vm); return; }
  if (q("[data-kgw-leaf-close]")) { openLeaf(null); scene?.focusLeaf(null); return; }
  const c = q("[data-kgw-collect]");
  if (c) { collectEgg(c.dataset.kgwCollect!); return; }
  const cl = q("[data-kgw-climb]");
  // P-WORLDS.KG11; KG15: in the Grove the avatar walks to the tree's foot first (onTree then starts the climb)
  if (cl) { const t = Number(cl.dataset.kgwClimb); if (scene?.mode() === "grove") { openLeaf(null); scene.walkToTree(t); } else startClimb(t); return; }
  const pl = q("[data-kgw-place]");
  if (pl) { beginPlace(pl.dataset.kgwPlace!); return; }
  const st = q("[data-kgw-stow]");
  if (st) { setSave(place(save, st.dataset.kgwStow!, null)); return; }
  if (q("[data-kgw-found-close]")) { hideFound(); return; }
  const f = q("[data-kgw-filter]");
  if (f) { chestFilter = f.dataset.value === "chest" ? "chest" : f.dataset.value === "cabin" ? "cabin" : "all"; paintChest(); return; }
  if (q("[data-kgw-retry]")) remount();
}

function setMode(mode: "grove" | "cabin"): void {
  if (!scene || scene.mode() === mode) return;
  closeGuide(); // its camera eases back in the mode it was opened in
  scene.setMode(mode);
  modeChanged(mode);
}

/** P-WORLDS.KG11: the keys while climbing (the arrows and WASD). */
const CLIMB_KEYS: Readonly<Record<string, "up" | "down" | "left" | "right">> = {
  arrowup: "up", w: "up", arrowdown: "down", s: "down", arrowleft: "left", a: "left", arrowright: "right", d: "right",
};
const WALK_KEYS: Record<string, [number, number]> = {
  w: [1, 0], arrowup: [1, 0], s: [-1, 0], arrowdown: [-1, 0], a: [0, -1], arrowleft: [0, -1], d: [0, 1], arrowright: [0, 1],
};

function syncWalk(): void {
  let fx = 0, fz = 0;
  for (const k of keys) { const v = WALK_KEYS[k]; if (v) { fx += v[0]; fz += v[1]; } }
  scene?.setWalk(Math.max(-1, Math.min(1, fx)), Math.max(-1, Math.min(1, fz)), runKey);
}

function typing(t: EventTarget | null): boolean {
  return t instanceof HTMLElement && (t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName));
}

function onKey(e: KeyboardEvent): void {
  if (!opened || typing(e.target)) return;
  const k = e.key.toLowerCase();
  if (k === "shift") { // P-WORLDS.KG15: Shift held runs (taken up or let go mid-walk too)
    const run = e.type === "keydown";
    if (run !== runKey) { runKey = run; syncWalk(); }
    return;
  }
  const climbDir = scene?.climbing() ? CLIMB_KEYS[k] : undefined; // P-WORLDS.KG11: ↑ ↓ held, ← → pressed
  if (e.type === "keyup") {
    if (climbDir === "up" || climbDir === "down") { climbKeys[climbDir] = false; climbInput({}); }
    if (keys.delete(k)) syncWalk();
    return;
  }
  if (climbDir && !e.ctrlKey && !e.metaKey && !e.altKey && !reveal?.isOpen() && !groomReview?.isOpen() && !groomOffer?.isOpen()) {
    const c = scene?.climbing();
    // P-WORLDS.KG15: at the tree's foot a fresh press of a key other than up steps off the trunk and walks (below)
    if (c && climbDir !== "up" && !e.repeat && !(c.t > 0) && c.from === `base:${c.tree}`) stopClimb();
    else {
      e.preventDefault();
      if (climbDir === "up" || climbDir === "down") { if (!climbKeys[climbDir]) { climbKeys[climbDir] = true; climbInput({}); } }
      else if (!e.repeat) climbInput({ [climbDir]: true });
      return;
    }
  }
  if (k === "escape") {
    if (avatarPop || viewPop) return; // the popover closes itself
    // P-WORLDS.KG3: the guide card closes itself when it has focus; otherwise Esc closes it before anything else
    if (e.target instanceof Element && e.target.closest(".kgw-guide")) return;
    e.preventDefault(); e.stopPropagation();
    if (frames?.escape()) return; // P-WORLDS.KG5: the frame dialog
    if (music?.escape()) return; // P-WORLDS.KG7: the music dialog (the music keeps playing)
    if (harp?.escape()) return; // P-WORLDS.KG12: stop the playing, then close the harmonica
    if (cook?.escape() || huntHud?.escape()) return; // P-WORLDS.KG16: the cook panel, the hunt
    if (reveal?.isOpen()) { reveal.close(); return; } // P-WORLDS.KG11: the reveal card, the groom dialogs, the tiers
    if (groomReview?.escape() || groomOffer?.escape() || tiers?.escape()) return;
    if (lureBench?.escape() || rodCraft?.escape() || rack?.escape()) return; // P-WORLDS.KG10: a step back, then the dialog
    if (fishing?.escape()) return; // P-WORLDS.KG7: the catch book, the catch card, then fishing itself
    if (bench?.escape()) return; // P-WORLDS.KG8: the forge dialog closes back to the bench's menu
    if (craft?.escape()) return; // P-WORLDS.KG4: the draft popup closes back to the guide's step
    if (guide?.isOpen()) { closeGuide(); return; }
    if (scene?.climbing()) { stopClimb(); return; } // P-WORLDS.KG11: jump down
    if (outside) { comeInside(); return; } // P-WORLDS.KG7, KG15: up from the fire or the dock before the world closes
    if (scene?.placing()) { scene.cancelPlace(); paintCensus(); return; }
    if (!$v("[data-kgw-found]")?.hidden) { hideFound(); return; }
    if (chestOpen) { openChest(false); return; }
    if (selected) { openLeaf(null); scene?.focusLeaf(null); return; }
    closeKgw();
    return;
  }
  const walkKey = !!WALK_KEYS[k] && !e.ctrlKey && !e.metaKey && !e.altKey;
  // P-WORLDS.KG15: a walk key while seated by the fire or fishing stands the avatar up where it is (the rod put away),
  // and it walks; the harmonica panel keeps its keys while it is open
  if (walkKey && outside && !e.repeat && !harp?.isOpen() && !frames?.isOpen() && !music?.isOpen()) standUp();
  if (frames?.isOpen() || music?.isOpen() || fishing?.isOpen() || bench?.probe().forge.open || lureBench?.isOpen() || rodCraft?.isOpen() || rack?.isOpen()) return; // KG5, KG7, KG8, KG10: a dialog has the keys
  if (scene?.placing() && (k === "q" || k === "e")) { e.preventDefault(); scene.turnPlace(k === "q" ? -1 : 1); return; }
  // P-WORLDS.KG18 (ADR-0733): E by the fire checks the roast left on the spit (the cook panel opens at it)
  if (k === "e" && !e.repeat && !e.ctrlKey && !e.metaKey && !e.altKey && roastHud?.canCheck() && !reveal?.isOpen() && !groomReview?.isOpen() && !groomOffer?.isOpen()) { e.preventDefault(); checkRoast(); return; }
  if (k === "e" && near && scene?.mode() === "cabin" && !guide?.isOpen() && !e.ctrlKey && !e.metaKey && !e.altKey) { e.preventDefault(); useStation(near, false); return; } // P-WORLDS.KG3
  // the walk keys, in the Grove too (KG15), unless the harmonica or a card over the world has the keys
  if (walkKey && !harp?.isOpen() && !reveal?.isOpen() && !groomReview?.isOpen() && !groomOffer?.isOpen()) {
    e.preventDefault();
    if (!keys.has(k)) { keys.add(k); syncWalk(); }
  }
}

function onBlur(): void { keys.clear(); runKey = false; syncWalk(); }

// ------------------------------------------------------------------------------------------------ mount

function tierNow(): PerfTier {
  return deps?.perf.tier({ animate: true }) ?? "full";
}

function showState(which: "loading" | "error" | "none", msg = ""): void {
  const l = $v("[data-kgw-loading]"), er = $v("[data-kgw-error]");
  if (l) l.hidden = which !== "loading";
  if (er) er.hidden = which !== "error";
  const m = $v("[data-kgw-error-msg]");
  if (m) m.textContent = msg;
}

function grow(): void {
  const { builtin, world } = pools();
  const grown = graph ? growForest(graph) : null;
  forest = grown && save.style === "island" ? palmForest(grown) : grown; // P-WORLDS.KG6: palm groves on the island
  eggs = forest ? eggsFor(forest, builtin, world) : [];
  const empty = $v("[data-kgw-empty]");
  if (empty) {
    empty.hidden = !!forest && forest.leaves.size > 0;
    empty.textContent = graph ? "Your knowledge graph has no nodes yet. As it learns, trees grow here." : "Open your knowledge graph first (unlock it if it asks), then come back: its nodes grow here as a grove.";
  }
}

function mount(): void {
  if (!view || !deps) return;
  const stage = $v("[data-kgw-stage]")!;
  const tier = tierNow();
  showState("loading");
  try {
    scene = mountKgwScene(stage, {
      tier, motion: !matchMedia("(prefers-reduced-motion: reduce)").matches, kit: worldHost.kit, items: itemSource(tier), save: sceneSave(save),
    }, {
      onFirstFrame: () => { showState("none"); tourAuto(); }, // P-WORLDS.KG20: a new user's tour, once the world drew
      onLeaf: (id) => { openLeaf(id); scene?.focusLeaf(id); },
      onEgg: (id) => collectEgg(id),
      onChest: () => openChest(!chestOpen),
      onItem: (uid) => beginPlace(uid),
      onPlaced: (uid, at) => { setSave(place(save, uid, at)); paintCensus(); },
      onHover: (id, x, y) => paintTip(id, x, y),
      onStation: (id) => useStation(id, true),
      onNear: (id) => { near = id; paintPrompt(); },
      onOutdoor: (spot) => goOutside(spot), // P-WORLDS.KG7
      onTree: (tree) => startClimb(tree), // P-WORLDS.KG11
      onClimb: (ev, at) => onClimb(ev, at),
      onStand: () => standUp(), // P-WORLDS.KG15: a click walks the avatar off from the fire, the dock or a tree
      onMode: (mode) => modeChanged(mode), // P-WORLDS.KG15: in or out through the front door
      onLost: () => { scene?.destroy(); scene = null; showState("error", "The 3D view stopped: the graphics driver reset it."); },
    });
  } catch (err) {
    scene = null;
    showState("error", `The 3D view could not start: ${err instanceof Error ? err.message : String(err)}`);
    return;
  }
  if (forest) scene.setWorld(forest, eggs);
  scene.setAvatar(makeAvatar(tier));
  for (const id of FRAME_IDS) applyFrame(id); // P-WORLDS.KG5: the pictures hung before
  applyTackle(); // P-WORLDS.KG10: the rods in the rack
  connectSasquatch(); // P-WORLDS.KG19
  if (!framesRaf) framesRaf = window.requestAnimationFrame(tickFrames);
  paintCensus();
}

function remount(): void {
  fishing?.close(); fishing = null; outside = null; // P-WORLDS.KG7: it draws with the old scene's line and bobber
  scene?.destroy();
  scene = null;
  openLeaf(null);
  hideFound();
  mount();
}

function paintTip(id: string | null, x: number, y: number): void {
  const tip = $v("[data-kgw-tip]");
  const stage = $v("[data-kgw-stage]");
  if (!tip || !stage) return;
  const l = id ? forest?.leaves.get(id) : null;
  if (!l) { tip.hidden = true; return; }
  const r = stage.getBoundingClientRect(), z = cssZoom(stage); // pointer and rect in zoomed pixels, the style in its own
  tip.textContent = l.name;
  tip.hidden = false;
  tip.style.left = `${Math.round((x - r.left) / z + 14)}px`;
  tip.style.top = `${Math.round((y - r.top) / z + 14)}px`;
}

/** P-WORLDS.KG16 (ADR-0721): Show labels. The scene picks the names (leafLabels); this places a pooled button for each
 *  just above its leaf (a click opens the leaf). Hidden in the Cabin, while an activity's panel is open, and off. */
const labelEls: HTMLButtonElement[] = [];
function paintLabels(): void {
  const layer = $v<HTMLElement>("[data-kgw-labels]"), stage = $v<HTMLElement>("[data-kgw-stage]");
  if (!layer || !stage) return;
  const show = !!scene && save.labels && scene.mode() === "grove" && !activityOpen();
  if (!show) { if (!layer.hidden) layer.hidden = true; return; }
  layer.hidden = false;
  if (labelEls.length && labelEls[0]!.parentElement !== layer) labelEls.length = 0; // the stage was rebuilt
  const list = scene!.leafLabels();
  const r = stage.getBoundingClientRect(), z = cssZoom(stage);
  for (let i = 0; i < list.length; i++) {
    const l = list[i]!;
    let b = labelEls[i];
    if (!b) {
      b = document.createElement("button");
      b.type = "button";
      layer.appendChild(b);
      labelEls.push(b);
    }
    if (b.dataset.kgwLabel !== l.id) { b.dataset.kgwLabel = l.id; b.textContent = l.name; b.setAttribute("aria-label", `Open ${l.name}`); }
    b.className = l.root ? "kgw-label kgw-label-root" : "kgw-label";
    b.hidden = false;
    b.style.transform = `translate(${((l.x - r.left) / z).toFixed(1)}px, ${((l.y - r.top) / z).toFixed(1)}px) translate(-50%, calc(-100% - 6px))`;
    b.style.opacity = l.alpha.toFixed(2);
  }
  for (let i = list.length; i < labelEls.length; i++) if (!labelEls[i]!.hidden) labelEls[i]!.hidden = true;
}

/** An activity's own panel is up (fishing, the harmonica, cooking, hunting): the world's names step aside. */
function activityOpen(): boolean {
  return !!(fishing?.isOpen() || harp?.isOpen() || dialogOpen());
}

async function refreshWorlds(): Promise<void> {
  worlds = await loadWorlds({
    list: () => bridge.worldsList(), importModule: (url) => import(/* @vite-ignore */ url), host: worldHost,
    provider: getMarketProvider(), receipts, now: Date.now, previous: worlds,
  });
}

/** Open the Knowledge World on the graph the Knowledge panel shows (?kgwDemo=1: a sample grove). */
export function openKgw(): void {
  if (!deps || opened) return;
  opened = true;
  opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  if (!view) view = buildView();
  if (!view.isConnected) document.body.appendChild(view);
  view.hidden = false;
  view.classList.remove("open");
  requestAnimationFrame(() => view?.classList.add("open"));
  demo = new URLSearchParams(location.search).get("kgwDemo") === "1";
  const g = demo ? { data: demoGraph(140), source: "sample grove" } : deps.graph();
  graph = g.data;
  source = g.source;
  ($v("[data-kgw-demo]") as HTMLElement).hidden = !demo;
  const src = $v("[data-kgw-source]");
  if (src) src.textContent = source;
  save = parseSave(uiPrefs.getItem(SAVE_KEY));
  tackle = parseTackle(uiPrefs.getItem(TACKLE_KEY)); // P-WORLDS.KG10
  points = parsePoints(uiPrefs.getItem(POINTS_KEY)); // P-WORLDS.KG11
  larder = parseLarder(uiPrefs.getItem(LARDER_KEY)); // P-WORLDS.KG16
  roastHud?.resume(parseRoast(uiPrefs.getItem(ROAST_KEY)), larder); // P-WORLDS.KG18: back on the spit, the fire out
  huntLog = parseHuntLog(uiPrefs.getItem(HUNT_LOG_KEY));
  sqSave = parseSasquatch(uiPrefs.getItem(SASQUATCH_KEY)); // P-WORLDS.KG19
  harpSave = parseHarmonica(uiPrefs.getItem(HARMONICA_KEY)); // P-WORLDS.KG12
  asks?.start(); // P-WORLDS.KG14
  tiers?.paint();
  // a groom still running gets its pill back; one that finished while the world was closed offers its finds
  void bridge.kgwGroomActive().then((v) => {
    if (!opened || !v) return;
    if (v.state === "running") groomHud?.watch(v.jobId, groomItems.get(v.jobId) ?? null);
    else if (v.state === "done" && !groomPrefs().seen.includes(v.jobId)) void groomEnded(v);
  }).catch(() => { /* no answer: nothing to resume */ });
  window.addEventListener("keydown", onKey, true);
  window.addEventListener("keyup", onKey, true);
  window.addEventListener("blur", onBlur);
  grow();
  mount();
  $v<HTMLButtonElement>("[data-kgw-close]")?.focus({ preventScroll: true });
  // P-WORLDS.KG20 (ADR-0735): the Tour button's New dot, again once the engine's kept preferences answered
  tour?.refresh();
  void uiPrefs.ready.then(() => { if (opened) tour?.refresh(); });
  // P-WORLDS.KG8 (ADR-0714): an import still running gets its progress pill back; exports asked for are remembered
  const pending = bench?.resume() ?? [];
  if (pending[0]) showNotice(`${pending[0]} The workbench brings it in.`, 9000);
  // the world draws lighter while the machine is busy (an import, a build) and recovers when it calms down
  loadTimer = window.setInterval(() => {
    void bridge.kgwSystem().then((s) => {
      if (!opened) return;
      load = nextLoad(load, s?.level ?? null, Date.now());
      scene?.setLoad(load.level);
    }).catch(() => { /* no answer: the level stays */ });
  }, LOAD_POLL_MS);
  // Installed worlds load in the background: then the avatars, their treasures and the right avatar figure arrive.
  void refreshWorlds().then(() => {
    if (!opened) return;
    grow();
    if (forest) scene?.setWorld(forest, eggs);
    scene?.setAvatar(makeAvatar(tierNow()));
    paintCensus();
    paintAvatarMenu();
  });
  if (demo) (window as unknown as { __kgwProbe?: unknown }).__kgwProbe = {
    scene: () => scene?.probe() ?? null,
    save: () => save,
    eggs: () => eggs.map((e) => ({ id: e.id, leaf: e.leaf, item: e.item, rarity: e.rarity, why: e.why })),
    avatars: () => roster().map((a) => a.id),
    shot: (pos: [number, number, number], target: [number, number, number]) => scene?.shot(pos, target),
    // P-WORLDS.KG3 (ADR-0709): the guide card's state (open, its step) and the station prompt shown
    guide: () => ({ open: !!guide?.isOpen(), step: guide?.current() ?? null, prompt: $v("[data-kgw-prompt]")?.hidden === false ? ($v("[data-kgw-prompt]")?.textContent ?? "") : null }),
    // P-WORLDS.KG4 (ADR-0710): the crafting flow (its step, target graph, auto-commit, draft counts, popup) and the graph
    craft: () => craft?.probe() ?? null,
    // P-WORLDS.KG7 (ADR-0713): the music player and where the avatar is outside; KG8 (ADR-0714): the workbench, the load
    music: () => music?.probe() ?? null,
    fish: () => fishing?.probe() ?? null,
    outside: () => outside,
    bench: () => bench?.probe() ?? null,
    load: () => load.level,
    // P-WORLDS.KG10 (ADR-0715): the tackle save, the lure workshop, the rod maker and the rack
    tackle: () => tackle,
    lures: () => lureBench?.probe() ?? null,
    rodCraft: () => rodCraft?.probe() ?? null,
    rack: () => rack?.probe() ?? null,
    // P-WORLDS.KG11 (ADR-0716): points and tiers, the groom pill and dialogs, the reveal, the climb
    points: () => ({ ...points, tier: tiers?.probe().tier ?? null }),
    tiers: () => tiers?.probe() ?? null,
    groom: () => ({ hud: groomHud?.probe() ?? null, offer: !!groomOffer?.isOpen(), review: groomReview?.probe() ?? null, reveal: !!reveal?.isOpen() }),
    climb: () => scene?.probe().climb ?? null,
    // P-WORLDS.KG12 (ADR-0717): the harmonica panel, its save, and the scene's harmonica and camera
    harp: () => ({ ui: harp?.probe() ?? null, save: harpSave, scene: scene?.probe().harmonica ?? null }),
    // P-WORLDS.KG14 (ADR-0719): the agents' asks stack
    asks: () => asks?.probe() ?? null,
    // P-WORLDS.KG16 (ADR-0721): the cook panel, the hunt HUD, the larder, the scene's spit, eating and bow, the labels
    camp: () => ({
      cook: cook?.probe() ?? null, hunt: huntHud?.probe() ?? null, larder: larder.items.map((i) => ({ id: i.id, kind: i.kind, species: i.species, lb: i.lb })),
      scene: scene?.probe().camp ?? null, huntLog,
      labels: [...document.querySelectorAll<HTMLElement>("[data-kgw-labels]:not([hidden]) .kgw-label:not([hidden])")].map((b) => ({ id: b.dataset.kgwLabel ?? "", text: b.textContent ?? "" })),
    }),
    // P-WORLDS.KG18 (ADR-0733): the roast left on the spit (stage, percent, the label over the spit, the chip, the nudges)
    roast: () => roastHud?.probe() ?? null,
    // where an animal of the hunt is on the stage (its body's middle), for a demo to aim at it like a user
    animalAt: (id: number) => {
      const a = huntHud?.probe().animals.find((x) => x.id === id);
      return a && scene ? scene.project3([a.x, 0.5, a.z]) : null;
    },
    // the sample grove only: an empty basket, so a demo run after many others still has room to keep its catch
    emptyBasket: () => { setLarder(EMPTY_LARDER); return 0; },
    // the sample grove only: put food in the basket, so a demo can roast without a catch first
    stock: (kind: "fish" | "game", species: string, lb: number) => {
      const f = kind === "fish" ? fishFood({ species, lb }, save.style, Date.now()) : gameFood(species as GameSpecies, lb, save.style, Date.now());
      const r = f ? addFood(larder, f, Math.random) : null;
      if (r?.item) setLarder(r.save);
      return r?.item?.id ?? null;
    },
    // the sample grove only: a points boost, so a demo can show a tier-up without hours of play
    addPoints: (n: number) => { earn({ kind: "groom-accepted", count: Math.max(1, Math.min(20, Math.floor(n / 5))) }, `demo:${Date.now()}`); return points.points; },
    // P-WORLDS.KG15 (ADR-0720): what a click on open Grove ground does (scene.probe().roam names the door, the fire and the dock's end)
    walkTo: (x: number, z: number) => scene?.roamTo(x, z) ?? false,
    // the sample grove only: find every old note at once, so a demo reaches the Leviathan lure without hours of play
    findAllNotes: () => { for (const c of CLUES) tackle = findClue(tackle, c.id).save; setTackle(tackle); return tackle.secret; },
    // P-WORLDS.KG19 (ADR-0734): the Sasquatch: its state, where it stands on the stage, its face, prints, signs, save
    // (sasquatchView: the same; `bbox` its world bounds' corners on the stage in client px, `onScreen` the share of that
    // box inside the 3D view, `allOn` every corner in front of the camera and on the canvas)
    sasquatch: () => sasquatchProbe(),
    sasquatchView: () => sasquatchProbe(),
    // the sample grove only: force a beat (peek, drink, run, thud, steal, campfire, hide), or land a Leviathan-class
    // monster of this style through the same path a real catch takes
    sasquatchDo: (kind: SqForce | "leviathan") => {
      if (kind !== "leviathan") return scene?.sasquatch().force(kind) ?? false;
      const m = MONSTERS[save.style][0];
      if (m) fishLanded({ species: m.id, lb: 900 });
      return sqSave.friend;
    },
    // the sample grove only: a stranger again (a fresh save: no friend, no stash, no warning), for a demo's second run
    sasquatchReset: () => { setSqSave(DEFAULT_SASQUATCH); connectSasquatch(); return true; },
    // P-WORLDS.KG5 (ADR-0711): the frame dialog (open frame, tab, busy, hover buttons) and the saved pictures
    frameUi: () => ({ ...(frames?.probe() ?? { open: null, buttons: [], tab: null, busy: false }), saved: save.frames, digitalSec: save.digitalSec }),
    graph: () => ({ source, nodes: graph?.nodes.length ?? 0, edges: graph?.edges.length ?? 0 }),
    // P-WORLDS.KG17 (ADR-0732): the time of day (the save's choice, whether the scene shows the day now) and, for QA on
    // the sample grove only, a setter that goes through the same save path as the View menu
    time: () => ({ mode: save.time, day: scene?.timeOfDay().day ?? null }),
    setTime: (mode: string) => { if (!isKgwTime(mode)) return null; setSave({ ...save, time: mode }); return scene?.timeOfDay() ?? null; },
    // P-WORLDS.KG20 (ADR-0735): the picture tour (open, by itself or not, the slide, the filter, the New dot, the
    // pictures asked for, the seen record)
    tour: () => tour?.probe() ?? null,
    // the sample grove only (the tour's capture): land this fish or monster of the place now through the catch's own
    // path (the catch card; a monster surfaces beside the dock); fishing must be open at the dock
    landFish: (species: string, lb: number) => fishing?.forceLand(species, lb) ?? false,
    // the sample grove only (the tour's capture): put away HUD text that would clutter a picture ("hint": the controls
    // hint; "clean": also the fishing panel and catch card, the station prompt, the roast chip, the points floats)
    shotMode: (mode: string) => { if (view) view.dataset.kgwShot = mode === "hint" || mode === "clean" ? mode : ""; return view?.dataset.kgwShot ?? ""; },
    // the sample grove only (the tour's capture): collect the first n treasures still hidden, through the path a click
    // on a treasure takes (each shows its "You found" card)
    collectEggs: (n: number) => {
      const ids = eggs.filter((e) => !Object.prototype.hasOwnProperty.call(save.owned, e.id)).slice(0, Math.max(0, Math.min(12, n))).map((e) => e.id);
      for (const id of ids) collectEgg(id);
      return ids.length;
    },
  };
}

export function closeKgw(): void {
  if (!view || !opened) return;
  tour?.close(); // P-WORLDS.KG20
  avatarPop?.close(); avatarPop = null;
  viewPop?.close(); viewPop = null;
  openChest(false);
  craft?.close(); closeGuide(); near = null; closeSound(); // P-WORLDS.KG3, KG4
  frames?.close(); if (framesRaf) window.cancelAnimationFrame(framesRaf); framesRaf = 0; // P-WORLDS.KG5
  music?.close(); music?.stop(); fishing?.close(); fishing = null; outside = null; tickedAt = 0; // P-WORLDS.KG7
  bench?.close(); bench?.detach(); window.clearInterval(loadTimer); loadTimer = 0; load = LOAD_START; notice = null; // P-WORLDS.KG8 (an import keeps running)
  lureBench?.close(); rodCraft?.close(); rack?.close(); window.clearTimeout(fireTimer); fireTimer = 0; bellRings = []; // P-WORLDS.KG10
  uiPrefs.setItem(TACKLE_KEY, JSON.stringify(tackle));
  // P-WORLDS.KG11: the groom keeps running on the engine (the pill re-attaches on reopen)
  reveal?.close(); groomOffer?.close(); groomReview?.close(); tiers?.close(); groomHud?.detach(); climbKeys.up = climbKeys.down = false;
  uiPrefs.setItem(POINTS_KEY, JSON.stringify(points));
  harp?.close(); pendingForged = null; // P-WORLDS.KG12
  cook?.close(); roastHud?.detach(); // P-WORLDS.KG18: a roast on the spit is saved and waits for the world to open again
  asks?.stop(); // P-WORLDS.KG14 (an unanswered ask stays open in the chat and the Fleet panel)
  window.clearTimeout(saveTimer);
  uiPrefs.setItem(SAVE_KEY, JSON.stringify(save));
  window.removeEventListener("keydown", onKey, true);
  window.removeEventListener("keyup", onKey, true);
  window.removeEventListener("blur", onBlur);
  keys.clear();
  scene?.destroy(); scene = null;
  forest = null; eggs = []; graph = null; selected = null;
  opened = false;
  view.classList.remove("open");
  const v = view;
  window.setTimeout(() => { if (!opened) v.hidden = true; }, 200);
  const back = opener; opener = null;
  if (back?.isConnected) back.focus();
}
