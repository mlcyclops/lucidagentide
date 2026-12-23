// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-RECOVER.1 (ADR-0385): the ownership proof that lets startup stop leftovers WITHOUT asking. A wrong
// "ours" force-kills a user's process; a wrong "not ours" strands the port and the omp session. Both
// directions are pinned, including the Windows quirks (recycled pids, stale ParentProcessId).

import { describe, expect, test } from "bun:test";
import { parseProcessList, planLeftovers, processListSpec, stopProcesses, taskkillArgs, type ProcRow } from "./leftover_reaper.ts";
import type { EngineRecord } from "./run_ledger.ts";

const T0 = 1_790_000_000_000; // recorded engine start
const ENGINE_EXE = "C:\\Users\\u\\AppData\\Local\\Programs\\LucidAgentIDE\\resources\\repo\\bin\\lucid-engine.exe";
const BUN_EXE = "C:\\Users\\u\\.bun\\bin\\bun.exe";
const SELF = 7000;
const row = (pid: number, ppid: number, name: string, exe: string | null, startedAt: number | null): ProcRow =>
  ({ pid, ppid, name, exe, command: null, startedAt });
const prev: EngineRecord = { pid: 100, startedAt: T0, exe: ENGINE_EXE };
const win = { selfPid: SELF, platform: "win32" };
const pids = (rows: { pid: number }[]): number[] => rows.map((r) => r.pid).sort((a, b) => a - b);

// The previous run's live tree: engine -> omp shim -> bun (real omp) -> python; engine -> whisper.
const liveTree = (): ProcRow[] => [
  row(100, 50, "lucid-engine.exe", ENGINE_EXE.toUpperCase(), T0 + 40), // case differs: still the same image on win32
  row(101, 100, "omp.exe", "C:\\x\\omp.exe", T0 + 900),
  row(102, 101, "bun.exe", BUN_EXE, T0 + 950),
  row(103, 102, "python.exe", "C:\\py\\python.exe", T0 + 5000),
  row(104, 100, "whisper-server.exe", "C:\\w\\whisper-server.exe", T0 + 1200),
];
// Things that must never be touched.
const bystanders = (): ProcRow[] => [
  row(SELF, 1, "LucidAgentIDE.exe", "C:\\app\\LucidAgentIDE.exe", T0 + 60_000),
  row(SELF + 1, SELF, "lucid-engine.exe", ENGINE_EXE, T0 + 61_000), // the CURRENT run's engine
  row(900, 1, "lucid-engine.exe", ENGINE_EXE, T0 - 3_600_000), // same name and image, different process
  row(901, 1, "bun.exe", BUN_EXE, T0 + 2000),
];

