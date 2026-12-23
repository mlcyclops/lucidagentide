// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/goal_memory.ts: the two parsers over awkward markdown, and the file
// operations over a scratch workspace.

import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { words } from "./cases_common.ts";

// The rules of ADR-0845 are not in this branch's desktop/ yet: GOAL_MEMORY_TS names the file at commit 8a556f345.
const g: typeof import("../../../../desktop/goal_memory.ts") = await import(process.env.GOAL_MEMORY_TS ?? "../../../../desktop/goal_memory.ts");

const PARSE = [
  "", "just some markdown, not a loop", "# Goal loop: x\n\n## Result\nGoal met in 2 iterations: all pass\n", "# Goal loop:x", "#Goal loop: x", "#\n\nGoal loop: split", "# Goal loop:\nnext line", "# Goal loop:   ", "# Goal loop:   \n\n", "# Goal loop: \r\n- condition: c\r\n",
  "  # Goal loop: indented", "x\u2028# Goal loop: after ls", "# Goal loop: a\n# Goal loop: b", "## Goal loop: two hashes", "\ufeff# Goal loop: bom",
  "# Goal loop: g\n-condition:c\n- verify: `make test`\n", "# Goal loop: g\n- condition:\n\nthe next line\n- verify: `  `\n", "# Goal loop: g\n- verify: ``\n- verify: `second`\n", "# Goal loop: g\n- verify: `multi\nline`\n", "# Goal loop: g\n- verify: unquoted\n",
  "# Goal loop: g\n## Iteration 1\n##  Iteration 22\n##Iteration 3\n## Iteration x\n## Iteration\n4\n### Iteration 5\n ## Iteration 6\n## Iteration7\n", "# Goal loop: g\n##\n## Iteration 1\n",
  "# Goal loop: g\n## Result\nstopped: hit the cap\n\n\n", "# Goal loop: g\n## Result: inline\n## Result \n  goal MET  \n", "# Goal loop: g\n## Results\nnot this\n### Result\nthe subgoal met it", "# Goal loop: g\n##Result\ngoal met", "# Goal loop: g\ntext ## Result\ngoal met_x", "# Goal loop: g\n## Result\n", "# Goal loop: g\n## Result\ngoal not met", "# Goal loop: g\n## Result\n\u00e9goal met\u00e9", "# Goal loop: g\n## Result\nxgoal met", "# Goal loop: g\n## Result\ngoal metx goal met",
];
const PIECES = ["# ", "Goal loop:", "- ", "condition:", "verify:", " `", "`", "## ", "Iteration ", "Result", "goal met", "1", "\n", "\n", " ", "x"];

const SUMMARY = [
  "", "not a report", "# After-Action Report: Fix the auth flow\n\n**\u2705 Goal met** - all tests pass\n", "# After-Action Report: Big job\n\n**\u23f9\ufe0f Stopped** - hit the cap\n", "# After-Action Report:\nnext\n**\ud83d\uded1 Cancelled**", "# After-Action Report:   \n", "#After-Action Report: x", "## After-Action Report: x",
  "**\u2757 Error** first **\u2705 Goal met**", "***\u2705 three stars**", "**\u2705**", "**\u23f9 no selector**", "**\u2705 a*b** **\u2705 c**", "**\u2705 open", "**\u2705 multi\nline  **", "**bold** **\u2705 ok **", "# After-Action Report: " + "a".repeat(200), "# After-Action Report: " + "\u{1F600}".repeat(60),
];

