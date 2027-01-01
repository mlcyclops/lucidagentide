// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_parity_bench_1.mjs
//
// P-PARITY.BENCH1: one-iteration smoke of the parity bench against the real app. Launches
// `bun desktop/scripts/bench_parity.mjs` (driver electron, runs 1, warmups 0, idle 5 s, frames 2 s), then asserts on
// the result JSON with its OWN code (not schema.mjs): schema string, every required metric id with a finite sample,
// min <= median <= p95 <= max, host fields, window verified 1440x900, no leftover process or listener.
// App command: PARITY_APP_CMD (default desktop/release/linux-unpacked/lucidagentide-desktop). Ports 7950 / 9350.

import { spawn } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync } from "node:fs";
import net from "node:net";
import { homedir, tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { stillOurs } from "./bench_parity/proc.mjs";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "..");
const PORT = 7958;
const CDP = 9358;
const defaultBin = path.join(ROOT, "desktop/release/linux-unpacked/lucidagentide-desktop");
const appCmd = process.env.PARITY_APP_CMD || defaultBin;
// The bench splits PARITY_APP_CMD itself; here only the existence check needs the binary, so take the whole value
// when it is an existing file (a path with spaces) and otherwise its first whitespace-separated word.
const appBin = existsSync(appCmd) ? appCmd : appCmd.trim().split(/\s+/)[0];

const failures = [];
const check = (ok, msg) => { if (!ok) failures.push(msg); };
const fin = (x) => typeof x === "number" && Number.isFinite(x);

function fail(msg) {
  console.error(`demo-P-PARITY.BENCH1 FAIL: ${msg}`);
  process.exit(1);
}

if (!existsSync(appBin)) fail(`app binary not found: ${appBin} (build desktop/release/linux-unpacked or set PARITY_APP_CMD)`);

const work = mkdtempSync(path.join(process.env.PARITY_BENCH_TMP || tmpdir(), "parity-bench1-"));
const out = path.join(work, "result.json");
const work2 = mkdtempSync(path.join(process.env.PARITY_BENCH_TMP || tmpdir(), "parity-bench1-int-"));

// Ownership of a process: it descended from the bench process we spawned (seen while it ran, identified by pid AND
// /proc start time so a recycled pid never matches), or its cmdline holds our own work dir. The app binary path alone
// is never a match: other agents run the same binary on this host.
const startTime = (pid) => {
  try {
    const t = readFileSync(`/proc/${pid}/stat`, "utf8");
    return t.slice(t.lastIndexOf(")") + 2).split(" ")[19];
  } catch { return null; }
};
const table = () => {
  const rows = [];
  for (const d of readdirSync("/proc")) {
    if (!/^\d+$/.test(d)) continue;
    try {
      const t = readFileSync(`/proc/${d}/stat`, "utf8");
      const f = t.slice(t.lastIndexOf(")") + 2).split(" ");
      rows.push({ pid: Number(d), ppid: Number(f[1]), start: f[19] });
    } catch {}
  }
  return rows;
};
let owned = new Map(); // pid -> start time, grown while the bench runs
function recordDescendants(root) {
  const rows = table();
  const keep = new Set([root]);
  for (let grew = true; grew;) {
    grew = false;
    for (const r of rows) if (!keep.has(r.pid) && keep.has(r.ppid)) { keep.add(r.pid); grew = true; }
  }
  for (const r of rows) if (keep.has(r.pid) && !owned.has(r.pid)) owned.set(r.pid, r.start);
}
function leftovers(ownedMap = owned, dir = work) {
  const hits = [];
  for (const [pid, st] of ownedMap) {
    if (pid === process.pid) continue;
    if (startTime(pid) === st) hits.push(`${pid}: descendant of the bench`);
  }
  for (const d of readdirSync("/proc")) {
    if (!/^\d+$/.test(d) || Number(d) === process.pid || ownedMap.has(Number(d))) continue;
    let cmd;
    try { cmd = readFileSync(`/proc/${d}/cmdline`, "utf8").split("\0").join(" "); } catch { continue; }
    if (cmd.includes(dir)) hits.push(`${d}: ${cmd.slice(0, 160)}`);
  }
  return hits;
}
const listening = (port) => new Promise((res) => {
  const s = net.connect({ port, host: "127.0.0.1" });
  s.once("connect", () => { s.destroy(); res(true); });
  s.once("error", () => res(false));
});