describe("planLeftovers", () => {
  test("the recorded engine and its whole descendant chain are selected, nothing else", () => {
    const plan = planLeftovers([...liveTree(), ...bystanders()], prev, win);
    expect(plan.engineVerdict).toBe("alive-ours");
    expect(pids(plan.targets)).toEqual([100, 101, 102, 103, 104]);
    expect(plan.targets[0]!.pid).toBe(100);
    expect(plan.targets.find((t) => t.pid === 100)!.role).toBe("engine");
    expect(plan.targets.find((t) => t.pid === 102)!.role).toBe("agent (omp)");
    expect(plan.targets.find((t) => t.pid === 103)!.role).toBe("scanner");
    expect(plan.targets.find((t) => t.pid === 104)!.role).toBe("speech (whisper)");
  });

  test("a recycled pid running a different image is not ours, and neither are its children", () => {
    const rows = [row(100, 50, "chrome.exe", "C:\\Program Files\\Google\\Chrome\\chrome.exe", T0 + 30_000), row(150, 100, "chrome.exe", "C:\\Program Files\\Google\\Chrome\\chrome.exe", T0 + 31_000), ...bystanders()];
    const plan = planLeftovers(rows, prev, win);
    expect(plan.engineVerdict).toBe("pid-reused");
    expect(plan.targets).toEqual([]);
  });

  test("a recycled pid with the same image but a different start time is not ours", () => {
    const rows = [row(100, 50, "lucid-engine.exe", ENGINE_EXE, T0 + 5_001), row(151, 100, "bun.exe", BUN_EXE, T0 + 6_000), ...bystanders()];
    const reused = planLeftovers(rows, prev, win);
    expect(reused.engineVerdict).toBe("pid-reused");
    expect(reused.targets).toEqual([]);
    // ...while a start inside the tolerance is the same process.
    expect(planLeftovers([row(100, 50, "lucid-engine.exe", ENGINE_EXE, T0 - 4_000)], prev, win).engineVerdict).toBe("alive-ours");
  });

  test("a stale ParentProcessId older than the engine is not a descendant", () => {
    // Windows never clears ParentProcessId: pid 160 was a child of an EARLIER holder of pid 100.
    const rows = [...liveTree(), row(160, 100, "notepad.exe", "C:\\Windows\\notepad.exe", T0 - 10_000), row(161, 160, "cmd.exe", "C:\\Windows\\cmd.exe", T0 - 9_000)];
    expect(pids(planLeftovers(rows, prev, win).targets)).toEqual([100, 101, 102, 103, 104]);
  });

  test("the current main and its descendants are never selected, even if they look like engine children", () => {
    // Contrived: the current main claims the live recorded engine as parent and was created after it.
    const live = planLeftovers([
      row(100, 50, "lucid-engine.exe", ENGINE_EXE, T0 + 40),
      row(SELF, 100, "LucidAgentIDE.exe", "C:\\app\\LucidAgentIDE.exe", T0 + 60_000),
      row(SELF + 1, SELF, "lucid-engine.exe", ENGINE_EXE, T0 + 61_000),
      row(101, 100, "omp.exe", "C:\\x\\omp.exe", T0 + 900),
    ], prev, win);
    expect(live.engineVerdict).toBe("alive-ours");
    expect(pids(live.targets)).toEqual([100, 101]);
    // The same with the engine gone.
    const rows = [
      row(SELF, 100, "LucidAgentIDE.exe", "C:\\app\\LucidAgentIDE.exe", T0 + 60_000),
      row(SELF + 1, SELF, "lucid-engine.exe", ENGINE_EXE, T0 + 61_000),
      row(101, 100, "omp.exe", "C:\\x\\omp.exe", T0 + 900),
    ];
    const plan = planLeftovers(rows, prev, win);
    expect(plan.engineVerdict).toBe("gone");
    expect(plan.targets).toEqual([]);
    expect(pids(plan.unproven)).not.toContain(SELF);
    // A ledger that names the current main itself as the engine selects nothing.
    const self = planLeftovers([row(SELF, 1, "bun.exe", BUN_EXE, T0)], { pid: SELF, startedAt: T0, exe: BUN_EXE }, win);
    expect(self.targets).toEqual([]);
  });

  test("children of a gone engine are reported as unproven and not selected", () => {
    const rows = [
      row(101, 100, "omp.exe", "C:\\x\\omp.exe", T0 + 900),
      row(102, 101, "bun.exe", BUN_EXE, T0 + 950),
      row(170, 100, "cmd.exe", "C:\\Windows\\cmd.exe", T0 - 1), // created BEFORE the engine: not its child
      ...bystanders(),
    ];
    const plan = planLeftovers(rows, prev, win);
    expect(plan.engineVerdict).toBe("gone");
    expect(plan.targets).toEqual([]);
    expect(plan.unproven.find((u) => u.pid === 101)).toMatchObject({ pid: 101, name: "omp.exe", startedAt: T0 + 900 });
  });

  test("when another program holds the engine pid, nothing is selected", () => {
    const rows = [
      row(100, 50, "chrome.exe", "C:\\chrome.exe", T0 + 20_000),
      row(101, 100, "omp.exe", "C:\\x\\omp.exe", T0 + 900), // the dead engine's
      row(180, 100, "chrome.exe", "C:\\chrome.exe", T0 + 21_000), // the stranger's own child
    ];
    const plan = planLeftovers(rows, prev, win);
    expect(plan.engineVerdict).toBe("pid-reused");
    expect(plan.targets).toEqual([]);
    expect(pids(plan.unproven)).toContain(101);
  });

  test("no engine record means no claim at all", () => {
    expect(planLeftovers(liveTree(), null, win)).toEqual({ engineVerdict: "no-record", targets: [] });
  });

  test("POSIX matches the recorded command on a token boundary and compares start times in seconds", () => {
    const px = { selfPid: SELF, platform: "linux" };
    const start = Math.floor(T0 / 1000) * 1000; // lstart resolution
    const p = (pid: number, ppid: number, command: string, s: number): ProcRow => ({ pid, ppid, name: "", exe: null, command, startedAt: s });
    const rec: EngineRecord = { pid: 100, startedAt: T0 + 400, exe: "/opt/Lucid Agent/bin/lucid-engine" };
    const ours = planLeftovers([p(100, 1, "/opt/Lucid Agent/bin/lucid-engine", start), p(101, 100, "/home/u/.bun/bin/bun omp acp", start)], rec, px);
    expect(pids(ours.targets)).toEqual([100, 101]);
    const other = planLeftovers([p(100, 1, "/opt/Lucid Agent/bin/lucid-engine-old", start)], rec, px);
    expect(other.engineVerdict).toBe("pid-reused");
  });
});

