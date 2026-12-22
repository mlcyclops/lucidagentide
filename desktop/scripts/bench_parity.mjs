// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/bench_parity.mjs: the parity performance bench. One command measures the Electron release
// build now and the Rust binary later (see bench_parity/DRIVER.md for the driver interface).
//
//   bun desktop/scripts/bench_parity.mjs --app-cmd "desktop/release/linux-unpacked/lucidagentide-desktop" --install-dir desktop/release/linux-unpacked
//
// Options: see parseArgs. --driver none measures only what needs no in-app driver (window_shown, engine_ready,
// idle, sizes). Extra flags: --settle-seconds (idle settle, default 15), --engine-timeout <s> (default 15; a
// timeout is recorded as skipped, never a hang), --driver-opt key=value (repeatable, goes to createDriver),
// --allow-network (default: the run is re-executed under `bwrap --unshare-net`, loopback only), --keep.

import { spawn, spawnSync } from "node:child_process";
import { closeSync, cpSync, existsSync, readFileSync, mkdirSync, mkdtempSync, openSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import net from "node:net";
import { homedir, tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { evictDir } from "./bench_parity/cold.mjs";
import { groupMembers, killIfSame, listTree, sampleProblem, snapshot, startTimeOf, TreeSampler } from "./bench_parity/proc.mjs";
import { frameSkips, SCHEMA, validateResult } from "./bench_parity/schema.mjs";
import { installedBytes, packageSizes } from "./bench_parity/size.mjs";
import { hostSpecs, loadAvg } from "./bench_parity/specs.mjs";
import { droppedFrames, summarize } from "./bench_parity/stats.mjs";
import { floatAndResize, hyprAvailable, watchWindows } from "./bench_parity/window.mjs";
import { prepareWorkDir } from "./bench_parity/workdir.mjs";

const SELF = fileURLToPath(import.meta.url);
const ROOT = resolve(dirname(SELF), "../..");
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const log = (...a) => console.error("[bench_parity]", ...a);
const PHASES = ["startup", "idle", "views", "input", "scroll", "size"];
const COLD_MAX_CACHED = 0.05;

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
  const o = { driver: "electron", label: "electron", packages: [], meta: {}, driverOpt: {}, runs: 10, warmups: 2, idleSeconds: 60, frameSeconds: 10, settleSeconds: 15, engineTimeout: 15, width: 1440, height: 900, port: 7960, cdpPort: 9360, keep: false, allowNetwork: false };
  const num = new Set(["runs", "warmups", "idleSeconds", "frameSeconds", "settleSeconds", "engineTimeout", "width", "height", "port", "cdpPort"]);
  const kv = (v, flag) => { const j = v.indexOf("="); if (j < 1) throw new Error(flag + " wants key=value"); return [v.slice(0, j), v.slice(j + 1)]; };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (!a.startsWith("--")) throw new Error("unexpected argument " + a);
    const k = a.slice(2).replace(/-(\w)/g, (_, c) => c.toUpperCase());
    if (k === "keep") { o.keep = true; continue; }
    if (k === "allowNetwork") { o.allowNetwork = true; continue; }
    const v = argv[++i];
    if (v === undefined) throw new Error("missing value for " + a);
    if (k === "package") o.packages.push(v);
    else if (k === "meta") { const [a1, b1] = kv(v, a); o.meta[a1] = b1; }
    else if (k === "driverOpt") { const [a1, b1] = kv(v, a); o.driverOpt[a1] = b1; }
    else if (k === "appCmd") o.appCmd = splitCmd(v);
    else if (k === "phases") o.phases = v.split(",").filter(Boolean);
    else if (k === "views") o.views = v.split(",").filter(Boolean);
    else if (num.has(k)) { o[k] = Number(v); if (!Number.isFinite(o[k])) throw new Error(a + " wants a number"); }
    else if (["driver", "label", "installDir", "workDir", "out"].includes(k)) o[k] = v;
    else throw new Error("unknown option " + a);
  }
  if (!o.appCmd?.length) throw new Error("--app-cmd is required");
  // spawn runs in the data dir, so a relative binary must be made absolute here
  if (o.appCmd[0].includes("/")) o.appCmd[0] = resolve(o.appCmd[0]);
  // no --install-dir: the install dir of a binary given by path is the dir that holds it (recorded under app.meta)
  if (!o.installDir && o.appCmd[0].includes("/")) {
    const d = dirname(o.appCmd[0]);
    // a dir that also holds other things (a system bin dir, a Cargo target dir) is not the install: eviction and size would be wrong
    if (["/usr/bin", "/usr/local/bin", "/bin"].includes(d) || existsSync(join(d, "deps")) || existsSync(join(d, ".fingerprint"))) o.installDirRefused = d;
    else { o.installDir = d; o.meta.installDirDerived = "true"; log("install dir derived from the binary: " + d + " (pass --install-dir to override)"); }
  }
  for (const p of o.phases ?? []) if (!PHASES.includes(p)) throw new Error("unknown phase " + p + " (known: " + PHASES.join(", ") + ")");
  return o;
}