// /tmp and /dev/shm: entries the run adds and leaves. Decision rule: only names Chromium or the app create count
// (org.chromium.*, scoped_dir*, Singleton*, .com.google*, chrome*, electron*, lucid*, parity*, playwright*,
// puppeteer*, bench*, pulse*, v8*). Any other new name belongs to some other process on this shared host and is ignored.
const OURS = /^(\.?org\.chromium\.|scoped_dir|Singleton|\.com\.google|\.?chrome|\.?electron|\.?lucid|parity|playwright|puppeteer|bench|pulse|v8)/i;
const listDirs = () => {
  const s = new Set();
  for (const d of ["/tmp", "/dev/shm"]) { try { for (const e of readdirSync(d)) s.add(`${d}/${e}`); } catch {} }
  return s;
};
const dirsBefore = listDirs();

try {
  if (await listening(PORT) || await listening(CDP)) fail(`port ${PORT} or ${CDP} already in use before the run`);
  const args = [
    path.join(ROOT, "desktop/scripts/bench_parity.mjs"),
    "--driver", "electron", "--label", "smoke", "--app-cmd", appCmd, "--work-dir", path.join(work, "data"),
    "--port", String(PORT), "--cdp-port", String(CDP), "--runs", "1", "--warmups", "0",
    "--idle-seconds", "5", "--frame-seconds", "2", "--width", "1440", "--height", "900", "--out", out,
  ];
  const child = spawn("bun", args, { cwd: ROOT, stdio: "inherit" });
  const exited = new Promise((res) => child.once("exit", (code, signal) => res({ status: code, signal })));
  const timer = setTimeout(() => child.kill("SIGTERM"), 20 * 60 * 1000);
  const poll = setInterval(() => recordDescendants(child.pid), 300);
  const r = await exited;
  clearInterval(poll); clearTimeout(timer);
  check(r.status === 0, `bench_parity.mjs exit ${r.status} (signal ${r.signal})`);
  check(existsSync(out), "result JSON not written");

  if (existsSync(out)) {
    const text = readFileSync(out, "utf8");
    const j = JSON.parse(text);
    const home = homedir();
    check(!text.includes(home), `result JSON contains the absolute home path ${home}`);
    check(j.run?.offline === true, `run.offline is ${j.run?.offline}`);
    const defs = j.run?.definitions;
    for (const k of ["frameSource", "keyToPaint", "firstMeaningfulPaint", "interactive"]) check(typeof defs?.[k] === "string" && defs[k].length > 0, `run.definitions.${k} missing`);
    check(fin(j.run?.refreshHz) && j.run.refreshHz > 0, `run.refreshHz ${j.run?.refreshHz}`);
    check(fin(j.run?.droppedFrameThresholdMs) && j.run.droppedFrameThresholdMs > 0, `run.droppedFrameThresholdMs ${j.run?.droppedFrameThresholdMs}`);
    const ce = j.app?.coldEviction;
    const coldPresent = Object.keys(j.metrics || {}).some((k) => k.startsWith("startup.cold."));
    if (coldPresent) {
      const fr = Array.isArray(ce) ? ce.map((e) => (typeof e === "number" ? e : e?.cachedFraction)) : [ce?.cachedFraction ?? ce?.fraction];
      check(fr.length > 0 && fr.every((x) => fin(x) && x <= 0.05), `app.coldEviction not a verified eviction (<= 0.05): ${JSON.stringify(ce)}`);
    }
    check(j.schema === "lucid-parity-bench/1", `schema is ${j.schema}`);
    check(j.driver === "electron", `driver is ${j.driver}`);
    for (const k of ["hostname", "cpuModel", "cores", "ramBytes", "gpu", "gpuDriver", "kernel", "os", "displayServer", "compositor", "resolution", "refreshHz", "powerProfile"]) {
      const v = j.host?.[k];
      check(v !== undefined && v !== null && v !== "" && !(typeof v === "number" && !Number.isFinite(v)), `host.${k} empty`);
    }
    const w = j.run?.window;
    check(w && w.width === 1440 && w.height === 900 && w.verified === true, `window ${JSON.stringify(w)}`);
    check(j.run?.runs === 1 && j.run?.warmups === 0 && j.run?.belowBaselineMinimum === true, "run counts / belowBaselineMinimum");

    const views = (j.views || []).map((v) => v.id);
    check(views.length >= 6, `only ${views.length} views in catalog`);
    const need = [];
    for (const w2 of ["cold", "warm"]) for (const m of ["window_shown_ms", "first_paint_ms", "interactive_ms", "engine_ready_ms"]) need.push(`startup.${w2}.${m}`);
    for (const m of ["rss_kb", "pss_kb", "cpu_pct", "threads", "processes", "voluntary_ctx_switches_per_s"]) need.push(`idle.${m}`);
    for (const v of views) for (const m of ["open_ms", "frame_median_ms", "frame_p95_ms", "frame_p99_ms", "dropped_frames", "frames", "pss_open_delta_kb", "pss_close_delta_kb", "cpu_pct", "gpu_cpu_pct"]) need.push(`view.${v}.${m}`);
    need.push("input.key_to_paint_ms");
    for (const m of ["frame_median_ms", "frame_p95_ms", "frame_p99_ms", "dropped_frames", "frames"]) need.push(`scroll.${m}`);

    // smoke criterion: every required id must be a real measurement here, so skipped is NOT accepted
    for (const id of need) {
      const m = j.metrics?.[id];
      if (!m) { check(false, `metric missing: ${id}`); continue; }
      const s = m.samples;
      check(Array.isArray(s) && s.length >= 1 && s.every(fin), `${id}: samples not finite/non-empty`);
      check(m.n === s?.length, `${id}: n ${m.n} != samples ${s?.length}`);
      check([m.min, m.median, m.p95, m.max].every(fin) && m.min <= m.median && m.median <= m.p95 && m.p95 <= m.max, `${id}: order min<=median<=p95<=max`);
      check(typeof m.unit === "string" && m.unit, `${id}: unit`);
    }
  }

  // T1: an interrupted bench (SIGINT) exits non-zero and leaves no process of its run alive within 20 s.
  const owned2 = new Map();
  const args2 = [
    path.join(ROOT, "desktop/scripts/bench_parity.mjs"),
    "--driver", "electron", "--label", "smoke-int", "--app-cmd", appCmd, "--work-dir", path.join(work2, "data"),
    "--port", "7957", "--cdp-port", "9357", "--runs", "1", "--warmups", "0", "--phases", "idle",
    "--idle-seconds", "60", "--width", "1440", "--height", "900", "--out", path.join(work2, "result.json"),
  ];
  const child2 = spawn("bun", args2, { cwd: ROOT, stdio: "inherit" });
  const exited2 = new Promise((res) => child2.once("exit", (code, signal) => res({ status: code, signal })));
  const grab = () => { const keep = owned; owned = owned2; try { recordDescendants(child2.pid); } finally { owned = keep; } };
  const poll2 = setInterval(grab, 300);
  const deadline = Date.now() + 120000;
  // The app runs in the bench's own network namespace, so its debugging port cannot be probed from here: the app is
  // "up" when a process carries this run's debugging-port flag (the port is this smoke's own).
  const appUp = () => readdirSync("/proc").some((d) => {
    if (!/^\d+$/.test(d)) return false;
    try { return readFileSync(`/proc/${d}/cmdline`, "utf8").includes("--remote-debugging-port=9357"); } catch { return false; }
  });
  let up = false;
  while (Date.now() < deadline && child2.exitCode === null && !(up = appUp())) await new Promise((r) => setTimeout(r, 500));
  check(up, "interrupt run: app never came up (no process with --remote-debugging-port=9357)");
  await new Promise((r) => setTimeout(r, 1000));
  grab();
  child2.kill("SIGINT");
  const r2 = await Promise.race([exited2, new Promise((res) => setTimeout(() => res(null), 20000))]);
  clearInterval(poll2);
  check(r2 !== null, "interrupt run: bench still running 20 s after SIGINT");
  check(r2 === null || r2.status !== 0, `interrupt run: bench exit ${r2?.status} (signal ${r2?.signal}), expected non-zero`);
  if (r2 === null) child2.kill("SIGKILL");
  const end = Date.now() + 20000;
  let left2 = leftovers(owned2, work2);
  while (left2.length && Date.now() < end) { await new Promise((r) => setTimeout(r, 500)); left2 = leftovers(owned2, work2); }
  check(left2.length === 0, `interrupt run: processes alive after SIGINT: ${left2.join(" | ")}`);
  // Stop only what the bench started; a foreign process that mentions the work dir is reported above, never killed.
  for (const pid of stillOurs([...owned2.keys()], owned2, startTime)) { try { process.kill(pid, "SIGKILL"); } catch {} }
} finally {
  await new Promise((r) => setTimeout(r, 1500));
  const left = leftovers();
  check(left.length === 0, `leftover processes: ${left.join(" | ")}`);
  rmSync(work2, { recursive: true, force: true });
  for (const pid of stillOurs([...owned.keys()], owned, startTime)) { if (pid !== process.pid) { try { process.kill(pid, "SIGKILL"); } catch {} } }
  rmSync(work, { recursive: true, force: true });
  const leaked = [...listDirs()].filter((e) => !dirsBefore.has(e) && OURS.test(path.basename(e)));
  check(leaked.length === 0, `entries left in /tmp or /dev/shm: ${leaked.join(", ")}`);
}

if (failures.length) {
  console.error(`demo-P-PARITY.BENCH1 FAIL (${failures.length}):\n- ${failures.join("\n- ")}`);
  process.exit(1);
}
console.log("demo-P-PARITY.BENCH1 PASS");
