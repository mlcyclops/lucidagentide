// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
import { describe, expect, test } from "bun:test";
import { CALM_HOLD_MS, LOAD_START, nextLoad, STRAIN_HOLD_MS, type KgwLoadState } from "./kgw_load.ts";

const run = (steps: ["ok" | "strained" | "blocked" | null, number][]): KgwLoadState =>
  steps.reduce<KgwLoadState>((s, [v, t]) => nextLoad(s, v, t), LOAD_START);

describe("the world's load level", () => {
  test("blocked drops straight to the lightest level", () => {
    expect(run([["blocked", 1000]]).level).toBe(2);
  });

  test("strained steps down one level, and again only if it stays strained", () => {
    expect(run([["strained", 1000]]).level).toBe(1);
    expect(run([["strained", 1000], ["strained", 1000 + STRAIN_HOLD_MS - 1]]).level).toBe(1);
    expect(run([["strained", 1000], ["strained", 1000 + STRAIN_HOLD_MS]]).level).toBe(2);
  });

  test("a calm spell steps back up one level at a time, and a strain in between restarts it", () => {
    const t0 = 1000;
    const s = run([["blocked", t0], ["ok", t0 + 1], ["ok", t0 + 1 + CALM_HOLD_MS]]);
    expect(s.level).toBe(1);
    expect(nextLoad(s, "ok", t0 + 1 + CALM_HOLD_MS * 2).level).toBe(0);
    const broken = run([["strained", t0], ["ok", t0 + 1], ["strained", t0 + 2], ["ok", t0 + 3], ["ok", t0 + 2 + CALM_HOLD_MS]]);
    expect(broken.level).toBe(1); // the calm clock restarted at t0 + 3
  });

  test("no answer changes nothing, and calm at full level stays put", () => {
    const s = run([["strained", 1000]]);
    expect(nextLoad(s, null, 999_999)).toBe(s);
    expect(nextLoad(LOAD_START, "ok", 5)).toBe(LOAD_START);
  });
});
