// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/goal_memory.test.ts
//
// P-GOAL.3 (ADR-0046): the loop's durable on-disk memory. Verifies the markdown record (header +
// per-iteration outcomes + result), that a null/unwritable memory is a safe no-op, and that the path
// stays confined to `.omp/loops/` even for a hostile goal string.

import { describe, expect, test } from "bun:test";
import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { appendGoalIteration, appendRunLog, archiveGoalReport, deleteGoalReport, finishGoalMemory, listGoalReports, listResumableLoops, parseGoalMemory, readGoalReport, readRunLog, restoreGoalReport, resumeGoalMemory, savePreflightReport, saveGoalReport, startGoalMemory, summarizeReport } from "./goal_memory.ts";

describe("goal_memory", () => {
  test("writes a durable markdown record under .omp/loops/", () => {
    const ws = mkdtempSync(join(homedir(), ".lucid-goalmem-"));
    try {
      const mem = startGoalMemory(ws, "abc123", { goal: "Make auth tests pass", condition: "npm test exits 0", command: "npm test" });
      expect(mem).not.toBeNull();
      expect(mem!.rel.replace(/\\/g, "/")).toContain(".omp/loops/");
      expect(existsSync(mem!.path)).toBe(true);

      appendGoalIteration(mem, 1, "Fixed the token parser.", { done: false, reason: "1 test still failing" });
      appendGoalIteration(mem, 2, "Fixed the expiry check.", { done: true, reason: "all tests pass" });
      finishGoalMemory(mem, "Goal met in 2 iterations: all tests pass");

      const md = readFileSync(mem!.path, "utf8");
      expect(md).toContain("# Goal loop: Make auth tests pass");
      expect(md).toContain("- verify: `npm test`");
      expect(md).toContain("## Iteration 1");
      expect(md).toContain("**checker:** not yet");
      expect(md).toContain("## Iteration 2");
      expect(md).toContain("**checker:** condition met");
      expect(md).toContain("## Result");
      expect(md).toContain("Goal met in 2 iterations");
    } finally { rmSync(ws, { recursive: true, force: true }); }
  });

  test("null memory (unwritable) is a safe no-op, never throws", () => {
    expect(() => { appendGoalIteration(null, 1, "x", { done: false, reason: "y" }); finishGoalMemory(null, "z"); }).not.toThrow();
  });

  test("path is confined to the loops root even for a hostile goal", () => {
    const ws = mkdtempSync(join(homedir(), ".lucid-goalmem2-"));
    try {
      const mem = startGoalMemory(ws, "id", { goal: "../../etc/passwd evil", condition: "c" });
      expect(mem).not.toBeNull();
      expect(mem!.path.replace(/\\/g, "/")).toContain("/.omp/loops/");
      expect(mem!.path).not.toContain("..");
    } finally { rmSync(ws, { recursive: true, force: true }); }
  });
});

