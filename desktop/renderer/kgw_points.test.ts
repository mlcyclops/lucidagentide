// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-WORLDS.KG11 (ADR-0716): the points model: what each deed is worth, idempotent awards, the capped key list and log,
// the six tiers with their cumulative perks and fixed reward ids, claims and the tolerant save.

import { describe, expect, test } from "bun:test";
import {
  award, claim, DEFAULT_POINTS, LOG_MAX, nextTier, PERK_TEXT, parsePoints, perks, POINTS_KEY, POINTS_MAX, pointsFor, SEEN_MAX, tierOf, TIERS,
  unclaimed, type PerkId, type PointsEvent, type PointsSave, type TierId,
} from "./kgw_points.ts";
import { NAME_MAX } from "./kgw_tackle.ts";

const fresh = (): PointsSave => parsePoints(null);
const withPoints = (points: number): PointsSave => ({ ...fresh(), points });
const tier = (id: TierId) => {
  const t = TIERS.find((x) => x.id === id);
  if (!t) throw new Error(`no tier ${id}`);
  return t;
};

describe("pointsFor", () => {
  test("catches by rarity, a monster 250, the first of a species +10", () => {
    const c = (rarity: "common" | "uncommon" | "rare" | "legendary", monster = false, first = false): number =>
      pointsFor({ kind: "catch", rarity, monster, first }).pts;
    expect(c("common")).toBe(5);
    expect(c("uncommon")).toBe(10);
    expect(c("rare")).toBe(25);
    expect(c("legendary")).toBe(60);
    expect(c("legendary", true)).toBe(250);
    expect(c("common", true)).toBe(250);
    expect(c("common", false, true)).toBe(15);
    expect(c("rare", false, true)).toBe(35);
    expect(c("legendary", true, true)).toBe(260);
    expect(pointsFor({ kind: "catch", rarity: "rare", monster: false, first: false }).label).toBe("Rare catch");
  });

  test("forging, crafting, notes, the secret, caches, crowns and grooming", () => {
    expect(pointsFor({ kind: "forge-lure", quality: 0.5 }).pts).toBe(15);
    expect(pointsFor({ kind: "forge-lure", quality: 0.79 }).pts).toBe(15);
    expect(pointsFor({ kind: "forge-lure", quality: 0.8 }).pts).toBe(20);
    expect(pointsFor({ kind: "forge-lure", quality: 1 }).pts).toBe(20);
    expect(pointsFor({ kind: "forge-lure", quality: Number.NaN }).pts).toBe(15);
    expect(pointsFor({ kind: "craft-rod" }).pts).toBe(20);
    expect(pointsFor({ kind: "note" }).pts).toBe(30);
    expect(pointsFor({ kind: "secret" }).pts).toBe(100);
    expect(pointsFor({ kind: "cache" }).pts).toBe(40);
    expect(pointsFor({ kind: "crown", tree: "3" }).pts).toBe(25);
    expect(pointsFor({ kind: "groom-done" }).pts).toBe(20);
  });

  test("treasures by rarity", () => {
    expect(pointsFor({ kind: "treasure", rarity: "common" }).pts).toBe(10);
    expect(pointsFor({ kind: "treasure", rarity: "uncommon" }).pts).toBe(20);
    expect(pointsFor({ kind: "treasure", rarity: "rare" }).pts).toBe(40);
    expect(pointsFor({ kind: "treasure", rarity: "legendary" }).pts).toBe(80);
  });

  test("groom accepted: 5 each, at most 100, junk counts are 0", () => {
    const g = (count: number): number => pointsFor({ kind: "groom-accepted", count }).pts;
    expect(g(1)).toBe(5);
    expect(g(7)).toBe(35);
    expect(g(20)).toBe(100);
    expect(g(21)).toBe(100);
    expect(g(1000)).toBe(100);
    expect(g(0)).toBe(0);
    expect(g(-4)).toBe(0);
    expect(g(Number.NaN)).toBe(0);
    expect(g(Number.POSITIVE_INFINITY)).toBe(0);
  });

  test("every label is short and has no long dashes", () => {
    const all: PointsEvent[] = [
      { kind: "catch", rarity: "common", monster: false, first: true }, { kind: "catch", rarity: "legendary", monster: true, first: false },
      { kind: "forge-lure", quality: 0.9 }, { kind: "craft-rod" }, { kind: "note" }, { kind: "secret" }, { kind: "treasure", rarity: "rare" },
      { kind: "cache" }, { kind: "crown", tree: "0" }, { kind: "groom-done" }, { kind: "groom-accepted", count: 3 },
    ];
    for (const e of all) {
      const { label, pts } = pointsFor(e);
      expect(pts).toBeGreaterThan(0);
      expect(label.length).toBeGreaterThan(0);
      expect(label.length).toBeLessThanOrEqual(80);
      expect(label).not.toMatch(/[\u2013\u2014]/);
    }
  });
});

