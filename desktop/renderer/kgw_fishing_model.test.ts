// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-WORLDS.KG7 (ADR-0713): fishing's pure half: the species tables, a fight to landing, a snap, slack, the predator
// (cut in time, too late) and the catch log.

import { describe, expect, test } from "bun:test";
import {
  cast, CAST_MAX, CAST_MIN, cut, hook, LINE_MAX, newFishing, parseCatchLog, pickSpecies, PREDATOR, predatorChance, recordCatch, reelIn,
  speciesById, SPECIES, step, strike, STYLES, type FishState, type Rand,
  BARE, BITE_WINDOW, castDistance, lostLure, MONSTER_CHANCE, MONSTERS, WAIT_MAX, WAIT_MIN, weighFish, type FishTackle,
} from "./kgw_fishing_model.ts";
import { DEFAULT_TACKLE, lureMods, NEUTRAL_LURE, rodMods, STARTER_ROD, tackleFor, type LureKind, type RodBuild } from "./kgw_tackle.ts";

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

  test("P-WORLDS.KG10: a monster up to 10000 lb is kept and recorded", () => {
    const nessie = { count: 1, best: 4500, first: 10 };
    expect(parseCatchLog({ "loch-ness": nessie, "king-gator": { count: 1, best: 12000, first: 0 } })).toEqual({ "loch-ness": nessie });
    expect(recordCatch({}, { species: "tiger-shark", lb: 900 }, 5)).toEqual({ "tiger-shark": { count: 1, best: 900, first: 5 } });
    expect(recordCatch({}, { species: "tiger-shark", lb: 10001 }, 5)).toEqual({});
  });
});

// ------------------------------------------------------------------------------------------------ P-WORLDS.KG10 (ADR-0715): the tackle

const LIGHT_ROD: RodBuild = { blank: "fiberglass", lengthM: 2.1, power: "light", action: "moderate", handle: "foam", reel: "spinning", color: 0x334455, wrap: 0xaa2222 };
const tackleOf = (lure: LureKind | null, rod: RodBuild | null = null): FishTackle => ({
  lure,
  mods: lure ? lureMods({ kind: lure, body: 0xc0c6cc, accent: 0, pattern: "solid", size: "medium", hooks: "single", finish: "matte" }, 0.5) : NEUTRAL_LURE,
  rod: rod ? rodMods(rod) : BARE.rod,
});
const sweep = (n: number, f: (x: number) => void): void => {
  for (let i = 0; i < n; i++) f((i + 0.5) / n);
};

describe("KG10 monsters", () => {
  test("every style has its monsters: valid, flagged, findable, never in SPECIES", () => {
    expect(MONSTERS.florida.map((f) => f.id)).toEqual(["king-gator"]);
    expect(MONSTERS.island.map((f) => f.id)).toEqual(["goliath-grouper", "tiger-shark"]);
    expect(MONSTERS.ozarks.map((f) => f.id)).toEqual(["loch-ness"]);
    for (const style of STYLES) {
      for (const f of SPECIES[style]) {
        expect(f.monster).toBeUndefined();
        expect(f.lengthM[0]).toBeGreaterThan(0);
        expect(f.lengthM[1]).toBeGreaterThan(f.lengthM[0]);
        expect(f.family.length).toBeGreaterThan(2);
      }
      for (const f of MONSTERS[style]) {
        expect(f.monster).toBe(true);
        expect(SPECIES[style]).not.toContain(f);
        expect(speciesById(f.id)).toBe(f);
        expect(f.max).toBeGreaterThan(f.min);
        expect(f.lengthM[1]).toBeGreaterThan(f.lengthM[0]);
        expect(f.note.length).toBeGreaterThan(10);
        expect(`${f.name} ${f.note}`).not.toMatch(/[\u2013\u2014]/);
      }
    }
    expect(speciesById("loch-ness")?.family).toBe("nessie");
    expect(speciesById("king-gator")?.name).toBe("Old Bonesnap");
  });

  test("lostLure: a cut, a snap or a predator takes the lure; a miss or slack line does not", () => {
    expect(lostLure("cut")).toBe(true);
    expect(lostLure("snap")).toBe(true);
    expect(lostLure("taken")).toBe(true);
    expect(lostLure("missed")).toBe(false);
    expect(lostLure("slack")).toBe(false);
    expect(lostLure(null)).toBe(false);
  });
});

