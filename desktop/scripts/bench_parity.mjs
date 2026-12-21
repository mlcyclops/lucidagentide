// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/bench_parity.mjs: the parity performance bench. One command measures the Electron release
// build now and the Rust binary later (see bench_parity/DRIVER.md for the driver interface).
//
//   bun desktop/scripts/bench_parity.mjs --app-cmd "desktop/release/linux-unpacked/lucid" --install-dir desktop/release/linux-unpacked
//
// Options: see the table in the spec; every flag is read below in parseArgs. --driver none measures only what
// needs no in-app driver (window_shown, engine_ready, idle, sizes). Extra flags: --settle-seconds (idle settle,
// default 15), --engine-timeout <s> (default 15; a timeout is recorded as skipped, never a hang), --keep.

import { spawn, spawnSync } from "node:child_process";
import { closeSync, existsSync, mkdirSync, mkdtempSync, openSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { cachedFraction, evictDir } from "./bench_parity/cold.mjs";
import { listTree, snapshot, TreeSampler } from "./bench_parity/proc.mjs";
import { SCHEMA, REQUIRED_METRICS, validateResult } from "./bench_parity/schema.mjs";
import { installedBytes, listFiles, packageSizes } from "./bench_parity/size.mjs";
import { hostSpecs, loadAvg } from "./bench_parity/specs.mjs";
import { summarize } from "./bench_parity/stats.mjs";
import { floatAndResize, hyprAvailable, waitFirstWindow } from "./bench_parity/window.mjs";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const log = (...a) => console.error("[bench_parity]", ...a);

// ---------- args ----------
function splitCmd(s) {
  const out = [];
  let cur = "", q = null, has = false;
  for (const ch of s) {
    if (q) ch === q ? (q = null) : (cur += ch);
    else if (ch === '"' || ch === "'") (q = ch), (has = true);
    else if (/\s/.test(ch)) { if (cur || has) out.push(cur); cur = ""; has = false; }
    else cur += ch;
  }
  if (cur || has) out.push(cur);
  return out;
}

export function parseArgs(argv) {
  const o = { driver: "electron", label: "electron", packages: [], meta: {}, runs: 10, warmups: 2, idleSeconds: 60, frameSeconds: 10, settleSeconds: 15, engineTimeout: 15, width: 1440, height: 900, port: 7960, cdpPort: 9360, keep: false };
  const num = new Set(["runs", "warmups", "idleSeconds", "frameSeconds", "settleSeconds", "engineTimeout", "width", "height", "port", "cdpPort"]);
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (!a.startsWith("--")) throw new Error("unexpected argument " + a);
    const k = a.slice(2).replace(/-(\w)/g, (_, c) => c.toUpperCase());
    if (k === "keep") { o.keep = true; continue; }
    const v = argv[++i];
    if (v === undefined) throw new Error("missing value for " + a);
    if (k === "package") o.packages.push(v);
    else if (k === "meta") { const j = v.indexOf("="); if (j < 1) throw new Error("--meta wants key=value"); o.meta[v.slice(0, j)] = v.slice(j + 1); }
    else if (k === "appCmd") o.appCmd = splitCmd(v);
    else if (k === "phases") o.phases = v.split(",").filter(Boolean);
    else if (k === "views") o.views = v.split(",").filter(Boolean);
    else if (num.has(k)) { o[k] = Number(v); if (!Number.isFinite(o[k])) throw new Error(a + " wants a number"); }
    else if (["driver", "label", "installDir", "workDir", "out"].includes(k)) o[k] = v;
    else throw new Error("unknown option " + a);
  }
  if (!o.appCmd?.length) throw new Error("--app-cmd is required");
  return o;
}

// ---------- child tracking and cleanup ----------
const live = new Set(); // app objects
function killApp(app) {
  const pids = new Set([...listTree(app.pid), ...(app.seen ?? [])]);
  for (const sig of ["SIGTERM", "SIGKILL"]) {
    try { process.kill(-app.pid, sig); } catch {}
    for (const p of pids) try { process.kill(p, sig); } catch {}
    if (sig === "SIGTERM") spawnSync("sleep", ["0.3"]);
  }
}
function killAll() { for (const a of live) killApp(a); live.clear(); }
let cleanupDirs = [];
function exitCleanup() {
  killAll();
  for (const d of cleanupDirs) try { rmSync(d, { recursive: true, force: true }); } catch {}
}
process.on("exit", exitCleanup);
for (const s of ["SIGINT", "SIGTERM", "SIGHUP"]) process.on(s, () => { exitCleanup(); process.exit(130); });