// ---------- offline: re-run ourselves in a network namespace with loopback only ----------
function reexecOffline(argv) {
  const child = spawn("bwrap", ["--unshare-net", "--die-with-parent", "--dev-bind", "/", "/", process.execPath, SELF, ...argv], { stdio: "inherit", detached: true }); // own process group: a group signal (Ctrl-C) reaches only this launcher, which forwards it; bwrap would otherwise die first and SIGKILL the inner process through --die-with-parent
  // Forward only; the inner process does the cleanup and this launcher exits after it, never before.
  // bwrap (--die-with-parent) would SIGKILL the inner process the moment it dies from the signal itself, so the signal goes to the inner bench process directly.
  const forward = (s) => { if (spawnSync("pkill", ["-" + s.slice(3), "-P", String(child.pid)]).status !== 0) child.kill(s); };
  for (const s of ["SIGINT", "SIGTERM", "SIGHUP"]) process.on(s, () => forward(s));
  child.on("error", (e) => { console.error("cannot start bwrap for the offline run (pass --allow-network to skip): " + e.message); process.exit(1); });
  child.on("exit", (code, sig) => process.exit(code ?? (sig ? 130 : 1)));
}

/** Fact, not a flag: the network namespace holds only loopback. */
export function onlyLoopback() {
  try { const n = readFileSync("/proc/self/net/dev", "utf8").split("\n").slice(2).map((l) => l.split(":")[0].trim()).filter(Boolean); return n.length > 0 && n.every((x) => x === "lo"); } catch { return false; } // /proc/self/net follows the process namespace; /sys/class/net shows the namespace sysfs was mounted in
}

// ---------- child tracking and cleanup ----------
const live = new Set(); // app objects
function noteTree(app) {
  for (const p of listTree(app.pid)) if (!app.seen.has(p)) { const st = startTimeOf(p); if (st) app.seen.set(p, st); }
}
// Signals go only to pids whose start time is the one recorded when first seen (a reused pid is never hit).
function killApp(app) {
  noteTree(app);
  for (const sig of ["SIGTERM", "SIGKILL"]) {
    if (groupMembers(app.pid).length) { try { process.kill(-app.pid, sig); } catch {} } // the group, while any member exists (a pgid is never reused while in use)
    for (const [p, st] of app.seen) killIfSame(p, st, sig);
    if (sig === "SIGTERM") spawnSync("sleep", ["0.3"]);
  }
  for (let i = 0; i < 20 && groupMembers(app.pid).length; i++) { try { process.kill(-app.pid, "SIGKILL"); } catch {} spawnSync("sleep", ["0.1"]); }
}
function exitCleanup() {
  for (const a of live) killApp(a);
  live.clear();
  for (const d of cleanupDirs) try { rmSync(d, { recursive: true, force: true }); } catch {}
}
const cleanupDirs = [];
process.on("exit", exitCleanup);
function installSignalCleanup() {
  for (const s of ["SIGINT", "SIGTERM", "SIGHUP"]) process.on(s, () => { exitCleanup(); process.exit(130); });
}