type Ops = [string, string][];
const OPS: Ops[] = [
  [["list", ""], ["delete", ".omp/loops/a-g.report.md"], ["archive", ".omp/loops/a-g.report.md"], ["list", ""], ["list", "archived"], ["read", ".omp/loops/archived/a-g.report.md"], ["restore", ".omp/loops/archived/a-g.report.md"], ["archive", ".omp/loops/a-g.report.md"], ["delete", ".omp/loops/archived/a-g.report.md"], ["delete", ".omp/loops/archived/a-g.report.md"]],
  [["read", "outside.txt"], ["read", "../outside"], ["read", ""], ["read", ".omp/loops"], ["read", ".omp/loops/nope.md"], ["read", "/.omp/loops/a-g.report.md"], ["archive", "outside.txt"], ["archive", ""], ["restore", "outside.txt"], ["delete", "x/archived/y"], ["resume", "outside.txt"]],
  [["resume", ".omp/loops/a-g.md"], ["resume", ".omp/loops/a-g.md"], ["resume", ".omp/loops/missing.md"]],
  [["delete", ".omp/loops/archived/../a-g.md.bak"]], [["delete", "archived/a"]], [["read", ".omp/loops/a-g.report.md"]], [["archive", ".omp/loops/a-g.report.md"], ["list", "archived"]], [["restore", ".omp/loops/a-g.report.md"]], [["read", "../../outside.txt"]],
  [["archive", ".omp/loops/a-g.report.md///"], ["restore", ".omp/loops/archived/a-g.report.md"], ["delete", ".omp/loops/archived"], ["delete", ".omp/loops/archived/"], ["archive", ".omp/loops/missing.report.md"]],
  [["read", ".omp\\loops\\a-g.report.md"], ["read", ".omp//loops/\\/a-g.report.md"], ["read", "./.omp/loops/a-g.report.md"], ["read", ".omp/./loops/a-g.report.md"], ["read", ".omp/loops/./a-g.report.md"], ["read", ".omp/loops/archived/../a-g.report.md"], ["read", ".omp/loops/a-g.report.md/"], ["read", ".omp/loops/.."], ["read", ".omp/loops/."], ["read", ".omp/loops/archived"], ["read", ".omp/loops/archived/"], ["read", ".omp/loops/a-g.md"], ["read", ".omp/loops/a-g.report.md\0"], ["read", ".omp/loops/" + "a".repeat(5000) + ".report.md"]],
  [["read", ".OMP/loops/a-g.report.md"], ["read", ".omp/LOOPS/a-g.report.md"], ["archive", ".omp/loops/a-g.REPORT.md"], ["archive", ".omp/loops/\u0430-g.report.md"], ["archive", ".omp/loops/a\u2010g.report.md"], ["archive", " .omp/loops/a-g.report.md"], ["archive", ".omp/loops/a-g.report.md "], ["list", ""]],
  [["archive", ".omp\\loops//a-g.report.md"], ["archive", ".omp/loops/archived/a-g.report.md"], ["restore", ".omp/loops/a-g.report.md"], ["delete", ".omp/loops/archived/../archived/a-g.report.md"], ["delete", ".omp/loops/archived/sub/a-g.report.md"], ["delete", ".omp/loops/Archived/a-g.report.md"], ["resume", ".omp/loops/archived/a-g.report.md"], ["restore", ".omp\\loops\\archived\\a-g.report.md"], ["list", ""]],
  [["archive", ".omp/loops/a-g.md"], ["restore", ".omp/loops/archived/a-g.md"], ["delete", ".omp/loops/archived/a-g.md"], ["resume", ".omp/loops/a-g.report.md"], ["resume", ".omp//loops//a-g.md"], ["resume", ".omp/loops/../loops/a-g.md"]],
];

const files = (ws: string) => ["", "archived"].flatMap((d) => {
  const dir = join(ws, ".omp", "loops", d);
  let entries;
  try { entries = readdirSync(dir, { withFileTypes: true }); } catch { return []; } // a missing folder lists as empty
  return entries.filter((e) => e.isFile()).map((e) => e.name).sort().map((n) => [d ? `${d}/${n}` : n, readFileSync(join(dir, n), "utf8")]);
});

function scratch<T>(f: (ws: string) => T): T {
  const ws = mkdtempSync(join(tmpdir(), "lucid-jobs-goal-"));
  try { return f(ws); } finally { rmSync(ws, { recursive: true, force: true }); }
}

