// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-WORLDS.KG7 (ADR-0713): fishing's pure half: the species tables, a fight to landing, a snap, slack, the predator
// (cut in time, too late) and the catch log.

import { describe, expect, test } from "bun:test";
import {
  cast, CAST_MAX, CAST_MIN, cut, hook, LINE_MAX, newFishing, parseCatchLog, pickSpecies, PREDATOR, predatorChance, recordCatch, reelIn,
  speciesById, SPECIES, step, strike, STYLES, type FishState, type Rand,
} from "./kgw_fishing_model.ts";

const DT = 0.05;
const fixed = (x: number): Rand => () => x;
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

/** Step the waiting bobber until something other than waiting or a nibble happens. */
function untilBite(s: FishState, rand: Rand): { s: FishState; nibbled: boolean } {
  let nibbled = false;
  for (let i = 0; i < 2000 && (s.phase === "waiting" || s.phase === "nibble"); i++) {
    s = step(s, DT, false, rand);
    if (s.ev.includes("nibble")) nibbled = true;
  }
  return { s, nibbled };
}

/** A careful angler: reels while the line is below 0.6, lets go above it. */
const careful = (s: FishState): boolean => s.tension < 0.6;

function fishOut(s: FishState, rand: Rand, reel: (s: FishState) => boolean, until: (s: FishState) => boolean = () => false): FishState {
  for (let i = 0; i < 6000 && s.phase === "hooked" && !until(s); i++) s = step(s, DT, reel(s), rand);
  return s;
}

describe("species", () => {
  test("every style has seven valid species, one legendary, every rarity", () => {
    for (const style of STYLES) {
      const list = SPECIES[style];
      expect(list.length).toBe(7);
      expect(new Set(list.map((f) => f.id)).size).toBe(7);
      expect(list.filter((f) => f.rarity === "legendary").length).toBe(1);
      for (const r of ["common", "uncommon", "rare", "legendary"] as const) expect(list.some((f) => f.rarity === r)).toBe(true);
      for (const f of list) {
        expect(f.id).toMatch(/^[a-z][a-z-]{2,40}$/);
        expect(f.name.length).toBeGreaterThan(2);
        expect(f.min).toBeGreaterThan(0);
        expect(f.max).toBeGreaterThan(f.min);
        expect(f.fight).toBeGreaterThanOrEqual(0);
        expect(f.fight).toBeLessThanOrEqual(1);
        expect(Number.isInteger(f.color) && f.color >= 0 && f.color <= 0xffffff).toBe(true);
        expect(f.note.length).toBeGreaterThan(10);
        expect(`${f.name} ${f.note}`).not.toMatch(/[\u2013\u2014]/);
        expect(speciesById(f.id)).toEqual(f);
        expect(predatorChance(f, f.min)).toBeGreaterThanOrEqual(0.1);
        expect(predatorChance(f, f.max)).toBeLessThanOrEqual(0.3);
      }
    }
    expect(PREDATOR).toEqual({ florida: "alligator", ozarks: "otter", island: "shark" });
    expect(speciesById("nope")).toBeNull();
  });

  test("a top roll on a far cast is the legendary; a low roll a common fish", () => {
    for (const style of STYLES) {
      expect(pickSpecies(style, fixed(0.9999), 1).rarity).toBe("legendary");
      expect(pickSpecies(style, fixed(0), 0).rarity).toBe("common");
    }
  });
});

describe("the cast and the bite", () => {
  test("the charge sets the distance; a nibble comes before the bite; the strike window passes", () => {
    const r = fixed(0.5);
    expect(cast(newFishing("florida"), 0, r).cast).toBe(CAST_MIN);
    expect(cast(newFishing("florida"), 1, r).cast).toBe(CAST_MAX);
    const s = cast(newFishing("florida"), 0.5, r);
    expect(s.phase).toBe("waiting");
    expect(s.ev).toEqual(["cast"]);
    expect(s.wait).toBeGreaterThanOrEqual(3);
    expect(s.wait).toBeLessThanOrEqual(12);
    const { s: bit, nibbled } = untilBite(s, r);
    expect(nibbled).toBe(true);
    expect(bit.phase).toBe("bite");
    expect(bit.ev).toContain("bite");
    let late = bit;
    for (let i = 0; i < 100 && late.phase === "bite"; i++) late = step(late, DT, false, r);
    expect(late.phase).toBe("lost");
    expect(late.loss).toBe("missed");
  });

  test("an early strike only makes the fish shy; reeling in cancels the cast", () => {
    const r = fixed(0.5);
    const s = cast(newFishing("ozarks"), 0.5, r);
    const early = strike(s, r);
    expect(early.phase).toBe("waiting");
    expect(early.ev).toEqual(["early"]);
    expect(early.wait).toBeGreaterThan(s.wait);
    const back = reelIn(early);
    expect(back.phase).toBe("idle");
    expect(cast(back, 0.2, r).phase).toBe("waiting");
  });
});

