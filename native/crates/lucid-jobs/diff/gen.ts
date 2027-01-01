// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential fixture generator: runs the TS originals in desktop/ and records input/expected pairs
// for tests/differential.rs. Run from the repo root: bun native/crates/lucid-jobs/diff/gen.ts
//
// Encodings (JSON cannot carry these): a non-finite or negative-zero f64 is {"$":"NaN"|"Infinity"|"-Infinity"|"-0"}.
// Instants are epoch milliseconds (numbers). Sets are sorted arrays. Each cron case names an IANA zone;
// gen.ts sets process.env.TZ to it before calling the TS code, Rust uses jiff's bundled tzdb for the same name.
import { describeCron, firesBetween, nextFire, parseCron } from "../../../../desktop/cron.ts";
import { addTurnSpend, normalizeBudget, overBudget } from "../../../../desktop/loop_budget.ts";
import { estimateGoalCost, estimateGoalTokens, formatTokens, formatUSD } from "../../../../desktop/loop_estimate.ts";
import { parseGoalVerdict } from "../../../../desktop/goal_verdict.ts";
import { enc } from "./cases_common.ts";
import loopReportCases from "./cases_loop_report.ts";
import loopRunlogCases from "./cases_loop_runlog.ts";
import goalMemoryCases from "./cases_goal_memory.ts";
import loopPreflightCases from "./cases_loop_preflight.ts";
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

// report_store reads homedir() at import time and Bun caches it at startup, so re-exec with HOME pointed at a scratch dir.
const scratch = process.env.LUCID_GEN_SCRATCH ?? mkdtempSync(join(tmpdir(), "lucid-jobs-gen-"));
if (!process.env.LUCID_GEN_SCRATCH) {
  const r = Bun.spawnSync([process.execPath, fileURLToPath(import.meta.url)], { env: { ...process.env, HOME: scratch, USERPROFILE: scratch, LUCID_GEN_SCRATCH: scratch }, stdout: "inherit", stderr: "inherit" });
  rmSync(scratch, { recursive: true, force: true });
  process.exit(r.exitCode ?? 1);
}
if (homedir() !== scratch) throw new Error("homedir() is not the scratch dir; refusing to touch the real home");
const reports = await import("../../../../desktop/report_store.ts");

const N = Number.NaN, INF = Infinity;
const u = (y: number, mo: number, d: number, h = 0, mi = 0, s = 0, ms = 0) => Date.UTC(y, mo - 1, d, h, mi, s, ms);

// July offset (getTimezoneOffset, minutes) proves the runtime honoured TZ.
const JULY: Record<string, number> = { UTC: 0, "America/New_York": 240, "Europe/London": -60, "Asia/Kolkata": -330, "Australia/Lord_Howe": -630 };
function setTz(tz: string) {
  process.env.TZ = tz;
  const off = new Date(Date.UTC(2026, 6, 1)).getTimezoneOffset();
  if (off !== JULY[tz]) throw new Error(`TZ ${tz} not honoured (offset ${off})`);
}
const sorted = (s: Set<number>) => [...s].sort((a, b) => a - b);
const ms = (d: Date | null) => d ? d.getTime() : null;

const out: Record<string, unknown[]> = {};
const add = (k: string, c: unknown) => (out[k] ??= []).push(c);

