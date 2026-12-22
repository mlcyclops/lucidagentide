// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Process hygiene for a capture run: what an earlier killed run left behind, and stopping what this run started.
// Nothing here signals a PID the run did not start: leftovers that are still alive are reported by PID, never killed.
import { execFileSync, spawn } from "node:child_process";
import { cpSync, readFileSync, readlinkSync, rmSync } from "node:fs";
import { connect } from "node:net";
import { hostname } from "node:os";
import { join } from "node:path";
import { childEnv } from "./env.mjs";

/** The QA engine's saved state: save() copies its folder aside, load() puts that copy back. One copy per port, so runs
 *  that share a work dir (the same --out) each get their own state back. */
export function engineState(root, workDir, port) {
  const snap = join(workDir, `engine-snapshot-${port}`);
  const copy = (from, to) => { rmSync(to, { recursive: true, force: true }); cpSync(from, to, { recursive: true, verbatimSymlinks: true }); };
  return { save: () => copy(root, snap), load: () => copy(snap, root) };
}

export function pidAlive(pid) {
  try { process.kill(pid, 0); return true; } catch (e) { return e.code === "EPERM"; }
}

function meminfoText() {
  try { return readFileSync("/proc/meminfo", "utf8"); } catch { return ""; } // no procfs (Windows, macOS)
}

/** Refuses to start a run when the machine has under minGb GiB of available memory (what `free -g` shows as available). */
export function assertMemory(minGb, meminfo = meminfoText()) {
  const kb = Number(/^MemAvailable:\s+(\d+) kB/m.exec(meminfo)?.[1]);
  if (!Number.isFinite(kb)) return; // no MemAvailable line (not Linux procfs): nothing to judge by
  const gb = Math.floor(kb / 1048576);
  if (gb < minGb) throw new Error(`only ${gb} GB of memory is available (free -g), under the ${minGb} GB a capture run needs: wait for other runs to finish, then start again`);
}

function cmdline(pid) {
  try { return readFileSync(`/proc/${pid}/cmdline`, "utf8").replaceAll("\0", " ").trim(); } catch { return ""; }
}

/**
 * Chromium's SingletonLock is a symlink to "<host>-<pid>". When that process is gone (or the PID now belongs to
 * something that does not use this profile) the lock, cookie and socket links are removed and true is returned.
 * When it is alive the call throws naming the PID. False when there is no lock.
 */
export function clearStaleProfileLock(profile) {
  let dest;
  try { dest = readlinkSync(join(profile, "SingletonLock")); } catch { return false; }
  const cut = dest.lastIndexOf("-");
  const pid = Number(dest.slice(cut + 1));
  const live = dest.slice(0, cut) === hostname() && Number.isInteger(pid) && pid > 0 && pidAlive(pid);
  const cmd = live ? cmdline(pid) : "";
  if (live && (!cmd || cmd.includes(profile))) {
    throw new Error(`Chromium profile ${profile} is in use by live PID ${pid}, which this run did not start (left by a killed run?). Stop it (kill ${pid}) or use another --out.`);
  }
  for (const n of ["SingletonLock", "SingletonCookie", "SingletonSocket"]) rmSync(join(profile, n), { force: true });
  return true;
}

/** Who listens on a local TCP port: null when it is free, else { pid } (pid null when it cannot be read). */
export async function portHolder(port) {
  try {
    const out = execFileSync("ss", ["-H", "-ltnp", `sport = :${port}`], { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"], env: childEnv() });
    if (!out.trim()) return null;
    const pid = /pid=(\d+)/.exec(out)?.[1];
    return { pid: pid ? Number(pid) : null };
  } catch { /* no ss: fall back to a connect probe */ }
  const open = await new Promise((res) => {
    const s = connect({ host: "127.0.0.1", port });
    s.once("connect", () => { s.destroy(); res(true); });
    s.once("error", () => res(false));
  });
  return open ? { pid: null } : null;
}

/** Throws, naming the holder, when something already listens on the port. Called before the run starts its own process there. */
export async function assertPortFree(port, what) {
  const h = await portHolder(port);
  if (!h) return;
  const who = h.pid ? `PID ${h.pid} (${cmdline(h.pid).slice(0, 120) || "command unknown"})` : "a process of another user";
  throw new Error(`port ${port} (${what}) is held by ${who}, which this run did not start. Stop it${h.pid ? ` (kill ${h.pid})` : ""} or pass another --port.`);
}

// ---- what this run started ----
const started = new Map(); // pid -> group (true: the child leads its own process group and the whole group is ours)

/** Registers a child this run spawned. group: it was spawned detached, so -pid addresses it and everything it started. */
export function track(child, { group = false } = {}) {
  if (child?.pid) started.set(child.pid, group);
  return child;
}
export function untrack(child) {
  if (child?.pid) started.delete(child.pid);
}
/** Signals a tracked child (its whole group when it has one). False when it is not tracked or already gone. */
export function signalStarted(child, sig) {
  if (!child?.pid || !started.has(child.pid)) return false;
  try { process.kill(started.get(child.pid) ? -child.pid : child.pid, sig); return true; } catch { return false; }
}
/** Last resort, synchronous (process "exit"): SIGKILL everything still tracked. */
export function killStarted() {
  for (const [pid, group] of started) { try { process.kill(group ? -pid : pid, "SIGKILL"); } catch { /* gone */ } }
  started.clear();
}

const running = (c) => c.exitCode === null && c.signalCode === null;

/** Spawns a child as the leader of its own process group and tracks the group. When the child exits by itself, what it
 *  left in the group is SIGKILLed right away: the group id cannot have been reused yet, and later nobody could tell. */
export function spawnGroup(file, args, opts = {}) {
  const c = track(spawn(file, args, { ...opts, detached: true }), { group: true });
  c.once("exit", () => { signalStarted(c, "SIGKILL"); untrack(c); });
  return c;
}

/** Stops a tracked child for good: SIGTERM, up to graceMs for it to exit, then SIGKILL of what is left (its group when
 *  it has one). Does nothing for a child that is not tracked. */
export async function stopStarted(c, graceMs = 300) {
  if (!c) return;
  if (running(c) && signalStarted(c, "SIGTERM")) {
    for (let t = 0; t < graceMs && running(c); t += 25) await new Promise((r) => setTimeout(r, 25));
  }
  signalStarted(c, "SIGKILL");
  untrack(c);
}
