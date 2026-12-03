// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-WORLDS.KG17 (ADR-0732): the Knowledge World's time of day: the clock rule, the save field and the two looks.

import { describe, expect, test } from "bun:test";
import { DAY_FROM_H, DAY_LOOK, DAY_TO_H, hexToLinear, isDay, isKgwTime, KGW_TIMES, luma, NIGHT_LOOK, timeLook, type KgwLook } from "./kgw_daylight.ts";
import { DEFAULT_SAVE, parseSave } from "./kgw_model.ts";

/** A local time today at h:m. */
const at = (h: number, m = 0): Date => { const d = new Date(2026, 5, 15, 0, 0, 0, 0); d.setHours(h, m, 0, 0); return d; };

describe("isDay", () => {
  test("night and day are fixed whatever the clock says", () => {
    for (const h of [0, 3, 7, 12, 18, 19, 23]) {
      expect(isDay(at(h), "night")).toBe(false);
      expect(isDay(at(h), "day")).toBe(true);
    }
  });

  test("auto is day from 07:00 up to 19:00 local, edges included at the start only", () => {
    expect(isDay(at(6, 59), "auto")).toBe(false);
    expect(isDay(at(DAY_FROM_H, 0), "auto")).toBe(true);
    expect(isDay(at(12, 30), "auto")).toBe(true);
    expect(isDay(at(18, 59), "auto")).toBe(true);
    expect(isDay(at(DAY_TO_H, 0), "auto")).toBe(false);
    expect(isDay(at(0, 0), "auto")).toBe(false);
    expect(isDay(at(23, 59), "auto")).toBe(false);
  });

  test("auto takes epoch ms the same as a Date", () => {
    expect(isDay(at(9).getTime(), "auto")).toBe(true);
    expect(isDay(at(21).getTime(), "auto")).toBe(false);
  });
});

describe("the save's time of day", () => {
  test("defaults to night, so a user who never chose sees the world as before", () => {
    expect(DEFAULT_SAVE.time).toBe("night");
    expect(parseSave(null).time).toBe("night");
  });

  test("an old save without the field parses to night and keeps everything else", () => {
    const old = { v: 1, hue: "#36ffb0", style: "ozarks", flow: "lively", fireflies: false, labels: true };
    const s = parseSave(JSON.stringify(old));
    expect(s.time).toBe("night");
    expect(s.hue).toBe("#36ffb0");
    expect(s.style).toBe("ozarks");
    expect(s.fireflies).toBe(false);
  });

  test("every choice round trips; anything else falls back to night", () => {
    for (const t of KGW_TIMES) expect(parseSave(JSON.stringify({ ...DEFAULT_SAVE, time: t })).time).toBe(t);
    for (const bad of ["noon", "", 1, null, true, { day: true }]) expect(parseSave(JSON.stringify({ time: bad })).time).toBe("night");
    expect(isKgwTime("auto")).toBe(true);
    expect(isKgwTime("Auto")).toBe(false);
  });
});