// ---- cron.parse
const parseExprs = [
  "*/15 9-17 1,15 * 1-5", "0 0 * * 7", "0 0 * * 0,7", "0 0 * * 0-7", "@daily", "@hourly", "@weekly", " @daily ", "@DAILY", "@monthly",
  "", "* * * *", "* * * * * *", "60 * * * *", "0 24 * * *", "0 0 0 * *", "0 0 * 13 *", "0 0 * * 8", "a b c d e", "0 0 * * 1-", "*/0 * * * *",
  "5-1 * * * *", "0 0 L * *", "0 0 * * mon", "5/15 * * * *", "1-5/0 * * * *", "1-5/2 * * * *", "0 0 */2 * *", "0 0 */1 * *", "0 0 1-31 * *",
  "0 0 * * */1", "0 0 * * */2", "  0   0 * *   *  ", "0\t0\t*\t*\t*", "0\u00a00 * * *", "01 02 * * *", "007 * * * *", "1,,2 * * * *", ",1 * * * *", "1, * * * *",
  "1e1 * * * *", "+1 * * * *", "-1 * * * *", "1.5 * * * *", "\u0663 * * * *", "99999999999999999999 * * * *", "*/99999999999999999999 * * * *", "1-5-7 * * * *",
  "*/ * * * *", "*/-1 * * * *", "* /5 * * * *", "*/5/2 * * * *", "0-59/20 * * * *", "59/10 * * * *", "0 0 31 2 *", "0 0 * 2,2,2 *", "*,5 * * * *", "5,* * * * *",
  "0 0 * * 7/2", "0 0 * * 5-7", "0 0 * * 6-7", "0 0 * * 7-7", "0 12 * * 1,3,5",
];
for (const expr of parseExprs) { const f = parseCron(expr); add("cron_parse", { expr, expected: f && { minute: sorted(f.minute), hour: sorted(f.hour), dom: sorted(f.dom), month: sorted(f.month), dow: sorted(f.dow), dom_any: f.domAny, dow_any: f.dowAny } }); }

