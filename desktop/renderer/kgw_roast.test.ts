// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-WORLDS.KG18 (ADR-0733): the roast left on the spit. Left alone it follows the cook panel's rules exactly (same
// timeline, same roast), by hand the side over the coals burns, the nudges come once each and in order, the status
// reads the stages, and a saved roast resumes where it was.

import { describe, expect, test } from "bun:test";
import { COOK_SECTORS, type LarderItem } from "./kgw_camp_types.ts";
import { addFood, BURN_WARN, EMPTY_LARDER, gameFood, newCook, RAW_UNDER, stepCook, type CookState } from "./kgw_cook.ts";
import { SPECIES, type Rand } from "./kgw_fishing_model.ts";
import {
  CATCHUP_MAX, earGain, LABEL_FAR, LABEL_NEAR, labelAlpha, nextCue, parseRoast, resumeRoast, ROAST_KEY, roastAlone, roastSave,
  roastStatus, type RoastCue, type RoastCues, type RoastSave,
} from "./kgw_roast.ts";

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
const fishItem = (lb = 1): LarderItem => ({ id: "k1", kind: "fish", species: bass.id, name: bass.name, lb, rarity: "common", style: "florida", at: 1 });
/** The cook panel open, nobody holding Turn or Raise. */
const PANEL = { lit: true, turn: false, raised: false };
const fresh = (): RoastCues => ({ perfect: false, burning: false });

/** Leave a roast alone for `secs` seconds a frame at a time, collecting the nudges and when they came. */
function leave(s: CookState, secs: number, rand: Rand, cues = fresh()): { got: RoastCue[]; at: number[]; minAt: number[] } {
  const st = roastStatus(s), got: RoastCue[] = [], at: number[] = [], minAt: number[] = [];
  for (let t = 0; t < secs - 1e-9; t += DT) {
    roastAlone(s, DT, true, rand);
    const c = nextCue(cues, roastStatus(s, st));
    if (c) { got.push(c); at.push(s.t); minAt.push(st.min); }
  }
  return { got, at, minAt };
}