describe("parseGoalMemory + resume (P-GOAL.4)", () => {
  test("parseGoalMemory extracts params + progress; succeeded reflects the Result", () => {
    const ws = mkdtempSync(join(homedir(), ".lucid-goalparse-"));
    try {
      const mem = startGoalMemory(ws, "p1", { goal: "Fix the build", condition: "make exits 0", command: "make" })!;
      appendGoalIteration(mem, 1, "tweaked the Makefile", { done: false, reason: "still failing" });
      finishGoalMemory(mem, "stopped: hit the cap");
      const parsed = parseGoalMemory(readFileSync(mem.path, "utf8"))!;
      expect(parsed.goal).toBe("Fix the build");
      expect(parsed.condition).toBe("make exits 0");
      expect(parsed.command).toBe("make");
      expect(parsed.iterations).toBe(1);
      expect(parsed.succeeded).toBe(false); // "stopped" ⇒ resumable
    } finally { rmSync(ws, { recursive: true, force: true }); }
  });

  test("parseGoalMemory: a met goal is NOT resumable; junk content ⇒ null", () => {
    expect(parseGoalMemory("# Goal loop: x\n\n## Result\nGoal met in 2 iterations: all pass\n")!.succeeded).toBe(true);
    expect(parseGoalMemory("just some markdown, not a loop")).toBeNull();
  });

  test("listResumableLoops returns only the stopped loop, newest first", () => {
    const ws = mkdtempSync(join(homedir(), ".lucid-goallist-"));
    try {
      const done = startGoalMemory(ws, "aaa", { goal: "Done one", condition: "c" })!;
      finishGoalMemory(done, "Goal met in 1 iteration: ok");
      const open = startGoalMemory(ws, "bbb", { goal: "Open one", condition: "c", command: "npm test" })!;
      finishGoalMemory(open, "stopped: hit the cap");
      const list = listResumableLoops(ws);
      expect(list.map((l) => l.goal)).toContain("Open one");
      expect(list.map((l) => l.goal)).not.toContain("Done one"); // succeeded loops are excluded
    } finally { rmSync(ws, { recursive: true, force: true }); }
  });

  test("resumeGoalMemory reopens an existing file (marks Resumed, returns prior); rejects traversal", () => {
    const ws = mkdtempSync(join(homedir(), ".lucid-goalresume-"));
    try {
      const mem = startGoalMemory(ws, "r1", { goal: "Resume me", condition: "c" })!;
      const r = resumeGoalMemory(ws, mem.rel);
      expect(r).not.toBeNull();
      expect(r!.prior).toContain("Resume me");
      expect(readFileSync(mem.path, "utf8")).toContain("## Resumed");
      expect(resumeGoalMemory(ws, "../../../etc/passwd")).toBeNull(); // confinement
      expect(resumeGoalMemory(ws, ".omp/loops/nope.md")).toBeNull();   // missing
    } finally { rmSync(ws, { recursive: true, force: true }); }
  });
});

