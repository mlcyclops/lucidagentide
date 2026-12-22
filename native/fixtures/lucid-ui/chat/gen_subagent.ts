// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// Golden pairs for native/crates/lucid-ui/src/areas/chat/subagent.rs, from the real TS modules.
import { mergeRunSamples, runEta, type RunSample, type TimedRun } from "../../../../desktop/renderer/subagent_filter.ts";
import { humanMs } from "../../../../desktop/turn_progress.ts";

const ms = [-1, NaN, Infinity, 0, 499, 500, 1499, 59_499, 59_500, 60_000, 70_000, 3_599_499, 3_600_000, 3_661_000, 90_061_000];
const t0 = 1_700_000_000_000;
const run = (name: string, done: boolean, lastAt: number, startedAt?: number, endedAt?: number): TimedRun =>
  ({ name, done, lastAt, ...(startedAt === undefined ? {} : { startedAt }), ...(endedAt === undefined ? {} : { endedAt }) });
const etas: [TimedRun, number[], number][] = [
  [run("a", true, t0, t0, t0 + 70_000), [], t0 + 80_000],
  [run("a", true, t0), [], t0],
  [run("a", true, t0, t0 + 5, t0), [], t0],
  [run("b", false, t0, t0), [60_000, 120_000], t0 + 11 * 60_000],
  [run("c", false, t0), [60_000, 120_000], t0 + 1000],
  [run("c", false, t0, 0), [60_000, 120_000], t0 + 1000],
  [run("d", false, t0 + 1000, t0), [60_000], t0 + 1000],
  [run("d", false, t0 + 1000, t0), [60_000, -5, NaN, 0], t0 + 1000],
  [run("e", false, t0 + 1000, t0), [60_000, 120_000, 180_000, 240_000], t0 + 30_000],
  [run("e", false, t0 + 1000, t0), [60_000, 120_000], t0 + 500_000],
  [run("e", false, t0 + 1000, t0), [0.5, 0.2], t0],
];
const stored: RunSample[] = [{ k: "x@1", ms: 5 }, { k: "y@2", ms: 6 }];
const merges: [RunSample[], TimedRun[], number][] = [
  [stored, [], 100],
  [stored, [run("x", true, 9, 1, 9), run("z", false, 9, 3, 9)], 100],
  [stored, [run("z", true, 9, 3, 9), run("z", true, 9, 3, 12), run("w", true, 9, 1.5, 4)], 100],
  [stored, [run("z", true, 9, 3, 9), run("w", true, 9, 4, 8)], 3],
  [[], [run("n", true, 9), run("m", true, 9, 2, 1)], 100],
];
const out = {
  humanMs: ms.map((m) => ({ ms: String(m), out: humanMs(m) })),
  runEta: etas.map(([r, samples, now]) => ({ run: r, samples: samples.map(String), now, out: runEta(r, samples, now) })),
  merge: merges.map(([s, runs, cap]) => ({ stored: s, runs, cap, out: mergeRunSamples(s, runs, cap), same: mergeRunSamples(s, runs, cap) === s })),
};
await Bun.write(new URL("./subagent.json", import.meta.url), JSON.stringify(out, null, 1) + "\n");
