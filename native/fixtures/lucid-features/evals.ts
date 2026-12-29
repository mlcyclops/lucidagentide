// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Writes evals.json beside this script: what the TypeScript evaluation report and rollup give for generated inputs,
// with the real DuckDB module behind the two ledgers. native/crates/lucid-features/tests/evals_differential.rs compares.
// The two route bodies are cut out of desktop/dev.ts and run as they are. Seeded: no clock, no randomness.
// Run from the repo root: bun native/fixtures/lucid-features/evals.ts
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { renderTurnEvalReport, evalMetricsForTurn, type ObservedTurn } from "../../../harness/brief/eval_report.ts";
import { computeEvalMetrics, hourEt, renderEvalMarkdown, renderLatencyRollupMarkdown, rollupLatency, type ApiLatencyCall, type RunRecord } from "../../../harness/brief/evals.ts";
import { renderEvalMetricsRollupMarkdown } from "../../../harness/brief/eval_metrics_report.ts";
import { Db } from "../../../harness/memory/db.ts";
import { evalMetricsToSample, ingestEvalMetrics, readEvalMetricsRows, type IngestStats } from "../../../harness/memory/eval_metrics_ingest.ts";
import { ingestLatency, readLatencyCalls } from "../../../harness/memory/latency_ingest.ts";
import { prng } from "../../crates/lucid-features/diff/prng.ts";

const here = import.meta.dir;
const dev = readFileSync(join(here, "..", "..", "..", "desktop", "dev.ts"), "utf8");
const NOW = 1_783_432_800_000;
const random = prng(187);
const { below, pick, many } = random;
const chance = (percent: number): boolean => below(100) < percent;

function cut(from: string, start: string, end: string): string {
  const a = dev.indexOf(start, dev.indexOf(from));
  const b = dev.indexOf(end, a);
  if (a < 0 || b < 0) throw new Error(`desktop/dev.ts no longer holds ${start} ... ${end}`);
  return dev.slice(a, b);
}
const transpile = (code: string): string => new Bun.Transpiler({ loader: "ts" }).transformSync(code);

// ── POST /api/eval/report ──
const readBodyLine = "const b = await readBody<Partial<ObservedTurn>>(req);";
const coerce = cut('"/api/eval/report"', readBodyLine, "const { title, markdown } = renderTurnEvalReport(turn);").slice(readBodyLine.length);
const route = new Function(`const Date = { now: () => ${NOW} };\n${transpile(`function route(b) {${coerce}\n return turn; }`)}\nreturn route;`)() as (b: unknown) => ObservedTurn;

const TEXTS = ["", "  ", "app.ts", "src/a.ts", "a|b\"c", "x\u00d7y\u2014z", "\ud83d\ude00 face", "line\nbreak", "bun test harness/", "cargo clippy", "npm run test", "tsc", "lint", "BUN TEST", "xbun test", "bun tests", "\u017fomething", "z".repeat(90), "deep/er/" + "n".repeat(40) + ".rs", "\ufeff\u00a0x\u0085", "trailing/"];
const ANY: unknown[] = [null, true, false, 0, 1, 7, 2.5, -3, 0.049, 12.35, 1e21, 1e-7, 2147483648, "", "  ", "12", " 0x1A ", "1e3", "abc", "Infinity", "-5", [], [1], [null], ["3"], [1, 2], {}, { a: 1 }];
// Every spelling of a number that `Number()` reads, and near misses.
const PREFIXED: unknown[] = ["0b101", "0B11", "0o17", "0O7", "0x+5", "0X1F", "0x", "0b2", "+0x1", "-0b1", " 0b1 ", "0x" + "f".repeat(20), "0x20000000000001", ["0b11"], [["0o7"]]];
const num = (): unknown => chance(82) ? pick([0, 1, 3, 10, 63, 140, 999, 1000, 1049, 1050, 2400, 16300, 200000, 1234567]) : chance(75) ? pick(ANY) : pick(PREFIXED);
const text = (): unknown => chance(80) ? pick(TEXTS) : pick(ANY);
const put = (o: Record<string, unknown>, key: string, percent: number, value: () => unknown): void => { if (chance(percent)) o[key] = value(); };

