// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-WORLDS.KG7 (ADR-0713): fishing's pure half: the species tables, a fight to landing, a snap, slack, the predator
// (cut in time, too late) and the catch log. P-WORLDS.KG16 (ADR-0721): Easy unchanged on a seeded stream, the prefs,
// the aimed cast and hot spots, the techniques, the perfect strike, the thrown hook, drag slip and side runs.

import { describe, expect, test } from "bun:test";
import {
  cast, CAST_MAX, CAST_MIN, cut, hook, LINE_MAX, newFishing, parseCatchLog, pickSpecies, PREDATOR, predatorChance, recordCatch, reelIn,
  speciesById, SPECIES, step, strike, STYLES, type FishState, type Rand,
  BARE, BITE_WINDOW, castDistance, lostLure, MONSTER_CHANCE, MONSTERS, WAIT_MAX, WAIT_MIN, weighFish, type FishTackle,
  ADV_BITE_WINDOW, ADV_WEIGHT, applyPrefs, catchOf, DEFAULT_FISH_PREFS, favoredTechnique, FISH_PREFS_KEY, HOT_SPOTS, HOT_WAIT, hotSpotAt, likesStructure,
  onBeat, PACE_HI, PACE_LO, parseFishPrefs, PULSE, SIDE_DRAIN, suggestSpot, sweep01, SWEEP_T, tap, TECHNIQUES, weighFor,
  type FishDrag, type FishPrefs, type FishSpecies,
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

// ------------------------------------------------------------------------------------------------ P-WORLDS.KG16 (ADR-0721): Advanced

const ADV: FishPrefs = { v: 1, mode: "advanced", technique: "float", drag: 3 };
const advOf = (o: Partial<Pick<FishPrefs, "technique" | "drag">>): FishPrefs => ({ ...ADV, ...o });
/** A state with the prefs fields blanked, so states of different prefs compare on the rules alone. */
const core = (s: FishState) => ({ ...s, mode: null, technique: null, drag: null });

describe("KG16 Easy is unchanged", () => {
  test("a seeded run with mode easy steps to exactly the states of today's rules, every advanced input ignored", () => {
    // `a` is today's call sequence (no prefs, no aim, no steering); `b` is the same stream in Easy with every advanced
    // input pushed at it (an aim, taps, the reel held while waiting, a drag change and steering mid-fight)
    const easy: FishPrefs = { v: 1, mode: "easy", technique: "twitch", drag: 1 };
    let steps = 0, landed = 0;
    for (const seed of [3, 19, 77]) {
      const style = STYLES[seed % 3]!;
      const ra = seeded(seed), rb = seeded(seed);
      let a = newFishing(style), b = newFishing(style, easy);
      for (let trip = 0; trip < 6; trip++) {
        const c = ra();
        expect(rb()).toBe(c);
        a = cast(a, c, ra);
        b = cast(b, c, rb, { prefs: easy, aim: 0.8 });
        expect(core(b)).toEqual(core(a));
        for (let i = 0; i < 2000 && (a.phase === "waiting" || a.phase === "nibble"); i++) {
          a = step(a, DT, false, ra);
          b = step(tap(b, rb), DT, true, rb, 1);
          expect(core(b)).toEqual(core(a));
        }
        a = strike(a, ra);
        b = strike(b, rb);
        expect(core(b)).toEqual(core(a));
        for (let i = 0; i < 6000 && a.phase === "hooked"; i++) {
          const reel = careful(a);
          a = step(a, DT, reel, ra);
          b = step(applyPrefs(b, { ...easy, drag: 5 }), DT, reel, rb, i % 40 < 20 ? 1 : -1);
          expect(core(b)).toEqual(core(a));
          steps++;
        }
        expect(b.phase).toBe(a.phase);
        if (a.phase === "landed") landed++;
        // nothing advanced ever moved
        expect([b.aim, b.hot, b.work, b.workT, b.pace, b.perfect, b.run, b.runLeft, b.slipping]).toEqual([0, null, 0, 0, 0, false, 0, 0, false]);
      }
    }
    expect(steps).toBeGreaterThan(300);
    expect(landed).toBeGreaterThan(0);
  });

  test("Easy keeps the 1.5 s bite window, no hot spot and no perfect strike; catches say easy", () => {
    const r = fixed(0.5);
    const sunk = HOT_SPOTS.florida.find((h) => h.id === "sunken-log")!;
    const s = cast(newFishing("florida"), (sunk.dist - CAST_MIN) / (CAST_MAX - CAST_MIN), r, { aim: sunk.aim });
    expect(s.hot).toBeNull();
    expect(s.biteWindow).toBe(BITE_WINDOW);
    expect(s.wait).toBe(WAIT_MIN + 0.5 * (WAIT_MAX - WAIT_MIN));
    const { s: bit } = untilBite(s, r);
    const hooked = strike(bit, r);
    expect(hooked.ev).toEqual(["hook"]);
    expect(hooked.perfect).toBe(false);
    const done = fishOut(hooked, r, careful);
    expect(done.phase).toBe("landed");
    expect(catchOf(done)).toEqual({ species: done.species!.id, lb: done.lb, mode: "easy" });
  });
});

describe("KG16 prefs", () => {
  test("parseFishPrefs: defaults, a round trip, and garbage dropped field by field", () => {
    expect(FISH_PREFS_KEY).toBe("lucid.kgw.fishpro.v1");
    expect(DEFAULT_FISH_PREFS).toEqual({ v: 1, mode: "easy", technique: "float", drag: 3 });
    for (const junk of [null, undefined, 42, "junk", "[1]", "{", [], true]) expect(parseFishPrefs(junk)).toEqual(DEFAULT_FISH_PREFS);
    const p: FishPrefs = { v: 1, mode: "advanced", technique: "slow-roll", drag: 5 };
    expect(parseFishPrefs(p)).toEqual(p);
    expect(parseFishPrefs(JSON.stringify(p))).toEqual(p);
    expect(parseFishPrefs({ mode: "hard", technique: "jig", drag: 9 })).toEqual(DEFAULT_FISH_PREFS);
    expect(parseFishPrefs({ mode: "advanced", drag: 2.5 })).toEqual({ v: 1, mode: "advanced", technique: "float", drag: 3 });
    expect(parseFishPrefs({ v: 7, technique: "bottom", drag: 1 })).toEqual({ v: 1, mode: "easy", technique: "bottom", drag: 1 });
    expect(parseFishPrefs({ mode: "advanced", technique: "twitch", drag: "4" })).toEqual({ v: 1, mode: "advanced", technique: "twitch", drag: 3 });
  });

  test("the mode and technique change only with the line in; the drag any time", () => {
    const r = fixed(0.5);
    const idle = newFishing("ozarks");
    const adv = applyPrefs(idle, advOf({ technique: "bottom", drag: 4 }));
    expect([adv.mode, adv.technique, adv.drag]).toEqual(["advanced", "bottom", 4]);
    const out = cast(adv, 0.5, r);
    expect(out.mode).toBe("advanced");
    const tried = applyPrefs(out, { v: 1, mode: "easy", technique: "float", drag: 2 });
    expect([tried.mode, tried.technique, tried.drag]).toEqual(["advanced", "bottom", 2]);
    // a reel-in keeps the prefs
    expect(reelIn(out).mode).toBe("advanced");
  });
});

describe("KG16 aimed cast and hot spots", () => {
  test("every place has three named hot spots in reach; each is found at its own aim and distance", () => {
    for (const style of STYLES) {
      const spots = HOT_SPOTS[style];
      expect(spots.length).toBe(3);
      expect(new Set(spots.map((h) => h.id)).size).toBe(3);
      for (const h of spots) {
        expect(h.name).toMatch(/^[a-z][a-z -]+$/);
        expect(h.aim).toBeGreaterThanOrEqual(-1);
        expect(h.aim).toBeLessThanOrEqual(1);
        expect(h.dist).toBeGreaterThan(CAST_MIN + 1.5);
        expect(h.dist).toBeLessThan(CAST_MAX);
        expect(hotSpotAt(style, h.aim, h.dist)).toBe(h);
        expect(hotSpotAt(style, h.aim, h.dist + 1.4)).toBe(h);
        // someone likes it
        expect(SPECIES[style].some((f) => likesStructure(f, h.id))).toBe(true);
      }
      expect(hotSpotAt(style, 1, CAST_MIN)).toBeNull();
      for (const t of TECHNIQUES) expect(spots).toContain(suggestSpot(style, t));
    }
  });

  test("the power sweeps up and down while held", () => {
    expect(sweep01(0)).toBe(0);
    expect(sweep01(SWEEP_T / 4)).toBeCloseTo(0.5, 9);
    expect(sweep01(SWEEP_T / 2)).toBeCloseTo(1, 9);
    expect(sweep01((SWEEP_T * 3) / 4)).toBeCloseTo(0.5, 9);
    expect(sweep01(SWEEP_T * 5)).toBeCloseTo(0, 9);
    expect(sweep01(Number.NaN)).toBe(0);
  });

  test("a cast near a hot spot waits x0.6 and doubles the bites of the species that like it", () => {
    const r = fixed(0.5);
    const sunk = HOT_SPOTS.florida.find((h) => h.id === "sunken-log")!;
    const on = cast(newFishing("florida", ADV), (sunk.dist - CAST_MIN) / (CAST_MAX - CAST_MIN), r, { prefs: ADV, aim: sunk.aim });
    const off = cast(newFishing("florida", ADV), 0, r, { prefs: ADV, aim: 1 });
    expect(on.hot).toBe(sunk);
    expect(on.aim).toBe(sunk.aim);
    expect(off.hot).toBeNull();
    expect(on.wait).toBeCloseTo(off.wait * HOT_WAIT, 9);
    expect(on.biteWindow).toBeCloseTo(ADV_BITE_WINDOW, 9);
    const likes = (f: FishSpecies): boolean => likesStructure(f, "sunken-log");
    let plain = 0, near = 0;
    sweep(3000, (x) => {
      if (likes(pickSpecies("florida", fixed(x), 0.5, BARE, { technique: "float", work: 0, hot: null }))) plain++;
      if (likes(pickSpecies("florida", fixed(x), 0.5, BARE, { technique: "float", work: 0, hot: "sunken-log" }))) near++;
    });
    expect(near).toBeGreaterThan(plain * 1.4);
  });
});

describe("KG16 techniques", () => {
  test("every place has a fish for every technique, and every species and monster has one", () => {
    for (const style of STYLES) {
      for (const t of TECHNIQUES) expect(SPECIES[style].some((f) => favoredTechnique(f) === t)).toBe(true);
      for (const f of [...SPECIES[style], ...MONSTERS[style]]) expect(TECHNIQUES).toContain(favoredTechnique(f));
    }
    expect(favoredTechnique(speciesById("largemouth-bass")!)).toBe("twitch");
    expect(favoredTechnique(speciesById("channel-catfish")!)).toBe("bottom");
    expect(favoredTechnique(speciesById("rainbow-trout")!)).toBe("slow-roll");
    expect(favoredTechnique(speciesById("bluegill")!)).toBe("float");
  });

  test("a well worked technique raises its favored species' bites up to x2.5; Advanced makes rare bites likelier", () => {
    let idle = 0, worked = 0;
    sweep(4000, (x) => {
      if (favoredTechnique(pickSpecies("florida", fixed(x), 0.5, BARE, { technique: "twitch", work: 0, hot: null })) === "twitch") idle++;
      if (favoredTechnique(pickSpecies("florida", fixed(x), 0.5, BARE, { technique: "twitch", work: 1, hot: null })) === "twitch") worked++;
    });
    expect(worked).toBeGreaterThan(idle * 1.6);
    expect(worked).toBeLessThan(idle * 2.5);
    let rare = 0, rareAdv = 0;
    sweep(4000, (x) => {
      const r1 = pickSpecies("ozarks", fixed(x), 0.5).rarity;
      const r2 = pickSpecies("ozarks", fixed(x), 0.5, BARE, { technique: "float", work: 0, hot: null }).rarity;
      if (r1 === "rare" || r1 === "legendary") rare++;
      if (r2 === "rare" || r2 === "legendary") rareAdv++;
    });
    expect(rareAdv).toBeGreaterThan(rare * 1.4);
  });

  test("Twitch: a tap on the pulse works the lure, a tap off it does not; Easy ignores taps", () => {
    const r = fixed(0.5);
    const tw = advOf({ technique: "twitch" });
    let s = cast(newFishing("florida", tw), 0.5, r, { prefs: tw });
    expect(onBeat(s)).toBe(false);
    for (let i = 0; i < 200 && s.workT < PULSE.twitch.period - 0.01; i++) s = step(s, 0.02, false, r);
    expect(s.phase === "waiting" || s.phase === "nibble").toBe(true);
    expect(onBeat(s)).toBe(true);
    const good = tap(s, r);
    expect(good.ev).toEqual(["tap"]);
    expect(good.work).toBeGreaterThan(s.work);
    expect(onBeat(good)).toBe(false);
    const twice = tap(good, r);
    expect(twice.ev).toEqual(["offbeat"]);
    expect(twice.work).toBeLessThan(good.work);
    const easy = cast(newFishing("florida"), 0.5, r);
    expect(tap(easy, r)).toEqual({ ...easy, ev: [] });
  });

  test("perfect twitching bites sooner than none", () => {
    const tw = advOf({ technique: "twitch" });
    const timeToBite = (work: boolean): number => {
      const r = fixed(0.5);
      let s = cast(newFishing("florida", tw), 0.5, r, { prefs: tw });
      let t = 0;
      for (let i = 0; i < 2000 && (s.phase === "waiting" || s.phase === "nibble"); i++) {
        if (work && onBeat(s)) s = tap(s, r);
        s = step(s, DT, false, r);
        t += DT;
      }
      expect(s.phase).toBe("bite");
      return t;
    };
    expect(timeToBite(true)).toBeLessThan(timeToBite(false) - 0.5);
  });

  test("Float: stillness works it, a tap spooks; Slow roll: a steady pace works it and creeps the line in", () => {
    const r = fixed(0.5);
    const fl = cast(newFishing("florida", ADV), 0.5, r, { prefs: ADV });
    const still = step(step(fl, 0.25, false, r), 0.25, false, r);
    expect(still.work).toBeGreaterThan(0);
    const spooked = tap(still, r);
    expect(spooked.ev).toEqual(["spook"]);
    expect(spooked.work).toBeLessThan(still.work);
    expect(spooked.wait).toBeGreaterThan(still.wait);
    const sr = advOf({ technique: "slow-roll" });
    let roll = cast(newFishing("florida", sr), 0.5, r, { prefs: sr });
    for (let i = 0; i < 60 && (roll.phase === "waiting" || roll.phase === "nibble"); i++) roll = step(roll, DT, roll.pace < (PACE_LO + PACE_HI) / 2, r);
    expect(roll.pace).toBeGreaterThan(PACE_LO);
    expect(roll.pace).toBeLessThan(PACE_HI);
    expect(roll.work).toBeGreaterThan(0.4);
    expect(roll.dist).toBeLessThan(roll.cast);
    // held all the way, the pace runs out of the band and the work falls back
    let fast = roll;
    for (let i = 0; i < 40 && (fast.phase === "waiting" || fast.phase === "nibble"); i++) fast = step(fast, DT, true, r);
    expect(fast.pace).toBeGreaterThan(PACE_HI);
    expect(fast.work).toBeLessThan(roll.work);
  });
});

describe("KG16 hook set and fight", () => {
  test("the Advanced bite window is 0.9 s and a strike in its first 0.35 s is perfect", () => {
    const r = fixed(0.5);
    const { s: bit } = untilBite(cast(newFishing("florida", ADV), 0.5, r, { prefs: ADV }), r);
    expect(bit.phase).toBe("bite");
    const fast = strike(step(bit, 0.1, false, r), r);
    expect(fast.phase).toBe("hooked");
    expect(fast.ev).toEqual(["hook", "perfect"]);
    expect(fast.perfect).toBe(true);
    const slow = strike(step(step(bit, 0.25, false, r), 0.2, false, r), r);
    expect(slow.phase).toBe("hooked");
    expect(slow.perfect).toBe(false);
    let late = bit, t = 0;
    for (let i = 0; i < 100 && late.phase === "bite"; i++) { late = step(late, DT, false, r); t += DT; }
    expect(late.loss).toBe("missed");
    expect(t).toBeLessThan(ADV_BITE_WINDOW + 2 * DT);
  });

  test("a head shake on a slack line throws an unperfect hook (no lure lost); a perfect hook holds", () => {
    const r = fixed(0.5);
    const bluegill = speciesById("bluegill")!;
    const base = hook(cast(newFishing("florida", ADV), 0.5, r, { prefs: ADV }), bluegill, 0.8, r);
    expect(base.perfect).toBe(false);
    const thrown = fishOut(base, r, () => false);
    expect(thrown.phase).toBe("lost");
    expect(thrown.loss).toBe("thrown");
    expect(thrown.ev).toContain("thrown");
    expect(lostLure(thrown.loss)).toBe(false);
    const held = fishOut({ ...base, perfect: true }, r, () => false);
    expect(held.loss).toBe("slack");
    // Easy never throws the hook
    expect(fishOut(hook(cast(newFishing("florida"), 0.5, r), bluegill, 0.8, r), r, () => false).loss).toBe("slack");
  });

  test("low drag slips line instead of snapping; drag 5 snaps like Easy", () => {
    const r = fixed(0.5);
    const tarpon = speciesById("tarpon")!;
    const at = (drag: FishDrag): FishState => {
      const p = advOf({ drag });
      return { ...hook(cast(newFishing("island", p), 1, r, { prefs: p }), tarpon, 90, r), perfect: true };
    };
    let s = at(1), slipped = false, gained = false;
    for (let i = 0; i < 6000 && s.phase === "hooked"; i++) {
      const was = s.dist;
      s = step(s, DT, true, r);
      if (s.ev.includes("slip")) slipped = true;
      if (s.slipping && s.dist > was) gained = true;
      expect(s.ev).not.toContain("snap");
    }
    expect(slipped).toBe(true);
    expect(gained).toBe(true);
    expect(s.loss).not.toBe("snap");
    const hard = fishOut(at(5), r, () => true);
    expect(hard.loss).toBe("snap");
  });

  test("higher drag reels faster", () => {
    const r = fixed(0.5);
    const bass = speciesById("largemouth-bass")!;
    const resting = (drag: FishDrag): FishState => {
      const p = advOf({ drag });
      return { ...hook(cast(newFishing("florida", p), 0.5, r, { prefs: p }), bass, 3, r), burst: false, left: 10, perfect: true };
    };
    const lo = step(resting(1), 0.2, true, r), hi = step(resting(5), 0.2, true, r);
    expect(hi.dist).toBeLessThan(lo.dist);
  });

  test("side runs: steering against the run drains the fish x1.8, steering with it pulls the line tighter", () => {
    const r = fixed(0.5);
    const cat = speciesById("channel-catfish")!;
    const start: FishState = { ...hook(cast(newFishing("florida", ADV), 1, r, { prefs: ADV }), cat, 15, r), perfect: true };
    expect(Math.abs(start.run)).toBeGreaterThan(0.4);
    let against = start, still = start;
    for (let i = 0; i < 100; i++) {
      against = step(against, DT, careful(against), r, -Math.sign(against.run));
      still = step(still, DT, careful(still), r, 0);
    }
    expect(against.phase).toBe("hooked");
    expect(still.phase).toBe("hooked");
    expect(still.stamina).toBeLessThan(1);
    expect(1 - against.stamina).toBeCloseTo((1 - still.stamina) * SIDE_DRAIN, 6);
    let along = start, plain = start;
    for (let i = 0; i < 10; i++) {
      along = step(along, DT, true, r, Math.sign(along.run));
      plain = step(plain, DT, true, r, 0);
    }
    expect(along.tension).toBeGreaterThan(plain.tension);
  });

  test("Advanced catches weigh x1.15 and carry their mode, technique and strike to the log", () => {
    const r = fixed(0.5);
    const bass = speciesById("largemouth-bass")!;
    const adv = cast(newFishing("florida", ADV), 0.5, r, { prefs: ADV });
    const bias = BARE.mods.sizeBias;
    expect(weighFor(adv, bass, fixed(0.5))).toBe(Math.round(weighFish(bass, fixed(0.5), bias) * ADV_WEIGHT * 10) / 10);
    expect(weighFor(cast(newFishing("florida"), 0.5, r), bass, fixed(0.5))).toBe(weighFish(bass, fixed(0.5), bias));
    const { s: bit } = untilBite(adv, r);
    const done = fishOut(strike(bit, r), r, careful);
    expect(done.phase).toBe("landed");
    const c = catchOf(done)!;
    expect(c).toEqual({ species: done.species!.id, lb: done.lb, mode: "advanced", technique: "float", perfect: true });
    expect(recordCatch({}, c, 5)).toEqual({ [c.species]: { count: 1, best: c.lb, first: 5 } });
    expect(catchOf(bit)).toBeNull();
  });
});