// ---------- result store ----------
function makeStore() {
  const metrics = {}, raw = { frames: {}, keyToPaint: [] };
  let skipped = [];
  const entry = (id, unit, needsDriver) => (metrics[id] ??= { unit, needsDriver, samples: [], warmupSamples: [] });
  return {
    metrics, raw,
    get skipped() { return skipped; },
    set skipped(v) { skipped = v; },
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

// ---------- environment, ports, data dirs ----------
const ENV_ALLOW = /^(PATH|DISPLAY|WAYLAND_DISPLAY|XDG_RUNTIME_DIR|XDG_SESSION_TYPE|XDG_CURRENT_DESKTOP|HYPRLAND_INSTANCE_SIGNATURE|LANG|LC_.*|TERM)$/;
function appEnv(dataDir, tmpDir, extra) {
  const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => ENV_ALLOW.test(k)));
  return {
    ...env,
    HOME: dataDir,
    XDG_CONFIG_HOME: join(dataDir, "config"),
    XDG_DATA_HOME: join(dataDir, "share"),
    XDG_CACHE_HOME: join(dataDir, "cache"),
    XDG_STATE_HOME: join(dataDir, "state"),
    TMPDIR: tmpDir,
    DBUS_SESSION_BUS_ADDRESS: "unix:path=/nonexistent", // libdbus would otherwise default to $XDG_RUNTIME_DIR/bus
    ...extra,
  };
}

const listening = (port) => new Promise((res) => {
  const s = net.connect({ port, host: "127.0.0.1" });
  s.once("connect", () => { s.destroy(); res(true); });
  s.once("error", () => res(false));
});

function dropSingletons(dir) {
  for (const e of readdirSync(dir, { withFileTypes: true })) {
    const p = join(dir, e.name);
    if (/^Singleton(Lock|Socket|Cookie)$/.test(e.name)) rmSync(p, { force: true });
    else if (e.isDirectory()) dropSingletons(p);
  }
}

/** The data dir becomes a copy of the primed template (first-run state already behind it). */
function restoreTemplate(ctx) {
  rmSync(ctx.dataDir, { recursive: true, force: true });
  cpSync(ctx.templateDir, ctx.dataDir, { recursive: true, verbatimSymlinks: true });
}

// ---------- launch ----------
async function launch(ctx, { tag, cold }) {
  const { o, driver, dataDir } = ctx;
  mkdirSync(dataDir, { recursive: true });
  for (const k of ["config", "share", "cache", "state"]) mkdirSync(join(dataDir, k), { recursive: true });
  mkdirSync(ctx.tmpDir, { recursive: true });
  let evict = null;
  if (cold && o.installDir) evict = evictDir(o.installDir);
  const spec = driver.launchSpec({ appCmd: o.appCmd, workDir: dataDir, port: o.port, cdpPort: o.cdpPort, width: o.width, height: o.height, cold });
  const logPath = join(ctx.workDir, tag + ".log");
  const logFd = openSync(logPath, "w");
  const watcher = ctx.hypr ? await watchWindows() : null; // before the spawn, so the open event cannot be missed
  const spawnEpochMs = Date.now();
  const child = spawn(spec.cmd, spec.args, { env: appEnv(dataDir, ctx.tmpDir, spec.env), cwd: dataDir, detached: true, stdio: ["ignore", logFd, logFd] });
  closeSync(logFd);
  const app = { pid: child.pid, child, exited: false, seen: new Map(), spawnEpochMs, evict, tag, logPath, watcher };
  const st = startTimeOf(child.pid);
  if (st) app.seen.set(child.pid, st);
  child.on("exit", () => (app.exited = true));
  child.on("error", (e) => { app.exited = true; app.error = e; });
  live.add(app);
  return app;
}

const treePids = (app) => { noteTree(app); return listTree(app.pid); };