function body(): unknown {
  const b: Record<string, unknown> = {};
  put(b, "runId", 70, text);
  put(b, "model", 80, () => chance(80) ? pick(["claude-opus-5", "gpt|x", "m\u00e9"]) : pick(ANY));
  put(b, "ctxTokens", 85, num);
  put(b, "outputTokens", 85, num);
  put(b, "totalTokens", 85, num);
  put(b, "costUsd", 80, () => chance(80) ? pick([0, 0.005, 0.015, 1.005, 0.42, 1234.5, -1]) : pick(ANY));
  put(b, "when", 30, text);
  put(b, "subagents", 20, num);
  put(b, "tools", 90, () => chance(95) ? Array.from({ length: below(9) }, () => {
    if (chance(5)) return pick(ANY);
    const t: Record<string, unknown> = {};
    put(t, "name", 95, () => chance(85) ? pick(["read", "edit", "bash", "write", " edit ", "cargo test", "pytest", "", "unattributed", "Zed", "abc"]) : pick(ANY));
    put(t, "path", 65, text);
    put(t, "add", 55, num);
    put(t, "del", 55, num);
    return t;
  }) : pick(ANY));
  put(b, "failures", 60, () => Array.from({ length: below(4) }, () => {
    if (chance(5)) return pick(ANY);
    const f: Record<string, unknown> = {};
    put(f, "tool", 92, () => chance(90) ? pick(["bash", "read", " bash ", "", "search", "cargo test"]) : pick(ANY));
    put(f, "reason", 70, text);
    put(f, "cmd", 60, text);
    return f;
  }));
  return b;
}

const line = (turn: ObservedTurn): string => JSON.stringify(evalMetricsToSample(evalMetricsForTurn(turn), NOW));
// Many distinct names, each more than once, so the order of first appearance shows.
const manyNames = {
  runId: "many", model: "m",
  tools: Array.from({ length: 90 }, (_, i) => ({ name: `tool-${(i * 7) % 40}`, path: `dir/${(i * 11) % 50}.ts`, add: i, del: i % 3 })),
  failures: Array.from({ length: 30 }, (_, i) => ({ tool: `tool-${(i * 13) % 55}`, reason: "r" })),
};
const requests = Array.from({ length: 40 }, (_, i) => {
  const text = JSON.stringify(i === 0 ? manyNames : chance(4) ? pick([[], 3, "x"]) : body());
  const turn = route(JSON.parse(text));
  const { title, markdown } = renderTurnEvalReport(turn);
  return { body: text, title, markdown, line: line(turn) };
});

// ── runs with the signals the route never supplies ──
const count = (): number => pick([0, 1, 2, 3, 6, 12, 40]);
const size = (): number => pick([0, 1, 4, 55, 63, 140, 999, 2400, 16300, 209000]);
function run(i: number): RunRecord {
  const tools = Array.from({ length: chance(70) ? below(10) : 0 }, () => {
    const t: Record<string, unknown> = {};
    put(t, "name", 75, () => pick(["read", "edit", "bash", " bash ", "", "b|a\u00d7", "\ud83d\ude00", "\ufb01le", "unattributed"]));
    put(t, "kind", 60, () => pick(["read", "edit", "other", "", "a-very-long-kind-name"]));
    put(t, "detail", 60, () => pick(TEXTS));
    put(t, "ok", 55, () => chance(70));
    put(t, "durationMs", 50, () => pick([0, 1, 15, 999, 1000, 1050, 3000, 4000, 61000, 0.5]));
    return t;
  });
  const r: RunRecord = {
    runId: `run-${i}`, model: pick(["claude-opus-5", "gpt|x", "m"]),
    tokens: { ctx: size(), output: size(), total: size() }, costUsd: pick([0, 0.005, 1.005, 0.42, 12]),
    toolCalls: chance(50) ? tools.length : count(),
    toolFailures: Array.from({ length: chance(50) ? below(4) : 0 }, () => ({
      tool: pick(["bash", "read", "ghost", "", "cargo test"]), reason: "r", cmd: chance(60) ? pick(TEXTS) : undefined,
    })),
    files: Array.from({ length: below(4) }, (_, n) => ({
      path: chance(50) ? `dir/f${n}.ts` : pick(TEXTS), add: size(), del: chance(50) ? 0 : size(),
      ...(chance(20) ? { aiAdd: size(), aiDel: size() } : {}),
    })),
    tools: tools.length ? tools : undefined,
  };
  if (chance(40)) r.reEdits = count();
  if (chance(35)) r.tests = { pass: count(), fail: count() };
  if (chance(35)) r.ac = { total: count(), met: count() };
  if (chance(25)) r.cleanLoc = size();
  if (chance(30)) r.dod = { total: count(), met: count() };
  return r;
}
const runs = Array.from({ length: 56 }, (_, i) => {
  const r = run(i);
  const m = computeEvalMetrics(r);
  return {
    run: r,
    markdown: renderEvalMarkdown(m, { costUsd: r.costUsd, totalTokens: r.tokens.total, when: chance(30) ? "2026-07-07" : undefined }),
    line: JSON.stringify(evalMetricsToSample(m, NOW)),
  };
});