const FILES = [
  { id: "abc123", goal: "Make auth tests pass", condition: "npm test exits 0", command: "npm test" as string | null, iterations: [{ n: 1, summary: "  Fixed it.  ", done: false, reason: "1 failing" }, { n: 2, summary: "", done: true, reason: "all pass" }, { n: 3, summary: "   ", done: false, reason: "" }, { n: 4, summary: "y".repeat(1300), done: false, reason: "long" }], result: "Goal met in 2 iterations" },
  { id: "id", goal: "../../etc/passwd evil", condition: "c", command: null, iterations: [], result: "" },
  { id: "e", goal: "", condition: "", command: "", iterations: [], result: "x\ny" },
  { id: "u", goal: "\u0130stanbul \u212a \u65e5\u672c -- " + "long ".repeat(12), condition: "c", command: "a `b`", iterations: [], result: "r" },
  { id: "t", goal: "!!!", condition: "c", command: null, iterations: [], result: "r" },
  { id: "s", goal: "a".repeat(39) + " b", condition: "c", command: null, iterations: [], result: "r" },
  { id: "../x", goal: "escape", condition: "c", command: null, iterations: [], result: "r" },
  { id: "../../../x", goal: "escape", condition: "c", command: null, iterations: [], result: "r" },
  { id: "sub/dir", goal: "nested", condition: "c", command: null, iterations: [], result: "r" },
  { id: "a\\b", goal: "backslash", condition: "c", command: null, iterations: [], result: "r" },
  { id: "", goal: "no id", condition: "c", command: null, iterations: [], result: "r" },
  { id: "x".repeat(300), goal: "too long", condition: "c", command: null, iterations: [], result: "r" },
  { id: "\u65e5\u672c \u0430", goal: "script", condition: "c", command: null, iterations: [], result: "r" },
];

export default function (): Record<string, unknown[]> {
  return {
    goal_parse: [...PARSE, ...words(11, 200, PIECES), ...words(12, 100, PIECES).map((w) => "# Goal loop: g\n" + w)].map((content) => ({ content, expected: g.parseGoalMemory(content) })),
    goal_summary: [...SUMMARY, ...words(13, 100, ["# ", "After-Action Report:", "**", "\u2705", "*", " ", "\n", "ok"])].map((markdown) => ({ markdown, expected: g.summarizeReport(markdown) })),
    goal_files: FILES.map((c) => scratch((ws) => {
      const mem = g.startGoalMemory(ws, c.id, { goal: c.goal, condition: c.condition, command: c.command ?? undefined });
      for (const it of c.iterations) g.appendGoalIteration(mem, it.n, it.summary, it);
      g.finishGoalMemory(mem, c.result);
      const report = g.saveGoalReport(ws, c.id, c.goal, "R");
      const preflight = g.savePreflightReport(ws, c.id, c.goal, "P");
      return { ...c, rel: mem?.rel ?? null, report, preflight, tree: files(ws) };
    })),
    goal_ops: OPS.map((ops) => scratch((ws) => {
      const loops = join(ws, ".omp", "loops");
      mkdirSync(loops, { recursive: true });
      writeFileSync(join(loops, "a-g.report.md"), "report");
      writeFileSync(join(loops, "a-g.md"), "# Goal loop: g\n");
      writeFileSync(join(ws, "outside.txt"), "secret");
      const expected = ops.map(([op, rel]) =>
        op === "read" ? g.readGoalReport(ws, rel)
        : op === "archive" ? g.archiveGoalReport(ws, rel)
        : op === "restore" ? g.restoreGoalReport(ws, rel)
        : op === "delete" ? g.deleteGoalReport(ws, rel)
        : op === "resume" ? g.resumeGoalMemory(ws, rel)?.prior ?? null
        : g.listGoalReports(ws, 50, rel === "archived").map((r) => [r.rel, r.id]));
      return { ops, expected, tree: files(ws) };
    })),
  };
}
