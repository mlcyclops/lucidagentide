// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-WORLDS.KG20 (ADR-0735): the Knowledge World's picture tour: the slide order, what is new since the version seen,
// the seen record's parse, the first-open rule and where an opening starts.

import { describe, expect, test } from "bun:test";
import {
  autoDecision, COLLAGE_ID, hasNews, isFirstOpen, KGW_NEXT, KGW_SINCE, lazyIndices, markSeen, newestVersion, openPlan, orderSlides,
  parseTourSeen, slidesNewSince, stepIndex, TOUR_DIR, TOUR_FRESH, TOUR_KEY, TOUR_SLIDES, visibleSlides, type TourSlide,
} from "./kgw_tour_model.ts";
import { isUiPrefKey } from "./ui_pref_keys.ts";
import { isNewerVersion } from "./plugin_catalog.ts";

const mk = (id: string, version: string): TourSlide =>
  ({ id, version, tag: "Explore", title: id, caption: id, alt: id, image: `${TOUR_DIR}/${id}.webp`, thumb: `${TOUR_DIR}/${id}-t.webp` });

/** A small tour: an older release, a newer one, the collage listed out of place. */
const SMALL: readonly TourSlide[] = [mk("a", "2.7.2-beta.3"), mk("b", "2.7.2-beta.7"), mk(COLLAGE_ID, "2.7.2-beta.3"), mk("c", "2.7.2-beta.7"), mk("d", "2.7.2")];

describe("the slides", () => {
  test("the collage of the ultimate catches comes first, the rest keep their order", () => {
    expect(orderSlides(SMALL).map((s) => s.id)).toEqual([COLLAGE_ID, "a", "b", "c", "d"]);
    expect(orderSlides(TOUR_SLIDES)[0]!.id).toBe(COLLAGE_ID);
    expect(orderSlides(TOUR_SLIDES)[0]!.title).toBe("The ultimate catches");
  });

  test("every shipped slide has a unique id, its own picture and thumbnail under the tour folder, a known release", () => {
    const ids = TOUR_SLIDES.map((s) => s.id);
    expect(new Set(ids).size).toBe(ids.length);
    for (const s of TOUR_SLIDES) {
      expect(s.image).toBe(`${TOUR_DIR}/${s.id}.webp`);
      expect(s.thumb).toBe(`${TOUR_DIR}/${s.id}-t.webp`);
      expect([KGW_SINCE, KGW_NEXT]).toContain(s.version);
      expect(s.title.length).toBeGreaterThan(0);
    }
    expect(isNewerVersion(KGW_NEXT, KGW_SINCE)).toBe(true);
  });

  test("the newest version is the highest any slide names", () => {
    expect(newestVersion(SMALL)).toBe("2.7.2");
    expect(newestVersion([])).toBeNull();
    expect(newestVersion(TOUR_SLIDES)).toBe(KGW_NEXT);
  });
});

describe("what is new since the version seen", () => {
  test("only slides newer than the version seen, in tour order", () => {
    expect(slidesNewSince(SMALL, "2.7.2-beta.3").map((s) => s.id)).toEqual(["b", "c", "d"]);
    expect(slidesNewSince(SMALL, "2.7.2-beta.7").map((s) => s.id)).toEqual(["d"]);
    expect(slidesNewSince(SMALL, "2.7.2")).toEqual([]);
  });

  test("a version from a later release than every slide (a downgrade) shows nothing new", () => {
    expect(slidesNewSince(SMALL, "3.0.0")).toEqual([]);
  });

  test("a user who never saw the tour has no What's new: all of it is new", () => {
    expect(slidesNewSince(SMALL, null)).toEqual([]);
  });

  test("the What's new filter keeps tour order; with nothing fresh it shows every slide", () => {
    expect(visibleSlides(SMALL, "new", ["d", "b"]).map((s) => s.id)).toEqual(["b", "d"]);
    expect(visibleSlides(SMALL, "new", []).map((s) => s.id)).toEqual([COLLAGE_ID, "a", "b", "c", "d"]);
    expect(visibleSlides(SMALL, "all", ["b"]).length).toBe(5);
  });
});

