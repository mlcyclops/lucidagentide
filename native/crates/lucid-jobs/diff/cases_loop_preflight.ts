// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/loop_preflight.ts: specs with blank, odd and seeded random answers,
// prior-run histories, and model replies.

import * as p from "../../../../desktop/loop_preflight.ts";
import { parseRunLog, runRecordLine, type LoopRunRecord } from "../../../../desktop/loop_runlog.ts";
import { words } from "./cases_common.ts";

const ANSWERS = [undefined, "", "   ", "a", "ab", "abc", "abcdef", "\u{1F600}\u{1F600}\u{1F600}", "workspace", "branch: x", "  padded...  ", "dots...", "...", "a | b\\c\r\nd", "\ufeffx\u0085", "do not touch `secrets`.", "long ".repeat(30)];
const GOALS = ["", "speed things up", "Make all auth tests pass and fix lint", "   spaced goal here   ", "a | b\nc", "ends with dots....", "\u{1F600}".repeat(6), "x".repeat(78) + "\u{1F600}y", "\n\n", "g".repeat(200)];
const TEXT_KEYS = ["command", "scope", "doneDefinition", "nonGoals", "risks", "feedback", "engineerNotes"] as const;

const full: p.PreflightSpec = { goal: "Make all auth tests pass", command: "npm test", scope: "branch: feat/auth", budgetUsd: 2, maxIters: 6, checkerIsCheap: true, doneDefinition: "42 tests green.", nonGoals: "edit payments.", risks: "infra", feedback: "no flakes", engineerNotes: "small diffs" };
const SPECS: p.PreflightSpec[] = [
  { goal: "" }, full,
  ...[0, -1, 0.005, 1234.5, 2].map((budgetUsd) => ({ ...full, budgetUsd })),
  ...[0, 1.5, 1e21].map((maxIters) => ({ ...full, maxIters, checkerIsCheap: false })),
  ...ANSWERS.flatMap((a) => [Object.assign({ goal: "Make all auth tests pass" }, ...TEXT_KEYS.map((k) => (a === undefined ? {} : { [k]: a }))) as p.PreflightSpec]),
  ...GOALS.map((goal) => ({ ...full, goal })),
  ...Array.from({ length: 60 }, (_, i) => {
    const picks = words(100 + i, TEXT_KEYS.length, ["a", " ", ".", "|", "\\", "\n", "`", "xy", "\u00e9"]);
    return { goal: words(200 + i, 1, ["goal", " ", ".", "word ", "|", "\n"])[0]!, ...Object.fromEntries(TEXT_KEYS.flatMap((k, j) => ((i >> (j % 6)) & 1 ? [[k, picks[j]!]] : []))) } as p.PreflightSpec;
  }),
];

const base: LoopRunRecord = { ts: 1, id: "r", goal: "make auth tests pass", outcome: "stopped", outcomeReason: "3 lint errors remain", iterations: 5, maxIters: 6, durationMs: 1, tools: 1, toolsByType: {}, added: 0, removed: 0, hasLoc: false, errors: 0, websites: 0, spendUsd: 0.4, hasSpend: true };
const RUNS: LoopRunRecord[] = [
  { ...base, id: "a", ts: 1 }, { ...base, id: "b", goal: "update the changelog", ts: 2 }, { ...base, id: "c", goal: "fix auth tests and lint", ts: 3, outcome: "met", hasSpend: false },
  { ...base, id: "d", goal: "Auth | lint\\ tests\npass now " + "z".repeat(80), ts: 4, outcome: "weird" as LoopRunRecord["outcome"], outcomeReason: "a|b\\\r\n" + "q".repeat(120), spendUsd: 1.005 },
  { ...base, id: "e", goal: "changelog auth", ts: 3, outcome: "error", iterations: 1.5, spendUsd: -1 }, { ...base, id: "f", goal: "\u65e5\u672c lint", ts: 9, outcome: "cancelled", outcomeReason: "" },
];
const HISTORY: [string, number, number][] = [["make all auth tests pass", 3, 6], ["", 3, 0], ["the and for", 3, 2], ["update changelog", 1, 1], ["auth lint changelog tests", 50, 6], ["lint", 0, 6], ["nothing shared", 3, 1], ["AUTH-TESTS", 2, 6], ["pass2 now", 3, 6], ["\u65e5\u672c", 3, 6], ["lint pass", 6, 6], ["changelog", 3, 2]];

const REPLIES = [
  "", "not json at all", "{", "}", "} {", "{}", "noise {\"maturedGoal\":\"do X\",\"suggestedCommand\":\"make test\"} trailing", "{\"maturedGoal\":\"a\"} {\"risks\":\"b\"}", "{\"maturedGoal\": 7, \"definitionOfDone\": null, \"suggestedCommand\": [\"x\"], \"nonGoals\": {}, \"risks\": true}",
  "{\"maturedGoal\":\"  padded  \",\"definitionOfDone\":\"\",\"suggestedCommand\":\"\",\"nonGoals\":\"n\",\"risks\":\"r\"}", "{\"risks\":\"" + "x".repeat(700) + "\"}", "{\"risks\":\"first\",\"risks\":\"second\"}", "```json\n{\"nonGoals\":\"fenced\"}\n```", "{\"a\":{\"maturedGoal\":\"nested\"}}", "{\"maturedGoal\":\"trailing comma\",}", "{'maturedGoal':'single'}",
];
const MERGE_SPECS: p.PreflightSpec[] = [{ goal: "g" }, { goal: "g", doneDefinition: "", command: "", nonGoals: "", risks: "" }, { goal: "g", doneDefinition: "mine", command: "cmd", nonGoals: "no", risks: "r" }];

export default function (): Record<string, unknown[]> {
  return {
    preflight_spec: SPECS.map((spec, i) => {
      const readiness = p.assessReadiness(spec);
      const goal = p.maturedGoalFrom(spec);
      const digest = i % 3 === 0 ? "Prior runs of similar loops:\n- x" : "";
      return { spec, readiness: { summary: readiness.summary, score: readiness.score }, checks: readiness.checks.map((c) => [c.key, c.label, c.ok, c.weight, c.nudge ?? null]), goal, criteria: p.successCriteria(spec), digest, prompt: p.preflightUserPrompt(spec, digest), design: p.renderLoopDesign(spec, readiness, goal) };
    }),
    preflight_system: Array.from({ length: 10 }, () => ({ expected: p.preflightSystemPrompt() })),
    preflight_history: HISTORY.map(([goal, limit, count]) => {
      const log = RUNS.slice(0, count).map(runRecordLine).join("\n");
      const records = parseRunLog(log);
      const relevant = p.relevantPriorRuns(records, goal, limit);
      const spec = { goal };
      return { log, goal, limit, total: count, ids: relevant.map((r) => r.id), digest: p.summarizePriorRuns(relevant), section: p.renderPriorRuns(count, relevant), design: p.renderLoopDesign(spec, p.assessReadiness(spec), "a\nb", { total: count, relevant }) };
    }),
    preflight_reply: REPLIES.flatMap((out) => MERGE_SPECS.map((spec) => {
      const expected = p.parsePreflightJson(out);
      const m = p.mergeMatured(spec, expected);
      return { out, spec, expected, merged: { doneDefinition: m.doneDefinition, command: m.command, nonGoals: m.nonGoals, risks: m.risks } };
    })),
  };
}