// ---- cron.next and cron.fires
const NY = "America/New_York", LON = "Europe/London", KOL = "Asia/Kolkata", LH = "Australia/Lord_Howe";
const nextCases: [string, string, number][] = [
  ["UTC", "0 2 * * 1-5", u(2026, 10, 9, 1, 59)], ["UTC", "0 2 * * 1-5", u(2026, 10, 9, 2, 0)], ["UTC", "0 2 * * 1-5", u(2026, 10, 9, 2, 0, 0, 1)],
  ["UTC", "*/15 9-17 * * *", u(2026, 10, 8, 17, 45)], ["UTC", "*/15 9-17 * * *", u(2026, 10, 8, 9, 7, 30, 500)],
  ["UTC", "0 9 31 * *", u(2026, 4, 1)], ["UTC", "0 9 29 2 *", u(2026, 3, 1)], ["UTC", "0 9 30 2 *", u(2026, 1, 1)], ["UTC", "0 0 31 4 *", u(2026, 1, 1)],
  ["UTC", "0 12 13 * 5", u(2026, 10, 8, 13)], ["UTC", "0 12 13 * 5", u(2026, 10, 9, 13)], ["UTC", "0 0 29 2 1", u(2026, 2, 1)],
  ["UTC", "0 0 * * 7", u(2026, 10, 9)], ["UTC", "0 0 * * 0,7", u(2026, 10, 9)], ["UTC", "@weekly", u(2026, 10, 9)], ["UTC", "@hourly", u(2026, 10, 9, 5, 30)], ["UTC", "@daily", u(2026, 12, 31, 23, 59)],
  ["UTC", "59 23 31 12 *", u(2026, 1, 1)], ["UTC", "0 0 1 1 *", u(2026, 1, 1)], ["UTC", "*/7 */5 * * *", u(2026, 6, 1, 3, 59)], ["UTC", "5/15 * * * *", u(2026, 6, 1, 3, 4)],
  ["UTC", "bad", u(2026, 1, 1)], ["UTC", "", u(2026, 1, 1)], ["UTC", "0 0 29 2 *", u(2096, 3, 1)], ["UTC", "0 0 29 2 *", u(2024, 3, 1)], ["UTC", "0 0 29 2 *", u(2100, 1, 1)],
  ["UTC", "0 0 1,15 * 1", u(2026, 10, 1)], ["UTC", "30 4 1,15 * 5", u(2026, 10, 31, 4, 30)], ["UTC", "0 0 * 2 *", u(2026, 2, 28, 23, 59)],
  // New York: spring forward 2026-03-08 (07:00Z is 03:00 EDT; 02:00-03:00 local missing), fall back 2026-11-01 (06:00Z repeats 01:00-02:00 local)
  [NY, "30 2 * * *", u(2026, 3, 8, 5, 0)], [NY, "30 2 * * *", u(2026, 3, 7, 17, 0)], [NY, "30 2 * * *", u(2026, 3, 9, 6, 0)], [NY, "0 2 * * *", u(2026, 3, 8, 5, 0)],
  [NY, "15 2 8 3 *", u(2026, 3, 1)], [NY, "*/30 2 * * *", u(2026, 3, 8, 5, 0)], [NY, "0 3 * * *", u(2026, 3, 8, 5, 0)], [NY, "59 2 * * *", u(2026, 3, 8, 5, 0)], [NY, "30 1 * * *", u(2026, 3, 8, 5, 0)],
  [NY, "0,30 2-3 * * *", u(2026, 3, 8, 5, 0)], [NY, "30 2 * * *", u(2026, 3, 8, 7, 0)], [NY, "0 * * * *", u(2026, 3, 8, 6, 30)],
  [NY, "30 1 * * *", u(2026, 11, 1, 4, 0)], [NY, "30 1 * * *", u(2026, 11, 1, 5, 29)], [NY, "30 1 * * *", u(2026, 11, 1, 5, 30)], [NY, "30 1 * * *", u(2026, 11, 1, 5, 45)],
  [NY, "30 1 * * *", u(2026, 11, 1, 6, 30)], [NY, "30 1 * * *", u(2026, 11, 1, 6, 31)], [NY, "0 1 * * *", u(2026, 11, 1, 4, 0)], [NY, "0 1 * * *", u(2026, 11, 1, 5, 0)], [NY, "*/15 1 * * *", u(2026, 11, 1, 5, 50)],
  [NY, "59 1 * * *", u(2026, 11, 1, 5, 59)], [NY, "0 * * * *", u(2026, 11, 1, 5, 0)], [NY, "0 * * * *", u(2026, 11, 1, 6, 0)], [NY, "30 * * * *", u(2026, 11, 1, 5, 30)], [NY, "0 0 * * *", u(2026, 11, 1, 3, 59)],
  [LON, "30 1 * * *", u(2026, 3, 29, 0, 0)], [LON, "30 1 * * *", u(2026, 3, 28, 12, 0)], [LON, "0 1 * * *", u(2026, 3, 28, 12, 0)], [LON, "0 2 * * *", u(2026, 3, 28, 12, 0)],
  [LON, "30 1 * * *", u(2026, 10, 25, 0, 0)], [LON, "30 1 * * *", u(2026, 10, 25, 0, 30)], [LON, "30 1 * * *", u(2026, 10, 25, 1, 30)], [LON, "0 * * * *", u(2026, 10, 25, 0, 0)], [LON, "0 * * * *", u(2026, 10, 25, 1, 0)],
  [KOL, "30 5 * * *", u(2026, 6, 1)], [KOL, "0 0 * * 0", u(2026, 6, 1)], [KOL, "*/45 * * * *", u(2026, 6, 1, 18, 29)], [KOL, "0 0 * * *", u(2026, 6, 1, 18, 29)],
  [LH, "15 2 * * *", u(2026, 10, 3, 12, 0)], [LH, "0 2 * * *", u(2026, 10, 3, 12, 0)], [LH, "45 2 * * *", u(2026, 10, 3, 12, 0)], [LH, "*/10 2 * * *", u(2026, 10, 3, 15, 0)],
  [LH, "45 1 * * *", u(2026, 4, 4, 12, 0)], [LH, "45 1 * * *", u(2026, 4, 4, 14, 45)], [LH, "45 1 * * *", u(2026, 4, 4, 15, 15)], [LH, "0 2 * * *", u(2026, 4, 4, 12, 0)], [LH, "0 * * * *", u(2026, 4, 4, 14, 0)],
];
for (const [tz, expr, after] of nextCases) { setTz(tz); add("cron_next", { tz, expr, after, expected: ms(nextFire(expr, new Date(after))) }); }

