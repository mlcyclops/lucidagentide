// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_tour_model.ts - P-WORLDS.KG20 (ADR-0735): the Knowledge World's picture tour. Pure: no DOM.
//
// The tour is a slideshow of real captures from the running world (desktop/scripts/capture_kgw_tour.mjs writes them
// under desktop/renderer/assets/kgw-tour/ with a manifest.json that names the avatar, cabin style and time of day of
// each). The first slide is always the collage of the ultimate catches (the Leviathan-class monsters); then avatars
// doing what the world offers. Each slide names the release that introduced what it shows.
//
// What the user has seen is one small record kept as an engine-kept UI preference (TOUR_KEY): the newest slide
// version seen and how many times the tour was opened. The rules:
//   - first open: nothing seen and never opened, so the tour opens once by itself after the world has drawn (never
//     over an ask, a card or a panel: autoDecision says "wait" while one is up);
//   - returning user: slides newer than the version seen are new; the Tour button shows a dot and the gallery opens at
//     the first new slide with the What's new filter on;
//   - opening the tour (by itself or by hand) records the newest slide version as seen.

import { isNewerVersion } from "./plugin_catalog.ts";

export type TourTag = "Catch" | "Camp" | "Explore" | "Avatars" | "New";
export type TourFilter = "all" | "new";

export interface TourSlide {
  readonly id: string;
  readonly title: string;
  /** One line under the picture. */
  readonly caption: string;
  /** The picture and its filmstrip thumbnail, relative to desktop/renderer/ (served as is). */
  readonly image: string;
  readonly thumb: string;
  /** What the picture shows, for a screen reader. */
  readonly alt: string;
  /** The release that introduced what it shows. */
  readonly version: string;
  readonly tag: TourTag;
}

export const TOUR_DIR = "assets/kgw-tour";
export const TOUR_KEY = "lucid.kgw.tour.v1";
/** The release the Knowledge World (its camp, fishing, monsters, avatars) first shipped in. */
export const KGW_SINCE = "2.7.2-beta.3";
/** The release that brings day mode, the roast left on the spit, the Sasquatch and this tour. */
export const KGW_NEXT = "2.7.2-beta.7";
/** The collage of the Leviathan-class monsters: always the first slide. */
export const COLLAGE_ID = "catches";

const slide = (id: string, tag: TourTag, version: string, title: string, caption: string, alt: string): TourSlide =>
  Object.freeze({ id, tag, version, title, caption, alt, image: `${TOUR_DIR}/${id}.webp`, thumb: `${TOUR_DIR}/${id}-t.webp` });

/** The slides in tour order (capture_kgw_tour.mjs captures one picture per id). */
export const TOUR_SLIDES: readonly TourSlide[] = Object.freeze([
  slide(COLLAGE_ID, "Catch", KGW_SINCE, "The ultimate catches",
    "Old Bonesnap, the Loch Ness Monster, a Goliath grouper and a tiger shark: only the Leviathan lure wakes them.",
    "Four Leviathan-class monsters surfacing beside the dock, two by two, each named on a small plate."),
  slide("dock", "Catch", KGW_SINCE, "Fishing at the dock",
    "Click the dock, hold Space to cast, and strike when the bobber goes under.",
    "An avatar on the dock at night with its line out on the lake and the fishing panel below."),
  slide("surfacing", "Catch", KGW_SINCE, "A monster surfaces",
    "Land a Leviathan-class monster and it rises beside the dock before it sinks again.",
    "The Loch Ness Monster surfacing beside the dock, its neck raised, with its catch card at the top."),
  slide("harmonica", "Camp", KGW_SINCE, "Harmonica by the fire",
    "Sit by the fire and play: the camera comes in close and the lessons keep score.",
    "A close-up of an avatar by the campfire playing the harmonica held in both hands."),
  slide("climb", "Explore", KGW_SINCE, "Climbing a banyan",
    "Open a leaf, choose Climb this tree and hold the up arrow to reach the crown.",
    "An avatar high in a glowing banyan tree, holding on to a branch."),
  slide("hunt", "Camp", KGW_SINCE, "Bow hunting",
    "The stand behind the cabin hands you the bow: hold to draw, let go to loose.",
    "An avatar in the woods behind the cabin drawing the bow, the reticle on an animal."),
  slide("roast", "New", KGW_NEXT, "Roasting on the spit",
    "Leave it roasting and walk off: a label over the spit says how done it is.",
    "Food turning on the spit over the campfire with the roast label over it."),
  slide("eat", "Camp", KGW_SINCE, "Dinner by the fire",
    "Take it off when it is perfect and eat it; some meals hide a find for the chest.",
    "An avatar by the fire eating the roast from its hands."),
  slide("sq-peek", "New", KGW_NEXT, "Something in the trees",
    "A Sasquatch lives in the woods. Watch the tree line: it peeks out, then ducks back.",
    "The Sasquatch leaning out from behind a tree at the edge of the grove."),
  slide("sq-drink", "New", KGW_NEXT, "A drink at the shore",
    "Some nights it comes down to the water for a drink.",
    "The Sasquatch crouched at the lake shore scooping water."),
  slide("sq-fire", "New", KGW_NEXT, "A friend at the fire",
    "Land a Leviathan-class monster and it may join you at the fire and share the meal.",
    "The Sasquatch sitting across the campfire from an avatar, beaming."),
  slide("day", "New", KGW_NEXT, "Day mode",
    "View, Time of day: Day, Night, or Auto with your clock.",
    "The grove, the cabin and the lake in daylight from above."),
  slide("night", "Explore", KGW_SINCE, "Night in the grove",
    "Your knowledge graph as a glowing grove: click any leaf to see what it connects to.",
    "The same view of the grove at night, the leaves glowing."),
  slide("avatars", "Avatars", KGW_SINCE, "Walk as any avatar",
    "The Avatar menu lists the mini Lucid and the casts of your installed Agent Worlds.",
    "An avatar on the cabin porch with the Avatar menu open beside it."),
  slide("workshop", "Explore", KGW_SINCE, "The cabin workshop",
    "Inside, the workbench forges lures and finds and the crafting table drafts new ideas.",
    "The cabin with its roof cut away: the workbench, the crafting table and the rod rack, an avatar inside."),
  slide("chest", "Explore", KGW_SINCE, "The Chest of Wonders",
    "Everything you find waits here. Set any of it in the cabin.",
    "The Chest of Wonders open in the cabin, listing treasures found in the grove."),
]);