describe("saveGoalReport (P-GOAL.9)", () => {
  test("writes the AAR beside the memory file, confined to the loops root", () => {
    const ws = mkdtempSync(join(homedir(), ".lucid-goalreport-"));
    try {
      const rel = saveGoalReport(ws, "rep1", "Make auth tests pass", "# After-Action Report: x\n\nbody\n");
      expect(rel).not.toBeNull();
      expect(rel!.replace(/\\/g, "/")).toBe(".omp/loops/rep1-make-auth-tests-pass.report.md");
      expect(readFileSync(join(ws, rel!), "utf8")).toContain("After-Action Report");
    } finally { rmSync(ws, { recursive: true, force: true }); }
  });

  test("shares the memory file's <id>-<slug> stem so they co-locate", () => {
    const ws = mkdtempSync(join(homedir(), ".lucid-goalreport2-"));
    try {
      const mem = startGoalMemory(ws, "stem9", { goal: "Fix the build", condition: "c" })!;
      const rel = saveGoalReport(ws, "stem9", "Fix the build", "report")!;
      // same directory + same id prefix as the memory file, distinguished by the .report.md suffix
      expect(mem.rel.replace(/\\/g, "/")).toBe(".omp/loops/stem9-fix-the-build.md");
      expect(rel.replace(/\\/g, "/")).toBe(".omp/loops/stem9-fix-the-build.report.md");
    } finally { rmSync(ws, { recursive: true, force: true }); }
  });

  test("a hostile goal cannot escape the loops root", () => {
    const ws = mkdtempSync(join(homedir(), ".lucid-goalreport3-"));
    try {
      const rel = saveGoalReport(ws, "id", "../../etc/passwd evil", "x");
      expect(rel).not.toBeNull();
      expect(rel!).not.toContain("..");
      expect(rel!.replace(/\\/g, "/")).toContain(".omp/loops/");
    } finally { rmSync(ws, { recursive: true, force: true }); }
  });

  // P-GOAL.14 (ADR-0112): browse past After-Action Reports.
  test("summarizeReport pulls the goal title + outcome badge from a report", () => {
    const md = "# After-Action Report: Fix the auth flow\n\n**✅ Goal met** - all tests pass\n\n## Scoreboard\n";
    expect(summarizeReport(md)).toEqual({ goal: "Fix the auth flow", outcome: "✅ Goal met" });
    const stopped = "# After-Action Report: Big job\n\n**⏹️ Stopped** - hit the iteration cap\n";
    expect(summarizeReport(stopped).outcome).toBe("⏹️ Stopped");
    expect(summarizeReport("not a report").goal).toBe("loop"); // fallback
  });

  test("listGoalReports lists saved reports (recent-first) and readGoalReport reads one back", () => {
    const ws = mkdtempSync(join(homedir(), ".lucid-reports-"));
    try {
      expect(listGoalReports(ws)).toEqual([]); // none yet
      saveGoalReport(ws, "aaa", "First goal", "# After-Action Report: First goal\n\n**✅ Goal met** - done\n");
      saveGoalReport(ws, "bbb", "Second goal", "# After-Action Report: Second goal\n\n**🛑 Cancelled** - stopped by you\n");
      const reports = listGoalReports(ws);
      expect(reports.length).toBe(2);
      expect(reports.map((r) => r.id).sort()).toEqual(["aaa", "bbb"]);
      const one = reports.find((r) => r.id === "aaa")!;
      expect(one.goal).toBe("First goal");
      expect(one.outcome).toBe("✅ Goal met");
      const md = readGoalReport(ws, one.rel);
      expect(md).toContain("After-Action Report: First goal");
      // confinement: a traversal rel is rejected
      expect(readGoalReport(ws, "../../../etc/passwd")).toBeNull();
    } finally { rmSync(ws, { recursive: true, force: true }); }
  });

  // P-REPORT.2 (ADR-0117): two-stage lifecycle - archive (soft) → restore, or archive → permanent delete.
  test("archive → restore, and archive → delete; delete NEVER touches an active report", () => {
    const ws = mkdtempSync(join(homedir(), ".lucid-lifecycle-"));
    try {
      const rel = saveGoalReport(ws, "aaa", "Some goal", "# After-Action Report: Some goal\n\n**✅ Goal met** - done\n")!;
      expect(listGoalReports(ws).length).toBe(1);
      expect(listGoalReports(ws, 50, true).length).toBe(0);       // archive empty

      // GUARD: deleting an ACTIVE report is refused (only archived can be permanently deleted).
      expect(deleteGoalReport(ws, rel)).toBe(false);
      expect(listGoalReports(ws).length).toBe(1);                  // still there

      // Archive → active empty, archive has 1.
      expect(archiveGoalReport(ws, rel)).toBe(true);
      expect(listGoalReports(ws).length).toBe(0);
      const arch = listGoalReports(ws, 50, true);
      expect(arch.length).toBe(1);
      expect(arch[0]!.rel.replace(/\\/g, "/")).toContain(".omp/loops/archived/");

      // Restore → back to active.
      expect(restoreGoalReport(ws, arch[0]!.rel)).toBe(true);
      expect(listGoalReports(ws).length).toBe(1);
      expect(listGoalReports(ws, 50, true).length).toBe(0);

      // Archive again, then PERMANENT delete → both empty.
      const rel2 = listGoalReports(ws)[0]!.rel;
      archiveGoalReport(ws, rel2);
      const archRel = listGoalReports(ws, 50, true)[0]!.rel;
      expect(deleteGoalReport(ws, archRel)).toBe(true);
      expect(listGoalReports(ws).length).toBe(0);
      expect(listGoalReports(ws, 50, true).length).toBe(0);
    } finally { rmSync(ws, { recursive: true, force: true }); }
  });
});