// ── POST /api/eval/rollup ──
const AsyncFunction = Object.getPrototypeOf(async () => {}).constructor;
const rollupBody = cut('"/api/eval/rollup"', "if (existsSync(EVAL_METRICS_LOG_PATH))", "const id = String(Date.now());");
const rollupRoute = new AsyncFunction(
  "db", "existsSync", "EVAL_METRICS_LOG_PATH", "LATENCY_LOG_PATH", "ingestEvalMetrics", "ingestLatency", "readEvalMetricsRows",
  "readLatencyCalls", "renderEvalMetricsRollupMarkdown", "rollupLatency", "renderLatencyRollupMarkdown",
  `${transpile(`async function body() {${rollupBody}\n return markdown; }`)}\nreturn body();`,
) as (...args: unknown[]) => Promise<string>;

// Every accepted row has its own time: DuckDB leaves the order of equal ones open.
let serial = 0;
const stamp = (): number => {
  serial++;
  const day = pick([
    Date.UTC(2026, 6, 15), Date.UTC(2026, 0, 15), Date.UTC(2026, 2, 8), Date.UTC(2026, 10, 1), Date.UTC(1966, 6, 4), Date.UTC(1800, 0, 1),
  ]);
  return day + below(24) * 3_600_000 + serial;
};
// Spellings JSON.stringify never writes.
const raw = (json: string): string => json.replaceAll('"@negzero"', "-0.0").replaceAll('"@sur"', '"a\\ud800"').replaceAll('"@pair"', '"\\ud83d\\ude00"');
const wrap = (json: string): string => chance(6) ? `\ufeff ${json}\r` : chance(4) ? `\u00a0${json}\t` : chance(2) ? `\u0085${json}` : json;
const JUNK = ["", "   ", "{ not json", "null", "[]", "7", '"text"', "{}", '{"runId":"x","model":"m"}', '{"id":"x"'];