describe("award", () => {
  test("adds points, logs the award, does not mutate the input", () => {
    const s = fresh();
    const r = award(s, { kind: "catch", rarity: "rare", monster: false, first: false }, "catch:1", 1000);
    expect(r.pts).toBe(25);
    expect(r.label).toBe("Rare catch");
    expect(r.save.points).toBe(25);
    expect(r.save.seen).toEqual(["catch:1"]);
    expect(r.save.log).toEqual([{ at: 1000, label: "Rare catch", pts: 25 }]);
    expect(r.tierUp).toBeNull();
    expect(s).toEqual(fresh());
    expect(DEFAULT_POINTS).toEqual({ v: 1, points: 0, seen: [], log: [], claimed: [] });
  });

  test("idempotent by key: the same key twice adds nothing", () => {
    const a = award(fresh(), { kind: "note" }, "note:bell-echo", 1);
    const b = award(a.save, { kind: "note" }, "note:bell-echo", 2);
    expect(b.pts).toBe(0);
    expect(b.save).toBe(a.save);
    expect(b.save.points).toBe(30);
    expect(b.tierUp).toBeNull();
    const c = award(b.save, { kind: "note" }, "note:fire-story", 3);
    expect(c.pts).toBe(30);
    expect(c.save.points).toBe(60);
  });

  test("a deed worth 0 does not burn its key", () => {
    const a = award(fresh(), { kind: "groom-accepted", count: 0 }, "groom:job1", 1);
    expect(a.pts).toBe(0);
    expect(a.save.seen).toEqual([]);
    const b = award(a.save, { kind: "groom-accepted", count: 2 }, "groom:job1", 2);
    expect(b.pts).toBe(10);
  });

  test("harmonica: 40 first, 10 for a later run at 90%+, 0 below", () => {
    expect(pointsFor({ kind: "harmonica", acc: 0.95, first: true })).toEqual({ pts: 40, label: "Mastered a song" });
    expect(pointsFor({ kind: "harmonica", acc: 0.9, first: false })).toEqual({ pts: 10, label: "Played a song well" });
    expect(pointsFor({ kind: "harmonica", acc: 0.89, first: false }).pts).toBe(0);
    expect(pointsFor({ kind: "harmonica", acc: Number.NaN, first: false }).pts).toBe(0);
  });

  test("a harmonica run below 90% does not burn its key", () => {
    const a = award(fresh(), { kind: "harmonica", acc: 0.5, first: false }, "harmonica:song1:1", 1);
    expect(a.pts).toBe(0);
    expect(a.save.seen).toEqual([]);
    const b = award(a.save, { kind: "harmonica", acc: 0.92, first: true }, "harmonica:song1:1", 2);
    expect(b.pts).toBe(40);
    expect(b.label).toBe("Mastered a song");
  });

  test("seen keeps the newest 4000 keys, the log the newest 50", () => {
    let s = fresh();
    for (let i = 0; i < SEEN_MAX + 25; i++) s = award(s, { kind: "catch", rarity: "common", monster: false, first: false }, `k${i}`, i).save;
    expect(SEEN_MAX).toBe(4000);
    expect(LOG_MAX).toBe(50);
    expect(s.seen.length).toBe(4000);
    expect(s.seen[0]).toBe("k25");
    expect(s.seen[s.seen.length - 1]).toBe(`k${SEEN_MAX + 24}`);
    expect(s.log.length).toBe(50);
    expect(s.log[0]?.at).toBe(SEEN_MAX + 25 - 50);
    expect(s.log[49]?.at).toBe(SEEN_MAX + 24);
    expect(s.points).toBe(5 * (SEEN_MAX + 25));
    // an evicted key may award again; a kept one may not
    expect(award(s, { kind: "catch", rarity: "common", monster: false, first: false }, "k0", 0).pts).toBe(5);
    expect(award(s, { kind: "catch", rarity: "common", monster: false, first: false }, "k25", 0).pts).toBe(0);
  });

  test("tierUp when an award crosses a tier's min, and only once", () => {
    let s = withPoints(140);
    const a = award(s, { kind: "craft-rod" }, "rod:1", 1);
    expect(a.save.points).toBe(160);
    expect(a.tierUp?.id).toBe("angler");
    s = a.save;
    const b = award(s, { kind: "craft-rod" }, "rod:2", 2);
    expect(b.tierUp).toBeNull();
    const again = award(b.save, { kind: "craft-rod" }, "rod:2", 3);
    expect(again.tierUp).toBeNull();
  });

  test("landing exactly on a min is a tier up; one below is not", () => {
    expect(award(withPoints(130), { kind: "craft-rod" }, "x", 0).tierUp?.id).toBe("angler");
    expect(award(withPoints(129), { kind: "craft-rod" }, "x", 0).tierUp).toBeNull();
  });

  test("an award crossing two tiers reports the highest", () => {
    const r = award(withPoints(140), { kind: "catch", rarity: "legendary", monster: true, first: true }, "m", 0);
    expect(r.save.points).toBe(400);
    expect(r.tierUp?.id).toBe("guide");
    expect(unclaimed(r.save).map((t) => t.id)).toEqual(["angler", "guide"]);
    const r2 = award(withPoints(380), { kind: "groom-accepted", count: 40 }, "g", 0);
    expect(r2.save.points).toBe(480);
    expect(r2.tierUp?.id).toBe("guide");
  });

  test("points stop at the ceiling", () => {
    const r = award(withPoints(POINTS_MAX - 3), { kind: "secret" }, "s", 0);
    expect(r.save.points).toBe(POINTS_MAX);
  });
});

