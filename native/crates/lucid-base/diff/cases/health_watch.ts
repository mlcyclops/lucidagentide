// Differential cases for desktop/health_watch.ts. Non-finite numbers are not JSON, so every number
// goes through enc(): finite => number, else the string "NaN" | "Infinity" | "-Infinity".
import {
  CompactionWatch,
  HEALTH_DEFAULTS,
  type HealthConfig,
  type HealthEpisode,
  type HealthInput,
  type HealthVerdict,
  type RecoverMark,
  RecoverMarker,
  type ResumeInput,
  type ResumeNoteInput,
  buildResumeNote,
  healthLabel,
  healthVerdict,
  newEpisode,
  onActivity,
  onProbe,
  onRecover,
  resumeVerdict,
} from "../../../../../desktop/health_watch.ts";

type Num = number | string;
const enc = (n: number): Num => (Number.isFinite(n) ? n : String(n));
const encEp = (e: HealthEpisode) => ({
  probes: enc(e.probes), recovers: enc(e.recovers), startedAt: enc(e.startedAt), lastActionAt: enc(e.lastActionAt),
});
const encCfg = (c: HealthConfig) => ({
  quietMs: enc(c.quietMs), probeMs: enc(c.probeMs), recoverMs: enc(c.recoverMs),
  maxProbes: enc(c.maxProbes), maxRecovers: enc(c.maxRecovers),
});
const encVerdict = (v: HealthVerdict) => ({ action: v.action, silentMs: enc(v.silentMs), reason: v.reason });

const NOW = 1_700_000_000_000;
const HOUR = 3_600_000;
const NAN = Number.NaN;
const INF = Number.POSITIVE_INFINITY;

function ep(over: Partial<HealthEpisode> = {}): HealthEpisode {
  return { probes: 0, recovers: 0, startedAt: NOW - HOUR, lastActionAt: NOW - HOUR, ...over };
}
function silent(ms: number, over: Partial<HealthInput> = {}): HealthInput {
  return { busy: true, dead: false, lastActivityAt: NOW - ms, now: NOW, openCalls: 0, compacting: false, episode: ep(), ...over };
}

function episodes(): HealthEpisode[] {
  return [
    newEpisode(NOW),
    ep(),
    ep({ probes: 2, recovers: 2 }),
    ep({ probes: NAN, recovers: -5 }),
    ep({ probes: 1.7, recovers: 0.2 }),
    ep({ probes: INF, recovers: -INF }),
    ep({ startedAt: NAN, lastActionAt: INF }),
    { probes: 0, recovers: 0, startedAt: 0, lastActionAt: 0 },
    ep({ probes: 3, recovers: 1, lastActionAt: NOW - 1 }),
    ep({ probes: -0.5, recovers: 99 }),
  ];
}
const stamps = [NOW, 0, NOW + 1, NAN, INF, -1, 12.5, -HOUR, NOW - HOUR, 1];

function stepCases(fn: string, f: (e: HealthEpisode, now: number) => HealthEpisode) {
  return episodes().map((e, i) => ({
    fn, input: { episode: encEp(e), now: enc(stamps[i]) }, output: encEp(f(e, stamps[i])),
  }));
}

