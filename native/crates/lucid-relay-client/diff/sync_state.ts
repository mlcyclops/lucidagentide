// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for sync_state: imports the original TS and records inputs plus outputs. Non-finite
// numbers travel as strings. Labels stay plain ASCII words: the port does not reproduce ICU collation.
import { planSync } from "../../../../desktop/collab/sync_state.ts";

export async function cases(): Promise<unknown[]> {
  const out: unknown[] = [];
  let seed = 31;
  const rand = (n: number) => {
    seed = (seed * 1103515245 + 12345) % 2147483648;
    return (seed >> 16) % n;
  };
  const pick = <T>(list: T[]): T => list[rand(list.length)]!;
  const lengths = [0, 1, 2, 3, 5, 8, 2.7, -4, Number.NaN, Number.POSITIVE_INFINITY, Number.NEGATIVE_INFINITY, 1e6];
  const labels = ["Ada", "ada", "Bo", "Cyd", "Lane 2", "Lane 10", "main session", "Zed", "lane-1", "lane_1", "A b", "Ab", "9 lives"];
  const spans = [-5, 0, 1, 1000, 59_999, 60_000, 60_001, Number.NaN, Number.POSITIVE_INFINITY, Number.NEGATIVE_INFINITY];
  const tag = (n: number) => (Number.isFinite(n) ? n : String(n));
  for (let i = 0; i < 200; i++) {
    const targets = Array.from({ length: rand(6) }, (_, j) => ({ target: `t${j}`, label: pick(labels), total: pick(lengths), seen: pick(lengths) }));
    const focus = pick(["t0", "t1", "t2", "gone"]);
    const away = pick(spans);
    const window = rand(3) === 0 ? pick(spans) : undefined;
    out.push({
      fn: "planSync",
      input: { targets: targets.map((t) => ({ ...t, total: tag(t.total), seen: tag(t.seen) })), focus, away: tag(away), window: window === undefined ? null : tag(window) },
      output: planSync(targets, focus, away, window),
    });
  }
  return out;
}
