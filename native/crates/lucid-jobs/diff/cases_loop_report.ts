// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/loop_report.ts: fixed edge inputs plus seeded random text.

import * as r from "../../../../desktop/loop_report.ts";
import { enc, words } from "./cases_common.ts";

const NAMES = [
  "", "   ", "Edit", "Write", "Bash", "execute_command", "Grep", "Read", "WebFetch", "web_search", "WebSearch", "web search", "web  search", "web\nsearch", "web\u{1F600}search", "web\u00e9search",
  "Google", "brave", "ddg", "curl", "browse", "apply_patch", "create", "insert", "replace", "shell", "run", "terminal", "process", "glob", "ripgrep", "rg", "cat", "open", "view", "delete", "remove",
  "rm", "rm -x", "rmdir", "rm_x", "rm9", "rm\u00e9", "xrm", "task", "agent", "delegate", "spawn", "MyCustomThing!!", "!!!", "a - b", "--x--", "\ufeffEdit\ufeff", "\u0085Edit", "\u0130nit", "todo",
  "a_very_long_unknown_tool_kind_name_here", "0123456789012345678901234567890", "\u65e5\u672c", "A \u65e5 B",
];
const URL_TEXT = [
  "", "see https://example.com/docs. also https://example.com/docs and http://a.io/x)", "HTTPS://A.io/X and https://a.io/x", "nothing ftp://x", "https:// x", "http://", "https://.", "http://...",
  "http:/x", "httpss://x", "shttp://x", "xhttps://y.z/q?u=https://b.com", "<https://a.b> \"http://c.d\" 'http://e.f' `http://g.h` {http://i.j} [http://k.l]", "https://a.b/(x)", "https://a.b/x]).,;:!?", "https://a.b\u00a0c https://d.e\u0085f",
  "http\u017f://x.y", "https://" + "a".repeat(250), "https://" + "a".repeat(190) + "\u{1F600}b", "https://\u00e9.com/\u65e5", "https://A.com https://a.com https://a.com/ .https://b.com.",
  "https://a|b\\c", "http://x\u2028http://y",
];
const NUMSTAT = [
  "", "12\t3\tsrc/a.ts\n0\t8\tsrc/b.ts\n", "-\t-\timg.png\n5\t0\tnote.md", "1\t2\ta\tb", "1\t2\t", "1\t2", "a\t2\tx", "1\t-\tx", "  7\t7\tpadded  ", "\u00a01\t1\tnbsp", "1 2 x", "01\t02\tz",
  "1.5\t2\tx", "+1\t2\tx", "\u0663\t1\tx", "1\t1\ta\rb", "1\t1\tx\r\n2\t2\ty\r\n", "1\t1\ta\u2028b", "3\t4\t{old => new}/f",
];
const REASONS = ["", "3 of 5 tests fail", "Lint errors remain!", "a1b22c", "# already # hashed#1", "\u0130stanbul 7", "caf\u00e9 au lait", "one two three four five six seven eight nine ten eleven twelve thirteen", "\n\t", "!!!", "\u0663 errors", "A\u00a0B\ufeffC"];
const DURATIONS = [0, 1, 49, 50, 150, 250, 449, 499, 500, 800, 850, 950, 999, 1000, 1005, 9949, 9950, 9999, 10000, 10499, 10500, 59499, 59500, 60000, 61000, 192000, 3599499, 3599500, 3600000, 3840000, 86400000, 3.6e12, -1, -1000, -90000, Number.NaN, Infinity, -Infinity];
const SPENDS = [0, -0, 0.000001, 0.004, 0.005, 0.009999, 0.01, 0.014999, 0.015, 0.025, 0.1, 1.005, 2.675, 12.3, 1e6, 1e21, -0.004, -1.5, Number.NaN, Infinity];
const BARS: [number, number, number][] = [[5, 10, 10], [0, 10, 4], [99, 0, 4], [3, 10, 20], [1, 40, 20], [1, 8, 4], [3, 8, 4], [7, 7, 20], [8, 7, 20], [1, 3, 20], [2, 3, 20], [1, 1000000, 20], [4294967295, 4294967295, 20], [5, 10, 0], [13, 26, 1]];

const PIES: [string, Record<string, number>][] = [
  ["T", { edit: 3, read: 0 }], ["T", { a: 0 }], ["T", {}], ["Tool calls by type", { b: 2, a: 2, c: 5 }], ["\"T\"\n[x]{y}", { "a\"b": 1, "  ": 2, ["a".repeat(40)]: 1 }], ["", { x: 1 }], ["t".repeat(30) + "\u{1F600}b", { y: 1 }],
];
const XY: [string, (string | number)[], number[], string | undefined][] = [
  ["L", ["Added", "Removed"], [0, 0], undefined], ["L", ["Added", "Removed"], [12, 4], "Lines"], ["L", [], [], undefined], ["E", [1, 2, 3], [0, 1, 0], "Errors"], ["Q\"", ["[a]", ""], [1, 2], "\n"],
];