// ---------- transcript seed ----------
function seedMessages(n = 400) {
  let s = 12345;
  const rnd = () => ((s = (s * 1103515245 + 12345) & 0x7fffffff) / 0x7fffffff);
  const words = "agent lane scan trust memory tool result diff patch build test fleet graph view session prompt token cache hook gate".split(" ");
  const para = () => Array.from({ length: 30 + Math.floor(rnd() * 40) }, () => words[Math.floor(rnd() * words.length)]).join(" ") + ".";
  return Array.from({ length: n }, (_, i) => ({ role: i % 2 ? "assistant" : "user", text: Array.from({ length: 1 + (i % 3) }, para).join("\n\n") }));
}

// ---------- result store ----------
function makeStore() {
  const metrics = {}, skipped = [], raw = { frames: {}, keyToPaint: [] };
  const entry = (id, unit, needsDriver) => (metrics[id] ??= { unit, needsDriver, samples: [], warmupSamples: [] });
  return {
    metrics, skipped, raw,
    add(id, unit, value, { warm = false, needsDriver = false } = {}) {
      if (!Number.isFinite(value)) throw new Error("metric " + id + " got a non-finite value " + value);
      entry(id, unit, needsDriver)[warm ? "warmupSamples" : "samples"].push(value);
    },
    skip(id, reason) { if (!skipped.some((s) => s.id === id)) skipped.push({ id, reason }); },
    finish() {
      for (const [id, m] of Object.entries(metrics)) {
        if (!m.samples.length) { delete metrics[id]; continue; }
        Object.assign(m, summarize(m.samples));
      }
    },
  };
}

// ---------- launch ----------
async function launch(ctx, { cold, tag }) {
  const { o, driver, workDir, store } = ctx;
  const dataDir = join(workDir, "data");
  if (cold) {
    rmSync(dataDir, { recursive: true, force: true });
    mkdirSync(dataDir, { recursive: true });
  }
  let evict = null;
  if (cold && o.installDir) evict = evictDir(o.installDir);
  const spec = driver.launchSpec({ appCmd: o.appCmd, workDir: dataDir, port: o.port, cdpPort: o.cdpPort, width: o.width, height: o.height, cold });
  const env = {
    ...Object.fromEntries(Object.entries(process.env).filter(([k]) => !k.startsWith("LUCID_"))),
    HOME: dataDir,
    XDG_CONFIG_HOME: join(dataDir, "config"),
    XDG_DATA_HOME: join(dataDir, "share"),
    XDG_CACHE_HOME: join(dataDir, "cache"),
    XDG_STATE_HOME: join(dataDir, "state"),
    ...spec.env,
  };
  for (const k of ["config", "share", "cache", "state"]) mkdirSync(join(dataDir, k), { recursive: true });
  const logFd = openSync(join(workDir, tag + ".log"), "w");
  const spawnEpochMs = Date.now();
  const child = spawn(spec.cmd, spec.args, { env, cwd: dataDir, detached: true, stdio: ["ignore", logFd, logFd] });
  closeSync(logFd);
  const app = { pid: child.pid, child, exited: false, seen: new Set([child.pid]), spawnEpochMs, evict, tag };
  child.on("exit", () => (app.exited = true));
  child.on("error", (e) => { app.exited = true; app.error = e; });
  live.add(app);
  return app;
}

const treePids = (app) => {
  const p = listTree(app.pid);
  for (const x of p) app.seen.add(x);
  return p;
};

async function stopApp(app, session) {
  if (session) try { await Promise.race([session.quit(), sleep(10000)]); } catch {}
  const until = Date.now() + 10000;
  while (!app.exited && Date.now() < until) await sleep(100);
  killApp(app); // kills the leftovers of the tree and the process group, whatever the clean exit left
  live.delete(app);
}

/**
 * One launch: measures the driver-free startup metrics and returns { app, session, times }.
 * engineState is shared across launches so one timeout turns the metric into a recorded skip.
 */
