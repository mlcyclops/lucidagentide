// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Process tree, memory, CPU, threads and wakeups from /proc. Linux only.

import { readFileSync, readdirSync } from "node:fs";
import { spawnSync } from "node:child_process";

let clk = 0;
export function clockTicks() {
  if (!clk) {
    const r = spawnSync("getconf", ["CLK_TCK"], { encoding: "utf8" });
    clk = Number.parseInt(r.stdout, 10) || 100;
  }
  return clk;
}

/** Parse /proc/<pid>/stat. comm may hold spaces and parens, so split after the LAST ')'. */
export function parseStat(text) {
  const open = text.indexOf("(");
  const close = text.lastIndexOf(")");
  const f = text.slice(close + 2).split(" ");
  return {
    pid: Number(text.slice(0, open).trim()),
    comm: text.slice(open + 1, close),
    state: f[0],
    ppid: Number(f[1]),
    utime: Number(f[11]),
    stime: Number(f[12]),
    pgrp: Number(f[2]),
    threads: Number(f[17]),
    startTime: f[19],
  };
}

/** Rss and Pss in kB from smaps_rollup text. */
export function parseSmapsRollup(text) {
  const rss = /^Rss:\s+(\d+) kB/m.exec(text);
  const pss = /^Pss:\s+(\d+) kB/m.exec(text);
  return { rssKb: rss ? Number(rss[1]) : 0, pssKb: pss ? Number(pss[1]) : 0 };
}

export function parseVoluntaryCtx(text) {
  const m = /^voluntary_ctxt_switches:\s+(\d+)/m.exec(text);
  return m ? Number(m[1]) : 0;
}

function tryRead(path) {
  try {
    return readFileSync(path, "utf8");
  } catch {
    return null;
  }
}

/** The pid and all descendants (ppid walk over the proc stat files), root first. */
export function listTree(rootPid) {
  const kids = new Map();
  let names;
  try {
    names = readdirSync("/proc");
  } catch {
    return [];
  }
  let rootAlive = false;
  for (const n of names) {
    if (!/^\d+$/.test(n)) continue;
    const t = tryRead("/proc/" + n + "/stat");
    if (!t) continue;
    const st = parseStat(t);
    if (st.pid === rootPid) rootAlive = true;
    let l = kids.get(st.ppid);
    if (!l) kids.set(st.ppid, (l = []));
    l.push(st.pid);
  }
  if (!rootAlive) return [];
  const out = [rootPid];
  for (let i = 0; i < out.length; i++) for (const k of kids.get(out[i]) ?? []) out.push(k);
  return out;
}

export function isGpuProcess(argv) {
  return argv.includes("--type=gpu-process");
}

function isGpuPid(pid) {
  const c = tryRead("/proc/" + pid + "/cmdline");
  return !!c && isGpuProcess(c.split(/[\0 ]/)); // Chromium children rewrite argv as one space-joined string
}

/** Pids of root and all descendants in a [{pid, ppid}] table. */
export function descendants(table, rootPid) {
  const kids = new Map();
  for (const { pid, ppid } of table) (kids.get(ppid) ?? kids.set(ppid, []).get(ppid)).push(pid);
  const out = [rootPid];
  for (let i = 0; i < out.length; i++) for (const k of kids.get(out[i]) ?? []) out.push(k);
  return out;
}

/** 100 = one core. */
export function cpuPercent({ cpuSeconds, wallSeconds }) {
  return (cpuSeconds / wallSeconds) * 100;
}

/** Root plus descendants right now, read from /proc. */
export async function liveTree(rootPid) {
  return listTree(rootPid);
}

/** Sum of Rss and Pss over the tree, plus process and thread counts. */
export function snapshot(rootPid) {
  const pids = listTree(rootPid);
  let rssKb = 0, pssKb = 0, threads = 0, processes = 0, unreadable = 0;
  for (const pid of pids) {
    const st = tryRead("/proc/" + pid + "/stat");
    if (!st) continue; // exited since the listing
    const sm = tryRead("/proc/" + pid + "/smaps_rollup");
    if (!sm) {
      if (parseStat(st).state !== "Z") unreadable++; // alive but unreadable: the numbers would undercount
      continue;
    }
    const m = parseSmapsRollup(sm);
    rssKb += m.rssKb;
    pssKb += m.pssKb;
    threads += parseStat(st).threads;
    processes++;
  }
  return { rssKb, pssKb, threads, processes, unreadable, gpuPids: pids.filter(isGpuPid) };
}