const WIDE: unknown[] = [null, 0, "@negzero", 1.25, 2.35, -7.5, 33.3, 2147483647, 2147483648, -2147483648.9, -2147483649, 1e19, 1e20, 9223372036854774784, "5", true, []];
const VALUES = ["churnPct", "tokensPerNetLoc", "tokensPerCleanLoc", "contextEfficiency", "toolFailRate", "wastedTokensEst", "testPassRate", "specConformance", "predictedAcceptance", "tokensPerQualityFeat"];
function metricsLine(ids: string[]): string {
  if (chance(8)) return pick(JUNK);
  const id = ids.length && chance(10) ? pick(ids) : chance(3) ? pick(["", "@sur", "a\u0000b"]) : `run-${ids.length}-${serial}`;
  ids.push(id);
  const s: Record<string, unknown> = {
    runId: chance(2) ? 5 : id,
    model: chance(2) ? pick([null, 3]) : pick(["claude-opus-5", "claude-opus-5", "haiku-4-5", "gpt|x", "", "@sur", "m\u00e9"]),
    ts: chance(5) ? pick([253402300800000, 8.7e15, "1", null, -62198755200001 - ++serial, 1000.5 + ++serial]) : stamp(),
    grossAdd: size(), grossDel: size(), netLoc: size() - 100,
  };
  if (chance(8)) s[pick(["grossAdd", "grossDel", "netLoc"])] = pick(WIDE);
  for (const key of VALUES) s[key] = chance(30) ? null : pick([0, 1, 5.5, 8, 10, 33.3, 40, 66.7, 300, 1049.5, 3164, 18700]);
  if (chance(12)) s[pick(VALUES)] = pick(WIDE);
  if (chance(5)) delete s[pick([...VALUES, "tiers", "netLoc", "model"])];
  if (!("tiers" in s) && chance(95)) {
    s.tiers = Object.fromEntries(VALUES.filter(() => chance(90)).map((k) => [k, chance(92) ? pick(["direct", "proxy", "needs_signal"]) : pick(["", 0, null, 5, true, [1, null, "a"], { b: 1 }, "@pair", 1e300])]));
    if (chance(4)) s.tiers = pick([[1, 2], [], {}, "x", null, { churnPct: "@sur" }, { "@sur": 1 }]);
  }
  let out = raw(JSON.stringify(s));
  // Half a surrogate pair outside `tiers`, and a field written twice: the last one counts.
  if (chance(10)) out = out.slice(0, -1) + "," + pick(['"x\\ud800":1', '"note":"\\udc00"', '"tiers":{"churnPct":"direct"}', '"tiers":{"churnPct":"a\\ud800"}', '"tiers":{"\\udc00":1}', '"tiers":null', '"ti\\u0065rs":[]']) + "}";
  return wrap(out);
}

function latencyLine(ids: string[]): string {
  if (chance(8)) return pick(JUNK);
  const id = ids.length && chance(10) ? pick(ids) : `lat-${ids.length}-${serial}`;
  ids.push(id);
  const s: Record<string, unknown> = {
    id: chance(2) ? pick(["", 5]) : id,
    model: chance(2) ? null : pick(["claude-opus-5", "haiku-4-5", "gpt", "@sur"]),
    ts: chance(4) ? pick([253402300800000, "1", null]) : stamp(),
    ttftMs: pick([0, 90, 200, 400, 999, 1000, 1050, 5600, 1.9]),
    totalMs: pick([500, 3000, 12000]),
    ok: chance(85),
  };
  if (chance(6)) s[pick(["ttftMs", "totalMs"])] = pick([-5, -3e9, 3e9, 2147483647, "1", null]);
  if (chance(3)) s.ok = pick(["yes", 1, null]);
  put(s, "tokensIn", 25, () => chance(60) ? 4000 : chance(50) ? pick(PREFIXED) : pick([null, "12", "", "abc", 3e9, 2.9, [], [null], [1, 2], {}, true]));
  put(s, "tokensOut", 25, () => chance(70) ? 500 : pick(["x", -2147483649, ["7"], { toString: 1 }, "0b1", "0x+5"]));
  put(s, "costUsd", 25, () => chance(70) ? 0.5 : pick([null, "abc", 1e20, 1e19, 2147483648, {}, { toString: 1 }, "@negzero", "0x" + "f".repeat(17), "0o17"]));
  put(s, "sessionId", 25, () => chance(70) ? "s1" : pick([null, 5, 5.5, true, 1e20, {}, [], ["a"]]));
  return wrap(raw(JSON.stringify(s)));
}

