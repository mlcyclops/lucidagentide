// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Acceptance tests for bench_parity/proc.mjs, written from the spec definitions (process tree via /proc/*/stat ppid,
// smaps_rollup Rss/Pss sums, cpu percent from utime+stime, GPU process by --type=gpu-process).
// Export names are ASSUMED (the spec leaves them open): parseStat, parseSmapsRollup, descendants, cpuPercent,
// isGpuProcess, plus liveTree(pid) reading the real /proc.
import { expect, test } from "bun:test";
import { spawn } from "node:child_process";
// @ts-ignore untyped .mjs
// liveTree and killIfSame read /proc, which exists on Linux only; the bench measures on Linux.
import * as proc from "./proc.mjs";

test("parseStat handles a comm with spaces and parens", () => {
  // pid (comm) state ppid pgrp session tty tpgid flags minflt cminflt majflt cmajflt utime stime ...
  const line = "4242 (my (weird) app) S 100 4242 4242 0 -1 4194304 10 0 0 0 150 50 0 0 20 0 7 0 12345 1000 100";
  const s = proc.parseStat(line);
  expect(s.pid).toBe(4242);
  expect(s.ppid).toBe(100);
  expect(s.utime + s.stime).toBe(200);
});

test("parseSmapsRollup sums Rss and Pss in kB", () => {
  const txt = [
    "55d0-7ffc [rollup]",
    "Rss:               12345 kB",
    "Pss:                 678 kB",
    "Pss_Anon:            100 kB",
    "Shared_Clean:          4 kB",
  ].join("\n");
  const r = proc.parseSmapsRollup(txt);
  expect(r.rssKb).toBe(12345);
  expect(r.pssKb).toBe(678);
});

test("descendants walks the ppid table and excludes unrelated pids", () => {
  const table = [
    { pid: 10, ppid: 1 }, { pid: 11, ppid: 10 }, { pid: 12, ppid: 11 },
    { pid: 13, ppid: 10 }, { pid: 20, ppid: 1 }, { pid: 21, ppid: 20 },
  ];
  const got = [...proc.descendants(table, 10)].sort((a: number, b: number) => a - b);
  expect(got).toEqual([10, 11, 12, 13]);
});

test("cpuPercent: 100 is one core", () => {
  // 200 ticks at 100 Hz = 2 s of cpu over 4 s wall = 50 percent; use ticks/hz explicit
  expect(proc.cpuPercent({ cpuSeconds: 2, wallSeconds: 4 })).toBeCloseTo(50, 5);
  expect(proc.cpuPercent({ cpuSeconds: 8, wallSeconds: 4 })).toBeCloseTo(200, 5);
});

test("isGpuProcess matches --type=gpu-process only", () => {
  expect(proc.isGpuProcess(["/app/x", "--type=gpu-process", "--gpu-preferences=abc"])).toBe(true);
  expect(proc.isGpuProcess(["/app/x", "--type=renderer"])).toBe(false);
  expect(proc.isGpuProcess(["/app/x"])).toBe(false);
});

test.skipIf(process.platform !== "linux")("liveTree finds a real child and grandchild of a spawned shell", async () => {
  const p = spawn("sh", ["-c", "sleep 30 & sleep 30; wait"], { stdio: "ignore" });
  try {
    await Bun.sleep(300);
    const tree = await proc.liveTree(p.pid!);
    const pids: number[] = [...tree].map((t: any) => (typeof t === "number" ? t : t.pid));
    expect(pids).toContain(p.pid!);
    expect(pids.length).toBeGreaterThanOrEqual(3);
  } finally {
    try { process.kill(-p.pid!); } catch {}
    p.kill("SIGKILL");
    Bun.spawnSync(["pkill", "-P", String(p.pid)]);
  }
});

// R9 and R10. ASSUMED export names, see the round 2 report: proc.mjs exports startTimeOf(pid) (the /proc stat
// start time field as a string, null when the pid is gone), killIfSame(pid, startTime, signal) (boolean, sends the
// signal only when the start time still matches), and parseStat returns the same value as `startTime`;
// workdir.mjs exports assertWorkDir(dir) which throws unless dir is missing, empty or holds `.parity-bench`.
test("parseStat exposes the start time (field 22)", () => {
  const line = "4242 (x) S 100 4242 4242 0 -1 4194304 10 0 0 0 150 50 0 0 20 0 7 0 12345 1000 100";
  expect(String(proc.parseStat(line).startTime)).toBe("12345");
});

test.skipIf(process.platform !== "linux")("killIfSame refuses a pid whose start time differs and kills one that matches", async () => {
  const p = spawn("sleep", ["30"], { stdio: "ignore" });
  try {
    await Bun.sleep(100);
    const st = proc.startTimeOf(p.pid!);
    expect(st).toBeTruthy();
    expect(proc.killIfSame(p.pid!, String(Number(st) + 1), "SIGKILL")).toBe(false);
    expect(() => process.kill(p.pid!, 0)).not.toThrow();
    expect(proc.killIfSame(p.pid!, st, "SIGKILL")).toBe(true);
    await new Promise((r) => p.once("exit", r));
  } finally { p.kill("SIGKILL"); }
});

test("assertWorkDir refuses a non-empty dir without the .parity-bench marker", async () => {
  const { mkdtempSync, writeFileSync, rmSync } = await import("node:fs");
  const { tmpdir } = await import("node:os");
  const { join } = await import("node:path");
  // @ts-ignore untyped .mjs
  const { assertWorkDir } = await import("./workdir.mjs");
  const d = mkdtempSync(join(tmpdir(), "parity-wd-test-"));
  try {
    expect(() => assertWorkDir(d)).not.toThrow(); // empty
    writeFileSync(join(d, "precious.txt"), "x");
    expect(() => assertWorkDir(d)).toThrow();
    writeFileSync(join(d, ".parity-bench"), "");
    expect(() => assertWorkDir(d)).not.toThrow();
    expect(() => assertWorkDir(join(d, "does-not-exist"))).not.toThrow();
  } finally { rmSync(d, { recursive: true, force: true }); }
});