const firesCases: [string, string, number, number, number][] = [
  ["UTC", "*/5 * * * *", u(2026, 6, 1, 0, 0), u(2026, 6, 1, 1, 0), 500], ["UTC", "@daily", u(2026, 6, 1), u(2026, 6, 4), 500], ["UTC", "@daily", u(2026, 6, 1), u(2026, 6, 4), 2],
  ["UTC", "@daily", u(2026, 6, 1), u(2026, 6, 4), 0], ["UTC", "@daily", u(2026, 6, 4), u(2026, 6, 1), 500], ["UTC", "@daily", u(2026, 6, 1), u(2026, 6, 1), 500],
  ["UTC", "@daily", u(2026, 6, 1), u(2026, 6, 2), 500], ["UTC", "@daily", u(2026, 6, 1, 0, 0, 0, 1), u(2026, 6, 2, 0, 0, 0, 1), 500], ["UTC", "bad", u(2026, 6, 1), u(2026, 6, 4), 500],
  ["UTC", "0 0 31 * *", u(2026, 1, 1), u(2027, 1, 1), 500], ["UTC", "0 0 29 2 *", u(2026, 1, 1), u(2033, 1, 1), 500], ["UTC", "* * * * *", u(2026, 6, 1), u(2026, 6, 2), 500], ["UTC", "* * * * *", u(2026, 6, 1), u(2026, 6, 2), 7],
  ["UTC", "0 12 13 * 5", u(2026, 1, 1), u(2026, 4, 1), 500], ["UTC", "0 0 * * 1-5", u(2026, 10, 5), u(2026, 10, 19), 500],
  [NY, "30 2 * * *", u(2026, 3, 6, 17), u(2026, 3, 10, 16), 500], [NY, "30 1 * * *", u(2026, 10, 30, 16), u(2026, 11, 3, 17), 500],
  [NY, "0 * * * *", u(2026, 3, 8, 5), u(2026, 3, 9, 4), 500], [NY, "0 * * * *", u(2026, 11, 1, 4), u(2026, 11, 2, 5), 500], [NY, "*/30 1-3 * * *", u(2026, 3, 8, 4), u(2026, 3, 8, 9), 500],
  [NY, "*/30 0-3 * * *", u(2026, 11, 1, 3), u(2026, 11, 1, 9), 500], [NY, "0 2 * * *", u(2026, 3, 1, 5), u(2026, 4, 1, 4), 500],
  [LON, "0 * * * *", u(2026, 3, 29, 0), u(2026, 3, 30, 0), 500], [LON, "0 * * * *", u(2026, 10, 25, 0), u(2026, 10, 26, 0), 500], [LON, "30 1 * * *", u(2026, 3, 27, 12), u(2026, 3, 31, 12), 500],
  [KOL, "0 */6 * * *", u(2026, 6, 1), u(2026, 6, 3), 500], [LH, "0 * * * *", u(2026, 10, 3, 12), u(2026, 10, 4, 12), 500], [LH, "0 * * * *", u(2026, 4, 4, 12), u(2026, 4, 5, 12), 500],
  [LH, "15 2 * * *", u(2026, 10, 2, 12), u(2026, 10, 6, 12), 500], [LH, "45 1 * * *", u(2026, 4, 3, 12), u(2026, 4, 7, 12), 500],
];
for (const [tz, expr, from, to, limit] of firesCases) { setTz(tz); add("cron_fires", { tz, expr, from, to, limit, expected: firesBetween(expr, new Date(from), new Date(to), limit).map((d) => d.getTime()) }); }