async function stopApp(app, session) {
  noteTree(app);
  app.watcher?.close();
  if (session) try { await Promise.race([session.quit(), sleep(10000)]); } catch {}
  const until = Date.now() + 10000;
  while (!app.exited && Date.now() < until) await sleep(100);
  killApp(app); // leftovers of the tree and the group, whatever the clean exit left
  live.delete(app);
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

/**
 * One launch, retried at most twice when the driver reports it attached after the main view was shown (a CDP connect that
 * stalled for seconds on a loaded host): that launch has no first-frame stamp, so it is discarded and logged, never used.
 */
async function startApp(ctx, args) {
  for (let attempt = 1; ; attempt++) {
    try { return await startAppOnce(ctx, args); } catch (e) {
      if (!e.lateAttach || attempt >= 3) throw e;
      log(args.tag + ": driver attached too late for a first-frame stamp, relaunching (attempt " + (attempt + 1) + " of 3)");
    }
  }
}

/** One launch: the driver-free startup times, then (with wantDriver) the driver's session. Returns { app, session, t }. */
async function startAppOnce(ctx, { cold, tag, wantDriver }) {
  const { o, driver, caps } = ctx;
  const app = await launch(ctx, { cold, tag });
  const t = {};
  const fail = async (e) => { await stopApp(app); throw e; };
  const attachArgs = { pid: app.pid, port: o.port, cdpPort: o.cdpPort, workDir: ctx.dataDir, spawnEpochMs: app.spawnEpochMs, logPath: app.logPath };
  const winP = ctx.hypr
    ? app.watcher.wait(() => treePids(app), 30000).then(async (w) => {
        t.windowShown = w.epochMs - app.spawnEpochMs;
        // the resize happens while the app paints; it is the same for every app measured (stated in the report)
        const win = await floatAndResize(w.window.address, o.width, o.height);
        ctx.window = win;
      })
    : Promise.resolve();
  const engP = ctx.engine.dead
    ? Promise.resolve()
    : pollEngine(o.port, o.engineTimeout * 1000, app).then((ms) => {
        if (ms === null) { ctx.engine.dead = true; ctx.engine.timeouts++; }
        else t.engineReady = ms - app.spawnEpochMs;
      });
  let session = null;
  const needsSession = wantDriver && (caps.paint || caps.views || caps.input || caps.scroll);
  const drvP = needsSession
    ? driver.attach(attachArgs).then(async (s) => {
        session = s;
        if (caps.paint) {
          // The first-frame stamp needs the driver's hook in place before the document starts; only the startup phase
          // records it. Every other phase only needs the app ready for input.
          if (tag.startsWith("startup-")) t.firstPaint = (await s.firstMeaningfulPaint()) - app.spawnEpochMs;
          t.interactive = (await s.interactive()) - app.spawnEpochMs;
        }
      })
    : Promise.resolve();
  const r = await Promise.allSettled([winP, engP, drvP]);
  app.watcher?.close();
  const bad = r.find((x) => x.status === "rejected");
  if (bad) return fail(Object.assign(new Error(tag + ": " + (bad.reason?.message ?? bad.reason)), { lateAttach: !!bad.reason?.lateAttach }));
  if (app.exited) return fail(new Error(tag + ": the app exited early" + (app.error ? ": " + app.error.message : "")));
  return { app, session, t };
}

// ---------- sampling ----------
async function sampleWindow(app, seconds) {
  const s = new TreeSampler(app.pid);
  const end = Date.now() + seconds * 1000;
  while (Date.now() < end) {
    s.tick();
    await sleep(Math.min(1000, Math.max(0, end - Date.now())));
  }
  s.tick();
  const res = s.result();
  log("sample window " + s.t0 + " to " + Date.now() + " ms epoch, cpu " + res.cpuPct.toFixed(1) + " percent");
  return res;
}

/** A sample window in which the app died or the tree could not be read produces no sample. */
function assertHealthy(app, tag, snap, win) {
  const why = sampleProblem(app, snap, win);
  if (why) throw new Error(tag + ": invalid sample window, " + why);
}

// ---------- phases ----------
const total = (o) => o.warmups + o.runs;

async function phaseStartup(ctx) {
  const { o, store } = ctx;
  const pending = []; // cold samples are kept only when every cold launch was verifiably evicted
  let coldOk = true, coldReason = "";
  restoreTemplate(ctx);
  for (let i = 0; i < total(o); i++) {
    const warm = i < o.warmups;
    for (const kind of ["cold", "warm"]) {
      log("startup", kind, "launch", i + 1, "of", total(o));
      if (kind === "cold") restoreTemplate(ctx);
      const { app, session, t } = await startApp(ctx, { cold: kind === "cold", tag: "startup-" + kind + "-" + i, wantDriver: ctx.caps.paint });
      if (kind === "cold") {
        const ev = app.evict;
        ctx.coldEvict.push({ run: i, warmup: warm, ...(ev ?? {}), cachedFraction: ev?.cachedFractionAfter ?? null });
        if (!o.installDir) { coldOk = false; coldReason = "give --install-dir, so the page cache can be evicted" + (o.installDirRefused ? " (" + o.installDirRefused + " is not an install dir of its own)" : ""); }
        else if (!ev?.fincore) { coldOk = false; coldReason = "fincore is not available, so the eviction was not verified"; }
        else if (ev.cachedFractionAfter > COLD_MAX_CACHED) { coldOk = false; coldReason = "eviction left " + ev.cachedFractionAfter.toFixed(3) + " of the install dir cached (limit " + COLD_MAX_CACHED + ")"; }
        pending.push({ warm, t });
      } else recordStartup(ctx, "warm", t, warm);
      await stopApp(app, session);
    }
  }
  if (coldOk) for (const p of pending) recordStartup(ctx, "cold", p.t, p.warm);
  else for (const k of ["window_shown_ms", "first_paint_ms", "interactive_ms", "engine_ready_ms"]) store.skip("startup.cold." + k, "cold start not verified: " + coldReason);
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

async function phaseIdle(ctx) {
  const { o, store } = ctx;
  restoreTemplate(ctx);
  for (let i = 0; i < total(o); i++) {
    const warm = i < o.warmups;
    log("idle launch", i + 1, "of", total(o));
    const tag = "idle-" + i;
    const { app, session } = await startApp(ctx, { cold: false, tag, wantDriver: true });
    try {
      await session?.detach?.(); // no automation client attached while the app is measured
      await sleep(o.settleSeconds * 1000);
      const w = await sampleWindow(app, o.idleSeconds);
      const snap = snapshot(app.pid);
      assertHealthy(app, tag, snap, w);
      store.add("idle.rss_kb", "kB", snap.rssKb, { warm });
      store.add("idle.pss_kb", "kB", snap.pssKb, { warm });
      store.add("idle.cpu_pct", "percent", w.cpuPct, { warm });
      store.add("idle.threads", "count", snap.threads, { warm });
      store.add("idle.processes", "count", snap.processes, { warm });
      store.add("idle.voluntary_ctx_switches_per_s", "per_s", w.voluntaryCtxPerS, { warm });
    } finally {
      await stopApp(app, session);
    }
  }
}

function frameMetrics(ctx, prefix, iv, warm) {
  const { store } = ctx;
  const d = { needsDriver: true, warm };
  const sm = summarize(iv);
  store.add(prefix + "frame_median_ms", "ms", sm.median, d);
  store.add(prefix + "frame_p95_ms", "ms", sm.p95, d);
  store.add(prefix + "frame_p99_ms", "ms", sm.p99, d);
  store.add(prefix + "frames", "count", iv.length, d);
  if (ctx.periodMs) store.add(prefix + "dropped_frames", "count", droppedFrames(iv, ctx.periodMs), d);
  else store.skip(prefix + "dropped_frames", "the refresh rate of the monitor holding the window is unknown");
}

async function phaseViews(ctx) {
  const { o, store } = ctx;
  for (let i = 0; i < total(o); i++) {
    const warm = i < o.warmups;
    log("views launch", i + 1, "of", total(o));
    restoreTemplate(ctx); // the app persists view state (Visualize view and style); every launch starts from the template
    const tag = "views-" + i;
    const { app, session } = await startApp(ctx, { cold: false, tag, wantDriver: true });
    try {
      if (i === 0) {
        const all = session.listViews();
        const unknown = (o.views ?? []).filter((id) => !all.some((v) => v.id === id));
        if (unknown.length) throw new Error("unknown view id(s) " + unknown.join(", ") + " (the driver lists: " + all.map((v) => v.id).join(", ") + ")");
        ctx.views = all.filter((v) => !o.views || o.views.includes(v.id));
      }
      for (const v of ctx.views) {
        const id = "view." + v.id + ".";
        const before = snapshot(app.pid).pssKb;
        const { openMs } = await session.openView(v.id);
        await sleep(2000);
        const afterOpen = snapshot(app.pid).pssKb;
        const sampler = new TreeSampler(app.pid);
        sampler.tick(); // baseline
        const tick = setInterval(() => sampler.tick(), 1000);
        let iv;
        try {
          if (ctx.caps.frames) iv = await session.sampleFrames(o.frameSeconds);
          else await sleep(o.frameSeconds * 1000); // same CPU window, no frame timing
        } finally { clearInterval(tick); }
        sampler.tick();
        const res = sampler.result();
        const snap = snapshot(app.pid);
        assertHealthy(app, tag + " " + v.id, snap, res);
        await session.closeView(v.id);
        await sleep(5000);
        const closeSnap = snapshot(app.pid);
        assertHealthy(app, tag + " " + v.id + " after close", closeSnap); // an app that quit is not freed memory
        const afterClose = closeSnap.pssKb;
        const d = { needsDriver: true, warm };
        store.add(id + "open_ms", "ms", openMs, d);
        if (iv) frameMetrics(ctx, id, iv, warm);
        else for (const s of frameSkips(id, ctx.caps)) store.skip(s.id, s.reason);
        store.add(id + "pss_open_delta_kb", "kB", afterOpen - before, d);
        store.add(id + "pss_close_delta_kb", "kB", afterClose - before, d);
        store.add(id + "cpu_pct", "percent", res.cpuPct, d);
        if (res.gpuCpuPct === null) store.skip(id + "gpu_cpu_pct", "no process with --type=gpu-process in the tree of " + o.label);
        else store.add(id + "gpu_cpu_pct", "percent", res.gpuCpuPct, d);
        if (!warm && iv) (store.raw.frames[v.id] ??= []).push(iv);
      }
    } finally {
      await stopApp(app, session);
    }
  }
}

async function phaseInteraction(ctx, { input, scroll }) {
  const { o, store } = ctx;
  restoreTemplate(ctx);
  for (let i = 0; i < total(o); i++) {
    const warm = i < o.warmups;
    log("input/scroll launch", i + 1, "of", total(o));
    const tag = "inter-" + i;
    const { app, session } = await startApp(ctx, { cold: false, tag, wantDriver: true });
    try {
      if (input) {
        const k = await session.keyToPaint(30);
        assertHealthy(app, tag, null, null);
        store.add("input.key_to_paint_ms", "ms", summarize(k).median, { needsDriver: true, warm });
        if (!warm) store.raw.keyToPaint.push(k);
      }
      if (scroll) {
        await session.seedTranscript(520);
        const iv = await session.scrollFrames(o.frameSeconds);
        assertHealthy(app, tag, snapshot(app.pid), null);
        frameMetrics(ctx, "scroll.", iv, warm);
        if (!warm) (store.raw.frames.scroll ??= []).push(iv);
      }
    } finally {
      await stopApp(app, session);
    }
  }
}

/** One unmeasured launch on an empty data dir: the driver gets through the first-run chain, then the dir becomes the template. */
async function prime(ctx) {
  log("priming launch (unmeasured)");
  rmSync(ctx.dataDir, { recursive: true, force: true });
  rmSync(ctx.templateDir, { recursive: true, force: true });
  const { app, session } = await startApp(ctx, { cold: true, tag: "prime", wantDriver: true });
  await stopApp(app, session);
  dropSingletons(ctx.dataDir);
  cpSync(ctx.dataDir, ctx.templateDir, { recursive: true, verbatimSymlinks: true });
}

// ---------- main ----------
export async function main(argv) {
  const o = parseArgs(argv);
  const startedAt = new Date().toISOString();
  const mod = await import("./bench_parity/driver_" + o.driver + ".mjs");
  const driver = mod.createDriver({ ...o, ...o.driverOpt });
  const caps = driver.capabilities;

  const workDir = o.workDir ? resolve(o.workDir) : mkdtempSync(join(tmpdir(), "parity-bench-"));
  prepareWorkDir(workDir);
  if (!o.workDir && !o.keep) cleanupDirs.push(workDir);

  const host = hostSpecs();
  const hypr = hyprAvailable();
  const store = makeStore();
  const ctx = { o, driver, caps, workDir, dataDir: join(workDir, "data"), templateDir: join(workDir, "template"), tmpDir: join(workDir, "tmp"), store, hypr, engine: { dead: false, timeouts: 0 }, window: null, views: [], coldEvict: [], periodMs: null };
  if (!hypr) {
    for (const k of ["cold", "warm"]) store.skip("startup." + k + ".window_shown_ms", "compositor is not Hyprland (no event socket)");
    store.skip("run.window", "compositor is not Hyprland: the window size cannot be set or verified");
  }

  const wanted = new Set(o.phases ?? PHASES);
  const supports = { startup: true, idle: true, size: true, views: caps.views, input: caps.input, scroll: caps.scroll };
  for (const p of PHASES) {
    if (!wanted.has(p)) store.skip(p, "not requested");
    else if (!supports[p]) store.skip(p, "driver " + driver.name + " does not support the " + p + " phase");
  }
  const run = (p) => wanted.has(p) && supports[p];
  if (!caps.paint && run("startup")) {
    for (const k of ["cold", "warm"]) for (const m of ["first_paint_ms", "interactive_ms"]) store.skip("startup." + k + "." + m, "driver " + driver.name + " has no paint or interactive signal");
  }

  const loadAvgStart = loadAvg();
  const app = { cmd: o.appCmd, installDir: o.installDir ? resolve(o.installDir) : undefined, meta: { ...o.meta } };
  if (run("size")) {
    if (o.installDir) app.installedBytes = installedBytes(o.installDir);
    else store.skip("size.installed", o.installDirRefused ? "give --install-dir (" + o.installDirRefused + " is not an install dir of its own)" : "no --install-dir");
    app.packages = o.packages.length ? packageSizes(o.packages) : [];
    if (!o.packages.length) store.skip("size.package", "no --package");
  }

  const launches = ["startup", "idle", "views", "input", "scroll"].some(run);
  if (launches) {
    for (const port of [o.port, o.cdpPort]) if (await listening(port)) throw new Error("something already listens on 127.0.0.1:" + port + "; pick other --port/--cdp-port");
    await prime(ctx);
    const hz = ctx.window?.refreshHz;
    ctx.periodMs = hz > 0 ? 1000 / hz : null;
    if (run("startup")) await phaseStartup(ctx);
    if (run("idle")) await phaseIdle(ctx);
    if (run("views")) await phaseViews(ctx);
    if (run("input") || run("scroll")) await phaseInteraction(ctx, { input: run("input"), scroll: run("scroll") });
  } else store.skip("run.window", "no phase in this run launches the app");

  store.finish();
  // engine_ready: a timeout leaves fewer samples than runs; keep the cause, not a count mismatch
  if (ctx.engine.timeouts) {
    const reason = "no HTTP 200 from 127.0.0.1:" + o.port + " within " + o.engineTimeout + " s in " + ctx.engine.timeouts + " launch(es), later launches did not wait (no engine behind this app, or a wrong --port)";
    for (const k of ["cold", "warm"]) {
      const id = "startup." + k + ".engine_ready_ms";
      if (!store.metrics[id] || store.metrics[id].n < o.runs) { delete store.metrics[id]; store.skip(id, reason); }
    }
  }
  if (ctx.coldEvict.length) app.coldEviction = ctx.coldEvict;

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
      refreshHz: ctx.window?.refreshHz ?? null,
      droppedFrameThresholdMs: ctx.periodMs ? 1.5 * ctx.periodMs : null,
      offline: onlyLoopback(),
      definitions: driver.definitions ?? {},
      loadAvgStart, loadAvgEnd: loadAvg(),
      belowBaselineMinimum: o.runs < 10 || o.warmups < 2,
      argv: process.argv.slice(2),
    },
    views: ctx.views,
    metrics: store.metrics,
    raw: store.raw,
    skipped: store.skipped,
  };

  const json = scrubPaths(JSON.stringify(result, null, 2));
  const problems = validateResult(JSON.parse(json), driver.name);
  const out = resolve(o.out ?? defaultOut(o, host));
  mkdirSync(dirname(out), { recursive: true });
  writeFileSync(out, json + "\n");
  if (problems.length) {
    console.error("result written to " + out + " but invalid:\n- " + problems.join("\n- "));
    return 1;
  }
  const stray = [];
  for (const port of [o.port, o.cdpPort]) if (await listening(port)) stray.push(port);
  if (stray.length) {
    console.error("a listener is still answering on 127.0.0.1:" + stray.join(", ") + " after the run: the app left something behind");
    return 1;
  }
  console.log("wrote " + out);
  return 0;
}

/** Paths under the repo become repo-relative, the home prefix becomes ~: a committed result names no user or directory layout. */
function scrubPaths(text) {
  return text.replaceAll(ROOT + "/", "").replaceAll(ROOT, ".").replaceAll(homedir(), "~");
}

function defaultOut(o, host) {
  const sha = spawnSync("git", ["rev-parse", "--short", "HEAD"], { cwd: ROOT, encoding: "utf8" }).stdout.trim() || "nogit";
  return join(ROOT, "bench-results", "parity", o.label + "-" + sha + "-" + host.hostname + ".json");
}

if (import.meta.main) {
  try {
    const argv = process.argv.slice(2);
    const o = parseArgs(argv);
    if (!o.allowNetwork && !onlyLoopback()) reexecOffline(argv);
    else {
      installSignalCleanup();
      main(argv).then(
        (c) => process.exit(c),
        (e) => { console.error("bench_parity failed: " + (e?.stack ?? e)); process.exit(1); },
      );
    }
  } catch (e) {
    console.error("bench_parity: " + e.message);
    process.exit(2);
  }
}