function verdictCases() {
  const cfgs: Record<string, HealthConfig> = {
    defaults: HEALTH_DEFAULTS,
    nanBudgets: { ...HEALTH_DEFAULTS, maxProbes: NAN, maxRecovers: NAN },
    brokenThresholds: { ...HEALTH_DEFAULTS, quietMs: NAN, probeMs: -1, recoverMs: NAN },
    tight: { quietMs: 1000, probeMs: 2000, recoverMs: 3000, maxProbes: 1, maxRecovers: 1 },
    fractional: { quietMs: 1000.5, probeMs: 2000, recoverMs: 3000, maxProbes: 2.9, maxRecovers: 0.9 },
    infinite: { quietMs: INF, probeMs: INF, recoverMs: INF, maxProbes: INF, maxRecovers: INF },
  };
  const frames: [string, HealthInput][] = [
    ["defaults", silent(0)],
    ["defaults", silent(10_000)],
    ["defaults", silent(89_999)],
    ["defaults", silent(90_000)],
    ["defaults", silent(91_000)],
    ["defaults", silent(179_999)],
    ["defaults", silent(180_000)],
    ["defaults", silent(181_000)],
    ["defaults", silent(419_999)],
    ["defaults", silent(420_000)],
    ["defaults", silent(421_000)],
    ["defaults", silent(10 * HOUR)],
    ["defaults", silent(1, { busy: false })],
    ["defaults", silent(10 * HOUR, { busy: false, openCalls: 3, episode: ep({ probes: 2, recovers: 2 }) })],
    ["defaults", silent(0, { busy: false, dead: true })],
    ["defaults", silent(0, { dead: true, openCalls: 4 })],
    ["defaults", silent(0, { dead: true, episode: ep({ recovers: 1 }) })],
    ["defaults", silent(0, { dead: true, episode: ep({ recovers: 2 }) })],
    ["defaults", silent(0, { dead: true, episode: ep({ recovers: 5 }) })],
    ["defaults", silent(181_000, { openCalls: 1 })],
    ["defaults", silent(181_000, { openCalls: 3 })],
    ["defaults", silent(500_000, { openCalls: 1.9 })],
    ["defaults", silent(500_000, { openCalls: 0.4 })],
    ["defaults", silent(500_000, { openCalls: -3 })],
    ["defaults", silent(420_000, { openCalls: NAN })],
    ["defaults", silent(420_000, { openCalls: INF })],
    ["defaults", silent(420_000, { openCalls: -INF })],
    ["defaults", silent(439_000, { compacting: true })],
    ["defaults", silent(439_000, { compacting: true, openCalls: 1 })],
    ["defaults", silent(60_000, { compacting: true })],
    ["defaults", silent(180_000, { episode: ep({ probes: 1 }) })],
    ["defaults", silent(180_000, { episode: ep({ probes: 2 }) })],
    ["defaults", silent(180_000, { episode: ep({ probes: 7 }) })],
    ["defaults", silent(180_000, { episode: ep({ probes: 1, lastActionAt: NOW - 29_999 }) })],
    ["defaults", silent(180_000, { episode: ep({ probes: 1, lastActionAt: NOW - 30_000 }) })],
    ["defaults", silent(180_000, { episode: ep({ probes: 1, lastActionAt: NAN }) })],
    ["defaults", silent(180_000, { episode: ep({ probes: 1, lastActionAt: -5 }) })],
    ["defaults", silent(180_000, { episode: newEpisode(NOW) })],
    ["defaults", silent(420_000, { episode: ep({ recovers: 1, lastActionAt: NOW - 1 }) })],
    ["defaults", silent(420_000, { episode: ep({ recovers: 1 }) })],
    ["defaults", silent(420_000, { episode: ep({ recovers: 2 }) })],
    ["defaults", silent(420_000, { episode: ep({ probes: NAN, recovers: -5 }) })],
    ["defaults", silent(1_000, { episode: ep({ probes: 1, lastActionAt: NOW }) })],
    ["defaults", silent(0, { lastActivityAt: NAN })],
    ["defaults", silent(0, { now: INF })],
    ["defaults", silent(0, { lastActivityAt: -INF, now: -1 })],
    ["defaults", silent(0, { dead: true, now: NAN })],
    ["defaults", silent(0, { lastActivityAt: NOW + HOUR })],
    ["defaults", silent(-HOUR)],
    ["defaults", { busy: true, dead: false, lastActivityAt: 0, now: 0, openCalls: 0, episode: newEpisode(0) }],
    ["defaults", silent(3_599_499)],
    ["defaults", silent(3_599_500)],
    ["nanBudgets", silent(180_000)],
    ["nanBudgets", silent(420_000)],
    ["nanBudgets", silent(0, { dead: true })],
    ["brokenThresholds", silent(10 * HOUR)],
    ["brokenThresholds", silent(10 * HOUR, { dead: true })],
    ["tight", silent(1500)],
    ["tight", silent(2500)],
    ["tight", silent(2500, { episode: ep({ probes: 1 }) })],
    ["tight", silent(3000, { episode: ep({ recovers: 1 }) })],
    ["fractional", silent(1000)],
    ["fractional", silent(2000, { episode: ep({ probes: 2 }) })],
    ["fractional", silent(3000)],
    ["infinite", silent(10 * HOUR)],
    ["infinite", silent(0, { dead: true })],
  ];
  return frames.map(([cfgName, i]) => {
    const v = healthVerdict(i, cfgs[cfgName]);
    return {
      fn: "healthVerdict",
      input: {
        busy: i.busy, dead: i.dead, lastActivityAt: enc(i.lastActivityAt), now: enc(i.now),
        openCalls: enc(i.openCalls), compacting: i.compacting ?? false, episode: encEp(i.episode),
        cfg: encCfg(cfgs[cfgName]),
      },
      output: { ...encVerdict(v), label: healthLabel(v) },
    };
  });
}

