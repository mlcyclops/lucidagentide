// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/call_pulse.ts and desktop/turn_progress.ts.
// - pulse: in = a run of looks; out = the evidence after each.
// - view: in = a history, a run of looks and a ProgressInput; out = the view, its lines, an aged copy and
//   the whole prompt phrase.
// - ledger: in = latency log lines; out = the turns taken.
import { PulseTracker, stoppedCallNote, type WorkerProcs } from "../../../../desktop/call_pulse.ts";
import type { ProcRow } from "../../../../desktop/leftover_reaper.ts";
import {
  agedProgress, DurationHistory, ledgerTurns, progressLine, progressView, wholeEtaPhrase,
  type ProgressInput,
} from "../../../../desktop/turn_progress.ts";
import { prng, type Prng } from "./prng.ts";

const NOW = 2_000_000;

interface Look { at: number; work: { procs: [number, string, number | null, number | null, number | null][]; measurable: boolean } | null; callStartedAt: number; lastWriteAt: number; live: number }

function looks(r: Prng): Look[] {
  let at = NOW - 1_200_000;
  const step = r.pick([15_000, 60_000, 160_000]);
  const moving = r.below(3) === 0;
  return Array.from({ length: r.below(14) }, (_, i): Look => {
    at += step;
    const procs: NonNullable<Look["work"]>["procs"] = [[40, "node.exe", NOW - 900_000, moving ? i * 16 : 16, r.below(20) === 0 ? i : 0]];
    if (r.below(12) === 0) procs.push([41, "curl.exe", r.pick([null, NOW - 2_000_000, NOW - 800_000]), r.pick([null, 0]), r.pick([null, 0])]);
    if (r.below(12) === 0) procs.push([40, "twin", NOW - 900_000, 1, 1]);
    return {
      at: r.below(15) === 0 ? at - step : at,
      work: r.below(8) === 0 ? null : { procs: r.below(10) === 0 ? [] : procs, measurable: r.below(8) > 0 },
      callStartedAt: NOW - 900_500,
      lastWriteAt: r.below(10) === 0 ? at : 0,
      live: r.pick([0, 0, 0, 1, 2.7, -1]),
    };
  });
}

function watch(run: Look[]): { tracker: PulseTracker; seen: unknown[] } {
  const tracker = new PulseTracker();
  const seen = run.map((l) => {
    const work: WorkerProcs | null = l.work && {
      measurable: l.work.measurable,
      procs: l.work.procs.map(([pid, name, startedAt, cpuMs, ioBytes]): ProcRow => ({
        pid, ppid: 1, name, exe: null, command: null, startedAt, ...(cpuMs === null ? {} : { cpuMs }), ...(ioBytes === null ? {} : { ioBytes }),
      })),
    };
    tracker.observe({ at: l.at, work, callStartedAt: l.callStartedAt, subagent: { lastWriteAt: l.lastWriteAt, live: l.live } });
    return tracker.evidence;
  });
  return { tracker, seen };
}

const MODELS = ["a", "b", " a ", ""];
const SCOPES = ["", "s1", "s2", "y".repeat(127) + "🦀"];
const LABELS = [
  "bash: bun test", "execute: node scrape.ts", "  Read: a  ", "bash: " + "x".repeat(33) + "🦀" + "tail", "task", "BASH", "read",
];

function history(r: Prng): { cap: number; turns: [string, number, string][]; tools: [string, number][] } {
  const scale = r.pick([1_000, 7_919, 60_000]);
  return {
    cap: r.pick([0, 3, 200]),
    turns: Array.from({ length: r.pick([0, 2, 5, 12, 30]) }, () => [r.pick(MODELS), r.below(20) * scale, r.pick(SCOPES)]),
    tools: Array.from({ length: r.below(12) }, () => [r.pick(["bash", "Bash ", "execute", "read", ""]), r.below(90) * 500]),
  };
}