/**
 * Accumulates CPU ticks and voluntary context switches over the tree between start() and result().
 * Call tick() about once a second; each pid and thread contributes its own deltas, so a process that
 * starts or exits inside the window still counts for the time it lived.
 */
export class TreeSampler {
  constructor(rootPid) {
    this.root = rootPid;
    this.ticks = new Map();
    this.ctx = new Map();
    this.cpuTicks = 0;
    this.gpuTicks = 0;
    this.ctxTotal = 0;
    this.sawGpu = false;
    this.t0 = Date.now();
  }
  tick() {
    const baseline = !this.started;
    this.started = true;
    const tree = listTree(this.root);
    if (!tree.length) this.emptyTicks = (this.emptyTicks ?? 0) + 1;
    for (const pid of tree) {
      const st = tryRead("/proc/" + pid + "/stat");
      if (!st) continue;
      const s = parseStat(st);
      const total = s.utime + s.stime;
      // the first tick is the baseline: ticks a pid burned before the window are not the window's. A pid first seen later was born inside the window, so its whole total counts.
      const d = baseline ? 0 : total - (this.ticks.get(pid) ?? 0);
      this.ticks.set(pid, total);
      this.cpuTicks += d;
      if (isGpuPid(pid)) {
        this.sawGpu = true;
        this.gpuTicks += d;
      }
      let tids = [];
      try {
        tids = readdirSync("/proc/" + pid + "/task");
      } catch {}
      for (const tid of tids) {
        const t = tryRead("/proc/" + pid + "/task/" + tid + "/status");
        if (!t) continue;
        const v = parseVoluntaryCtx(t);
        const key = pid + ":" + tid;
        this.ctxTotal += v - (this.ctx.get(key) ?? v);
        this.ctx.set(key, v);
      }
    }
  }
  /** Percent (100 = one core) and wakeups per second over the wall time since construction. gpuCpuPct is null with no GPU process. */
  result() {
    const sec = (Date.now() - this.t0) / 1000;
    const hz = clockTicks();
    return {
      seconds: sec,
      emptyTicks: this.emptyTicks ?? 0,
      cpuPct: (this.cpuTicks / hz / sec) * 100,
      gpuCpuPct: this.sawGpu ? (this.gpuTicks / hz / sec) * 100 : null,
      voluntaryCtxPerS: this.ctxTotal / sec,
    };
  }
}

/** Start time (clock ticks since boot, as a string) of a pid; null when it is gone. Tells a pid from a later reuse of it. */
export function startTimeOf(pid) {
  const t = tryRead("/proc/" + pid + "/stat");
  return t ? parseStat(t).startTime : null;
}

/** Why a sample window is invalid (the app exited, its tree is gone or unreadable), or null when it is usable. */
export function sampleProblem(app, snap, win) {
  if (app.exited) return "the app exited";
  if (snap && snap.processes === 0) return "the process tree read back empty";
  if (snap && snap.unreadable > 2) return snap.unreadable + " tree members were unreadable";
  if (win && win.emptyTicks > 0) return "the tree was empty during " + win.emptyTicks + " ticks";
  return null;
}

/** The pids that are still the processes recorded in owned (pid -> start time); a recycled or foreign pid is not. */
export function stillOurs(pids, owned, startTime = startTimeOf) {
  return pids.filter((pid) => owned.has(pid) && startTime(pid) === owned.get(pid));
}

/** Signal pid only when its start time is still the one recorded. Returns whether the signal was sent. */
export function killIfSame(pid, startTime, signal) {
  if (startTime == null || startTimeOf(pid) !== String(startTime)) return false;
  try {
    process.kill(pid, signal);
    return true;
  } catch {
    return false;
  }
}

/** Live (non-zombie) pids whose process group is pgid. The kernel never reuses a pid that is still a pgid, so signalling -pgid is safe while this is non-empty. */
export function groupMembers(pgid) {
  const out = [];
  let names;
  try {
    names = readdirSync("/proc");
  } catch {
    return out;
  }
  for (const n of names) {
    if (!/^\d+$/.test(n)) continue;
    const t = tryRead("/proc/" + n + "/stat");
    if (!t) continue;
    const st = parseStat(t);
    if (st.pgrp === pgid && st.state !== "Z") out.push(st.pid);
  }
  return out;
}
