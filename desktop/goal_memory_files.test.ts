// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { afterAll, beforeAll, describe, expect, mock, test } from "bun:test";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, posix, win32 } from "node:path";
import { appendGoalIteration, finishGoalMemory, loopIdOf, saveGoalReport, startGoalMemory } from "./goal_memory.ts";

describe("memory appends follow the loops folder (P-GOAL.15)", () => {
  const { mkdirSync, renameSync, symlinkSync, writeFileSync } = require("node:fs") as typeof import("node:fs");
  const { tmpdir } = require("node:os") as typeof import("node:os");
  const linkTest = process.platform === "win32" ? test.skip : test;
  linkTest("iteration and result lines are not written once the loops folder is a link", () => {
    const base = mkdtempSync(join(tmpdir(), "lucid-memswap-"));
    try {
      const ws = join(base, "ws"), out = join(base, "out");
      mkdirSync(join(ws, ".omp", "loops"), { recursive: true });
      const mem = startGoalMemory(ws, "m1", { goal: "Some goal", condition: "c" })!;
      renameSync(join(ws, ".omp", "loops"), out);
      writeFileSync(join(out, "m1-some-goal.md"), "keep");
      symlinkSync(out, join(ws, ".omp", "loops"));
      appendGoalIteration(mem, 1, "x", { done: false, reason: "y" });
      finishGoalMemory(mem, "z");
      expect(readFileSync(join(out, "m1-some-goal.md"), "utf8")).toBe("keep");
    } finally { rmSync(base, { recursive: true, force: true }); }
  });
});

// P-GOAL.15: report moves on a file system without hard links, and moves left half done.
describe("report moves keep the report whole (P-GOAL.15)", () => {
  const fs = require("node:fs") as typeof import("node:fs");
  const { tmpdir } = require("node:os") as typeof import("node:os");
  const real = { ...fs };
  const posixTest = process.platform === "win32" ? test.skip : test;
  const fail = { link: false, writeAfter: -1, gone: "" };
  let g: typeof import("./goal_memory.ts");
  beforeAll(async () => {
    mock.module("node:fs", () => ({
      ...real,
      unlinkSync: (p: string) => { if (p === fail.gone) { real.unlinkSync(p); throw Object.assign(new Error("ENOENT"), { code: "ENOENT" }); } return real.unlinkSync(p); },
      linkSync: (a: string, b: string) => { if (fail.link) throw Object.assign(new Error("EPERM"), { code: "EPERM" }); return real.linkSync(a, b); },
      writeFileSync: (f: unknown, d: unknown, o?: unknown) => {
        if (typeof f === "number" && fail.writeAfter >= 0) {
          const b = Buffer.from(d as Uint8Array);
          real.writeSync(f, b, 0, Math.min(fail.writeAfter, b.length));
          throw Object.assign(new Error("ENOSPC"), { code: "ENOSPC" });
        }
        return real.writeFileSync(f as never, d as never, o as never);
      },
    }));
    g = await import("./goal_memory.ts?moves");
  });
  afterAll(() => { mock.module("node:fs", () => real); });

  function setup(): { ws: string; loops: string; done: () => void } {
    const ws = real.mkdtempSync(join(tmpdir(), "lucid-moves-"));
    const loops = join(ws, ".omp", "loops");
    real.mkdirSync(join(loops, "archived"), { recursive: true });
    return { ws, loops, done: () => { fail.link = false; fail.writeAfter = -1; fail.gone = ""; real.rmSync(ws, { recursive: true, force: true }); } };
  }

  test("a copy that stops part way keeps the source, leaves no target, and can be retried", () => {
    const s = setup();
    try {
      const body = "# After-Action Report: A\n" + "y".repeat(200000);
      real.writeFileSync(join(s.loops, "aaa-a.report.md"), body);
      fail.link = true; fail.writeAfter = 65536;
      expect(g.archiveGoalReport(s.ws, ".omp/loops/aaa-a.report.md")).toBe(false);
      expect(real.readFileSync(join(s.loops, "aaa-a.report.md"), "utf8")).toBe(body);
      expect(real.existsSync(join(s.loops, "archived", "aaa-a.report.md"))).toBe(false);
      fail.writeAfter = -1;
      expect(g.archiveGoalReport(s.ws, ".omp/loops/aaa-a.report.md")).toBe(true);
      expect(real.readFileSync(join(s.loops, "archived", "aaa-a.report.md"), "utf8")).toBe(body);
    } finally { s.done(); }
  });

  test("a refused copy leaves the file already on the other shelf alone", () => {
    const s = setup();
    try {
      real.writeFileSync(join(s.loops, "aaa-a.report.md"), "active");
      real.writeFileSync(join(s.loops, "archived", "aaa-a.report.md"), "archived");
      fail.link = true;
      expect(g.archiveGoalReport(s.ws, ".omp/loops/aaa-a.report.md")).toBe(false);
      expect(real.readFileSync(join(s.loops, "archived", "aaa-a.report.md"), "utf8")).toBe("archived");
    } finally { s.done(); }
  });

  posixTest("a copy move keeps the bytes, mode and modified time", () => {
    const s = setup();
    try {
      const src = join(s.loops, "aaa-a.report.md");
      const bytes = Buffer.concat([Buffer.from("# After-Action Report: A\n"), Buffer.from([0xff, 0xfe, 0x80])]);
      real.writeFileSync(src, bytes);
      real.chmodSync(src, 0o600);
      real.utimesSync(src, 1700000000, 1700000000);
      fail.link = true;
      expect(g.archiveGoalReport(s.ws, ".omp/loops/aaa-a.report.md")).toBe(true);
      const dst = join(s.loops, "archived", "aaa-a.report.md");
      expect(real.readFileSync(dst).equals(bytes)).toBe(true);
      const st = real.statSync(dst);
      expect(st.mode & 0o777).toBe(0o600);
      expect(Math.round(st.mtimeMs / 1000)).toBe(1700000000);
    } finally { s.done(); }
  });

  posixTest("listing keeps both names of a report that is on both shelves", () => {
    const s = setup();
    try {
      real.writeFileSync(join(s.loops, "archived", "aaa-a.report.md"), "# After-Action Report: A\n");
      real.linkSync(join(s.loops, "archived", "aaa-a.report.md"), join(s.loops, "aaa-a.report.md"));
      g.listGoalReports(s.ws, 50, true);
      g.listGoalReports(s.ws);
      expect(real.existsSync(join(s.loops, "aaa-a.report.md"))).toBe(true);
      expect(real.existsSync(join(s.loops, "archived", "aaa-a.report.md"))).toBe(true);
    } finally { s.done(); }
  });

  posixTest("recovery finishes only a move older than its age limit, keeping the archived name", () => {
    const s = setup();
    try {
      real.writeFileSync(join(s.loops, "archived", "aaa-a.report.md"), "# After-Action Report: A\n");
      real.linkSync(join(s.loops, "archived", "aaa-a.report.md"), join(s.loops, "aaa-a.report.md"));
      real.writeFileSync(join(s.loops, "bbb-b.report.md"), "# After-Action Report: B\n");
      g.recoverHalfMoves(s.ws);
      expect(real.existsSync(join(s.loops, "aaa-a.report.md"))).toBe(true);
      g.recoverHalfMoves(s.ws, 0);
      expect(real.existsSync(join(s.loops, "aaa-a.report.md"))).toBe(false);
      expect(real.readFileSync(join(s.loops, "archived", "aaa-a.report.md"), "utf8")).toBe("# After-Action Report: A\n");
      expect(real.existsSync(join(s.loops, "bbb-b.report.md"))).toBe(true);
    } finally { s.done(); }
  });

  posixTest("a move whose source is already gone keeps the moved report", () => {
    const s = setup();
    try {
      real.writeFileSync(join(s.loops, "aaa-a.report.md"), "# After-Action Report: A\n");
      fail.gone = join(s.loops, "aaa-a.report.md");
      expect(g.archiveGoalReport(s.ws, ".omp/loops/aaa-a.report.md")).toBe(true);
      expect(real.readFileSync(join(s.loops, "archived", "aaa-a.report.md"), "utf8")).toBe("# After-Action Report: A\n");
    } finally { s.done(); }
  });

  test("resume takes only a goal memory file", () => {
    const s = setup();
    try {
      const mem = "# Goal loop: A\n\n- condition: c\n";
      for (const f of ["run-log.jsonl", "aaa-a.report.md", "aaa-a.preflight.md"]) real.writeFileSync(join(s.loops, f), mem);
      real.writeFileSync(join(s.loops, "notes.md"), "plain notes\n");
      for (const f of ["run-log.jsonl", "aaa-a.report.md", "aaa-a.preflight.md", "notes.md"]) {
        expect(g.resumeGoalMemory(s.ws, `.omp/loops/${f}`)).toBeNull();
        expect(real.readFileSync(join(s.loops, f), "utf8")).not.toContain("## Resumed");
      }
    } finally { s.done(); }
  });
});