describe("the seen record", () => {
  test("its key is kept by the engine", () => {
    expect(TOUR_KEY).toBe("lucid.kgw.tour.v1");
    expect(isUiPrefKey(TOUR_KEY)).toBe(true);
  });

  test("round-trips through JSON", () => {
    const s = { v: 1 as const, seen: "2.7.2-beta.7", opens: 3 };
    expect(parseTourSeen(JSON.stringify(s))).toEqual(s);
    expect(parseTourSeen(s)).toEqual(s);
  });

  test("anything malformed reads as never seen, never throws", () => {
    for (const raw of [null, undefined, "", "{", "[]", "42", 42, [], "null", { seen: 5 }, { seen: "<b>", opens: -1 }, { opens: Number.NaN }]) {
      expect(parseTourSeen(raw)).toEqual(TOUR_FRESH);
    }
  });

  test("a bad field drops alone: a garbled version keeps the openings (so the tour does not open by itself again)", () => {
    expect(parseTourSeen({ seen: "soon", opens: 2 })).toEqual({ v: 1, seen: null, opens: 2 });
    expect(parseTourSeen({ seen: "2.7.2-beta.3", opens: "x" })).toEqual({ v: 1, seen: "2.7.2-beta.3", opens: 0 });
    expect(parseTourSeen({ seen: "2.7.2-beta.3", opens: 2.9 }).opens).toBe(2);
    expect(parseTourSeen({ seen: "2.7.2-beta.3", opens: 1e12 }).opens).toBe(1_000_000);
  });
});

describe("the first open", () => {
  test("opens by itself only for a user who never saw it, and waits while something else is up", () => {
    expect(isFirstOpen(TOUR_FRESH)).toBe(true);
    expect(autoDecision(TOUR_FRESH, false)).toBe("open");
    expect(autoDecision(TOUR_FRESH, true)).toBe("wait");
    const seen = markSeen(TOUR_FRESH, SMALL);
    expect(autoDecision(seen, false)).toBe("never");
    expect(autoDecision({ v: 1, seen: null, opens: 1 }, false)).toBe("never");
  });

  test("an opening records the newest slide version and counts; it never moves the version back", () => {
    const s1 = markSeen(TOUR_FRESH, SMALL);
    expect(s1).toEqual({ v: 1, seen: "2.7.2", opens: 1 });
    expect(markSeen({ v: 1, seen: "3.1.0", opens: 4 }, SMALL)).toEqual({ v: 1, seen: "3.1.0", opens: 5 });
    expect(markSeen({ v: 1, seen: "2.7.2-beta.3", opens: 1 }, SMALL).seen).toBe("2.7.2");
  });

  test("the New dot: before the first open, and again when newer slides ship", () => {
    expect(hasNews(SMALL, TOUR_FRESH)).toBe(true);
    expect(hasNews(SMALL, markSeen(TOUR_FRESH, SMALL))).toBe(false);
    expect(hasNews(SMALL, { v: 1, seen: "2.7.2-beta.7", opens: 1 })).toBe(true);
  });
});

describe("where an opening starts", () => {
  test("a new user starts at the collage with every slide", () => {
    expect(openPlan(SMALL, TOUR_FRESH)).toEqual({ filter: "all", start: COLLAGE_ID, fresh: [] });
  });

  test("a returning user starts at the first new slide with What's new on", () => {
    expect(openPlan(SMALL, { v: 1, seen: "2.7.2-beta.3", opens: 1 })).toEqual({ filter: "new", start: "b", fresh: ["b", "c", "d"] });
  });

  test("nothing new, or everything new: every slide from the collage, no filter offered", () => {
    expect(openPlan(SMALL, { v: 1, seen: "2.7.2", opens: 2 })).toEqual({ filter: "all", start: COLLAGE_ID, fresh: [] });
    expect(openPlan(SMALL, { v: 1, seen: "1.0.0", opens: 1 })).toEqual({ filter: "all", start: COLLAGE_ID, fresh: [] });
  });

  test("the shipped tour offers What's new to a user who saw the first Knowledge World release", () => {
    const p = openPlan(TOUR_SLIDES, { v: 1, seen: KGW_SINCE, opens: 1 });
    expect(p.filter).toBe("new");
    expect(p.fresh.length).toBeGreaterThan(0);
    expect(TOUR_SLIDES.find((s) => s.id === p.start)!.version).toBe(KGW_NEXT);
  });
});

describe("moving and loading", () => {
  test("steps stop at either end", () => {
    expect(stepIndex(0, -1, 5)).toBe(0);
    expect(stepIndex(4, 1, 5)).toBe(4);
    expect(stepIndex(2, 1, 5)).toBe(3);
    expect(stepIndex(3, 0, 0)).toBe(0);
  });

  test("only the current picture and its neighbors load", () => {
    expect(lazyIndices(0, 5)).toEqual([0, 1]);
    expect(lazyIndices(2, 5)).toEqual([2, 3, 1]);
    expect(lazyIndices(4, 5)).toEqual([4, 3]);
    expect(lazyIndices(0, 1)).toEqual([0]);
  });
});