describe("the roast left on the spit", () => {
  test("the key", () => {
    expect(ROAST_KEY).toBe("lucid.kgw.roast.v1");
  });

  test("left alone it roasts exactly as with the panel open, turned for me or by hand", () => {
    for (const manual of [false, true]) {
      const a = newCook(fishItem(2), { manual }), b = newCook(fishItem(2), { manual });
      const ra = seeded(7), rb = seeded(7);
      for (let n = 0; n < 60 * 30; n++) {
        stepCook(a, DT, PANEL, ra);
        if (n < 60 * 8) stepCook(b, DT, PANEL, rb); // the panel open for 8 s, then "Leave it roasting"
        else roastAlone(b, DT, true, rb);
      }
      expect(b.sectors).toEqual(a.sectors);
      expect(b.t).toBe(a.t);
      expect(b.angle).toBe(a.angle);
      expect(b.flares).toBe(a.flares);
      if (manual) expect(a.flares).toBeGreaterThan(0);
    }
  });

  test("a long span at once comes out as the same span frame by frame", () => {
    const a = newCook(fishItem(3), { manual: false }), b = newCook(fishItem(3), { manual: false });
    for (let t = 0; t < 40 - 1e-9; t += DT) roastAlone(a, DT, true, seeded(1));
    roastAlone(b, 40, true, seeded(1));
    expect(b.t).toBeCloseTo(a.t, 6);
    for (let k = 0; k < COOK_SECTORS; k++) expect(Math.abs(b.sectors[k]! - a.sectors[k]!)).toBeLessThan(0.02);
    expect(Math.abs(roastStatus(b).mean - roastStatus(a).mean)).toBeLessThan(0.005);
  });

  test("turned for me: the perfect nudge, then the burn nudge, then it chars", () => {
    const s = newCook(fishItem(1), { manual: false });
    const r = leave(s, 60, seeded(2));
    expect(r.got).toEqual(["perfect", "burning"]);
    expect(r.at[0]!).toBeLessThan(r.at[1]!);
    expect(r.at[0]! / 18).toBeGreaterThan(0.8); // about when a 1 lb fish is done
    expect(r.at[0]! / 18).toBeLessThan(1.15);
    expect(roastStatus(s).stage).toBe("charred");
  });

  test("by hand and left alone: the side over the coals burns while the far side is raw, then it chars", () => {
    const s = newCook(fishItem(1), { manual: true });
    const r = leave(s, 40, seeded(3));
    expect(r.got).toEqual(["burning"]);
    expect(r.minAt[0]!).toBeLessThan(RAW_UNDER);
    expect(roastStatus(s).stage).toBe("charred");
    expect(s.angle).toBe(0);
    expect(s.flares).toBeGreaterThan(0);
  });

  test("the status reads the stages, the percent and the risk", () => {
    const s = newCook(fishItem(1), { manual: false });
    const set = (v: readonly number[]) => {
      for (let k = 0; k < COOK_SECTORS; k++) s.sectors[k] = v[k] ?? v[0]!;
      return roastStatus(s);
    };
    expect(set([0.45])).toMatchObject({ stage: "raw", pct: 50, risk: 0 });
    expect(set([0.6])).toMatchObject({ stage: "rare", pct: 67 });
    expect(set([0.87])).toMatchObject({ stage: "done", pct: 97 });
    expect(set([0.95])).toMatchObject({ stage: "perfect", pct: 100, risk: 0 });
    const over = set([1.4, 1]);
    expect(over).toMatchObject({ stage: "done", pct: 100 });
    expect(over.risk).toBeCloseTo(1 / 3, 6);
    expect(set([BURN_WARN, 1]).stage).toBe("done");
    expect(set([1.5, 1]).stage).toBe("burning");
    expect(set([1.5, 0.2])).toMatchObject({ stage: "burning", pct: 22 });
    expect(set([1.7, 1])).toMatchObject({ stage: "charred", risk: 1 });
  });

  test("each nudge comes once; past burning no perfect nudge", () => {
    const s = newCook(fishItem(1), { manual: false });
    const set = (v: number) => { s.sectors.fill(v); return roastStatus(s); };
    const c = fresh();
    expect(nextCue(c, set(0.5))).toBeNull();
    expect(nextCue(c, set(1))).toBe("perfect");
    expect(nextCue(c, set(1.1))).toBeNull();
    expect(nextCue(c, set(1.5))).toBe("burning");
    expect(nextCue(c, set(1.7))).toBeNull();
    const d = fresh();
    expect(nextCue(d, set(1.5))).toBe("burning");
    expect(nextCue(d, set(1))).toBeNull();
    expect(d).toEqual({ perfect: true, burning: true });
  });

  test("a saved roast resumes where it was and roasts on the same", () => {
    const l = addFood(EMPTY_LARDER, gameFood("deer", 100, "ozarks", 1), seeded(1));
    const food = l.item!;
    const a = newCook(food, { manual: false });
    leave(a, 30, seeded(4));
    const save = roastSave(a, { perfect: false, burning: false });
    const back = parseRoast(JSON.stringify(save));
    expect(back).toEqual(save);
    const b = resumeRoast(back!, l.save)!;
    expect(b.food).toEqual(food);
    expect(b.manual).toBe(false);
    expect(b.sectors).toEqual(a.sectors);
    expect(b.t).toBe(a.t);
    leave(a, 30, seeded(5));
    leave(b, 30, seeded(5));
    expect(b.sectors).toEqual(a.sectors);
    expect(resumeRoast(back!, EMPTY_LARDER)).toBeNull(); // its food left the basket
    const m = newCook(food, { manual: true });
    leave(m, 5, seeded(6));
    const r = resumeRoast(parseRoast(roastSave(m, { perfect: true, burning: false }))!, l.save)!;
    expect(r.manual).toBe(true);
    expect(r.nextFlare).toBe(m.nextFlare);
    expect(r.flare).toBe(0);
  });

  test("parseRoast drops junk, takes old saves and never throws", () => {
    const good: RoastSave = { v: 1, food: "k1", manual: false, t: 12, angle: 3, sectors: [0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5], nextFlare: 9, flares: 1, cues: { perfect: false, burning: false } };
    expect(parseRoast(good)).toEqual(good);
    const nan = [...good.sectors];
    nan[3] = Number.NaN;
    for (const junk of [
      null, undefined, 3, "x", "{", "null", [], {}, { ...good, v: 2 }, { ...good, food: "x1" }, { ...good, food: 7 }, { ...good, manual: "yes" },
      { ...good, sectors: [1, 2] }, { ...good, sectors: nan }, { ...good, sectors: [-1, 0, 0, 0, 0, 0, 0, 0] }, { ...good, sectors: "x" },
      { ...good, t: -1 }, { ...good, angle: Number.POSITIVE_INFINITY },
    ]) expect(parseRoast(junk)).toBeNull();
    const old = { v: 1, food: good.food, manual: good.manual, t: good.t, angle: good.angle, sectors: good.sectors }; // before the flare clock and cues
    expect(parseRoast(old)).toEqual({ ...good, nextFlare: 11, flares: 0, cues: { perfect: false, burning: false } });
    expect(parseRoast({ ...good, flares: 1.5, nextFlare: -2, cues: { perfect: "yes", burning: true } }))
      .toEqual({ ...good, nextFlare: 11, flares: 0, cues: { perfect: false, burning: true } });
  });

  test("roastAlone ignores a bad span, caps a long one, and a cold fire cooks nothing", () => {
    const s = newCook(fishItem(1), { manual: false });
    roastAlone(s, Number.NaN, true, seeded(1));
    roastAlone(s, -5, true, seeded(1));
    expect(s.t).toBe(0);
    roastAlone(s, 30, false, seeded(1));
    expect(roastStatus(s).max).toBe(0);
    roastAlone(s, 1e9, true, seeded(1));
    expect(s.t).toBeCloseTo(30 + CATCHUP_MAX, 3);
  });

  test("the label fades out with distance; the sizzle quiets", () => {
    expect(labelAlpha(0)).toBe(1);
    expect(labelAlpha(LABEL_NEAR)).toBe(1);
    expect(labelAlpha(6)).toBeGreaterThan(0);
    expect(labelAlpha(6)).toBeLessThan(1);
    expect(labelAlpha(LABEL_FAR)).toBe(0);
    expect(labelAlpha(20)).toBe(0);
    expect(labelAlpha(Number.POSITIVE_INFINITY)).toBe(0);
    expect(earGain(2)).toBeGreaterThan(0.95);
    expect(earGain(20)).toBe(0);
    expect(earGain(Number.POSITIVE_INFINITY)).toBe(0);
    let last = 2;
    for (let d = 0; d <= 20; d += 0.5) { const g = earGain(d); expect(g).toBeLessThanOrEqual(last); last = g; }
  });
});