// Fixed process tables, one per engine state, for both platforms. Only a live recorded engine and its
// strict descendants are selected; children that name a recorded engine pid that is not alive as ours
// are listed in `unproven` with name, pid and start time, and are not selected.
const HOUR = 3_600_000;
const POSIX_EXE = "/opt/Lucid Agent/bin/lucid-engine";
const px = { selfPid: SELF, platform: "linux" };
const prx = (pid: number, ppid: number, command: string, startedAt: number | null): ProcRow => {
  const first = command.split(" ")[0]!;
  return { pid, ppid, name: first.split("/").pop()!, exe: null, command, startedAt };
};
const S0 = Math.floor(T0 / 1000) * 1000;
const prevPx: EngineRecord = { pid: 100, startedAt: S0, exe: POSIX_EXE };

interface Table { platform: "win32" | "linux"; prev: EngineRecord; rows: ProcRow[] }
const opts = (t: Table) => (t.platform === "win32" ? win : px);
const tables = {
  win32: {
    alive: [...liveTree(), ...bystanders()],
    gone: [row(101, 100, "omp.exe", "C:\\x\\omp.exe", T0 + 900), row(102, 101, "bun.exe", BUN_EXE, T0 + 950), ...bystanders()],
    held: [row(100, 50, "notepad.exe", "C:\\Windows\\notepad.exe", T0 + 20_000), row(101, 100, "omp.exe", "C:\\x\\omp.exe", T0 + 900), ...bystanders()],
    // pid 100 was reused by another program that has gone too; 105 is that program's child.
    reusedGone: [row(101, 100, "omp.exe", "C:\\x\\omp.exe", T0 + 900), row(105, 100, "notepad.exe", "C:\\Windows\\notepad.exe", T0 + 30_000), ...bystanders()],
    // the machine restarted: every process is newer than the boot, and 101 names pid 100 by chance.
    restart: [row(4, 0, "System", null, T0 + 24 * HOUR), row(100, 4, "svchost.exe", "C:\\Windows\\System32\\svchost.exe", T0 + 24 * HOUR + 1000), row(101, 100, "svchost.exe", "C:\\Windows\\System32\\svchost.exe", T0 + 24 * HOUR + 2000)],
    restartGone: [row(4, 0, "System", null, T0 + 24 * HOUR), row(101, 100, "notepad.exe", "C:\\Windows\\notepad.exe", T0 + 24 * HOUR + 2000)],
  },
  linux: {
    alive: [prx(100, 1, POSIX_EXE, S0), prx(101, 100, "/home/u/.bun/bin/bun omp acp", S0 + 1000), prx(102, 101, "/usr/bin/python3 scan.py", S0 + 5000)],
    gone: [prx(101, 1, "/home/u/.bun/bin/bun omp acp", S0 + 1000), prx(103, 100, "/home/u/.bun/bin/bun omp acp", S0 + 1000), prx(104, 103, "/usr/bin/python3 scan.py", S0 + 5000)],
    held: [prx(100, 1, "/usr/bin/vim notes.txt", S0 + 20_000), prx(103, 100, "/home/u/.bun/bin/bun omp acp", S0 + 1000)],
    reusedGone: [prx(103, 100, "/home/u/.bun/bin/bun omp acp", S0 + 1000), prx(105, 100, "/bin/sh -c sleep 60", S0 + 30_000)],
    restart: [prx(1, 0, "/sbin/init", S0 + 24 * HOUR), prx(100, 1, "/usr/sbin/sshd -D", S0 + 24 * HOUR + 1000), prx(103, 100, "/usr/sbin/sshd -D", S0 + 24 * HOUR + 2000)],
    restartGone: [prx(1, 0, "/sbin/init", S0 + 24 * HOUR), prx(103, 100, "/bin/sh -c sleep 60", S0 + 24 * HOUR + 2000)],
  },
};
const t = (platform: "win32" | "linux", key: keyof typeof tables.win32): Table =>
  ({ platform, prev: platform === "win32" ? prev : prevPx, rows: tables[platform][key] });
const plan = (x: Table) => planLeftovers(x.rows, x.prev, opts(x));