async function startApp(ctx, { cold, tag, wantDriver }) {
  const { o, driver, store } = ctx;
  const app = await launch(ctx, { cold, tag });
  const t = {};
  const fail = async (e) => { await stopApp(app); throw e; };
  const winP = ctx.hypr
    ? waitFirstWindow(() => treePids(app), 30000).then(async (w) => {
        t.windowShown = w.epochMs - app.spawnEpochMs;
        ctx.window = await floatAndResize(w.window.address, o.width, o.height);
      })
    : Promise.resolve();
  const engP = ctx.engine.dead
    ? Promise.resolve()
    : pollEngine(o.port, o.engineTimeout * 1000, app).then((ms) => {
        if (ms === null) {
          ctx.engine.dead = true;
          store.skip("startup.cold.engine_ready_ms", "no HTTP 200 from 127.0.0.1:" + o.port + " within " + o.engineTimeout + " s (no engine behind this app, or a wrong --port)");
          store.skip("startup.warm.engine_ready_ms", "no HTTP 200 from 127.0.0.1:" + o.port + " within " + o.engineTimeout + " s (no engine behind this app, or a wrong --port)");
          store.skip("startup.cold.engine_ready_ms", "see above");
        } else t.engineReady = ms - app.spawnEpochMs;
      });
  let session = null;
  const drvP = wantDriver && ctx.caps.paint
    ? driver.attach({ pid: app.pid, port: o.port, cdpPort: o.cdpPort, workDir: join(ctx.workDir, "data"), spawnEpochMs: app.spawnEpochMs }).then(async (s) => {
        session = s;
        t.firstPaint = (await s.firstMeaningfulPaint()) - app.spawnEpochMs;
        t.interactive = (await s.interactive()) - app.spawnEpochMs;
      })
    : wantDriver && (ctx.caps.views || ctx.caps.input || ctx.caps.scroll)
      ? driver.attach({ pid: app.pid, port: o.port, cdpPort: o.cdpPort, workDir: join(ctx.workDir, "data"), spawnEpochMs: app.spawnEpochMs }).then((s) => (session = s))
      : Promise.resolve();
  const r = await Promise.allSettled([winP, engP, drvP]);
  const bad = r.find((x) => x.status === "rejected");
  if (bad) {
    const e = bad.reason;
    // a signal the platform cannot give is a skip, a failure to meet the exact window is fatal
    return fail(new Error(tag + ": " + (e?.message ?? e)));
  }
  if (app.exited) return fail(new Error(tag + ": the app exited early" + (app.error ? ": " + app.error.message : "")));
  return { app, session, t };
}

async function pollEngine(port, timeoutMs, app) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline && !app.exited) {
    try {
      const res = await fetch("http://127.0.0.1:" + port + "/", { signal: AbortSignal.timeout(500) });
      await res.arrayBuffer();
      if (res.status === 200) return Date.now();
    } catch {}
    await sleep(10);
  }
  return null;
}

function recordStartup(ctx, kind, t, warm) {
  const { store, caps } = ctx;
  const p = "startup." + kind + ".";
  if (ctx.hypr) store.add(p + "window_shown_ms", "ms", t.windowShown, { warm });
  if (t.engineReady !== undefined) store.add(p + "engine_ready_ms", "ms", t.engineReady, { warm });
  if (caps.paint) {
    store.add(p + "first_paint_ms", "ms", t.firstPaint, { warm, needsDriver: true });
    store.add(p + "interactive_ms", "ms", t.interactive, { warm, needsDriver: true });
  }
}

async function sampleWindow(app, seconds) {
  const s = new TreeSampler(app.pid);
  const end = Date.now() + seconds * 1000;
  while (Date.now() < end) {
    s.tick();
    await sleep(Math.min(1000, Math.max(0, end - Date.now())));
  }
  s.tick();
  return s.result();
}

const dropped = (iv, thresholdMs) => iv.filter((x) => x > thresholdMs).length;

// ---------- phases ----------
async function phaseStartup(ctx) {
  const { o } = ctx;
  for (let i = 0; i < o.warmups + o.runs; i++) {
    const warm = i < o.warmups;
    for (const kind of ["cold", "warm"]) {
      log("startup", kind, "launch", i + 1, "of", o.warmups + o.runs);
      const { app, session, t } = await startApp(ctx, { cold: kind === "cold", tag: "startup-" + kind + "-" + i, wantDriver: ctx.caps.paint });
      if (kind === "cold" && app.evict) ctx.coldEvict.push({ ...app.evict, run: i, warmup: warm });
      recordStartup(ctx, kind, t, warm);
      await stopApp(app, session);
    }
  }
}

