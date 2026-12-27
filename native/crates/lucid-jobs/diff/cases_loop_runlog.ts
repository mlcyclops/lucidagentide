// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/loop_runlog.ts: hostile and coerced run-log lines.

import * as l from "../../../../desktop/loop_runlog.ts";
import { enc } from "./cases_common.ts";
import { METRICS } from "./cases_loop_report.ts";

const base = { ts: 1000, id: "r", goal: "g", outcome: "met", outcomeReason: "ok", iterations: 2, maxIters: 6, durationMs: 1000, tools: 4, toolsByType: { shell: 4 }, added: 0, removed: 0, hasLoc: false, errors: 0, websites: 0, spendUsd: 0, hasSpend: false };
const line = (over: Record<string, unknown>) => JSON.stringify({ ...base, ...over });

const ODD_VALUES = ["", " 12 ", "0x1f", "0b11", "0o7", "1e3", ".5", "5.", "+3", "-3", "Infinity", "-Infinity", "infinity", "inf", "nan", "1_0", "0x", "-0x1", "\u00a07\u00a0", "abc", true, false, null, [], [5], ["7"], [1, 2], [null], [true], {}, -0, 1.5, 1e21, 1e-7, 0.1 + 0.2];
const ODD_REASONS = [undefined, null, 0, -0, 1.5, 1e21, true, false, "", [1, null, [2, 3]], {}, "3 of 5 tests fail", "2 of 5 tests fail", "caf\u00e9 \u{1F600}", "quote \" back \\ nl \n tab \t ctl \u0001 ls \u2028"];

const LOGS: string[] = [
  "", "\n\n", "not json", "{\"partial\": true}", "null", "5", "\"x\"", "[1]", "{\"id\":1,\"goal\":\"g\",\"outcome\":\"met\"}", "{\"id\":\"a\",\"goal\":\"g\"}",
  "{\"id\":\"a\",\"goal\":\"g\",\"outcome\":\"met\"}", "\ufeff{\"id\":\"bom\",\"goal\":\"g\",\"outcome\":\"met\"}\r", "{\"id\":\"a\",\"goal\":\"g\",\"outcome\":\"weird\",\"id\":\"b\"}", "{\"id\":\"a\",\"goal\":\"g\",\"outcome\":\"met\",}",
  "{\"id\":\"big\",\"goal\":\"g\",\"outcome\":\"met\",\"ts\":1e999,\"iterations\":-1e999}",
  [line({ id: "1" }), "", "not json", line({ id: "2", outcome: "stopped", outcomeReason: "stopped: 3 of 5 tests fail" }), line({ id: "3", outcome: "stopped", outcomeReason: "stopped: 1 of 5 tests fail" }), line({ id: "4", outcome: "error", outcomeReason: "loop error: timeout" }), line({ id: "5", outcome: "cancelled", outcomeReason: "" }), line({ id: "6", outcome: "stopped", outcomeReason: "!!!" })].join("\n"),
  [line({ iterations: 3, toolsByType: { edit: 1, shell: "2" }, tools: 3, added: 10, errors: 1, spendUsd: 0.1, hasSpend: true, command: "npm test" }), line({ iterations: 4, spendUsd: 0.2, hasSpend: true, command: 7 }), line({ toolsByType: null, spendUsd: 9, hasSpend: "true", hasLoc: true }), line({ toolsByType: "x", outcome: "stopped", durationMs: 7 })].join("\n"),
  line({ toolsByType: ["3", null] }),
  ...ODD_VALUES.map((v) => line({ ts: v, iterations: v, maxIters: v, durationMs: v, tools: v, toolsByType: { k: v }, added: v, removed: v, errors: v, websites: v, spendUsd: v, hasSpend: v, hasLoc: v, command: v })),
  ...ODD_REASONS.map((v) => line({ outcome: "stopped", outcomeReason: v })),
  [line({ iterations: 1 }), line({ iterations: 2 }), line({ iterations: 2, outcome: "stopped", outcomeReason: "cap" })].join("\n"),
];

/** A number as JSON.stringify writes it (non-finite is null), so the Rust side compares plain JSON. */
const stats = (s: l.RunStats) => JSON.parse(JSON.stringify({ ...s, toolsByType: Object.entries(s.toolsByType) }));

/** The TS keeps a parsed record's raw `toolsByType` values; the port coerces them as `aggregateRuns` does. */
const coerced = (r: l.LoopRunRecord): l.LoopRunRecord => ({ ...r, toolsByType: Object.fromEntries(Object.entries(r.toolsByType).map(([k, v]) => [k, Number(v) || 0])) });

export default function (): Record<string, unknown[]> {
  return {
    runlog_parse: LOGS.map((content) => {
      const records = l.parseRunLog(content);
      const s = l.aggregateRuns(records);
      return { content, lines: records.map((r) => l.runRecordLine(coerced(r))), stats: stats(s), summary: l.summarizeRunStats(s) };
    }),
    runlog_record: [...METRICS, ...METRICS.map((m) => ({ ...m, spendUsd: 0.1 + 0.2, durationMs: 0.5 }))].map((m, i) => ({
      metrics: { ...m, toolCalls: Object.entries(m.toolCalls) }, id: "id" + i, ts: enc(1_700_000_000_000 + i), expected: l.runRecordLine(l.toRunRecord(m, { id: "id" + i, ts: 1_700_000_000_000 + i })),
    })),
  };
}