function labelCases() {
  const rows: HealthVerdict[] = [];
  for (const action of ["ok", "quiet", "probe", "recover"] as const) {
    for (const silentMs of [0, 499, 500, 45_000, 59_499, 59_500, 60_000, 421_000, 3_600_000, 3_661_000, NAN, -1, INF]) {
      rows.push({ action, silentMs, reason: "x" });
    }
  }
  return rows.map((v) => ({ fn: "healthLabel", input: encVerdict(v), output: healthLabel(v) }));
}

function resumeCases() {
  const inputs: ResumeInput[] = [
    { recovered: true, sessionAlive: true, resumesSoFar: 0 },
    { recovered: true, sessionAlive: true, resumesSoFar: 1 },
    { recovered: true, sessionAlive: true, resumesSoFar: 2 },
    { recovered: true, sessionAlive: true, resumesSoFar: 99 },
    { recovered: false, sessionAlive: true, resumesSoFar: 0 },
    { recovered: false, sessionAlive: false, resumesSoFar: 5 },
    { recovered: true, sessionAlive: false, resumesSoFar: 0 },
    { recovered: true, sessionAlive: true, resumesSoFar: 0, max: NAN },
    { recovered: true, sessionAlive: true, resumesSoFar: 0, max: INF },
    { recovered: true, sessionAlive: true, resumesSoFar: 0, max: -1 },
    { recovered: true, sessionAlive: true, resumesSoFar: 0, max: 0 },
    { recovered: true, sessionAlive: true, resumesSoFar: 1, max: 1 },
    { recovered: true, sessionAlive: true, resumesSoFar: 2, max: 3.7 },
    { recovered: true, sessionAlive: true, resumesSoFar: 1.9, max: 2 },
    { recovered: true, sessionAlive: true, resumesSoFar: NAN },
    { recovered: true, sessionAlive: true, resumesSoFar: INF },
    { recovered: true, sessionAlive: true, resumesSoFar: -1 },
  ];
  return inputs.map((i) => ({
    fn: "resumeVerdict",
    input: { recovered: i.recovered, sessionAlive: i.sessionAlive, resumesSoFar: enc(i.resumesSoFar), max: i.max === undefined ? null : enc(i.max) },
    output: resumeVerdict(i),
  }));
}

function noteCases() {
  const base: ResumeNoteInput = {
    request: "add a health endpoint to the server",
    progress: "I have added the route and was about to write the test",
    pending: ["write src/server.ts", "bash: bun test"],
    stalledMs: 420_000, attempt: 1, max: 2,
  };
  const inputs: ResumeNoteInput[] = [
    base,
    { ...base, request: "", progress: "", pending: [] },
    { ...base, request: "q".repeat(400), progress: "a".repeat(300) },
    { ...base, request: "q".repeat(401), progress: "a".repeat(301) },
    { ...base, request: "q".repeat(5000), progress: "a".repeat(5000) },
    { ...base, request: "  spaced \t\n out \r\n  text  ", progress: "\n\n" },
    { ...base, request: "caf\u00e9 \u65e5\u672c\u8a9e \u00a0nbsp\u00a0 and \u3000ideographic", progress: "\u00e9".repeat(310) },
    { ...base, pending: ["  ", "", "real work", "\t\n"] },
    { ...base, pending: ["p".repeat(80), "p".repeat(81), " x  y "] },
    { ...base, stalledMs: NAN, attempt: NAN, max: INF },
    { ...base, stalledMs: -5, attempt: -1, max: 0 },
    { ...base, stalledMs: 0, attempt: 2.7, max: 3.2 },
    { ...base, stalledMs: 59_499 },
    { ...base, stalledMs: 59_500 },
    { ...base, stalledMs: 3_600_000 },
    { ...base, stalledMs: 7_384_000 },
    { ...base, request: "C:\\Users\\x\\file.ts and /usr/local/bin \"quoted\"", progress: "path/sep\\mix" },
  ];
  return inputs.map((i) => ({
    fn: "buildResumeNote",
    input: { request: i.request, progress: i.progress, pending: i.pending, stalledMs: enc(i.stalledMs), attempt: enc(i.attempt), max: enc(i.max) },
    output: buildResumeNote(i),
  }));
}