const blockSets: r.LoopBlock[][] = [
  [],
  [{ iter: 1, tool: "npm", tier: "T2", reason: "risk-dial" }, { iter: 1, tool: "rm", tier: "T4", reason: "catastrophic" }, { iter: 2, tool: "bash", tier: "T4", reason: "security-gate" }],
  [{ iter: 3, tool: "a|b\\c\r\nd" + "x".repeat(80), tier: "T3", reason: "managed-deny" }],
  Array.from({ length: 53 }, (_, i) => ({ iter: i + 1, tool: "t" + i, tier: (["T0", "T1", "T2", "T3", "T4"] as const)[i % 5]!, reason: (["call-budget", "risk-dial"] as const)[i % 2]! })),
];
const dials: (r.LoopMetrics["dial"] | null)[] = [null, {}, { shell: "T1", "web-fetch": "T0" }, { subagent: "T4", "web-search": "T2", delete: "T3", edit: "T1", shell: "T0", "web-fetch": "T2" }];

function metrics(over: Partial<r.LoopMetrics>): r.LoopMetrics {
  return {
    goal: "make auth tests pass", condition: "npm test exits 0", command: "npm test", outcome: "met", outcomeReason: "all tests pass", iterations: 2, maxIters: 6, durationMs: 192000,
    toolCalls: { edit: 4, shell: 6, read: 2 }, loc: { added: 40, removed: 9, files: 3 }, errors: [{ iter: 1, detail: "tool call rejected: bash" }], blocks: [], dial: { shell: "T1", "web-fetch": "T0" },
    websites: ["https://example.com/docs"], perIteration: [{ n: 1, tools: 7, errors: 1, done: false, reason: "1 test still failing" }, { n: 2, tools: 5, errors: 0, done: true, reason: "all green" }],
    ...over,
  };
}
export const METRICS: r.LoopMetrics[] = [
  metrics({}),
  metrics({ toolCalls: {}, loc: null, errors: [], websites: [], outcome: "stopped", outcomeReason: "hit the cap", perIteration: [{ n: 1, tools: 0, errors: 0, done: false, reason: "" }], dial: undefined }),
  metrics({ outcome: "cancelled", command: "", condition: "", loc: { added: 0, removed: 0, files: 1 }, spendUsd: 0.004, budgetUsd: 2, peakContextTokens: 21000 }),
  metrics({ outcome: "error", command: undefined, goal: "a|b\nc", spendUsd: 0, budgetUsd: 0, peakContextTokens: 0, blocks: blockSets[1]! }),
  metrics({ spendUsd: null, budgetUsd: 3, perIteration: [], errors: [{ iter: 1, detail: "path C:\\tmp | bad\r\n" + "\u00e9".repeat(200) }] }),
  metrics({ errors: Array.from({ length: 52 }, (_, i) => ({ iter: i + 1, detail: "d" + i })), websites: ["https://a.io/x|y", "https://b.io"], blocks: blockSets[3]!, loc: { added: 1200, removed: 3, files: 9 } }),
  metrics({ spendUsd: 12.5, peakContextTokens: 1500000, perIteration: [{ n: 1, tools: 1, errors: 0, done: false, reason: "regex a\\|b failed " + "z".repeat(150) }] }),
];

export default function (): Record<string, unknown[]> {
  return {
    report_normalize: [...NAMES, ...words(1, 120, ["web", "search", "fetch", " ", "rm", "_", "-", "Edit", "X", "\n", "9", "\u{1F600}", "se", "a"])].map((raw) => ({ raw, expected: r.normalizeToolName(raw) })),
    report_urls: [...URL_TEXT, ...words(2, 120, ["http", "s", "://", "a", ".", " ", ")", "]", "\"", "HTTP", "/", "?", "!", "\u00e9"])].flatMap((text) => [50, 2, 0].map((cap) => ({ text, cap, expected: r.extractUrls(text, cap) }))),
    report_numstat: NUMSTAT.map((out) => ({ out, expected: r.parseNumstat(out) })),
    report_stall: [...REASONS, ...words(3, 80, ["a", "B", "1", "23", " ", "#", "-", "\u00e9", "\n", "x y"])].map((reason) => ({ reason, expected: r.stallSignature(reason) })),
    report_bar: BARS.map(([value, max, width]) => ({ value, max, width, expected: r.bar(value, max, width) })),
    report_spend: SPENDS.map((n) => ({ n: enc(n), expected: r.formatSpend(n) })),
    report_duration: DURATIONS.map((n) => ({ n: enc(n), expected: r.formatDuration(n) })),
    report_pie: [...PIES, ["T", { z: 1, y: 1, x: 1 }] as [string, Record<string, number>], ["T", { big: 100, small: 1 }] as [string, Record<string, number>], ["T", { q: 4294967295 }] as [string, Record<string, number>]].map(([title, data]) => ({ title, data: Object.entries(data), expected: r.mermaidPie(title, data) })),
    report_xy: [...XY, ...XY.map(([t, x, v]) => [t + "2", x, v.map((n) => n * 7), "Y"] as [string, (string | number)[], number[], string])].map(([title, x, values, y]) => ({ title, x: x.map(String), values, y: y ?? "Count", expected: r.mermaidBar(title, x, values, y) })),
    report_blocks: blockSets.flatMap((blocks) => dials.map((dial) => ({ blocks, dial, expected: r.renderBlocks(blocks, dial ?? undefined) }))),
    report_full: [...METRICS, ...METRICS.map((m) => ({ ...m, durationMs: 800, maxIters: 1, iterations: 1 }))].map((m) => ({ metrics: { ...m, toolCalls: Object.entries(m.toolCalls) }, expected: r.renderLoopReport(m), summary: r.summarizeLoop(m) })),
  };
}