describe("goal memory names and run log lines (P-GOAL.15)", () => {
  const fs = require("node:fs") as typeof import("node:fs");
  const { tmpdir } = require("node:os") as typeof import("node:os");
  const { appendRunLog, listResumableLoops, readRunLog } = require("./goal_memory.ts") as typeof import("./goal_memory.ts");
  function loops(): { ws: string; dir: string } {
    const ws = mkdtempSync(join(tmpdir(), "lucid-names-"));
    const dir = join(ws, ".omp", "loops");
    fs.mkdirSync(dir, { recursive: true });
    return { ws, dir };
  }

  test("only goal memory files are offered to resume", () => {
    const { ws, dir } = loops();
    try {
      const mem = "# Goal loop: A\n\n- condition: c\n";
      for (const f of ["aaa-a.report.md", "aaa-a.preflight.md", "m1-a.md"]) fs.writeFileSync(join(dir, f), mem);
      expect(listResumableLoops(ws).map((r) => r.rel)).toEqual([join(".omp", "loops", "m1-a.md")]);
    } finally { rmSync(ws, { recursive: true, force: true }); }
  });

  test("a run log record after a cut-off line starts on its own line", () => {
    const { ws, dir } = loops();
    try {
      fs.writeFileSync(join(dir, "run-log.jsonl"), '{"ts":1,"id":"a"');
      expect(appendRunLog(ws, { ts: 2, id: "b", goal: "g", outcome: "met", iterations: 1 } as never)).toBe(true);
      expect(readRunLog(ws).map((r) => r.id)).toEqual(["b"]);
    } finally { rmSync(ws, { recursive: true, force: true }); }
  });
});

describe("a resumed loop's report sits beside its memory file (P-GOAL.15)", () => {
  test("the loop id is the same for a rel with either separator, and names the report", () => {
    const ws = mkdtempSync(join(tmpdir(), "lucid-loopid-"));
    try {
      for (const p of [win32, posix]) {
        const id = loopIdOf(p.join(".omp", "loops", "abc-ship-it.md"));
        expect(id).toBe("abc");
        expect(saveGoalReport(ws, id, "Ship it", "# r")).toBe(join(".omp", "loops", "abc-ship-it.report.md"));
      }
    } finally { rmSync(ws, { recursive: true, force: true }); }
  });
});