describe("the fight", () => {
  test("a careful angler lands the fish", () => {
    const r = fixed(0.5);
    const { s: bit } = untilBite(cast(newFishing("florida"), 0.5, r), r);
    const hooked = strike(bit, r);
    expect(hooked.phase).toBe("hooked");
    expect(hooked.ev).toEqual(["hook"]);
    const f = hooked.species;
    expect(f).not.toBeNull();
    expect(SPECIES.florida).toContain(f!);
    expect(hooked.lb).toBeGreaterThanOrEqual(f!.min);
    expect(hooked.lb).toBeLessThanOrEqual(f!.max);
    expect(hooked.predatorAt).toBeNull();
    let maxT = 0;
    let s = hooked;
    for (let i = 0; i < 6000 && s.phase === "hooked"; i++) {
      s = step(s, DT, careful(s), r);
      maxT = Math.max(maxT, s.tension);
    }
    expect(s.phase).toBe("landed");
    expect(s.ev).toContain("land");
    expect(s.loss).toBeNull();
    expect(maxT).toBeLessThan(1);
    expect(s.species).toBe(f);
  });

  test("reeling straight through a strong fish's run snaps the line", () => {
    const r = fixed(0.5);
    const tarpon = speciesById("tarpon")!;
    const s = fishOut(hook(cast(newFishing("island"), 1, r), tarpon, 90, r), r, () => true);
    expect(s.phase).toBe("lost");
    expect(s.loss).toBe("snap");
    expect(s.ev).toContain("snap");
  });

  test("never reeling lets the fish shake loose", () => {
    const r = fixed(0.5);
    const s = fishOut(hook(cast(newFishing("florida"), 0.5, r), speciesById("bluegill")!, 0.8, r), r, () => false);
    expect(s.phase).toBe("lost");
    expect(s.loss).toBe("slack");
    expect(s.ev).toContain("slack");
    expect(s.dist).toBeLessThan(LINE_MAX);
  });
});

describe("the predator", () => {
  function predatorFight(): FishState {
    const r = fixed(0.01);
    const s = hook(cast(newFishing("florida"), 1, r), speciesById("largemouth-bass")!, 8, r);
    expect(s.predatorAt).not.toBeNull();
    return s;
  }

  test("cutting the line in time frees the fish and sends the predator off", () => {
    const r = fixed(0.01);
    let warned = false;
    const s = fishOut(predatorFight(), r, careful, (x) => {
      if (x.ev.includes("warn")) warned = true;
      return x.predator?.phase === "near";
    });
    expect(warned).toBe(true);
    expect(s.phase).toBe("hooked");
    expect(s.predator).toEqual({ kind: "alligator", phase: "near", t: 0 });
    const freed = cut(s);
    expect(freed.phase).toBe("lost");
    expect(freed.loss).toBe("cut");
    expect(freed.ev).toEqual(["cut"]);
    expect(freed.predator?.phase).toBe("leave");
    // the rod keeps its lure: a new cast works right away
    expect(cast(freed, 0.5, r).phase).toBe("waiting");
  });

  test("too late, the predator takes the fish and the line", () => {
    const r = fixed(0.01);
    const near = fishOut(predatorFight(), r, careful, (x) => x.predator?.phase === "near");
    expect(near.phase).toBe("hooked");
    const s = fishOut(near, r, () => false);
    expect(s.phase).toBe("lost");
    expect(s.loss).toBe("taken");
    expect(s.ev).toContain("taken");
    expect(s.predator?.phase).toBe("strike");
    // the strike plays out, then the predator is gone
    let after = s;
    for (let i = 0; i < 200; i++) after = step(after, DT, false, r);
    expect(after.predator).toBeNull();
  });

  test("a predator comes for roughly one fight in ten to one in five", () => {
    const rand = seeded(7);
    let fights = 0, came = 0;
    for (let n = 0; n < 500; n++) {
      const style = STYLES[n % 3]!;
      const { s: bit } = untilBite(cast(newFishing(style), rand(), rand), rand);
      let s = strike(bit, rand);
      if (s.phase !== "hooked") continue;
      fights++;
      let seen = false;
      for (let i = 0; i < 6000 && s.phase === "hooked"; i++) {
        s = step(s, DT, careful(s), rand);
        if (s.ev.includes("warn")) seen = true;
      }
      if (seen) came++;
    }
    expect(fights).toBe(500);
    const rate = came / fights;
    expect(rate).toBeGreaterThan(0.05);
    expect(rate).toBeLessThan(0.25);
  });
});

describe("the catch log", () => {
  test("parseCatchLog keeps known species with sane entries and drops junk", () => {
    for (const junk of [null, undefined, 42, "junk", "[1,2]", [], true]) expect(parseCatchLog(junk)).toEqual({});
    const good = { count: 2, best: 4.5, first: 1000 };
    const log = parseCatchLog({
      "largemouth-bass": good,
      nope: good,
      bluegill: { count: -1, best: 1, first: 0 },
      "red-snapper": { count: 1.5, best: 3, first: 0 },
      walleye: { count: 1, best: Number.NaN, first: 0 },
      tarpon: "x",
      grouper: [good],
      "moon-marlin": { count: 1, best: 300, first: -5 },
    });
    expect(log).toEqual({ "largemouth-bass": good });
    expect(parseCatchLog(JSON.stringify({ walleye: { count: 3, best: 6.2, first: 5 } }))).toEqual({ walleye: { count: 3, best: 6.2, first: 5 } });
  });

  test("recordCatch counts, keeps the best and the first time; junk changes nothing", () => {
    let log = recordCatch({}, { species: "walleye", lb: 3.1 }, 100);
    expect(log).toEqual({ walleye: { count: 1, best: 3.1, first: 100 } });
    log = recordCatch(log, { species: "walleye", lb: 2 }, 200);
    log = recordCatch(log, { species: "walleye", lb: 7.4 }, 300);
    expect(log.walleye).toEqual({ count: 3, best: 7.4, first: 100 });
    expect(recordCatch(log, { species: "nope", lb: 1 }, 400)).toBe(log);
    expect(recordCatch(log, { species: "walleye", lb: Number.NaN }, 400)).toBe(log);
    expect(parseCatchLog(JSON.parse(JSON.stringify(log)))).toEqual(log);
  });
});