async function phaseIdle(ctx) {
  const { o, store } = ctx;
  for (let i = 0; i < o.runs; i++) {
    log("idle run", i + 1);
    const { app, session } = await startApp(ctx, { cold: false, tag: "idle-" + i, wantDriver: true });
    await sleep(o.settleSeconds * 1000);
    const w = await sampleWindow(app, o.idleSeconds);
    const snap = snapshot(app.pid);
    store.add("idle.rss_kb", "kB", snap.rssKb);
    store.add("idle.pss_kb", "kB", snap.pssKb);
    store.add("idle.cpu_pct", "percent", w.cpuPct);
    store.add("idle.threads", "count", snap.threads);
    store.add("idle.processes", "count", snap.processes);
    store.add("idle.voluntary_ctx_switches_per_s", "per_s", w.voluntaryCtxPerS);
    await stopApp(app, session);
  }
}

async function phaseViews(ctx) {
  const { o, store, driver } = ctx;
  const thr = ctx.dropThresholdMs;
  for (let i = 0; i < o.runs; i++) {
    log("views run", i + 1);
    const { app, session } = await startApp(ctx, { cold: false, tag: "views-" + i, wantDriver: true });
    try {
      if (i === 0) ctx.views = session.listViews().filter((v) => !o.views || o.views.includes(v.id));
      for (const v of ctx.views) {
        const id = "view." + v.id + ".";
        const before = snapshot(app.pid).pssKb;
        const { openMs } = await session.openView(v.id);
        await sleep(2000);
        const afterOpen = snapshot(app.pid).pssKb;
        const sampler = new TreeSampler(app.pid);
        const tick = setInterval(() => sampler.tick(), 1000);
        let iv;
        try { iv = await session.sampleFrames(o.frameSeconds); } finally { clearInterval(tick); }
        sampler.tick();
        const res = sampler.result();
        await session.closeView(v.id);
        await sleep(5000);
        const afterClose = snapshot(app.pid).pssKb;
        const sm = summarize(iv);
        const d = { needsDriver: true };
        store.add(id + "open_ms", "ms", openMs, d);
        store.add(id + "frame_median_ms", "ms", sm.median, d);
        store.add(id + "frame_p95_ms", "ms", sm.p95, d);
        store.add(id + "frame_p99_ms", "ms", sm.p99, d);
        store.add(id + "dropped_frames", "count", dropped(iv, thr), d);
        store.add(id + "pss_open_delta_kb", "kB", afterOpen - before, d);
        store.add(id + "pss_close_delta_kb", "kB", afterClose - before, d);
        store.add(id + "cpu_pct", "percent", res.cpuPct, d);
        if (res.gpuCpuPct === null) store.skip(id + "gpu_cpu_pct", "no process with --type=gpu-process in the tree of " + o.label);
        else store.add(id + "gpu_cpu_pct", "percent", res.gpuCpuPct, d);
        (store.raw.frames[v.id] ??= []).push(iv);
      }
    } finally {
      await stopApp(app, session);
    }
  }
}

async function phaseInteraction(ctx, { input, scroll }) {
  const { o, store } = ctx;
  const thr = ctx.dropThresholdMs;
  for (let i = 0; i < o.runs; i++) {
    log("input/scroll run", i + 1);
    const { app, session } = await startApp(ctx, { cold: false, tag: "inter-" + i, wantDriver: true });
    try {
      if (input) {
        const k = await session.keyToPaint(30);
        store.add("input.key_to_paint_ms", "ms", summarize(k).median, { needsDriver: true });
        store.raw.keyToPaint.push(k);
      }
      if (scroll) {
        await session.seedTranscript(seedMessages());
        const iv = await session.scrollFrames(o.frameSeconds);
        const sm = summarize(iv);
        const d = { needsDriver: true };
        store.add("scroll.frame_median_ms", "ms", sm.median, d);
        store.add("scroll.frame_p95_ms", "ms", sm.p95, d);
        store.add("scroll.frame_p99_ms", "ms", sm.p99, d);
        store.add("scroll.dropped_frames", "count", dropped(iv, thr), d);
        (store.raw.frames.scroll ??= []).push(iv);
      }
    } finally {
      await stopApp(app, session);
    }
  }
}