describe("the looks", () => {
  const hex = /^#[0-9a-f]{6}$/;

  test("the night look is the KG2 night's own numbers (the night must not drift)", () => {
    expect(NIGHT_LOOK.fog).toBe("#0b1630");
    expect(NIGHT_LOOK.fogDensity).toBe(0.0105);
    expect(NIGHT_LOOK.hemiSky).toBe("#5a74b8");
    expect(NIGHT_LOOK.hemiGround).toBe("#14261a");
    expect(NIGHT_LOOK.hemi).toBe(0.6);
    expect(NIGHT_LOOK.key).toBe("#b8c8ff");
    expect(NIGHT_LOOK.keyIntensity).toBe(1.3);
    expect(NIGHT_LOOK.keyDir).toEqual([-0.4, 0.3, -0.87]);
    expect(NIGHT_LOOK.env).toBe(0.38);
    expect(NIGHT_LOOK.exposure).toBe(1.15);
    expect(NIGHT_LOOK.bloom).toEqual({ strength: 0.6, radius: 0.5, threshold: 0.86 });
    expect([NIGHT_LOOK.leafGlow, NIGHT_LOOK.veinGlow, NIGHT_LOOK.haloGlow, NIGHT_LOOK.warm, NIGHT_LOOK.propGlow]).toEqual([1, 1, 1, 1, 1]);
    expect(NIGHT_LOOK.leafFog).toEqual([0.043, 0.086, 0.188]);
    expect(NIGHT_LOOK.mist).toBe(0.16);
    expect(NIGHT_LOOK.fireflies).toBe(true);
    expect(NIGHT_LOOK.saturation).toBe(1.08);
    expect(NIGHT_LOOK.treeline).toBe("#0e1a13");
  });

  test("timeLook picks the look and each says which it is", () => {
    expect(timeLook(true)).toBe(DAY_LOOK);
    expect(timeLook(false)).toBe(NIGHT_LOOK);
    expect(DAY_LOOK.day).toBe(true);
    expect(NIGHT_LOOK.day).toBe(false);
  });

  test("both are well formed", () => {
    for (const l of [NIGHT_LOOK, DAY_LOOK] as KgwLook[]) {
      for (const c of [l.fog, l.hemiSky, l.hemiGround, l.key, l.glint, l.mistColor, l.treeline]) expect(c).toMatch(hex);
      expect(l.saturation).toBeGreaterThanOrEqual(1);
      expect(l.saturation).toBeLessThan(1.4);
      for (const c of [l.skyZenith, l.skyHorizon, l.leafFog]) for (const v of c) { expect(v).toBeGreaterThanOrEqual(0); expect(v).toBeLessThanOrEqual(1); }
      expect(l.keyDir[1]).toBeGreaterThan(0); // the key light is above the horizon
      expect(l.exposure).toBeGreaterThan(0);
      expect(l.fogDensity).toBeGreaterThan(0);
      expect(l.bloom.threshold).toBeGreaterThan(0);
    }
  });

  test("the day is brighter than the night where it shows, and stays clear of white", () => {
    expect(luma(DAY_LOOK.skyHorizon)).toBeGreaterThan(luma(NIGHT_LOOK.skyHorizon) * 4);
    expect(luma(DAY_LOOK.skyZenith)).toBeGreaterThan(luma(NIGHT_LOOK.skyZenith) * 4);
    expect(luma(hexToLinear(DAY_LOOK.fog))).toBeGreaterThan(luma(hexToLinear(NIGHT_LOOK.fog)) * 4);
    expect(DAY_LOOK.keyIntensity).toBeGreaterThan(NIGHT_LOOK.keyIntensity);
    expect(DAY_LOOK.fogDensity).toBeLessThan(NIGHT_LOOK.fogDensity); // lighter haze
    // the light-sky washout guard (ADR-0707): exposure comes down, the sky is a blue gradient, not white
    expect(DAY_LOOK.exposure).toBeLessThan(NIGHT_LOOK.exposure);
    expect(luma(DAY_LOOK.skyHorizon)).toBeLessThan(0.8);
    expect(DAY_LOOK.skyZenith[2]).toBeGreaterThan(DAY_LOOK.skyZenith[0] * 3); // blue overhead
    // bloom only on what is far brighter than a sunlit surface
    expect(DAY_LOOK.bloom.threshold).toBeGreaterThan(NIGHT_LOOK.bloom.threshold);
    expect(DAY_LOOK.bloom.strength).toBeLessThan(NIGHT_LOOK.bloom.strength);
    // a clear day, not an overcast one: a pale blue (not grey) horizon, thin haze, colors pushed back up after ACES
    expect(DAY_LOOK.skyHorizon[2] - DAY_LOOK.skyHorizon[0]).toBeGreaterThan(0.3);
    expect(DAY_LOOK.fogDensity).toBeLessThanOrEqual(NIGHT_LOOK.fogDensity / 3);
    expect(DAY_LOOK.saturation).toBeGreaterThan(NIGHT_LOOK.saturation);
  });

  test("an afternoon sun: well up, front-lighting the cabin's face (+z) from the left, out over the lake", () => {
    const d = DAY_LOOK.keyDir, n = Math.hypot(d[0], d[1], d[2]);
    expect(Math.asin(d[1] / n)).toBeGreaterThan((20 * Math.PI) / 180);
    expect(Math.asin(d[1] / n)).toBeLessThan((45 * Math.PI) / 180); // low enough to show in a view out over the lake
    expect(d[2] / n).toBeGreaterThan(0.3);
    expect(d[0]).toBeLessThan(0);
  });

  test("the graph stays legible by day: glow lowered, never off; the cabin glow faint; no fireflies", () => {
    for (const g of [DAY_LOOK.leafGlow, DAY_LOOK.veinGlow, DAY_LOOK.haloGlow, DAY_LOOK.propGlow]) {
      expect(g).toBeGreaterThanOrEqual(0.3);
      expect(g).toBeLessThan(1);
    }
    expect(DAY_LOOK.warm).toBeLessThan(0.3);
    expect(DAY_LOOK.mist).toBeLessThan(NIGHT_LOOK.mist);
    expect(DAY_LOOK.fireflies).toBe(false);
  });

  test("the day's leaf fog is its fog color, linear", () => {
    const f = hexToLinear(DAY_LOOK.fog);
    for (let i = 0; i < 3; i++) expect(Math.abs(DAY_LOOK.leafFog[i]! - f[i]!)).toBeLessThan(0.01);
    // and the horizon matches the fog closely enough that the far treeline melts into it
    for (let i = 0; i < 3; i++) expect(Math.abs(DAY_LOOK.skyHorizon[i]! - f[i]!)).toBeLessThan(0.08);
  });

  test("hexToLinear is the sRGB transfer", () => {
    expect(hexToLinear("#000000")).toEqual([0, 0, 0]);
    expect(hexToLinear("#ffffff")).toEqual([1, 1, 1]);
    expect(hexToLinear("#808080")[0]).toBeCloseTo(0.2158, 3);
  });
});