export interface TourSeen {
  readonly v: 1;
  /** The newest slide version seen (null: never seen). */
  readonly seen: string | null;
  /** How many times the tour was opened. */
  readonly opens: number;
}

export const TOUR_FRESH: TourSeen = Object.freeze({ v: 1, seen: null, opens: 0 });

const VERSION = /^\d{1,4}\.\d{1,4}\.\d{1,4}(?:-[0-9A-Za-z.-]{1,24})?$/;
const OPENS_MAX = 1_000_000;

/** A stored record (an object or its JSON); anything malformed reads as its default field (never throws). */
export function parseTourSeen(raw: unknown): TourSeen {
  let o: unknown = raw;
  if (typeof o === "string") {
    try { o = JSON.parse(o); } catch { return TOUR_FRESH; }
  }
  if (!o || typeof o !== "object" || Array.isArray(o)) return TOUR_FRESH;
  const r = o as Record<string, unknown>;
  const seen = typeof r.seen === "string" && VERSION.test(r.seen) ? r.seen : null;
  const opens = typeof r.opens === "number" && Number.isFinite(r.opens) && r.opens > 0 ? Math.min(Math.floor(r.opens), OPENS_MAX) : 0;
  return seen === null && opens === 0 ? TOUR_FRESH : { v: 1, seen, opens };
}

/** Tour order: the collage of the ultimate catches first, the rest as listed. */
export function orderSlides(slides: readonly TourSlide[]): TourSlide[] {
  const first = slides.filter((s) => s.id === COLLAGE_ID);
  return [...first, ...slides.filter((s) => s.id !== COLLAGE_ID)];
}

/** The newest version any slide names (null for no slides). */
export function newestVersion(slides: readonly TourSlide[]): string | null {
  let best: string | null = null;
  for (const s of slides) if (best === null || isNewerVersion(s.version, best)) best = s.version;
  return best;
}

/** Slides newer than the version seen, in tour order. A user who never saw the tour has nothing "new": all of it is. */
export function slidesNewSince(slides: readonly TourSlide[], seen: string | null): TourSlide[] {
  if (seen === null) return [];
  return orderSlides(slides).filter((s) => isNewerVersion(s.version, seen));
}

/** Never seen and never opened: the tour opens by itself once. */
export const isFirstOpen = (s: TourSeen): boolean => s.seen === null && s.opens === 0;

/** The Tour button's New dot: a first open still to come, or slides newer than the version seen. */
export function hasNews(slides: readonly TourSlide[], s: TourSeen): boolean {
  return isFirstOpen(s) || slidesNewSince(slides, s.seen).length > 0;
}

/** After the world drew: open it now, wait (an ask, a card or a panel is up), or never (it was seen). */
export function autoDecision(s: TourSeen, blocked: boolean): "open" | "wait" | "never" {
  if (!isFirstOpen(s)) return "never";
  return blocked ? "wait" : "open";
}

export interface TourPlan {
  filter: TourFilter;
  /** The slide to open at. */
  start: string;
  /** The ids newer than the version seen (empty: no What's new filter to offer). */
  fresh: string[];
}

/** Where a new opening starts: at the first new slide with What's new on when some (not all) slides are new since the
 *  version seen; otherwise every slide from the collage. */
export function openPlan(slides: readonly TourSlide[], s: TourSeen): TourPlan {
  const ordered = orderSlides(slides);
  const fresh = slidesNewSince(slides, s.seen).map((x) => x.id);
  const offer = fresh.length > 0 && fresh.length < ordered.length;
  return offer ? { filter: "new", start: fresh[0]!, fresh } : { filter: "all", start: ordered[0]?.id ?? "", fresh: [] };
}

/** The slides a filter shows, in tour order (What's new with nothing fresh shows them all). */
export function visibleSlides(slides: readonly TourSlide[], filter: TourFilter, fresh: readonly string[]): TourSlide[] {
  const ordered = orderSlides(slides);
  if (filter === "all" || !fresh.length) return ordered;
  const set = new Set(fresh);
  return ordered.filter((s) => set.has(s.id));
}

/** The record after an opening: the newest slide version seen (never moved back), one more opening. */
export function markSeen(s: TourSeen, slides: readonly TourSlide[]): TourSeen {
  const newest = newestVersion(slides);
  const seen = newest !== null && (s.seen === null || isNewerVersion(newest, s.seen)) ? newest : s.seen;
  return { v: 1, seen, opens: Math.min(s.opens + 1, OPENS_MAX) };
}

/** One step through `n` slides, stopping at either end. */
export function stepIndex(i: number, delta: number, n: number): number {
  if (n <= 0) return 0;
  return Math.max(0, Math.min(n - 1, i + delta));
}

/** The pictures to load for slide `i` of `n`: it, then its neighbors (the rest wait until they are near). */
export function lazyIndices(i: number, n: number): number[] {
  return [i, i + 1, i - 1].filter((k) => k >= 0 && k < n);
}

export const versionLabel = (v: string): string => `New in ${v}`;