describe("tiers", () => {
  test("ids, labels, mins and perks as listed", () => {
    expect(TIERS.map((t) => t.id)).toEqual(["deckhand", "angler", "guide", "captain", "legend", "leviathan-master"]);
    expect(TIERS.map((t) => t.label)).toEqual(["Deckhand", "Angler", "Guide", "Captain", "Legend", "Leviathan Master"]);
    expect(TIERS.map((t) => t.min)).toEqual([0, 150, 400, 900, 1800, 3500]);
    expect(TIERS.map((t) => [...t.perks])).toEqual([[], ["pack-plus-one"], ["bite-sense"], ["climb-sense"], ["deep-groom"], ["leviathan-pair"]]);
    for (const t of TIERS) {
      expect(t.blurb.length).toBeGreaterThan(0);
      expect(`${t.label} ${t.blurb}`).not.toMatch(/[\u2013\u2014]/);
    }
    for (const k of Object.keys(PERK_TEXT) as PerkId[]) expect(PERK_TEXT[k]).not.toMatch(/[\u2013\u2014]/);
    expect(POINTS_KEY).toBe("lucid.kgw.points.v1");
  });

  test("tierOf and nextTier at the boundaries", () => {
    expect(tierOf(0).id).toBe("deckhand");
    expect(tierOf(149).id).toBe("deckhand");
    expect(tierOf(150).id).toBe("angler");
    expect(tierOf(399).id).toBe("angler");
    expect(tierOf(400).id).toBe("guide");
    expect(tierOf(899).id).toBe("guide");
    expect(tierOf(900).id).toBe("captain");
    expect(tierOf(1799).id).toBe("captain");
    expect(tierOf(1800).id).toBe("legend");
    expect(tierOf(3499).id).toBe("legend");
    expect(tierOf(3500).id).toBe("leviathan-master");
    expect(tierOf(POINTS_MAX).id).toBe("leviathan-master");
    expect(tierOf(-5).id).toBe("deckhand");
    expect(tierOf(Number.NaN).id).toBe("deckhand");
    expect(nextTier(0)?.id).toBe("angler");
    expect(nextTier(149)?.id).toBe("angler");
    expect(nextTier(150)?.id).toBe("guide");
    expect(nextTier(1800)?.id).toBe("leviathan-master");
    expect(nextTier(3499)?.id).toBe("leviathan-master");
    expect(nextTier(3500)).toBeNull();
  });

  test("perks are cumulative", () => {
    expect([...perks(0)]).toEqual([]);
    expect([...perks(149)]).toEqual([]);
    expect([...perks(150)]).toEqual(["pack-plus-one"]);
    expect([...perks(400)].sort()).toEqual(["bite-sense", "pack-plus-one"]);
    expect([...perks(900)].sort()).toEqual(["bite-sense", "climb-sense", "pack-plus-one"]);
    expect(perks(1800).has("deep-groom")).toBe(true);
    expect(perks(1799).has("deep-groom")).toBe(false);
    expect(perks(3500).size).toBe(5);
    expect(perks(3499).has("leviathan-pair")).toBe(false);
  });

  test("rewards: fixed ids, kinds, names, counts and builds", () => {
    expect(tier("deckhand").reward).toBeNull();
    const angler = tier("angler").reward;
    expect(angler?.kind).toBe("lure");
    if (angler?.kind === "lure") {
      expect(angler.design.id).toBe("lure:tier-angler");
      expect(angler.design.name).toBe("Angler's Copper Spinner");
      expect(angler.design.build.kind).toBe("spinner");
      expect(angler.count).toBe(6);
    }
    const guide = tier("guide").reward;
    expect(guide?.kind).toBe("rod");
    if (guide?.kind === "rod") {
      expect(guide.design.id).toBe("rod:tier-guide");
      expect(guide.design.name).toBe("Guide's Ash Fly Rod");
      expect(guide.design.build.reel).toBe("fly");
      expect(guide.design.build.power).toBe("light");
    }
    const captain = tier("captain").reward;
    expect(captain?.kind).toBe("lure");
    if (captain?.kind === "lure") {
      expect(captain.design.id).toBe("lure:tier-captain");
      expect(captain.design.name).toBe("Captain's Deep Diver");
      expect(captain.design.build.kind).toBe("crankbait");
      expect(captain.design.build.size).toBe("large");
      expect(captain.count).toBe(5);
    }
    const legend = tier("legend").reward;
    expect(legend?.kind).toBe("rod");
    if (legend?.kind === "rod") {
      expect(legend.design.id).toBe("rod:tier-legend");
      expect(legend.design.name).toBe("Legend's Carbon Big-Game");
      expect(legend.design.build.blank).toBe("carbon");
      expect(legend.design.build.power).toBe("x-heavy");
      expect(legend.design.build.reel).toBe("big-game");
    }
    const levi = tier("leviathan-master").reward;
    expect(levi?.kind).toBe("lure");
    if (levi?.kind === "lure") {
      expect(levi.design.id).toBe("lure:tier-leviathan-master");
      expect(levi.design.name).toBe("Moonbone Leviathan");
      expect(levi.design.build.kind).toBe("leviathan");
      expect(levi.count).toBe(3);
    }
    for (const t of TIERS) {
      const r = t.reward;
      if (!r) continue;
      expect(r.design.id).toBe(`${r.kind}:tier-${t.id}`);
      expect(r.design.name.length).toBeLessThanOrEqual(NAME_MAX);
      expect(r.design.name).not.toMatch(/[\u2013\u2014]/);
      if (r.kind === "lure") {
        expect(r.design.quality).toBeGreaterThanOrEqual(0);
        expect(r.design.quality).toBeLessThanOrEqual(1);
      } else {
        expect(r.design.build.lengthM).toBeGreaterThanOrEqual(1.8);
        expect(r.design.build.lengthM).toBeLessThanOrEqual(3.6);
      }
      for (const hex of r.kind === "lure" ? [r.design.build.body, r.design.build.accent] : [r.design.build.color, r.design.build.wrap]) {
        expect(Number.isInteger(hex)).toBe(true);
        expect(hex).toBeGreaterThanOrEqual(0);
        expect(hex).toBeLessThanOrEqual(0xffffff);
      }
    }
  });
});

