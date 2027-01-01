// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// Golden pairs for native/crates/lucid-ui/src/areas/chat/steps.rs, from the real TS modules.
import { describeTool } from "../../../../desktop/renderer/tool_describe.ts";
import { foldSummary, stepKey } from "../../../../desktop/renderer/tool_fold.ts";
import { resultWindowLine } from "../../../../desktop/renderer/result_window_view.ts";

const calls = [
  { name: "bash", intent: "Running the lane tests", title: "bun test", input: "bun test" },
  { name: "other", title: "Reading model role settings" },
  { name: "bash", kind: "execute", title: "bash", input: "bun test desktop" },
  { name: "execute", title: "execute" },
  { name: "edit", path: "src/app.ts" },
  { name: "edit", path: "  ", input: "\n\n  first line  \nsecond" },
  { name: "grep", input: "TODO\n  in: src" },
  { name: "read", input: "x".repeat(200) },
  { name: "read", input: "\u00e9".repeat(97) },
  { name: "read", input: JSON.stringify({ path: "desktop/turn_progress.ts", limit: 40 }, null, 2) },
  { name: "other", input: "{\n  \"flag\": true" },
  { name: "other", input: "{\"path\": \"  \", \"url\": \"https://x.y\\nmore\"}" },
  { name: "other", input: "{\"path\": 3, \"query\": \"q1\", \"query\": \"q2\"}" },
  { name: "other" },
  { name: "tool", title: "tool" },
  { name: "read", input: "a.ts" },
  { name: "fetch" },
  { name: "task" },
  { name: "mystery", kind: "other", title: "one" },
  { name: "x", kind: "Read", title: "READ" },
  { name: "webfetch", title: "Fetch it now" },
];
const keys = [["bash", "git  status\n"], ["execute", "git status"], ["read", "a.ts"], ["bash", "a.ts"], ["tool", "", ""], ["Glob", "", " Src/*.TS\t x "]];
const folds: [string[], number][] = [
  [["bash", "read", "grep", "read", "grep", "read"], 2], [[], 3], [[], 0], [[], 2.7], [["webfetch"], 0],
  [["edit", "write", "task", "mystery", "mystery", "browse", "browse"], 1], [["create", "agent"], 0],
];
const spills = [
  { storedBytes: 2.1 * 1024 * 1024, shownBytes: 3.7 * 1024, artifactId: "0" },
  { storedBytes: 1000, shownBytes: 1023.5 },
  { storedBytes: 1.25 * 1024, shownBytes: -1 },
  { storedBytes: 1.75 * 1024 * 1024, shownBytes: 0.5 },
];
const out = {
  describe: calls.map((c) => ({ in: c, out: describeTool(c) })),
  stepKey: keys.map(([n, i, t]) => ({ name: n, input: i, intent: t ?? null, out: stepKey(n!, i, t) })),
  fold: folds.map(([q, p]) => ({ quick: q, processing: p, out: foldSummary(q, p) })),
  spill: spills.map((s) => ({ in: s, out: resultWindowLine(s) })),
};
await Bun.write(new URL("./steps.json", import.meta.url), JSON.stringify(out, null, 1) + "\n");