const scratch = mkdtempSync(join(tmpdir(), "lucid-evals-fixture-"));
const ledgers: unknown[] = [];
try {
  for (let i = 0; i <= 30; i++) {
    const evalIds: string[] = [], latencyIds: string[] = [];
    const many_ = (make: (ids: string[]) => string, ids: string[]): string | null =>
      chance(8) ? null : Array.from({ length: below(16) }, () => make(ids)).join("\n") + (chance(80) ? "\n" : "");
    // The last pair holds many models, each more than once.
    const crowd = (make: (n: number) => object): string => Array.from({ length: 50 }, (_, n) => JSON.stringify(make(n))).join("\n");
    const metrics = i < 30 ? many_(metricsLine, evalIds)
      : crowd((n) => ({ runId: `c${n}`, model: `model-${(n * 7) % 35}`, ts: stamp(), grossAdd: n, grossDel: 0, netLoc: n, tiers: {} }));
    const latency = i < 30 ? many_(latencyLine, latencyIds)
      : crowd((n) => ({ id: `c${n}`, model: `model-${(n * 7) % 35}`, ts: Date.UTC(2026, 6, 15, 15) + n, ttftMs: n, totalMs: n, ok: true }));
    const metricsPath = join(scratch, `${i}.metrics.jsonl`), latencyPath = join(scratch, `${i}.latency.jsonl`);
    if (metrics != null) writeFileSync(metricsPath, metrics);
    if (latency != null) writeFileSync(latencyPath, latency);
    const db = await Db.open(join(scratch, `${i}.duckdb`));
    try {
      let metricStats: IngestStats | null = null, latencyStats: IngestStats | null = null;
      const markdown = await rollupRoute(
        db, existsSync, metricsPath, latencyPath,
        async (d: Db, p: string) => (metricStats = await ingestEvalMetrics(d, p)),
        async (d: Db, p: string) => (latencyStats = await ingestLatency(d, p)),
        readEvalMetricsRows, readLatencyCalls, renderEvalMetricsRollupMarkdown, rollupLatency, renderLatencyRollupMarkdown,
      );
      ledgers.push({
        metrics, latency, markdown, metricStats, latencyStats,
        // Of a row's tiers the report reads the known names that are set, as text.
        rows: (await readEvalMetricsRows(db)).map((r) => JSON.stringify({ ...r, tiers: Object.fromEntries(VALUES.flatMap((k) => r.tiers?.[k] ? [[k, [r.tiers[k]].join()]] : [])) })),
        calls: await readLatencyCalls(db, { includeFailed: true }),
      });
    } finally {
      db.close();
    }
  }
} finally {
  rmSync(scratch, { recursive: true, force: true });
}

// ── latency: hours of the day, and the comparisons the route does not render ──
const around = [
  Date.UTC(2026, 2, 8, 7), Date.UTC(2026, 10, 1, 6), Date.UTC(2007, 2, 11, 7), Date.UTC(2006, 3, 2, 7), Date.UTC(1974, 0, 6, 7),
  Date.UTC(1942, 1, 9, 7), Date.UTC(1919, 2, 30, 7), Date.UTC(1883, 10, 18, 17), Date.UTC(1800, 0, 1, 12, 56, 2), Date.UTC(1800, 0, 1, 13), 0,
  Date.UTC(2026, 6, 15, 12), Date.UTC(2026, 6, 15, 21),
];
const hours = [
  ...around.flatMap((t) => [t - 1, t, t + 3_599_999]),
  -8.64e15, -62_198_755_200_001, -377_705_116_800_001, 253_402_214_400_000 + 3 * 3_600_000, 253_402_300_799_999,
  ...Array.from({ length: 80 }, () => (below(2_000_000) - 1_000_000) * 3_600_000 + below(3_600_000)),
].map((ts) => [ts, hourEt(ts).hour]);

const FEW = ["a", "b", "c"], MANY = Array.from({ length: 25 }, (_, i) => `model-${i}`);
const calls = (models: string[]): ApiLatencyCall[] => Array.from({ length: below(30) + (models === MANY ? 40 : 0) }, () => ({
  model: pick(models), ts: stamp(), ttftMs: pick([0, 90, 200, 999, 1050, 5600]), totalMs: pick([500, 3000, 12345]), ok: true,
}));
const comparisons = Array.from({ length: 16 }, (_, i) => {
  const period = pick(["weekly", "monthly"] as const), metric = pick(["ttft", "total"] as const), businessOnly = i > 0 && chance(60);
  const models = i === 0 ? MANY : FEW;
  const now = calls(models), before = i === 0 || chance(80) ? calls(models) : null;
  const roll = (c: ApiLatencyCall[]) => rollupLatency(c, { period, periodStart: 0, metric, businessOnly });
  return { period, metric, businessOnly, now, before, markdown: renderLatencyRollupMarkdown(roll(now), before ? roll(before) : undefined) };
});

// The repo holds no literal dash characters, so they are written escaped.
const fixture = JSON.stringify({ now: NOW, requests, runs, ledgers, hours, comparisons }).replace(/[\u2013\u2014]/g, (c) => `\\u${c.charCodeAt(0).toString(16)}`);
writeFileSync(join(here, "evals.json"), fixture + "\n");