// ---------- main ----------
export async function main(argv) {
  const o = parseArgs(argv);
  const startedAt = new Date().toISOString();
  const mod = await import("./bench_parity/driver_" + o.driver + ".mjs");
  const driver = mod.createDriver({ ...o });
  const caps = driver.capabilities;

  const workDir = o.workDir ? resolve(o.workDir) : mkdtempSync(join(tmpdir(), "parity-bench-"));
  mkdirSync(workDir, { recursive: true });
  if (!o.workDir && !o.keep) cleanupDirs.push(workDir);

  const host = hostSpecs();
  const hypr = hyprAvailable();
  const store = makeStore();
  const ctx = { o, driver, caps, workDir, store, hypr, engine: { dead: false }, window: null, views: [], coldEvict: [], dropThresholdMs: host.refreshHz ? 1500 / host.refreshHz : 25 };
  if (!hypr) {
    store.skip("startup.cold.window_shown_ms", "compositor is not Hyprland (no event socket)");
    store.skip("startup.warm.window_shown_ms", "compositor is not Hyprland (no event socket)");
    store.skip("run.window", "compositor is not Hyprland: the window size cannot be set or verified");
  }

  const wanted = new Set(o.phases ?? ["startup", "idle", "views", "input", "scroll", "size"]);
  const supports = { startup: true, idle: true, size: true, views: caps.views, input: caps.input, scroll: caps.scroll };
  for (const p of ["startup", "idle", "views", "input", "scroll", "size"]) {
    if (!wanted.has(p)) { if (!o.phases) store.skip(p, "not requested"); continue; }
    if (!supports[p]) store.skip(p, "driver " + driver.name + " does not support the " + p + " phase");
  }
  const run = (p) => wanted.has(p) && supports[p];
  if (!caps.paint && run("startup")) {
    for (const k of ["cold", "warm"]) for (const m of ["first_paint_ms", "interactive_ms"]) store.skip("startup." + k + "." + m, "driver " + driver.name + " has no paint or interactive signal");
  }
  if (!caps.paint && run("idle")) log("idle: no interactive signal, the settle starts when the window is mapped");

  const loadAvgStart = loadAvg();
  const app = { cmd: o.appCmd, installDir: o.installDir ? resolve(o.installDir) : undefined, meta: { ...o.meta } };
  if (run("size")) {
    if (o.installDir) app.installedBytes = installedBytes(o.installDir);
    else store.skip("size.installed", "no --install-dir");
    app.packages = o.packages.length ? packageSizes(o.packages) : [];
    if (!o.packages.length) store.skip("size.package", "no --package");
  }

  if (run("startup")) await phaseStartup(ctx);
  if (run("idle")) await phaseIdle(ctx);
  if (run("views")) await phaseViews(ctx);
  if (run("input") || run("scroll")) await phaseInteraction(ctx, { input: run("input"), scroll: run("scroll") });

  store.finish();
  // engine_ready skipped: drop the stale entries when samples exist
  if (store.metrics["startup.cold.engine_ready_ms"]) store.skipped = store.skipped.filter((s) => !s.id.endsWith("engine_ready_ms"));
  const cachedAfter = ctx.coldEvict.map((e) => e.cachedFractionAfter).filter((x) => x !== null);
  if (ctx.coldEvict.length) app.coldEviction = ctx.coldEvict;
  void cachedFraction; void listFiles;

  const result = {
    schema: SCHEMA,
    label: o.label,
    driver: driver.name,
    app,
    host,
    run: {
      startedAt, finishedAt: new Date().toISOString(),
      runs: o.runs, warmups: o.warmups, idleSeconds: o.idleSeconds, frameSeconds: o.frameSeconds,
      window: ctx.window ?? { width: o.width, height: o.height, verified: false, xwayland: false },
      loadAvgStart, loadAvgEnd: loadAvg(),
      belowBaselineMinimum: o.runs < 10 || o.warmups < 2,
      argv: process.argv.slice(2),
    },
    views: ctx.views,
    metrics: store.metrics,
    raw: store.raw,
    skipped: store.skipped,
  };
  if (cachedAfter.length) result.run.coldCachedFractionMax = Math.max(...cachedAfter);

  const required = new Set(REQUIRED_METRICS(driver.name, ctx.views.map((v) => v.id)));
  void required;
  const problems = validateResult(result, driver.name);
  const out = resolve(o.out ?? defaultOut(o, host));
  mkdirSync(dirname(out), { recursive: true });
  writeFileSync(out, JSON.stringify(result, null, 2) + "\n");
  if (problems.length) {
    console.error("result written to " + out + " but invalid:\n- " + problems.join("\n- "));
    return 1;
  }
  console.log("wrote " + out);
  return 0;
}

function defaultOut(o, host) {
  const sha = spawnSync("git", ["rev-parse", "--short", "HEAD"], { cwd: ROOT, encoding: "utf8" }).stdout.trim() || "nogit";
  return join(ROOT, "bench-results", "parity", o.label + "-" + sha + "-" + host.hostname + ".json");
}

if (import.meta.main) {
  main(process.argv.slice(2)).then(
    (c) => process.exit(c),
    (e) => { console.error("bench_parity failed: " + (e?.stack ?? e)); process.exit(1); },
  );
}