describe("unclaimed and claim", () => {
  test("reached tiers with a reward, lowest first; claim removes one at a time", () => {
    expect(unclaimed(fresh())).toEqual([]);
    expect(unclaimed(withPoints(149))).toEqual([]);
    expect(unclaimed(withPoints(150)).map((t) => t.id)).toEqual(["angler"]);
    const s = withPoints(1000);
    expect(unclaimed(s).map((t) => t.id)).toEqual(["angler", "guide", "captain"]);
    const a = claim(s, "guide");
    expect(a.claimed).toEqual(["guide"]);
    expect(unclaimed(a).map((t) => t.id)).toEqual(["angler", "captain"]);
    const b = claim(a, "angler");
    expect(b.claimed).toEqual(["angler", "guide"]);
    expect(s.claimed).toEqual([]);
  });

  test("claiming twice, an unreached tier, or the rewardless deckhand changes nothing", () => {
    const s = claim(withPoints(500), "angler");
    expect(claim(s, "angler")).toBe(s);
    expect(claim(s, "captain")).toBe(s);
    expect(claim(s, "deckhand")).toBe(s);
    expect(claim(s, "nope" as TierId)).toBe(s);
  });

  test("claims survive later awards", () => {
    const s = claim(withPoints(150), "angler");
    const r = award(s, { kind: "secret" }, "secret", 0);
    expect(r.save.claimed).toEqual(["angler"]);
    expect(unclaimed(r.save)).toEqual([]);
  });
});

