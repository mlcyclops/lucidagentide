// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-RECOVER.5 (ADR-0848): a full process listing counts only when it holds this process's own pid and every
// line or item was understood; a descendant that started after the listing is reported, not stopped.

import { describe, expect, test } from "bun:test";
import { checkProcessList, planLeftovers, processListSpec, type ProcRow } from "./leftover_reaper.ts";
import type { EngineRecord } from "./run_ledger.ts";

const SELF = 4000;
const T0 = Date.UTC(2026, 11, 1, 12, 0, 0);

const psLine = (pid: number, ppid: number, cmd: string): string => `${String(pid).padStart(6)} ${String(ppid).padStart(5)} Tue Dec  1 12:00:00 2026 ${cmd}`;
const winItem = (p: number, pp: number, n: string): Record<string, unknown> => ({ p, pp, n, x: `C:\\x\\${n}`, c: T0 });

describe("checkProcessList: POSIX", () => {
  const good = [psLine(1, 0, "/sbin/init"), psLine(SELF, 1, "/usr/bin/bun main.ts"), psLine(77, 1, "/usr/bin/vim notes.txt")].join("\n");

  test("a complete listing with this process in it is accepted", () => {
    expect(checkProcessList("linux", good, SELF).map((r) => r.pid)).toEqual([1, SELF, 77]);
  });
  test("a listing without this process is an error", () => {
    expect(() => checkProcessList("linux", [psLine(1, 0, "/sbin/init"), psLine(77, 1, "/usr/bin/vim")].join("\n"), SELF)).toThrow();
  });
  test("a line that is not understood is an error", () => {
    expect(() => checkProcessList("linux", `${good}\nsomething else`, SELF)).toThrow();
  });
  test("a listing cut inside its last line is an error", () => {
    expect(() => checkProcessList("linux", `${good}\n    78     1 Tue Dec`, SELF)).toThrow();
  });
  test("an unknown month in the start time is an error", () => {
    expect(() => checkProcessList("linux", `${good}\n    79     1 Tue Foo  1 12:00:00 2026 /bin/sh`, SELF)).toThrow();
  });
  test("an empty full listing is an error; a one-pid listing may be empty", () => {
    expect(() => checkProcessList("linux", "", SELF)).toThrow();
    expect(checkProcessList("linux", "", null)).toEqual([]);
  });
  test("a one-pid listing does not need this process", () => {
    expect(checkProcessList("linux", psLine(77, 1, "/usr/bin/vim"), null).map((r) => r.pid)).toEqual([77]);
  });
});

describe("checkProcessList: win32", () => {
  test("a complete listing with this process in it is accepted", () => {
    const out = JSON.stringify([winItem(4, 0, "System"), winItem(SELF, 4, "LucidAgentIDE.exe")]);
    expect(checkProcessList("win32", out, SELF).map((r) => r.pid)).toEqual([4, SELF]);
  });
  test("output that is not JSON is an error", () => {
    expect(() => checkProcessList("win32", "not json", SELF)).toThrow();
    expect(() => checkProcessList("win32", `[${JSON.stringify(winItem(SELF, 4, "a.exe"))}`, SELF)).toThrow();
  });
  test("an item without a pid or parent pid is an error", () => {
    const out = JSON.stringify([winItem(SELF, 4, "LucidAgentIDE.exe"), { n: "x.exe" }]);
    expect(() => checkProcessList("win32", out, SELF)).toThrow();
  });
  test("a listing without this process is an error", () => {
    expect(() => checkProcessList("win32", JSON.stringify([winItem(4, 0, "System")]), SELF)).toThrow();
  });
  test("the query does not hide errors", () => {
    const script = processListSpec("win32").args.join(" ");
    expect(script).not.toContain("SilentlyContinue");
    expect(script).toContain("$ErrorActionPreference = 'Stop'");
  });
});

describe("planLeftovers: a descendant that started after the listing", () => {
  const exe = "C:\\Program Files\\Lucid\\lucid-engine.exe";
  const prev: EngineRecord = { pid: 100, startedAt: T0, exe };
  const row = (pid: number, ppid: number, name: string, startedAt: number): ProcRow => ({ pid, ppid, name, exe: `C:\\x\\${name}`, command: null, startedAt });
  const listedAt = T0 + 60_000;
  const rows: ProcRow[] = [
    { pid: 100, ppid: 1, name: "lucid-engine.exe", exe, command: null, startedAt: T0 },
    row(101, 100, "omp.exe", T0 + 1000),
    row(102, 100, "bun.exe", listedAt + 3000), // within the 5 s tolerance
    row(103, 100, "explorer.exe", listedAt + 2 * 3_600_000), // after the listing: not proven
    row(104, 103, "WINWORD.EXE", listedAt + 2 * 3_600_000 + 500),
  ];

  test("is not selected and is reported with its subtree", () => {
    const plan = planLeftovers(rows, prev, { selfPid: SELF, platform: "win32", listedAt });
    expect(plan.engineVerdict).toBe("alive-ours");
    expect(plan.targets.map((t) => t.pid)).toEqual([100, 101, 102]);
    expect((plan.unproven ?? []).map((u) => u.pid).sort()).toEqual([103, 104]);
  });
});

describe("checkProcessList: blank command and time zone", () => {
  test("a process with a blank command keeps its row with an empty name", () => {
    const out = [psLine(SELF, 1, "/usr/bin/bun main.ts"), `${String(81).padStart(6)} ${String(1).padStart(5)} Tue Dec  1 12:00:00 2026   `].join("\n");
    const rows = checkProcessList("linux", out, SELF);
    expect(rows.find((r) => r.pid === 81)).toMatchObject({ pid: 81, ppid: 1, name: "" });
  });
  test("ps start times are read as UTC, whatever the local zone", () => {
    const zone = process.env.TZ;
    process.env.TZ = "America/New_York"; // bun test runs in UTC, where local and UTC parsing agree
    let rows: ProcRow[];
    try { rows = checkProcessList("linux", psLine(SELF, 1, "/usr/bin/bun"), SELF); } finally { process.env.TZ = zone; }
    expect(rows[0]!.startedAt).toBe(Date.UTC(2026, 11, 1, 12, 0, 0));
    expect(processListSpec("linux").env).toMatchObject({ TZ: "UTC0", LC_ALL: "C" });
  });
});