setTz("UTC");
const describeExprs = ["0 2 * * *", "30 18 * * 1-5", "0 9 * * 0,6", "0 9 * * 6,0", "0 9 * * 7", "15 7 * * 1,3", "0 * * * *", "30 * * * *", "5 * * * *", "*/15 9-17 * * 1-5", "nope", "", "@daily", "@hourly", "@weekly",
  "0 0 1 * *", "0 0 * * 1", "0 9 * 6 *", "0 9 15 * *", " 0 2 * * * ", "0  2 * *  *", "0 0 * * 1,2,3,4,5", "0 0 * * 5,1,4,3,2", "0 0 * * 1-3", "0 12 * * 0-6", "0 0 * * 0,7", "9 5 * * 3", "*/5 * * * *", "0 0-23 * * *", "0 0-22 * * *", "0 2 * 1-12 *", "0 2 * 1-11 *", "61 * * * *"];
for (const expr of describeExprs) add("cron_describe", { expr, expected: describeCron(expr) });

// ---- goal_verdict
const longReason = "x".repeat(300), bmp = "\u00e9".repeat(260), emoji120 = "\u{1F600}".repeat(130);
const verdicts = [
  '{"done": true, "reason": "all tests pass"}', '{"done": false, "reason": "2 tests failing"}', 'Result: {"done": false, "reason": "2 tests failing"} ok', '{"done": "yes", "reason": "x"}', '{"done": 1, "reason": "x"}',
  '{"done": true}', '{"done": true, "reason": null}', '{"done": true, "reason": 42}', '{"done": true, "reason": 0.1}', '{"done": true, "reason": 1e21}', '{"done": true, "reason": -0}', '{"done": true, "reason": 12345678901234567890}',
  '{"done": true, "reason": true}', '{"done": true, "reason": false}', '{"done": true, "reason": [1,2,3]}', '{"done": true, "reason": [null,1,[2,3]]}', '{"done": true, "reason": {"a":1}}', '{"done": true, "reason": []}', '{"done": true, "reason": ""}',
  '{"done": true, "reason": "' + longReason + '"}', '{"done": true, "reason": "' + bmp + '"}', '{"done": true, "reason": "' + emoji120 + '"}', '{"done": true, "reason": "a\\nb\\u00e9\\ud83d\\ude00"}',
  '{"done": true, "reason": "a}b"}', '{"a":{"done":true}}', '{ foo } {"done":true,"reason":"second"}', '{"reason":"first","done":true}', '{"done":true,"done":false}', '{"done": false, "done": true}', '{"done": true "reason": "x"}', '{"done": tru',
  '{"done": true, "reason": "x",}', '{"done": True}', '{"done": NaN}', "{'done': true}", '{"done": true, "reason": "x"} trailing {"done": false}', 'prefix {"done"\n: true,\n"reason": "multi\\nline"} suffix', '{"done"}', '{"x": "done"}',
  "", "   \n ", "I think it might be okay maybe?", "The command passed with exit code 0.", "Tests passed but lint failed.", "It finished with exit code 1.", "All tests pass", "SUCCESS", "succeeded", "Build Succeeded!", "exit code 0", "exit code 10",
  "passed but still running", "not done yet", "all good: success, no errors", "passed, 0 errors", "unsuccessful", "success-ful", "no failures: passed", "passed\u00e9", "\u00e9passed", "x\u00e9failed passed", "passedfail", "pass", "done", "  padded passed  ", "\ufeffpassed", "PASSED " + longReason, "failed " + bmp, "passed! " + emoji120,
  "İ passed", "Ǆ passed", "\u212a passed",
];
for (const out_ of verdicts) add("goal_verdict", { out: out_, expected: parseGoalVerdict(out_) });