describe("KG10 tackle in the trip", () => {
  test("BARE leaves the cast distance, the wait and the bite window as before", () => {
    const plain = cast(newFishing("ozarks"), 0.7, fixed(0.3));
    const bare = cast(newFishing("ozarks"), 0.7, fixed(0.3), { tackle: BARE, night: true });
    for (const s of [plain, bare]) {
      expect(s.cast).toBe(castDistance(0.7));
      expect(s.wait).toBe(WAIT_MIN + 0.3 * (WAIT_MAX - WAIT_MIN));
      expect(s.biteWindow).toBe(BITE_WINDOW);
      expect(s.tackle).toEqual(BARE);
    }
    expect(plain.nibbleAt).toBe(bare.nibbleAt);
    expect(newFishing("island").tackle).toBe(BARE);
  });

  test("the tackle is kept on the state; the rod scales the cast, the lure the wait and the window", () => {
    const tk = tackleOf("fly", { ...LIGHT_ROD, lengthM: 3.6, action: "fast" });
    const s = cast(newFishing("ozarks"), 1, fixed(0.5), { tackle: tk });
    expect(s.tackle).toBe(tk);
    expect(s.cast).toBeCloseTo(Math.min(LINE_MAX - 2, CAST_MAX * tk.rod.castK), 6);
    expect(s.cast).toBeGreaterThan(CAST_MAX);
    expect(s.biteWindow).toBeCloseTo(BITE_WINDOW * tk.mods.biteWindowK, 6);
    // the next cast without a tackle keeps it
    expect(cast(reelIn(s), 1, fixed(0.5)).tackle).toBe(tk);
    // a glow finish shortens the wait at night only
    const glow: FishTackle = { ...BARE, lure: "spoon", mods: { ...NEUTRAL_LURE, glow: true } };
    const day = cast(newFishing("florida"), 0.5, fixed(0.5), { tackle: glow });
    const night = cast(newFishing("florida"), 0.5, fixed(0.5), { tackle: glow, night: true });
    expect(night.wait).toBeCloseTo(day.wait * 0.85, 6);
  });

  test("a lure shifts the bites toward the species it likes", () => {
    const liked = new Set(["rainbow-trout", "brown-trout", "goggle-eye"]);
    let bare = 0, fly = 0;
    sweep(2000, (x) => {
      if (liked.has(pickSpecies("ozarks", fixed(x), 0.5).id)) bare++;
      if (liked.has(pickSpecies("ozarks", fixed(x), 0.5, tackleOf("fly")).id)) fly++;
    });
    // about half the bites without a lure, about three in four with the fly
    expect(fly).toBeGreaterThan(bare * 1.3);
    // a bare hook picks exactly as before
    sweep(500, (x) => expect(pickSpecies("island", fixed(x), 0.8, BARE)).toBe(pickSpecies("island", fixed(x), 0.8)));
    // no normal lure ever picks a monster
    for (const kind of ["spinner", "crankbait", "spoon", "jig", "popper", "soft-worm", "fly"] as const) {
      sweep(300, (x) => expect(pickSpecies("florida", fixed(x), 1, tackleOf(kind)).monster).toBeUndefined());
    }
  });

  test("the Leviathan lure picks a monster at MONSTER_CHANCE", () => {
    for (const style of STYLES) {
      let monsters = 0;
      const seen = new Set<string>();
      sweep(1000, (x) => {
        const f = pickSpecies(style, fixed(x), 0.5, tackleOf("leviathan"));
        if (f.monster) { monsters++; seen.add(f.id); }
      });
      expect(monsters / 1000).toBeCloseTo(MONSTER_CHANCE, 2);
      expect(seen.size).toBe(MONSTERS[style].length);
    }
    const rand = seeded(11);
    let n = 0;
    for (let i = 0; i < 3000; i++) if (pickSpecies("island", rand, 0.5, tackleOf("leviathan")).monster) n++;
    expect(n / 3000).toBeGreaterThan(MONSTER_CHANCE - 0.04);
    expect(n / 3000).toBeLessThan(MONSTER_CHANCE + 0.04);
  });

  test("a positive size bias weighs heavier fish", () => {
    const f = speciesById("largemouth-bass")!;
    expect(weighFish(f, fixed(0.5), 0.3)).toBeGreaterThan(weighFish(f, fixed(0.5)));
    expect(weighFish(f, fixed(0.5), -0.25)).toBeLessThan(weighFish(f, fixed(0.5)));
    expect(weighFish(f, fixed(0.5), 99)).toBeLessThanOrEqual(f.max);
  });

  test("a monster never draws a predator", () => {
    const r = fixed(0);
    const gator = speciesById("king-gator")!;
    const s = hook(cast(newFishing("florida"), 1, r, { tackle: tackleOf("leviathan") }), gator, 800, r);
    expect(s.predatorAt).toBeNull();
    // the same roll on a normal fish brings one
    expect(hook(cast(newFishing("florida"), 1, r), speciesById("largemouth-bass")!, 8, r).predatorAt).not.toBeNull();
    let x = s, warned = false;
    for (let i = 0; i < 400 && x.phase === "hooked"; i++) {
      x = step(x, DT, careful(x), r);
      if (x.ev.includes("warn")) warned = true;
    }
    expect(warned).toBe(false);
  });

  test("a monster on a light rod: overpowered once, and reeling straight through snaps the line", () => {
    const r = fixed(0.5);
    const tk = tackleOf("leviathan", LIGHT_ROD);
    const hooked = hook(cast(newFishing("florida"), 0.5, r, { tackle: tk }), speciesById("king-gator")!, 800, r);
    expect(hooked.ev).toEqual(["hook", "overpowered"]);
    let s = hooked, over = 0;
    for (let i = 0; i < 6000 && s.phase === "hooked"; i++) {
      s = step(s, DT, true, r);
      if (s.ev.includes("overpowered")) over++;
    }
    expect(over).toBe(0);
    expect(s.phase).toBe("lost");
    expect(s.loss).toBe("snap");
    expect(lostLure(s.loss)).toBe(true);
    // a bare rod never warns
    expect(hook(cast(newFishing("florida"), 0.5, r), speciesById("largemouth-bass")!, 8, r).ev).toEqual(["hook"]);
  });

  test("the rod's maxLb limits monsters only: the starter rod on a 600 lb Moon Marlin is not overpowered", () => {
    const r = fixed(0.5);
    const tk = tackleFor(DEFAULT_TACKLE);
    expect(tk.rod.maxLb).toBeLessThan(600);
    const s = hook(cast(newFishing("island"), 1, r, { tackle: tk }), speciesById("moon-marlin")!, 600, r);
    expect(s.ev).toEqual(["hook"]);
    let x = s;
    for (let i = 0; i < 6000 && x.phase === "hooked"; i++) {
      x = step(x, DT, careful(x), r);
      expect(x.ev).not.toContain("overpowered");
    }
  });

  test("a patient angler lands every monster on a strong rod; the starter rod loses them all", () => {
    const STRONG: RodBuild = { blank: "graphite", lengthM: 2.4, power: "x-heavy", action: "moderate", handle: "wrap", reel: "big-game", color: 0x23252a, wrap: 0xd4a83a };
    const runs = (style: (typeof STYLES)[number], id: string, rod: RodBuild, seed: number): { landed: number[]; lost: number } => {
      const rand = seeded(seed);
      const m = speciesById(id)!;
      const tackle = tackleOf("leviathan", rod);
      const landed: number[] = [];
      let lost = 0;
      for (let n = 0; n < 8; n++) {
        let s = hook(cast(newFishing(style), 0.3 + 0.6 * rand(), rand, { tackle }), m, weighFish(m, rand), rand);
        // reel while the line is under 0.62, for at most ten minutes
        for (let i = 0; i < 12000 && s.phase === "hooked"; i++) s = step(s, DT, s.tension < 0.62, rand);
        if (s.phase === "landed") landed.push(s.fightT);
        else if (s.phase === "lost") lost++;
      }
      return { landed, lost };
    };
    const where = [["florida", "king-gator"], ["island", "goliath-grouper"], ["island", "tiger-shark"], ["ozarks", "loch-ness"]] as const;
    where.forEach(([style, id], k) => {
      const strong = runs(style, id, STRONG, 100 + k);
      expect(strong.landed.length).toBeGreaterThanOrEqual(6);
      const times = [...strong.landed, ...Array.from({ length: 8 - strong.landed.length }, () => Infinity)].sort((a, b) => a - b);
      const median = (times[3]! + times[4]!) / 2;
      expect(median).toBeGreaterThanOrEqual(45);
      expect(median).toBeLessThanOrEqual(180);
      const weak = runs(style, id, STARTER_ROD.build, 200 + k);
      expect(weak.landed.length).toBe(0);
      expect(weak.lost).toBe(8);
    });
  });
});