describe("parsePoints", () => {
  test("junk becomes the default and never throws", () => {
    for (const v of [null, undefined, 0, 42, true, "", "not json", "{", "[]", [], [1, 2], () => 1, Symbol("x")]) {
      expect(parsePoints(v)).toEqual({ v: 1, points: 0, seen: [], log: [], claimed: [] });
    }
  });

  test("a JSON string round-trips", () => {
    let s = fresh();
    s = award(s, { kind: "catch", rarity: "legendary", monster: false, first: true }, "c1", 10).save;
    s = award(s, { kind: "secret" }, "secret", 20).save;
    s = claim(s, "angler");
    expect(parsePoints(JSON.stringify(s))).toEqual(s);
    expect(parsePoints(s)).toEqual(s);
  });

  test("negative, fractional, huge and non-finite points are clamped", () => {
    expect(parsePoints({ points: -50 }).points).toBe(0);
    expect(parsePoints({ points: 12.9 }).points).toBe(12);
    expect(parsePoints({ points: 1e30 }).points).toBe(POINTS_MAX);
    expect(parsePoints({ points: "500" }).points).toBe(0);
    expect(parsePoints(JSON.stringify({ points: 1e400 })).points).toBe(0);
  });

  test("seen: non-strings and duplicates dropped, the newest 4000 kept", () => {
    expect(parsePoints({ seen: ["a", 3, null, "", "b", "a"] }).seen).toEqual(["b", "a"]);
    const many = Array.from({ length: SEEN_MAX + 10 }, (_, i) => `k${i}`);
    const p = parsePoints({ seen: many });
    expect(p.seen.length).toBe(SEEN_MAX);
    expect(p.seen[0]).toBe("k10");
    expect(parsePoints({ seen: ["x".repeat(300)] }).seen).toEqual([]);
  });

  test("log: bad entries dropped, values cleaned, the newest 50 kept", () => {
    const p = parsePoints({ log: [{ at: 5, label: "Rare catch", pts: 25 }, { at: 6, pts: 3 }, "junk", { at: -1, label: "x".repeat(200), pts: -7 }] });
    expect(p.log.length).toBe(2);
    expect(p.log[0]).toEqual({ at: 5, label: "Rare catch", pts: 25 });
    expect(p.log[1]?.at).toBe(0);
    expect(p.log[1]?.pts).toBe(0);
    expect(p.log[1]?.label.length).toBe(80);
    const long = parsePoints({ log: Array.from({ length: 70 }, (_, i) => ({ at: i, label: "Cache", pts: 40 })) });
    expect(long.log.length).toBe(LOG_MAX);
    expect(long.log[0]?.at).toBe(20);
    expect(long.log[LOG_MAX - 1]?.at).toBe(69);
  });

  test("claimed: unknown and rewardless ids dropped, deduped, in tier order", () => {
    const p = parsePoints({ points: 4000, claimed: ["legend", "bogus", "angler", "deckhand", 7, "angler"] });
    expect(p.claimed).toEqual(["angler", "legend"]);
  });
});