type WatchOp =
  | { t: "observe"; method: string; session: string; owner: string | null; at: number }
  | { t: "active"; at: number }
  | { t: "reset" };

function compactionCases() {
  const S = "_omp/compaction/start";
  const E = "_omp/compaction/end";
  const C = 30 * 60_000;
  const ob = (method: string, at: number, session = "main", owner: string | null = "main"): WatchOp =>
    ({ t: "observe", method, session, owner, at });
  const ac = (at: number): WatchOp => ({ t: "active", at });
  const scripts: WatchOp[][] = [
    [ac(0)],
    [ob(S, 0), ac(1), ob(E, 2), ac(3)],
    [ob(S, 0, "utility"), ac(1)],
    [ob(S, 0, "main", null), ac(1)],
    [ob(S, 0, "", ""), ac(1)],
    [ob(S, 0), ob(S, C - 60_000), ac(C - 1), ac(C), ac(C + 1)],
    [ob(S, 0), ob(S, 1), ob(E, 2, "utility"), ob(E, 3), ac(4), ob(E, 5), ac(6), ob(E, 7), ac(8)],
    [ob(E, 0), ob(E, 1), ac(2), ob(S, 3), ac(4)],
    [ob("_omp/other", 0), ob("session/update", 1), ac(2)],
    [ob(S, 100), { t: "reset" }, ac(101), ob(S, 200), ac(200 + C - 1), ac(200 + C)],
    [ob(S, 0), ob(S, 10), { t: "reset" }, ob(E, 20), ob(S, 30), ac(C + 29), ac(C + 30)],
    [ob(S, 5), ob(E, 6), ob(S, C + 100), ac(C + 101), ac(2 * C + 99), ac(2 * C + 100)],
  ];
  return scripts.map((ops) => {
    let now = 0;
    const w = new CompactionWatch(() => now);
    const out: (boolean | null)[] = [];
    for (const op of ops) {
      if (op.t === "reset") { w.reset(); out.push(null); continue; }
      now = op.at;
      out.push(op.t === "active" ? w.active : w.observe(op.method, op.session, op.owner));
    }
    return { fn: "CompactionWatch", input: ops, output: out };
  });
}

type MarkerOp = { t: "set"; mark: RecoverMark } | { t: "take" } | { t: "clear" };

function markerCases() {
  const m = (reason: string, pending: string[] = []): MarkerOp =>
    ({ t: "set", mark: { reason, at: NOW, silentMs: 420_000, pending } });
  const take: MarkerOp = { t: "take" };
  const clear: MarkerOp = { t: "clear" };
  const scripts: MarkerOp[][] = [
    [take],
    [m("stalled", ["write x.ts"]), take, take],
    [m("stalled"), clear, take],
    [m("a"), clear, m("a later stall"), take],
    [m("a"), m("b"), take, take],
    [clear, clear, take],
    [m("\u65e5\u672c", ["", "  ", "x"]), take],
    [m(""), take, m("again"), take],
    [take, m("late"), take],
    [m("x"), take, clear, take],
  ];
  return scripts.map((ops) => {
    const r = new RecoverMarker();
    const out: (RecoverMark | null)[] = [];
    for (const op of ops) {
      if (op.t === "set") r.set(op.mark);
      else if (op.t === "clear") r.clear();
      else out.push(r.take());
    }
    return { fn: "RecoverMarker", input: ops, output: out };
  });
}

export function cases(): unknown {
  return [
    ...episodes().map((e, i) => ({ fn: "newEpisode", input: enc(stamps[i]), output: encEp(newEpisode(stamps[i])) })),
    ...stepCases("onActivity", onActivity),
    ...stepCases("onProbe", onProbe),
    ...stepCases("onRecover", onRecover),
    ...verdictCases(),
    ...labelCases(),
    ...resumeCases(),
    ...noteCases(),
    ...compactionCases(),
    ...markerCases(),
  ];
}
