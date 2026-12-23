// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-RECOVER.5 (ADR-0848): what stopping the current engine selects, and when a signal is sent.

import { describe, expect, test } from "bun:test";
import { currentEngineTargets, listProcesses, stopProcesses, type ProcRow } from "./leftover_reaper.ts";
import type { EngineRecord } from "./run_ledger.ts";

const SELF = 4000;
const T0 = Date.UTC(2026, 11, 1, 12, 0, 0);
const ENGINE = "C:\\Program Files\\Lucid\\lucid-engine.exe";
const row = (pid: number, ppid: number, name: string, startedAt: number | null, exe = `C:\\x\\${name}`): ProcRow => ({ pid, ppid, name, exe, command: null, startedAt });
const ledger: EngineRecord = { pid: 100, startedAt: T0, exe: ENGINE };
const base = { childPid: 100, ledgerEngine: ledger, selfPid: SELF, platform: "win32", listedAt: T0 + 60_000 };

describe("currentEngineTargets", () => {
  const live = [row(100, SELF, "lucid-engine.exe", T0, ENGINE), row(101, 100, "omp.exe", T0 + 1000), row(102, 101, "bun.exe", T0 + 1500)];

  test("an engine still running after the listing: it and its strict descendants", () => {
    const r = currentEngineTargets({ ...base, rows: live, stillRunning: true });
    expect(r.targets.map((t) => t.pid)).toEqual([100, 101, 102]);
    expect(r.unproven).toEqual([]);
    expect(r.walked).toBe(true);
  });

  test("an engine that exited during the listing: a program now holding its pid is not selected", () => {
    const rows = [row(100, 50, "notepad.exe", T0 + 30_000), row(105, 100, "child.exe", T0 + 31_000)];
    const r = currentEngineTargets({ ...base, rows, stillRunning: false });
    expect(r.targets).toEqual([]);
    expect(r.walked).toBe(false);
  });

  test("an engine with an unknown start time: nothing selected and nothing verified", () => {
    const rows = live.map((x) => (x.pid === 100 ? { ...x, startedAt: null } : x));
    const r = currentEngineTargets({ ...base, rows, stillRunning: true });
    expect(r.targets).toEqual([]);
    expect(r.walked).toBe(false);
  });

  test("a descendant that started after the listing is reported with its subtree", () => {
    const rows = [...live, row(103, 100, "explorer.exe", T0 + 3 * 3_600_000), row(104, 103, "WINWORD.EXE", T0 + 3 * 3_600_000 + 10)];
    const r = currentEngineTargets({ ...base, rows, stillRunning: true });
    expect(r.targets.map((t) => t.pid)).toEqual([100, 101, 102]);
    expect(r.unproven.map((u) => u.pid).sort()).toEqual([103, 104]);
  });
});

describe.skipIf(process.platform === "win32")("stopProcesses signals", () => {
  test("no SIGKILL when the listing after SIGTERM fails", async () => {
    const child = Bun.spawn(["sh", "-c", "trap '' TERM; echo ready; exec sleep 30"], { stdout: "pipe" });
    try {
      await child.stdout.getReader().read(); // the trap is set once "ready" arrives; an ignored signal stays ignored across exec
      const me = (await listProcesses(process.platform)).find((r) => r.pid === child.pid)!;
      let calls = 0;
      const list = async (): Promise<ProcRow[]> => { calls++; if (calls === 1) return listProcesses(process.platform); throw new Error("listing failed"); };
      const fate = await stopProcesses([me], { graceMs: 300, list });
      expect(fate.get(child.pid)).toBe("stop-failed");
      expect(child.signalCode).toBeNull();
      expect(child.exitCode).toBeNull();
    } finally {
      child.kill("SIGKILL");
    }
  });

  test("a start time that moves in a later listing reports stop-failed, with no SIGKILL", async () => {
    const child = Bun.spawn(["sh", "-c", "trap '' TERM; echo ready; exec sleep 30"], { stdout: "pipe" });
    try {
      await child.stdout.getReader().read();
      const me = (await listProcesses(process.platform)).find((r) => r.pid === child.pid)!;
      let calls = 0;
      const list = async (): Promise<ProcRow[]> => {
        const rows = await listProcesses(process.platform);
        return ++calls === 1 ? rows : rows.map((r) => (r.pid === child.pid ? { ...r, startedAt: r.startedAt! + 1000 } : r));
      };
      const fate = await stopProcesses([me], { graceMs: 300, list });
      expect(fate.get(child.pid)).toBe("stop-failed");
      expect(child.exitCode).toBeNull();
      expect(child.signalCode).toBeNull();
    } finally {
      child.kill("SIGKILL");
    }
  });

  test("a target whose pid now shows another start time is not signalled", async () => {
    const child = Bun.spawn(["sleep", "30"]);
    try {
      const me = (await listProcesses(process.platform)).find((r) => r.pid === child.pid)!;
      const fate = await stopProcesses([{ ...me, startedAt: me.startedAt! - 3_600_000 }], { graceMs: 300 });
      expect(child.signalCode).toBeNull();
      expect(fate.get(child.pid)).toBe("stop-failed");
    } finally {
      child.kill("SIGKILL");
    }
  });
});