// ---- loop_budget
const spends = [{ usd: 0, peak: 0, turns: 0 }, { usd: 0.07, peak: 9000, turns: 2 }, { usd: 1e-9, peak: 1, turns: 41 }];
const turnIn: [number, number][] = [[0.02, 1200], [0.05, 3400], [N, -100], [-0.5, INF], [-INF, N], [INF, 5], [0, 0], [0.1, 9000], [0.1, 100], [1e300, 1e300], [0.3, 0.3], [5e-324, 1], [-0, -0]];
for (const s of spends) for (const [uu, c] of turnIn) {
  const r = addTurnSpend({ usd: s.usd, peakContextTokens: s.peak, turns: s.turns }, uu, c);
  add("budget_add_turn", { spend: { usd: enc(s.usd), peak: enc(s.peak), turns: s.turns }, usd: enc(uu), ctx: enc(c), expected: { usd: enc(r.usd), peak: enc(r.peakContextTokens), turns: r.turns } });
}
const overIn: [number, number][] = [[0.49, 0.5], [0.5, 0.5], [0.51, 0.5], [9999, 0], [9999, -1], [0, 0], [0, 0.01], [N, 1], [1, N], [INF, 1], [1, INF], [INF, INF], [-1, 1], [0.1 + 0.2, 0.3], [1, -0], [1e-300, 1e-300]];
for (const [s, c] of overIn) add("budget_over", { spent: enc(s), cap: enc(c), expected: overBudget(s, c) });
const normIn = [2.5, 0, -3, 1.239, 1.234, 1.235, 1.005, 0.005, 0.004, 0.0049999, 1e-9, 5e-324, 1e21, 1e300, 123456.789, N, INF, -INF, -0, 0.1 + 0.2, 99.995, 2.675];
for (const x of normIn) add("budget_normalize", { cap: enc(x), expected: enc(normalizeBudget(x)) });
const normStr = ["2.5", "1.239", "abc", "", "  ", " 2.5 ", "\t3\n", ".5", "5.", "+3", "-3", "1e2", "1E2", "1e-2", "1_0", "1,5", "Infinity", "-Infinity", "NaN", "0", "-0", "00012", "1e400", "5e-324", "1 2", "1.2.3", "2.675", "\u00a07\u00a0", "--1", "1e", "e1", "0.005", "1.005"];
for (const s of normStr) add("budget_normalize_str", { s, expected: enc(normalizeBudget(s)) });