// P-GOAL.15 (ADR-0845): every file goal_memory touches stays inside the real `<workspace>/.omp/loops`.
// A link at .omp, loops, archived or the file itself is refused; reads never wait on a FIFO and stop at 8 MiB.
describe("loops folder stays real (P-GOAL.15)", () => {
  const { linkSync, mkdirSync, symlinkSync, writeFileSync } = require("node:fs") as typeof import("node:fs");
  const { tmpdir } = require("node:os") as typeof import("node:os");
  const canLink = (() => {
    const d = mkdtempSync(join(tmpdir(), "lucid-linkprobe-"));
    try { writeFileSync(join(d, "a"), ""); symlinkSync(join(d, "a"), join(d, "b")); return true; } catch { return false; } finally { rmSync(d, { recursive: true, force: true }); }
  })();
  const linkTest = canLink ? test : test.skip;
  const posixTest = process.platform === "win32" ? test.skip : test;
  const REPORT = "# After-Action Report: Some goal\n\n**✅ Goal met** - done\n";
  const MEMORY = "# Goal loop: Some goal\n\n- condition: c\n- status: running\n\n";

  function setup(): { ws: string; out: string; loops: string; done: () => void } {
    const base = mkdtempSync(join(tmpdir(), "lucid-loops-"));
    const ws = join(base, "ws");
    const out = join(base, "out");
    mkdirSync(join(ws, ".omp", "loops", "archived"), { recursive: true });
    mkdirSync(out);
    return { ws, out, loops: join(ws, ".omp", "loops"), done: () => rmSync(base, { recursive: true, force: true }) };
  }

  linkTest("a linked report file is not read or listed", () => {
    const s = setup();
    try {
      writeFileSync(join(s.out, "x.report.md"), REPORT);
      symlinkSync(join(s.out, "x.report.md"), join(s.loops, "aaa-x.report.md"));
      expect(readGoalReport(s.ws, ".omp/loops/aaa-x.report.md")).toBeNull();
      expect(listGoalReports(s.ws).length).toBe(0);
    } finally { s.done(); }
  });

  linkTest("a linked loops folder is not read, listed or written", () => {
    const s = setup();
    try {
      rmSync(s.loops, { recursive: true });
      writeFileSync(join(s.out, "aaa-x.report.md"), REPORT);
      writeFileSync(join(s.out, "m1-some-goal.md"), MEMORY);
      symlinkSync(s.out, s.loops);
      expect(readGoalReport(s.ws, ".omp/loops/aaa-x.report.md")).toBeNull();
      expect(listGoalReports(s.ws).length).toBe(0);
      expect(listResumableLoops(s.ws).length).toBe(0);
      expect(saveGoalReport(s.ws, "bbb", "Other", REPORT)).toBeNull();
      expect(existsSync(join(s.out, "bbb-other.report.md"))).toBe(false);
    } finally { s.done(); }
  });

  linkTest("a linked .omp folder is not written", () => {
    const s = setup();
    try {
      rmSync(join(s.ws, ".omp"), { recursive: true });
      symlinkSync(s.out, join(s.ws, ".omp"));
      expect(startGoalMemory(s.ws, "m1", { goal: "Some goal", condition: "c" })).toBeNull();
      expect(existsSync(join(s.out, "loops"))).toBe(false);
    } finally { s.done(); }
  });

  linkTest("saveGoalReport does not write through a linked file", () => {
    const s = setup();
    try {
      writeFileSync(join(s.out, "keep.txt"), "keep");
      symlinkSync(join(s.out, "keep.txt"), join(s.loops, "aaa-some-goal.report.md"));
      expect(saveGoalReport(s.ws, "aaa", "Some goal", REPORT)).toBeNull();
      expect(readFileSync(join(s.out, "keep.txt"), "utf8")).toBe("keep");
    } finally { s.done(); }
  });

  linkTest("resumeGoalMemory refuses a linked memory file and leaves its target alone", () => {
    const s = setup();
    try {
      writeFileSync(join(s.out, "m.md"), MEMORY);
      symlinkSync(join(s.out, "m.md"), join(s.loops, "m1-some-goal.md"));
      expect(resumeGoalMemory(s.ws, ".omp/loops/m1-some-goal.md")).toBeNull();
      expect(readFileSync(join(s.out, "m.md"), "utf8")).toBe(MEMORY);
      expect(listResumableLoops(s.ws).length).toBe(0);
    } finally { s.done(); }
  });

  linkTest("the run log is not read or appended through a link", () => {
    const s = setup();
    try {
      writeFileSync(join(s.out, "log.jsonl"), "");
      symlinkSync(join(s.out, "log.jsonl"), join(s.loops, "run-log.jsonl"));
      const rec = { ts: 1, id: "a", goal: "g", outcome: "met", iterations: 1 } as never;
      expect(appendRunLog(s.ws, rec)).toBe(false);
      expect(readFileSync(join(s.out, "log.jsonl"), "utf8")).toBe("");
      expect(readRunLog(s.ws).length).toBe(0);
    } finally { s.done(); }
  });

  posixTest("the run log is not appended through a hard link", () => {
    const s = setup();
    try {
      writeFileSync(join(s.out, "log.jsonl"), "");
      linkSync(join(s.out, "log.jsonl"), join(s.loops, "run-log.jsonl"));
      const rec = { ts: 1, id: "a", goal: "g", outcome: "met", iterations: 1 } as never;
      expect(appendRunLog(s.ws, rec)).toBe(false);
      expect(readFileSync(join(s.out, "log.jsonl"), "utf8")).toBe("");
    } finally { s.done(); }
  });

  linkTest("a workspace reached through a link still works", () => {
    const s = setup();
    try {
      const alias = join(s.out, "alias");
      symlinkSync(s.ws, alias);
      const rel = saveGoalReport(alias, "aaa", "Some goal", REPORT);
      expect(rel).not.toBeNull();
      expect(readGoalReport(alias, rel!)).toBe(REPORT);
    } finally { s.done(); }
  });

  test("deleteGoalReport removes only a *.report.md directly in archived", () => {
    const s = setup();
    try {
      writeFileSync(join(s.loops, "aaa-x.report.md"), REPORT);
      writeFileSync(join(s.loops, "archived", "notes.md"), "n");
      mkdirSync(join(s.loops, "archived", "sub"));
      writeFileSync(join(s.loops, "archived", "sub", "bbb-x.report.md"), REPORT);
      expect(deleteGoalReport(s.ws, ".omp/loops/archived/../aaa-x.report.md")).toBe(false);
      expect(existsSync(join(s.loops, "aaa-x.report.md"))).toBe(true);
      expect(deleteGoalReport(s.ws, ".omp/loops/archived/notes.md")).toBe(false);
      expect(existsSync(join(s.loops, "archived", "notes.md"))).toBe(true);
      expect(deleteGoalReport(s.ws, ".omp/loops/archived/sub/bbb-x.report.md")).toBe(false);
      expect(existsSync(join(s.loops, "archived", "sub", "bbb-x.report.md"))).toBe(true);
    } finally { s.done(); }
  });

  linkTest("deleteGoalReport refuses a linked archived folder", () => {
    const s = setup();
    try {
      rmSync(join(s.loops, "archived"), { recursive: true });
      writeFileSync(join(s.out, "aaa-x.report.md"), REPORT);
      symlinkSync(s.out, join(s.loops, "archived"));
      expect(deleteGoalReport(s.ws, ".omp/loops/archived/aaa-x.report.md")).toBe(false);
      expect(existsSync(join(s.out, "aaa-x.report.md"))).toBe(true);
    } finally { s.done(); }
  });

  test("archive and restore move only *.report.md from the matching shelf", () => {
    const s = setup();
    try {
      writeFileSync(join(s.loops, "m1-some-goal.md"), MEMORY);
      writeFileSync(join(s.loops, "run-log.jsonl"), "");
      writeFileSync(join(s.loops, "aaa-x.report.md"), REPORT);
      writeFileSync(join(s.loops, "archived", "bbb-x.report.md"), REPORT);
      expect(archiveGoalReport(s.ws, ".omp/loops/m1-some-goal.md")).toBe(false);
      expect(archiveGoalReport(s.ws, ".omp/loops/run-log.jsonl")).toBe(false);
      expect(existsSync(join(s.loops, "m1-some-goal.md"))).toBe(true);
      expect(existsSync(join(s.loops, "run-log.jsonl"))).toBe(true);
      expect(archiveGoalReport(s.ws, ".omp/loops/archived/bbb-x.report.md")).toBe(false);
      expect(restoreGoalReport(s.ws, ".omp/loops/aaa-x.report.md")).toBe(false);
    } finally { s.done(); }
  });

  test("archive and restore keep an existing file of the same name", () => {
    const s = setup();
    try {
      writeFileSync(join(s.loops, "aaa-x.report.md"), "active");
      writeFileSync(join(s.loops, "archived", "aaa-x.report.md"), "archived");
      expect(archiveGoalReport(s.ws, ".omp/loops/aaa-x.report.md")).toBe(false);
      expect(restoreGoalReport(s.ws, ".omp/loops/archived/aaa-x.report.md")).toBe(false);
      expect(readFileSync(join(s.loops, "aaa-x.report.md"), "utf8")).toBe("active");
      expect(readFileSync(join(s.loops, "archived", "aaa-x.report.md"), "utf8")).toBe("archived");
    } finally { s.done(); }
  });

  test("a report or memory file over 8 MiB is not read whole", () => {
    const s = setup();
    try {
      const big = "# After-Action Report: Big\n" + "x".repeat(9 * 1024 * 1024);
      writeFileSync(join(s.loops, "aaa-big.report.md"), big);
      const r = readGoalReport(s.ws, ".omp/loops/aaa-big.report.md");
      expect(r === null || r.length <= 8 * 1024 * 1024).toBe(true);
      writeFileSync(join(s.loops, "m2-big.md"), MEMORY + "x".repeat(9 * 1024 * 1024));
      const m = resumeGoalMemory(s.ws, ".omp/loops/m2-big.md");
      expect(m === null || m.prior.length <= 8 * 1024 * 1024).toBe(true);
    } finally { s.done(); }
  });

  posixTest("a FIFO in the loops folder never blocks a read", () => {
    const s = setup();
    try {
      Bun.spawnSync(["mkfifo", join(s.loops, "aaa-x.report.md")]);
      Bun.spawnSync(["mkfifo", join(s.loops, "m1-some-goal.md")]);
      Bun.spawnSync(["mkfifo", join(s.loops, "run-log.jsonl")]);
      const mod = join(import.meta.dir, "goal_memory.ts");
      const code = `const g = await import(${JSON.stringify(mod)}); const ws = ${JSON.stringify(s.ws)};` +
        `console.log(JSON.stringify([g.readGoalReport(ws, ".omp/loops/aaa-x.report.md"), g.listGoalReports(ws).length, g.listResumableLoops(ws).length, g.readRunLog(ws).length, g.resumeGoalMemory(ws, ".omp/loops/m1-some-goal.md")]));`;
      const p = Bun.spawnSync([process.execPath, "-e", code], { timeout: 5000 });
      expect(p.exitCode).toBe(0);
      expect(p.stdout.toString().trim()).toBe("[null,0,0,0,null]");
    } finally { s.done(); }
  }, 15000);

  linkTest("iteration and result lines are not written through a swapped file", () => {
    const s = setup();
    try {
      const mem = startGoalMemory(s.ws, "m1", { goal: "Some goal", condition: "c" })!;
      writeFileSync(join(s.out, "keep.txt"), "keep");
      writeFileSync(join(s.out, "hard.txt"), "hard");
      rmSync(mem.path);
      symlinkSync(join(s.out, "keep.txt"), mem.path);
      appendGoalIteration(mem, 1, "x", { done: false, reason: "y" });
      finishGoalMemory(mem, "z");
      expect(readFileSync(join(s.out, "keep.txt"), "utf8")).toBe("keep");
      rmSync(mem.path);
      linkSync(join(s.out, "hard.txt"), mem.path);
      appendGoalIteration(mem, 1, "x", { done: false, reason: "y" });
      finishGoalMemory(mem, "z");
      expect(readFileSync(join(s.out, "hard.txt"), "utf8")).toBe("hard");
    } finally { s.done(); }
  });

  linkTest("savePreflightReport does not write through a linked file", () => {
    const s = setup();
    try {
      writeFileSync(join(s.out, "keep.txt"), "keep");
      symlinkSync(join(s.out, "keep.txt"), join(s.loops, "aaa-some-goal.preflight.md"));
      expect(savePreflightReport(s.ws, "aaa", "Some goal", "p")).toBeNull();
      expect(readFileSync(join(s.out, "keep.txt"), "utf8")).toBe("keep");
    } finally { s.done(); }
  });

  posixTest("save and resume refuse a hard-linked file", () => {
    const s = setup();
    try {
      writeFileSync(join(s.out, "r.txt"), "keep");
      linkSync(join(s.out, "r.txt"), join(s.loops, "aaa-some-goal.report.md"));
      expect(saveGoalReport(s.ws, "aaa", "Some goal", REPORT)).toBeNull();
      expect(readFileSync(join(s.out, "r.txt"), "utf8")).toBe("keep");
      writeFileSync(join(s.out, "m.txt"), MEMORY);
      linkSync(join(s.out, "m.txt"), join(s.loops, "m1-some-goal.md"));
      expect(resumeGoalMemory(s.ws, ".omp/loops/m1-some-goal.md")).toBeNull();
      expect(readFileSync(join(s.out, "m.txt"), "utf8")).toBe(MEMORY);
    } finally { s.done(); }
  });

  linkTest("a linked archived folder is not listed, filled or emptied", () => {
    const s = setup();
    try {
      rmSync(join(s.loops, "archived"), { recursive: true });
      writeFileSync(join(s.out, "bbb-x.report.md"), REPORT);
      symlinkSync(s.out, join(s.loops, "archived"));
      writeFileSync(join(s.loops, "aaa-x.report.md"), REPORT);
      expect(listGoalReports(s.ws, 50, true).length).toBe(0);
      expect(archiveGoalReport(s.ws, ".omp/loops/aaa-x.report.md")).toBe(false);
      expect(existsSync(join(s.out, "aaa-x.report.md"))).toBe(false);
      expect(restoreGoalReport(s.ws, ".omp/loops/archived/bbb-x.report.md")).toBe(false);
      expect(existsSync(join(s.out, "bbb-x.report.md"))).toBe(true);
    } finally { s.done(); }
  });
});

describe("run log over the read cap (P-GOAL.15)", () => {
  test("only its last 8 MiB is read, from the first full line, and appending still works", () => {
    const { mkdirSync, writeFileSync } = require("node:fs") as typeof import("node:fs");
    const { tmpdir } = require("node:os") as typeof import("node:os");
    const ws = mkdtempSync(join(tmpdir(), "lucid-runlog-"));
    try {
      const loops = join(ws, ".omp", "loops");
      mkdirSync(loops, { recursive: true });
      const line = (ts: number) => JSON.stringify({ ts, id: `r${ts}`, goal: "g", outcome: "met", iterations: 1 }) + "\n";
      const pad = "x".repeat(1024);
      writeFileSync(join(loops, "run-log.jsonl"), line(1) + `{"pad":"${pad.repeat(9 * 1024)}"}\n` + line(2));
      expect(readRunLog(ws).map((r) => r.ts)).toEqual([2]);
      expect(appendRunLog(ws, JSON.parse(line(3)))).toBe(true);
      expect(readRunLog(ws).map((r) => r.ts)).toEqual([3, 2]);
    } finally { rmSync(ws, { recursive: true, force: true }); }
  });
});
