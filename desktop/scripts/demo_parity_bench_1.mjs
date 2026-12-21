// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_parity_bench_1.mjs
//
// P-PARITY.BENCH1: one-iteration smoke of the parity bench against the real app. Launches
// `bun desktop/scripts/bench_parity.mjs` (driver electron, runs 1, warmups 0, idle 5 s, frames 2 s), then asserts on
// the result JSON with its OWN code (not schema.mjs): schema string, every required metric id with a finite sample,
// min <= median <= p95 <= max, host fields, window verified 1440x900, no leftover process or listener.
// App command: PARITY_APP_CMD (default desktop/release/linux-unpacked/lucidagentide-desktop). Ports 7950 / 9350.

import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync } from "node:fs";
import net from "node:net";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "..");
const PORT = 7950;
const CDP = 9350;
const defaultBin = path.join(ROOT, "desktop/release/linux-unpacked/lucidagentide-desktop");
const appCmd = process.env.PARITY_APP_CMD || defaultBin;
const appBin = appCmd.trim().split(/\s+/)[0];

const failures = [];
const check = (ok, msg) => { if (!ok) failures.push(msg); };
const fin = (x) => typeof x === "number" && Number.isFinite(x);

function fail(msg) {
  console.error(`demo-P-PARITY.BENCH1 FAIL: ${msg}`);
  process.exit(1);
}

if (!existsSync(appBin)) fail(`app binary not found: ${appBin} (build desktop/release/linux-unpacked or set PARITY_APP_CMD)`);

const work = mkdtempSync(path.join(tmpdir(), "parity-bench1-"));
const out = path.join(work, "result.json");
const appReal = realpathSync(appBin);

const baseline = new Set();
// cmdline of every live process that mentions the app dir, the work dir or a bench port argument
function leftovers() {
  const hits = [];
  for (const d of readdirSync("/proc")) {
    if (!/^\d+$/.test(d) || Number(d) === process.pid) continue;
    let cmd;
    try { cmd = readFileSync(`/proc/${d}/cmdline`, "utf8").split("\0").join(" "); } catch { continue; }
    if (!cmd) continue;
    if (cmd.includes(appReal) || cmd.includes(work) || cmd.includes(`--remote-debugging-port=${CDP}`)) { if (!baseline.has(d) || cmd.includes(work)) hits.push(`${d}: ${cmd.slice(0, 160)}`); }
  }
  return hits;
}
const listening = (port) => new Promise((res) => {
  const s = net.connect({ port, host: "127.0.0.1" });
  s.once("connect", () => { s.destroy(); res(true); });
  s.once("error", () => res(false));
});

for (const h of leftovers()) baseline.add(h.split(":")[0]);
// pids already running the app binary (another run) are not ours: only new ones count

try {
  if (await listening(PORT) || await listening(CDP)) fail(`port ${PORT} or ${CDP} already in use before the run`);
  const args = [
    path.join(ROOT, "desktop/scripts/bench_parity.mjs"),
    "--driver", "electron", "--label", "smoke", "--app-cmd", appCmd, "--work-dir", path.join(work, "data"),
    "--port", String(PORT), "--cdp-port", String(CDP), "--runs", "1", "--warmups", "0",
    "--idle-seconds", "5", "--frame-seconds", "2", "--width", "1440", "--height", "900", "--out", out,
  ];
  const r = spawnSync("bun", args, { cwd: ROOT, stdio: "inherit", timeout: 20 * 60 * 1000 });
  check(r.status === 0, `bench_parity.mjs exit ${r.status} (signal ${r.signal})`);
  check(existsSync(out), "result JSON not written");

  if (existsSync(out)) {
    const j = JSON.parse(readFileSync(out, "utf8"));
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
    for (const v of views) for (const m of ["open_ms", "frame_median_ms", "frame_p95_ms", "frame_p99_ms", "dropped_frames", "pss_open_delta_kb", "pss_close_delta_kb", "cpu_pct", "gpu_cpu_pct"]) need.push(`view.${v}.${m}`);
    need.push("input.key_to_paint_ms");
    for (const m of ["frame_median_ms", "frame_p95_ms", "frame_p99_ms", "dropped_frames"]) need.push(`scroll.${m}`);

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
} finally {
  await new Promise((r) => setTimeout(r, 1500));
  const left = leftovers();
  check(left.length === 0, `leftover processes: ${left.join(" | ")}`);
  check(!(await listening(PORT)), `listener left on ${PORT}`);
  check(!(await listening(CDP)), `listener left on ${CDP}`);
  for (const h of leftovers()) { try { process.kill(Number(h.split(":")[0]), "SIGKILL"); } catch {} }
  rmSync(work, { recursive: true, force: true });
}

if (failures.length) {
  console.error(`demo-P-PARITY.BENCH1 FAIL (${failures.length}):\n- ${failures.join("\n- ")}`);
  process.exit(1);
}
console.log("demo-P-PARITY.BENCH1 PASS");
