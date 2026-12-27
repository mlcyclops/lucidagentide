// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Old-pages trial: the processes of one app and what they hold. Linux: PSS (smaps_rollup) and the graphics memory the
// kernel counts per client (fdinfo). Windows: private working set. macOS: the footprint `top` shows.

import { readFileSync, readdirSync, readlinkSync } from "node:fs";

export interface Use { mb: number; gpuMb: number | null; cpuSeconds: number | null; /** Seconds the graphics card drew for it, and the driver (Linux). */ drawSeconds: number | null; driver: string | null; processes: number; names: Record<string, number> }

const MB = 1024 * 1024;
const run = (...cmd: string[]): string => Bun.spawnSync(cmd, { windowsHide: true }).stdout.toString();

/** pid -> parent pid, for every process. */
function parents(): Map<number, number> {
  if (process.platform === "linux") {
    const out = new Map<number, number>();
    for (const d of readdirSync("/proc")) {
      if (!/^\d+$/.test(d)) continue;
      try { const s = readFileSync(`/proc/${d}/stat`, "utf8"); out.set(Number(d), Number(s.slice(s.lastIndexOf(")") + 2).split(" ")[1])); } catch { /* it ended */ }
    }
    return out;
  }
  const text = process.platform === "win32"
    ? run("powershell", "-NoProfile", "-Command", "Get-CimInstance Win32_Process | ForEach-Object { \"$($_.ProcessId) $($_.ParentProcessId)\" }")
    : run("ps", "-axo", "pid=,ppid=");
  return new Map(text.trim().split(/\r?\n/).map((l) => l.trim().split(/\s+/).map(Number) as [number, number]));
}

export function tree(root: number): number[] {
  const up = parents(), out = [root];
  for (let i = 0; i < out.length; i++) for (const [pid, ppid] of up) if (ppid === out[i] && pid !== ppid && !out.includes(pid)) out.push(pid);
  return out;
}

/** macOS starts a web view's processes through launchd, so they are nobody's child: the new ones since `known`. */
export function webkitPids(): number[] {
  if (process.platform !== "darwin") return [];
  return run("ps", "-axo", "pid=,comm=").split("\n").filter((l) => /com\.apple\.WebKit\./.test(l)).map((l) => Number(l.trim().split(/\s+/)[0]));
}

function linux(pids: number[], onlyExe?: string): Use {
  let kb = 0, ticks = 0, n = 0, driver: string | null = null;
  const gpu = new Map<string, { kb: number; ns: number }>(), names: Record<string, number> = {};
  for (const pid of pids) {
    try {
      if (onlyExe && readlinkSync(`/proc/${pid}/exe`) !== onlyExe) continue;
      const pss = Number(/^Pss:\s+(\d+)/m.exec(readFileSync(`/proc/${pid}/smaps_rollup`, "utf8"))?.[1] ?? 0);
      const stat = readFileSync(`/proc/${pid}/stat`, "utf8"), rest = stat.slice(stat.lastIndexOf(")") + 2).split(" ");
      const name = stat.slice(stat.indexOf("(") + 1, stat.lastIndexOf(")"));
      kb += pss; ticks += Number(rest[11]) + Number(rest[12]); n++;
      names[name] = Math.round(((names[name] ?? 0) + pss / 1024) * 10) / 10;
      for (const fd of readdirSync(`/proc/${pid}/fdinfo`)) {
        const t = readFileSync(`/proc/${pid}/fdinfo/${fd}`, "utf8"), id = /^drm-client-id:\s+(\d+)/m.exec(t)?.[1];
        if (!id) continue;
        driver = /^drm-driver:\s+(\S+)/m.exec(t)?.[1] ?? driver;
        const sum = (re: RegExp): number => [...t.matchAll(re)].reduce((a, m) => a + Number(m[1]), 0);
        gpu.set(id, { kb: sum(/^drm-memory-(?:vram|gtt):\s+(\d+) KiB/gm), ns: sum(/^drm-engine-gfx:\s+(\d+) ns/gm) });
      }
    } catch { /* it ended meanwhile */ }
  }
  const all = [...gpu.values()];
  return { mb: kb / 1024, gpuMb: all.reduce((a, b) => a + b.kb, 0) / 1024, cpuSeconds: ticks / 100, drawSeconds: all.reduce((a, b) => a + b.ns, 0) / 1e9, driver, processes: n, names };
}

function windows(pids: number[]): Use {
  const text = run("powershell", "-NoProfile", "-Command",
    "Get-CimInstance Win32_PerfRawData_PerfProc_Process | ForEach-Object { \"$($_.IDProcess) $($_.WorkingSetPrivate) $($_.Name)\" }");
  const names: Record<string, number> = {};
  let bytes = 0, n = 0;
  for (const line of text.trim().split(/\r?\n/)) {
    const [pid, ws, name = ""] = line.split(" ");
    if (!pids.includes(Number(pid))) continue;
    const key = name.replace(/#\d+$/, "");
    bytes += Number(ws); n++;
    names[key] = Math.round((names[key] ?? 0) + Number(ws) / MB);
  }
  return { mb: bytes / MB, gpuMb: null, cpuSeconds: null, drawSeconds: null, driver: null, processes: n, names };
}

function macos(pids: number[]): Use {
  const names: Record<string, number> = {};
  // `top` cuts a name at 16 letters, which makes one of all of WebKit's helpers.
  const whole = new Map(run("ps", "-axo", "pid=,comm=").split("\n").map((l) => { const [pid = "", ...comm] = l.trim().split(/\s+/); return [Number(pid), comm.join(" ").split("/").pop() ?? ""] as const; }));
  let mb = 0, n = 0;
  for (const line of run("top", "-l", "1", "-stats", "pid,mem,command").split("\n")) {
    const m = /^(\d+)\*?\s+(\d+)([BKMG])[+-]?\s+(.+?)\s*$/.exec(line.trim());
    if (!m || !pids.includes(Number(m[1]))) continue;
    const v = Number(m[2]) * ({ B: 1 / MB, K: 1 / 1024, M: 1, G: 1024 }[m[3]!] ?? 0);
    mb += v; n++;
    const name = whole.get(Number(m[1])) || m[4]!;
    names[name] = Math.round((names[name] ?? 0) + v);
  }
  return { mb, gpuMb: null, cpuSeconds: null, drawSeconds: null, driver: null, processes: n, names };
}

/** What the app holds now. `onlyExe` (Linux): count only processes of that program, so the engine Electron starts is not in it. */
export function measure(root: number, opts: { onlyExe?: string; notWebkit?: ReadonlySet<number> } = {}): Use {
  const pids = tree(root);
  if (process.platform === "linux") return linux(pids, opts.onlyExe);
  if (process.platform === "win32") return windows(pids);
  return macos([...pids, ...webkitPids().filter((p) => !opts.notWebkit?.has(p))]);
}