function view(seed: number): { in: unknown; out: unknown } {
  const r = prng(seed);
  const h = history(r);
  const built = new DurationHistory(h.cap);
  for (const [m, ms, s] of h.turns) built.addTurn(m, ms, s);
  for (const [n, ms] of h.tools) built.addTool(n, ms);
  const run = looks(r);
  const { tracker } = watch(run);
  const busy = r.below(10) > 0;
  const input: ProgressInput = {
    busy,
    compacting: r.below(15) === 0,
    dead: r.below(15) === 0,
    startedAt: r.pick([null, NOW + 5, NOW - 500, NOW - 61_000, NOW - 900_000, NOW - 5_400_000]),
    lastActivityAt: r.pick([NOW - 100, NOW - 5_000, NOW - 29_999, NOW - 600_000, NOW - 1_500_000, NOW + 100]),
    stepsDone: r.pick([0, 1, 2.9, -1]),
    stepsOpen: r.below(3) ? [{ label: r.pick(LABELS), elapsedMs: r.pick([900, 61_000, 299_000, 320_000, 900_000]) }, { label: r.pick(LABELS), elapsedMs: 500 }].slice(0, 1 + r.below(2)) : [],
    lastHealth: r.below(8) === 0 ? { action: r.pick(["probe", "recover"] as const), at: r.pick([NOW - 10_000, NOW - 59_999, NOW - 60_000, NOW + 5]) } : null,
    model: r.pick(MODELS),
    scope: r.pick(SCOPES),
    history: built,
    pulse: tracker.evidence,
    now: NOW,
  };
  const p = progressView(input);
  const age = r.pick([-1, 0, 1_000, 70_000, 4_000_000]);
  const helpers = Array.from({ length: r.below(3) }, () => r.pick([null, 0, 30_000, 5_000_000]));
  const { history: _history, pulse: _pulse, ...plain } = input;
  return {
    in: { history: h, looks: run, input: plain, age, helpers },
    out: {
      view: p,
      line: progressLine(p, false),
      etaLine: progressLine(p, true),
      aged: agedProgress(p, age),
      whole: wholeEtaPhrase(busy ? p.estimate : null, helpers),
      samples: built.turnSamples(input.model, input.scope),
    },
  };
}

const LINES = [
  '{"model":"a","totalMs":5000,"ok":true,"sessionId":"s1"}', '{"model":" b ","totalMs":1.5}', '{"model":"a","totalMs":300,"ok":false}',
  '{"model":"a","totalMs":300,"ok":0}', '{"model":7,"totalMs":300}', '{"model":"a","totalMs":-1}', '{"model":"a","totalMs":0}',
  '{"model":"a","totalMs":1e999}', '{"model":"a","totalMs":2,"sessionId":7}', "  ", "", "null", "7",
  "[]", "not json", '{"model":"a","totalMs":"7"}', '\ufeff{"model":"c","totalMs":9}\u00a0',
];

// A process without a name starts, moves and exits, with and without a subagent write in the same look.
function unnamed(): Look[][] {
  const node: [number, string, number, number, number] = [40, "node.exe", NOW - 900_000, 16, 0];
  const nameless = (cpu: number): [number, string, number, number, number] => [41, "", NOW - 800_000, cpu, 0];
  return [true, false].map((written) => [[node], [node, nameless(0)], [node, nameless(16)], [node]].map((procs, i): Look => {
    const at = NOW - 600_000 + i * 15_000;
    return { at, work: { procs, measurable: true }, callStartedAt: NOW - 900_500, lastWriteAt: written ? at : 0, live: 0 };
  }));
}

export function cases(): Record<string, { in: unknown; out: unknown }[]> {
  const many = <T>(n: number, f: (seed: number) => T): T[] => Array.from({ length: n }, (_, i) => f(i + 1));
  return {
    pulse: [...many(150, (seed) => looks(prng(seed + 7_000))), ...unnamed()].map((run) => ({ in: run, out: watch(run).seen })),
    view: many(600, view),
    ledger: [{ in: LINES, out: [...ledgerTurns(LINES)] }],
    note: [0, 89_999, 90_000, 3_600_000].map((flat) => ({ in: flat, out: stoppedCallNote("bash: x", flat) })),
  };
}