describe("planLeftovers: which leftovers are stopped and which are only reported", () => {
  for (const p of ["win32", "linux"] as const) {
    test(`${p}: engine alive as ours: it and its strict descendants are selected, nothing is unproven`, () => {
      const r = plan(t(p, "alive"));
      expect(r.engineVerdict).toBe("alive-ours");
      expect(pids(r.targets)).toEqual(p === "win32" ? [100, 101, 102, 103, 104] : [100, 101, 102]);
      expect(r.unproven).toEqual([]);
    });

    test(`${p}: engine gone: its children are reported as unproven with name, pid and start time, none selected`, () => {
      const r = plan(t(p, "gone"));
      expect(r.engineVerdict).toBe("gone");
      expect(r.targets).toEqual([]);
      const child = p === "win32" ? { pid: 101, name: "omp.exe", startedAt: T0 + 900 } : { pid: 103, name: "bun", startedAt: S0 + 1000 };
      expect(r.unproven.find((u) => u.pid === child.pid)).toMatchObject(child);
    });

    test(`${p}: engine pid held by another program: nothing selected, the old engine's child is unproven`, () => {
      const r = plan(t(p, "held"));
      expect(r.engineVerdict).toBe("pid-reused");
      expect(r.targets).toEqual([]);
      expect(pids(r.unproven)).toContain(p === "win32" ? 101 : 103);
    });

    test(`${p}: engine pid reused by a program that has also gone: nothing selected`, () => {
      const r = plan(t(p, "reusedGone"));
      expect(r.engineVerdict).toBe("gone");
      expect(r.targets).toEqual([]);
      expect(pids(r.unproven)).toContain(p === "win32" ? 101 : 103);
    });

    test(`${p}: a restart of the machine in between: nothing selected`, () => {
      const held = plan(t(p, "restart"));
      expect(held.engineVerdict).toBe("pid-reused");
      expect(held.targets).toEqual([]);
      const gone = plan(t(p, "restartGone"));
      expect(gone.engineVerdict).toBe("gone");
      expect(gone.targets).toEqual([]);
      expect(pids(gone.unproven)).toContain(p === "win32" ? 101 : 103);
    });

    test(`${p}: an unknown start time never matches the engine and is never selected`, () => {
      const x = t(p, "alive");
      const rows = x.rows.map((r) => (r.pid === 100 ? { ...r, startedAt: null } : r));
      const r = planLeftovers(rows, x.prev, opts(x));
      expect(r.engineVerdict).not.toBe("alive-ours");
      expect(r.targets).toEqual([]);
      const orphan = planLeftovers([...t(p, "gone").rows.map((q) => ({ ...q, startedAt: null }))], x.prev, opts(x));
      expect(orphan.targets).toEqual([]);
    });
  }
});

describe("parseProcessList", () => {
  test("win32 JSON: one object or an array; null creation time survives as null", () => {
    const one = parseProcessList("win32", `{"p":100,"pp":50,"n":"lucid-engine.exe","x":"C:\\\\a\\\\lucid-engine.exe","c":${T0}}`);
    expect(one).toEqual([row(100, 50, "lucid-engine.exe", "C:\\a\\lucid-engine.exe", T0)]);
    const many = parseProcessList("win32", `[{"p":4,"pp":0,"n":"System","x":null,"c":null},{"p":9,"pp":4,"n":"x.exe","x":"","c":${T0}}]`);
    expect(many).toEqual([row(4, 0, "System", null, null), row(9, 4, "x.exe", null, T0)]);
    expect(parseProcessList("win32", "not json")).toEqual([]);
  });

  test("POSIX ps: lstart becomes local epoch ms and the command keeps its spaces", () => {
    const out = "  4242     1 Wed Sep  3 10:04:05 2026 /opt/Lucid Agent/bin/lucid-engine --x\n";
    const rows = parseProcessList("linux", out);
    expect(rows).toHaveLength(1);
    expect(rows[0]).toMatchObject({
      pid: 4242, ppid: 1, command: "/opt/Lucid Agent/bin/lucid-engine --x",
      startedAt: new Date(2026, 8, 3, 10, 4, 5).getTime(),
    });
  });
});

describe("stopProcesses", () => {
  test.skipIf(process.platform === "win32")("a target with an unknown start time is not signalled", async () => {
    const child = Bun.spawn(["sleep", "30"]);
    try {
      const fate = await stopProcesses([{ pid: child.pid, ppid: process.pid, name: "sleep", exe: null, command: "sleep 30", startedAt: null }], { graceMs: 300 });
      expect(child.exitCode).toBeNull();
      expect(child.signalCode).toBeNull();
      expect(fate.get(child.pid)).not.toBe("stopped");
    } finally {
      child.kill("SIGKILL");
    }
  });
});

describe("kill commands", () => {
  test("taskkill names every proven pid and never walks the tree itself", () => {
    expect(taskkillArgs([100, 101])).toEqual(["/F", "/PID", "100", "/PID", "101"]);
  });
  test("a single-pid probe refuses a non-integer pid (it is interpolated into the query)", () => {
    expect(() => processListSpec("win32", 1.5)).toThrow();
    expect(processListSpec("win32", 42).args.at(-1)).toContain("-Filter 'ProcessId=42'");
  });
});