// ---- loop_estimate
const iterIn = [6, 0, 99, N, 1, 20, 21, 1.9, 0.9, -5, -0.5, INF, -INF, 2.5, 19.999, 1e30, -0];
for (const x of iterIn) add("estimate_tokens", { max_iters: enc(x), expected: estimateGoalTokens({ maxIters: x }) });
const flat = { inPerM: 10, outPerM: 10 };
const costIn: [number, { inPerM: number; outPerM: number }, { inPerM: number; outPerM: number }, number][] = [
  [1, flat, flat, 0], [1, flat, flat, 1], [6, flat, flat, 0], [99, flat, flat, 0], [6, { inPerM: 3, outPerM: 15 }, { inPerM: 0.25, outPerM: 1.25 }, 0.9], [6, { inPerM: 3, outPerM: 15 }, { inPerM: 0.25, outPerM: 1.25 }, 0.5],
  [N, flat, flat, 0.5], [3, flat, flat, N], [3, flat, flat, 2], [3, flat, flat, -1], [3, flat, flat, INF], [3, flat, flat, -INF], [3, flat, flat, 0.3333333333333333], [0, flat, flat, 0.7], [20, { inPerM: 15, outPerM: 75 }, { inPerM: 0.8, outPerM: 4 }, 0.85],
  [5, { inPerM: 0, outPerM: 0 }, flat, 0.5], [5, { inPerM: N, outPerM: 1 }, flat, 0.5], [5, { inPerM: 1e308, outPerM: 1e308 }, flat, 0.5], [4, { inPerM: -3, outPerM: 15 }, flat, 0.2],
];
for (const [x, m, c, r] of costIn) {
  const e = estimateGoalCost({ maxIters: x, makerPrice: m, checkerPrice: c, cacheRate: r });
  add("estimate_cost", { max_iters: enc(x), maker: { in_per_m: enc(m.inPerM), out_per_m: enc(m.outPerM) }, checker: { in_per_m: enc(c.inPerM), out_per_m: enc(c.outPerM) }, cache: enc(r), expected: { iters: e.iters, net: enc(e.net), full: enc(e.full), savings: enc(e.savings), cache_rate: enc(e.cacheRate) } });
}
const usdIn = [0, 0.426, 12.3, 0.005, 0.015, 0.025, 1.005, 2.675, -0.004, -0.005, -0.006, -1.5, -0, 1e21, 1e20, 123456789.987, N, INF, -INF, 0.1 + 0.2, 0.994, 0.995, 99.999, 5e-324];
for (const x of usdIn) add("format_usd", { n: enc(x), expected: formatUSD(x) });
const tokIn = [900, 1_500, 21_000, 63_000, 1_200_000, 0, 999, 999.5, 1000, 1049, 1050, 9999, 9999.9, 10_000, 10_499, 10_500, 999_499, 999_500, 999_999, 999_999.9, 1_000_000, 1_049_999, 1_050_000, 12_345_678, 1e12, 1e21, N, INF, -INF, -5, -1500, -0, 0.1 + 0.2, 0.5, 1e-7];
for (const x of tokIn) add("format_tokens", { n: enc(x), expected: formatTokens(x) });

// ---- report_store
const briefs = join(scratch, ".omp", "lucid-briefs");
const archive = join(briefs, "archived");
type BFile = { name: string; text: string; secs: number; archived?: boolean };
const put = (f: BFile) => { const dir = f.archived ? archive : briefs; mkdirSync(dir, { recursive: true }); writeFileSync(join(dir, f.name), f.text); utimesSync(join(dir, f.name), f.secs, f.secs); };
const wipe = () => rmSync(briefs, { recursive: true, force: true });

for (const [id, role] of [
  ["1", "Product Owner"], ["1", "  -- QA / Test --  "], ["1", ""], ["1", "!!!"], ["1", "\u65e5\u672c"], ["1", "Kelvin \u212a"], ["1", "\u0130stanbul"], ["1", "a very long role name that goes past the cap"],
  ["1", "twenty-three characters -x"], ["abc", "dev"], ["../../x", "dev"], ["..", "dev"], ["a/b", "dev"], ["", "dev"], ["1", "Stra\u00dfe \u0391\u03a3"], ["1", "42"],
] as [string, string][]) {
  wipe();
  add("brief_save", { id, role, expected: reports.saveBrief(id, role, "# T") });
}

