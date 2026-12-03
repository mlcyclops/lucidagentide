// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-WORLDS.KG16 (ADR-0721): the campfire roast's pure half: the larder (parsing, limits, ids), the cook's timing and
// grades, flare-ups by hand only, and the odds of a find inside a meal.

import { describe, expect, test } from "bun:test";
import { COOK_SECTORS, type CookGrade, type LarderItem } from "./kgw_camp_types.ts";
import {
  addFood, cookSeconds, COOK_PREFS_KEY, DEFAULT_COOK_PREFS, doneness, eatFind, EMPTY_LARDER, FIND_TABLE, findChance, fishFood, gameFood,
  LARDER_KEY, LARDER_MAX, newCook, parseCookPrefs, parseLarder, spitView, stepCook, takeFood, takeOff, type CookState, type LarderSave,
} from "./kgw_cook.ts";
import { MONSTERS, SPECIES, type Rand } from "./kgw_fishing_model.ts";

const DT = 1 / 60;
/** A seeded 0..1 stream (mulberry32). */
function seeded(seed: number): Rand {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

const bass = SPECIES.florida[0]!;
const fishItem = (lb = 1, o: Partial<LarderItem> = {}): LarderItem =>
  ({ id: "k1", kind: "fish", species: bass.id, name: bass.name, lb, rarity: "common", style: "florida", at: 1, ...o });
const gameItem = (lb = 1, o: Partial<LarderItem> = {}): LarderItem =>
  ({ id: "k2", ...gameFood("turkey", lb, "ozarks", 1), ...o });

const LIT = { lit: true, turn: false, raised: false };

/** Step a roast for `secs` seconds with a fixed input. */
function roast(s: CookState, secs: number, i = LIT, rand: Rand = seeded(1)): CookState {
  for (let t = 0; t < secs - 1e-9; t += DT) stepCook(s, DT, i, rand);
  return s;
}

/** Seconds until the mean dose reaches 1. */
function timeToDone(s: CookState, i = LIT): number {
  const rand = seeded(2);
  for (let n = 0; n < 60 * 600; n++) {
    if (doneness(s).mean >= 1) return s.t;
    stepCook(s, DT, i, rand);
  }
  return Infinity;
}

describe("the larder", () => {
  test("keys", () => {
    expect(LARDER_KEY).toBe("lucid.kgw.larder.v1");
    expect(COOK_PREFS_KEY).toBe("lucid.kgw.cookpro.v1");
    expect(LARDER_MAX).toBe(12);
  });

  test("parseLarder drops garbage and never throws", () => {
    for (const junk of [null, undefined, 3, "nope", "{", "[]", [], {}, { items: 5 }, { items: [null, 1, "x"] }]) {
      expect(parseLarder(junk).items).toEqual([]);
    }
    const good = fishItem(2.5);
    const bad: unknown[] = [
      { ...good, id: "x1" }, { ...good, id: "k" }, { ...good, kind: "rock" }, { ...good, species: "nope" },
      { ...good, species: MONSTERS.florida[0]!.id }, { ...good, lb: 0 }, { ...good, lb: -1 }, { ...good, lb: Number.NaN },
      { ...good, rarity: "mythic" }, { ...good, style: "mars" }, { ...good, name: "" }, { ...good, at: "today" },
      { ...gameItem(), species: "dragon" },
    ];
    const s = parseLarder({ v: 1, items: [good, ...bad, { ...good }, gameItem()] });
    expect(s.items.map((i) => i.id)).toEqual(["k1", "k2"]);
    expect(parseLarder(JSON.stringify(s))).toEqual(s);
  });

  test("parseLarder keeps at most LARDER_MAX", () => {
    const items = Array.from({ length: 20 }, (_, n) => fishItem(1, { id: `k${n.toString(36)}` }));
    expect(parseLarder({ v: 1, items }).items.length).toBe(LARDER_MAX);
  });

  test("addFood gives unique ids and refuses when full", () => {
    let s: LarderSave = EMPTY_LARDER;
    const f = fishFood({ species: bass.id, lb: 1.2 }, "florida", 5)!;
    // a stuck rand still gives unique ids
    const stuck: Rand = () => 0.5;
    for (let n = 0; n < LARDER_MAX; n++) {
      const r = addFood(s, f, n % 2 ? stuck : seeded(n));
      expect(r.item).not.toBeNull();
      s = r.save;
    }
    expect(new Set(s.items.map((i) => i.id)).size).toBe(LARDER_MAX);
    for (const i of s.items) expect(i.id).toMatch(/^k[0-9a-z]+$/);
    const full = addFood(s, f, seeded(99));
    expect(full.item).toBeNull();
    expect(full.save).toBe(s);
    expect(parseLarder(JSON.parse(JSON.stringify(s)) as unknown).items.length).toBe(LARDER_MAX);
  });

  test("takeFood removes one item", () => {
    const a = addFood(EMPTY_LARDER, gameFood("deer", 120, "ozarks", 1), seeded(3));
    const b = addFood(a.save, gameFood("rabbit", 3, "ozarks", 2), seeded(4));
    const t = takeFood(b.save, a.item!.id);
    expect(t.item?.species).toBe("deer");
    expect(t.save.items.map((i) => i.species)).toEqual(["rabbit"]);
    expect(takeFood(t.save, "k404").item).toBeNull();
  });

  test("fishFood names the species and refuses monsters", () => {
    const f = fishFood({ species: bass.id, lb: 3 }, "florida", 7);
    expect(f).toEqual({ kind: "fish", species: bass.id, name: bass.name, lb: 3, rarity: bass.rarity, style: "florida", at: 7 });
    for (const m of MONSTERS.florida) expect(fishFood({ species: m.id, lb: 300 }, "florida", 7)).toBeNull();
    expect(fishFood({ species: "nope", lb: 1 }, "florida", 7)).toBeNull();
  });

  test("gameFood names the animal", () => {
    expect(gameFood("deer", 150, "ozarks", 1).name).toBe("White-tailed deer");
    expect(gameFood("turkey", 15, "florida", 1).name).toBe("Wild turkey");
    expect(gameFood("rabbit", 3, "island", 1).name).toBe("Cottontail rabbit");
    expect(gameFood("boar", 150, "island", 1).name).toBe("Wild boar");
    expect(gameFood("fowl", 3, "island", 1).name).toBe("Jungle fowl");
    expect(gameFood("deer", 180, "ozarks", 1, "legendary").rarity).toBe("legendary");
  });
});

describe("the roast", () => {
  test("a 1 lb fish turned for me is done in about 18 s", () => {
    const t = timeToDone(newCook(fishItem(1), { manual: false }));
    expect(Math.abs(t - 18) / 18).toBeLessThan(0.15);
  });

  test("the time scales by the cube root of the weight; game is slower", () => {
    const t8 = timeToDone(newCook(fishItem(8), { manual: false }));
    expect(Math.abs(t8 - 36) / 36).toBeLessThan(0.15);
    const g = timeToDone(newCook(gameItem(1), { manual: false }));
    expect(g).toBeGreaterThan(timeToDone(newCook(fishItem(1), { manual: false })) * 1.25);
    expect(cookSeconds({ kind: "game", lb: 1 })).toBeCloseTo(18 * 1.4, 6);
  });

  test("raised halves the heat; an unlit fire cooks nothing", () => {
    const low = roast(newCook(fishItem(1), { manual: false }), 12, { lit: true, turn: false, raised: true });
    const high = roast(newCook(fishItem(1), { manual: false }), 12);
    expect(doneness(low).mean / doneness(high).mean).toBeCloseTo(0.5, 2);
    const cold = roast(newCook(fishItem(1), { manual: false }), 12, { lit: false, turn: false, raised: false });
    expect(doneness(cold).mean).toBe(0);
  });

  test("flare-ups happen only when turned by hand", () => {
    const auto = roast(newCook(fishItem(4), { manual: false }), 60, LIT, seeded(5));
    expect(auto.flares).toBe(0);
    const hand = roast(newCook(fishItem(4), { manual: true }), 60, { lit: true, turn: true, raised: false }, seeded(5));
    expect(hand.flares).toBeGreaterThanOrEqual(4);
    expect(hand.flares).toBeLessThanOrEqual(8);
    // none over a cold fire
    expect(roast(newCook(fishItem(4), { manual: true }), 60, { lit: false, turn: true, raised: false }).flares).toBe(0);
  });

  test("a flare-up triples the heat unless the spit is raised", () => {
    const s = newCook(fishItem(1), { manual: true });
    s.nextFlare = 0.001;
    stepCook(s, DT, LIT, seeded(1));
    expect(s.flare).toBeGreaterThan(1.4);
    const before = doneness(s).mean;
    stepCook(s, 0.1, LIT, seeded(1));
    const hot = doneness(s).mean - before;
    const r = newCook(fishItem(1), { manual: true });
    r.nextFlare = 0.001;
    stepCook(r, DT, { lit: true, turn: false, raised: true }, seeded(1));
    const b2 = doneness(r).mean;
    stepCook(r, 0.1, { lit: true, turn: false, raised: true }, seeded(1));
    expect(hot / (doneness(r).mean - b2)).toBeCloseTo(6, 1);
    expect(spitView(s, true).flare).toBeGreaterThan(0);
  });

  test("by hand without turning, the side over the coals chars while the top stays raw", () => {
    const s = roast(newCook(fishItem(1), { manual: true }), 20, LIT);
    const d = doneness(s);
    expect(d.grade).toBe("charred");
    expect(d.min).toBeLessThan(0.5);
    expect(s.angle).toBe(0);
  });

  test("grades follow the thresholds", () => {
    const s = newCook(fishItem(1), { manual: false });
    const set = (v: readonly number[]): CookGrade => {
      for (let k = 0; k < COOK_SECTORS; k++) s.sectors[k] = v[k] ?? v[0]!;
      return doneness(s).grade;
    };
    expect(set([0.49, 1, 1])).toBe("raw");
    expect(set([0.5, 1, 1])).toBe("rare");
    expect(set([0.84, 1, 1])).toBe("rare");
    expect(set([0.85, 1, 1])).toBe("done");
    expect(set([0.9])).toBe("perfect");
    expect(set([1.3, 0.95])).toBe("perfect");
    expect(set([1.31, 0.95])).toBe("done");
    expect(set([1.6, 0.95])).toBe("done");
    expect(set([1.61, 0.95])).toBe("charred");
    expect(set([1.7, 0.1])).toBe("charred");
  });

  test("turned for me, taking it off at the right time is perfect; left on, it chars", () => {
    const s = newCook(fishItem(1), { manual: false });
    const rand = seeded(8);
    let grade: CookGrade = "raw";
    for (let n = 0; n < 60 * 60 && grade !== "perfect"; n++) {
      stepCook(s, DT, LIT, rand);
      grade = doneness(s).grade;
    }
    expect(grade).toBe("perfect");
    expect(takeOff(s)).toBe("perfect");
    roast(s, 40);
    expect(takeOff(s)).toBe("charred");
  });

  test("the spit view follows the state", () => {
    const s = roast(newCook(fishItem(1), { manual: false }), 3);
    const v = spitView(s, true);
    expect(v.food?.id).toBe("k1");
    expect(v.sectors.length).toBe(COOK_SECTORS);
    expect(v.angle).toBeCloseTo((Math.PI * 2 * 3) / 6, 1);
    expect(v.sizzle).toBeGreaterThan(0.2);
    expect(spitView(s, false).sizzle).toBe(0);
    expect(spitView(s, true)).toBe(v);
  });
});

describe("finds", () => {
  const N = 10000;
  /** The share of N meals that hold a find. */
  function rate(food: LarderItem, grade: CookGrade, seed: number): number {
    const rand = seeded(seed);
    let hits = 0;
    for (let n = 0; n < N; n++) if (eatFind(food, grade, new Set(), rand)) hits++;
    return hits / N;
  }

  test("the chances match the table within 2 points", () => {
    expect(Math.abs(rate(fishItem(), "done", 1) - 0.22)).toBeLessThan(0.02);
    expect(Math.abs(rate(gameItem(), "done", 2) - 0.3)).toBeLessThan(0.02);
    expect(Math.abs(rate(fishItem(), "perfect", 3) - 0.33)).toBeLessThan(0.02);
    expect(Math.abs(rate(fishItem(), "charred", 4) - 0.11)).toBeLessThan(0.02);
    expect(Math.abs(rate(fishItem(1, { rarity: "rare" }), "done", 5) - 0.37)).toBeLessThan(0.02);
    expect(rate(fishItem(), "raw", 6)).toBe(0);
    expect(rate(fishItem(1, { rarity: "legendary" }), "done", 7)).toBe(1);
    expect(findChance(gameItem(), "perfect")).toBeCloseTo(0.45, 6);
  });

  test("the rarity roll is 55 / 30 / 12 / 3, one step up for a legendary food", () => {
    const count = (food: LarderItem, seed: number): Record<string, number> => {
      const rand = seeded(seed);
      const c: Record<string, number> = { common: 0, uncommon: 0, rare: 0, legendary: 0 };
      let n = 0;
      while (n < N) {
        const f = eatFind(food, "done", new Set(), rand);
        if (!f) continue;
        c[f.rarity] = (c[f.rarity] ?? 0) + 1;
        n++;
      }
      return c;
    };
    const c = count(fishItem(), 11);
    expect(Math.abs(c.common! / N - 0.55)).toBeLessThan(0.02);
    expect(Math.abs(c.uncommon! / N - 0.3)).toBeLessThan(0.02);
    expect(Math.abs(c.rare! / N - 0.12)).toBeLessThan(0.02);
    expect(Math.abs(c.legendary! / N - 0.03)).toBeLessThan(0.02);
    const l = count(fishItem(1, { rarity: "legendary" }), 12);
    expect(l.common).toBe(0);
    expect(Math.abs(l.uncommon! / N - 0.55)).toBeLessThan(0.02);
    expect(Math.abs(l.legendary! / N - 0.15)).toBeLessThan(0.02);
  });

  test("every find is in its table at its rarity", () => {
    const rand = seeded(13);
    for (let n = 0; n < 2000; n++) {
      const food = n % 2 ? fishItem(1, { rarity: "legendary" }) : gameItem(1, { rarity: "legendary", species: n % 3 ? "deer" : "boar" });
      const f = eatFind(food, "perfect", new Set(), rand)!;
      const e = FIND_TABLE[food.kind].find((x) => x.item === f.item);
      expect(e?.rarity).toBe(f.rarity);
    }
  });

  test("the species' own items come first", () => {
    const rand = seeded(14);
    const turkey = gameItem(15, { rarity: "legendary" });
    const all = new Set(FIND_TABLE.game.map((e) => e.item));
    for (let n = 0; n < 2000; n++) {
      // even when owned, the turkey's own uncommon item wins
      const f = eatFind(turkey, "done", all, rand)!;
      if (f.rarity === "uncommon") expect(f.item).toBe("p:turkey-fan");
    }
    const boar = gameItem(150, { species: "boar", rarity: "legendary" });
    for (let n = 0; n < 2000; n++) {
      const f = eatFind(boar, "done", new Set(), rand)!;
      if (f.rarity === "rare") expect(f.item).toBe("p:boar-tusk");
    }
  });

  test("items not owned yet come next", () => {
    const rand = seeded(15);
    const owned = new Set(["p:old-key", "p:silver-dollar", "p:fishing-lure", "p:gold-ring", "p:message-bottle", "p:moon-pearl-oyster"]);
    const seen = new Set<string>();
    for (let n = 0; n < 3000; n++) {
      const f = eatFind(fishItem(), "perfect", owned, rand);
      if (f) seen.add(f.item);
    }
    expect([...seen].sort()).toEqual(["p:brass-compass", "p:golden-scale", "p:pocket-watch", "p:red-bobber"]);
    // everything owned: any item of the rarity
    const allOwned = new Set(FIND_TABLE.fish.map((e) => e.item));
    const any = new Set<string>();
    for (let n = 0; n < 3000; n++) {
      const f = eatFind(fishItem(), "perfect", allOwned, rand);
      if (f?.rarity === "common") any.add(f.item);
    }
    expect([...any].sort()).toEqual(["p:old-key", "p:red-bobber"]);
  });
});

describe("prefs", () => {
  test("parseCookPrefs", () => {
    expect(parseCookPrefs(null)).toEqual(DEFAULT_COOK_PREFS);
    expect(parseCookPrefs("{")).toEqual(DEFAULT_COOK_PREFS);
    expect(parseCookPrefs({ auto: "yes" })).toEqual(DEFAULT_COOK_PREFS);
    expect(parseCookPrefs({ v: 1, auto: false })).toEqual({ v: 1, auto: false });
    expect(parseCookPrefs(JSON.stringify({ v: 1, auto: false }))).toEqual({ v: 1, auto: false });
    expect(DEFAULT_COOK_PREFS.auto).toBe(true);
  });
});