const one = (name: string, text: string): BFile => ({ name, text, secs: 7 });
const listScen: { files: BFile[]; limit: number; archived: boolean }[] = [
  ...["## Sub\n# Top", "#NoSpace\r\n# Real\r\nmore", "  # indented", "\uFEFF# after a BOM", "x\u2028# after a line separator", "x\u0085# after NEL", "#  ", "# ", "#\n", "#\n\n  Spans  \nlines", "#\n \n", "#\t\u00a0tabbed\u00a0 \r", "#\u0085nel", "# " + "\u{1F600}".repeat(61), "# " + "a".repeat(200), "", "# one\n# two"].map((text) => ({ files: [one("1-t.md", text)], limit: 50, archived: false })),
  { files: ["100-dev.md", "200-po-lead.md", "notes.md", "A1B-X.md", "-x.md", "1-.md", ".md", "\u00e9-x.md", "a_b-c.md", "1-a\u2028b.md"].map((n, i) => ({ name: n, text: "# " + n, secs: 100 - i })), limit: 50, archived: false },
  { files: [{ name: "1-a.md", text: "# old", secs: 10 }, { name: "2-a.md", text: "# new", secs: 30 }, { name: "3-a.md", text: "# mid", secs: 20 }, one("skip.txt", "# no"), one("X.MD", "# no")], limit: 2, archived: false },
  { files: [{ name: "c-x.md", text: "# c", secs: 1 }, { name: "a-x.md", text: "# a", secs: 3 }, { name: "B-x.md", text: "# B", secs: 2 }], limit: 50, archived: false },
  { files: [one("1-a.md", "# t")], limit: 0, archived: false },
  { files: [one("1-a.md", "# active"), { name: "2-b.md", text: "# gone", secs: 9, archived: true }], limit: 50, archived: true },
  { files: [one("1-a.md", "# active"), { name: "2-b.md", text: "# gone", secs: 9, archived: true }], limit: 50, archived: false },
  { files: [], limit: 50, archived: false },
];
for (const sc of listScen) {
  wipe();
  sc.files.forEach(put);
  add("brief_list", { ...sc, expected: reports.listBriefs(sc.limit, sc.archived) });
}

type BOp = [string, string, boolean?];
const names = (d: string) => { try { return readdirSync(d); } catch { return []; } }; // a missing folder lists as empty
const tree = () => [briefs, archive].map((d) => names(d).filter((n) => n !== "archived").sort().map((n) => [n, readFileSync(join(d, n), "utf8")]));
const opScen: BOp[][] = [
  [["delete", "1-a.md"], ["archive", "1-a.md"], ["archive", "1-a.md"], ["read", "1-a.md"], ["read", "1-a.md", true], ["restore", "1-a.md"], ["archive", "1-a.md"], ["delete", "1-a.md"], ["delete", "1-a.md"]],
  [["restore", "1-a.md"]], [["archive", "missing.md"], ["restore", "missing.md"], ["delete", "missing.md"], ["read", "missing.md"]],
  [["read", "../../outside.md"]], [["read", "/1-a.md"]], [["read", "x/../1-a.md"]], [["read", ""]], [["read", ".."]],
  [["archive", ""]], [["restore", ""]], [["delete", ""]], [["archive", "../../outside.md"]], [["delete", "../1-a.md"]], [["archive", "/1-a.md"], ["delete", "/1-a.md"]],
  [["archive", "1-a.md"], ["delete", "x/../1-a.md"]],
];
for (const ops of opScen) {
  wipe();
  put(one("1-a.md", "# t"));
  writeFileSync(join(scratch, "outside.md"), "secret");
  const results = ops.map(([op, rel, archived]) =>
    op === "read" ? reports.readBrief(rel, archived ?? false)
    : op === "archive" ? reports.archiveBrief(rel)
    : op === "restore" ? reports.restoreBrief(rel)
    : reports.deleteBrief(rel));
  add("brief_ops", { ops, expected: results, tree: tree() });
}
rmSync(scratch, { recursive: true, force: true });

// ---- one file per later module
for (const cases of [loopReportCases, loopRunlogCases, goalMemoryCases, loopPreflightCases]) Object.assign(out, cases());

const body = Object.entries(out).map(([k, v]) => `${JSON.stringify(k)}: [\n${v.map((c) => "  " + JSON.stringify(c)).join(",\n")}\n]`).join(",\n");
// JSON.stringify writes a lone surrogate as a `\udXXX` escape (an odd run of backslashes), a pair as raw text.
if (/(?<!\\)(?:\\\\)*\\ud[89a-f][0-9a-f]{2}/.test(body)) throw new Error("lone surrogate in fixture: serde_json cannot read it");
writeFileSync(new URL("../tests/fixtures/differential.json", import.meta.url), `{\n${body}\n}\n`);
console.log(Object.entries(out).map(([k, v]) => `${k}=${v.length}`).join(" "));
