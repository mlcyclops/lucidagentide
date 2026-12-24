// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Old-pages trial: opens the old window at each place, uses it, closes it, and writes the numbers.
//
//   bun measure.ts rust --bin <lucid-old-pages> [--pages world,viz,game,creator,guide,trainer,reports] [--seconds 30] [--cycles 20] [--out r.json]
//   bun measure.ts electron --bin <unpacked app>/lucidagentide-desktop ...
//
// Linux: run it with DISPLAY of a private X server that draws with the graphics card, and without WAYLAND_DISPLAY; the
// use is real mouse and keyboard input (xdotool). Windows and macOS: the use is a script inside the page.

import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { loadavg, tmpdir } from "node:os";
import { join } from "node:path";
import { electronApp, rustApp, within, type App, type Kind } from "./apps.ts";
import { startEngine } from "./engine.ts";
import type { Use } from "./processes.ts";

const [target, ...argv] = process.argv.slice(2);
const arg = (name: string, or: string): string => { const i = argv.indexOf(`--${name}`); return i < 0 ? or : argv[i + 1]!; };
const LINUX = process.platform === "linux";
const PAGES = arg("pages", "world,viz,game,creator,guide,trainer,reports").split(",") as Kind[];
const SECONDS = Number(arg("seconds", "30")), CYCLES = Number(arg("cycles", "20")), PORT = Number(arg("port", "7823"));
/** How long the app rests after a page closed, before its memory counts. */
const REST = Number(arg("rest", "30")) * 1000;
const SETTLE = Number(arg("settle", "30")) * 1000;
/** A script to run in the page before its use is measured, to try out a change. */
const BEFORE = arg("before", "");
const BIN = arg("bin", ""), OUT = arg("out", "old-pages.json"), SHOTS = arg("shots", "");
const sleep = Bun.sleep;

// ---------------------------------------------------------------------------------------------- use

const xdo = async (...a: (string | number)[]): Promise<void> => { await Bun.spawn(["xdotool", ...a.map(String)], { stdout: "ignore", stderr: "ignore" }).exited; };
const FRAME = "#prevFrame";
const STAGE: Record<Kind, string> = { world: ".kgw-canvas", viz: "#vizView canvas", game: FRAME, guide: FRAME, trainer: "#trainerFrame", reports: ".reports-modal", creator: "[data-dsn-overlay]" };

/** The page's drawing area on the screen. The window sits at 0,0 (sway's rule); the page may be zoomed. */
async function area(app: App, kind: Kind): Promise<{ x: number; y: number; w: number; h: number }> {
  const r = await app.eval<number[]>(`(() => { const e = [...document.querySelectorAll(${JSON.stringify(STAGE[kind])})].find((x) => x.getBoundingClientRect().width > 50), r = e.getBoundingClientRect(), z = devicePixelRatio; return [r.x * z, r.y * z, r.width * z, r.height * z]; })()`);
  return { x: app.origin.x + r[0]!, y: app.origin.y + r[1]!, w: r[2]!, h: r[3]! };
}

async function realUse(app: App, kind: Kind, seconds: number): Promise<void> {
  const a = await area(app, kind), end = Date.now() + seconds * 1000;
  const at = (fx: number, fy: number): [number, number] => [Math.round(a.x + a.w * fx), Math.round(a.y + a.h * fy)];
  const sweep = (from: number, to: number, y: number, bend = 0): (string | number)[] =>
    Array.from({ length: 40 }, (_, i) => { const f = i / 39, p = at(from + (to - from) * f, y + bend * Math.sin(f * 6)); return ["mousemove", ...p, "sleep", 0.016]; }).flat();
  if (kind === "game") { await xdo("mousemove", ...at(0.5, 0.6), "click", 1, "sleep", 0.3, "key", "Return", "sleep", 0.5); }
  for (let n = 0; Date.now() < end; n++) {
    const l = n % 2 ? 0.7 : 0.35, r = n % 2 ? 0.35 : 0.7;
    if (kind === "world") {
      await xdo("mousemove", ...at(l, 0.5), "mousedown", 1, ...sweep(l, r, 0.5), "mouseup", 1);
      await xdo("keydown", n % 2 ? "w" : "s", "sleep", 1.2, "keyup", n % 2 ? "w" : "s", "click", "--repeat", 3, "--delay", 60, n % 2 ? 4 : 5);
    } else if (kind === "viz") {
      await xdo("mousemove", ...at(l, 0.45), "mousedown", 1, ...sweep(l, r, 0.45), "mouseup", 1, "click", "--repeat", 3, "--delay", 60, n % 2 ? 4 : 5, "sleep", 0.5);
    } else if (kind === "game") {
      await xdo(...sweep(l - 0.2, r + 0.2, 0.8), "key", "Return");
    } else if (kind === "guide" || kind === "trainer" || kind === "reports") {
      await xdo("mousemove", ...at(l, 0.6), ...(n ? [] : ["click", 1]), "click", "--repeat", 8, "--delay", 60, n % 6 < 3 ? 5 : 4, ...sweep(l, r, 0.5));
    } else {
      await xdo("mousemove", ...at(l, 0.3 + (n % 8) * 0.05), "mousedown", 1, ...sweep(l, r, 0.3 + (n % 8) * 0.05, 0.08), "mouseup", 1, "sleep", 0.1);
    }
  }
}

/** Without a way to send real input (CI): the same gestures as events inside the page. A game's frame gets none. */
const scriptedUse = (kind: Kind, seconds: number): string => `(async () => {
  const e = document.querySelector(${JSON.stringify(STAGE[kind])}), r = e.getBoundingClientRect(), end = Date.now() + ${seconds * 1000};
  const fire = (t, fx) => e.dispatchEvent(new PointerEvent(t, { bubbles: true, cancelable: true, pointerId: 1, pointerType: "mouse", isPrimary: true, button: t === "pointermove" ? -1 : 0, buttons: t === "pointerup" ? 0 : 1, clientX: r.x + r.width * fx, clientY: r.y + r.height * 0.5 }));
  for (let n = 0; Date.now() < end; n++) {
    fire("pointerdown", 0.35);
    for (let i = 0; i < 40; i++) { fire("pointermove", n % 2 ? 0.7 - i * 0.008 : 0.35 + i * 0.008); await new Promise((d) => setTimeout(d, 16)); }
    fire("pointerup", 0.5);
    e.dispatchEvent(new WheelEvent("wheel", { bubbles: true, cancelable: true, deltaY: n % 2 ? 120 : -120, clientX: r.x + r.width / 2, clientY: r.y + r.height / 2 }));
    await new Promise((d) => setTimeout(d, 300));
  }
  return true;
})()`;

/** The Design page opens empty: a 1920 x 1080 document and the brush, as a user would start. */
const START_DESIGN = `(async () => {
  const wait = async (f) => { for (let i = 0; i < 100; i++) { const x = f(); if (x) return x; await new Promise((d) => setTimeout(d, 50)); } throw new Error("the Design page did not answer"); };
  const q = (s) => () => { const b = document.querySelector(s); return b && !b.disabled ? b : null; };
  if (!q("[data-dsn-tool=brush]")()) {
    if (!q("[data-dsn-new-create]")()) (await wait(q("[data-dsn-new]"))).click();
    (await wait(q("[data-dsn-new-create]"))).click();
  }
  (await wait(q("[data-dsn-tool=brush]"))).click();
  return true;
})()`;

/** The Trainer asks for a role first: its own sample. Its frame has the page's origin, so the page can reach it. */
const START_TRAINER = `(async () => {
  const doc = document.getElementById("trainerFrame").contentDocument;
  for (let i = 0; i < 100; i++) { const b = [...doc.querySelectorAll("button")].find((x) => /sample role/i.test(x.textContent) && x.offsetWidth); if (b) { b.click(); return true; } await new Promise((d) => setTimeout(d, 50)); }
  return false;
})()`;

const shot = async (name: string): Promise<void> => { if (SHOTS && LINUX) await Bun.spawn(["grim", join(SHOTS, `${name}.png`)], { env: { ...process.env, WAYLAND_DISPLAY: arg("wayland", "wayland-0") } }).exited; };
const round = (u: Use): Use => ({ ...u, mb: Math.round(u.mb), gpuMb: u.gpuMb === null ? null : Math.round(u.gpuMb) });

/** Milliseconds from the driver's request to the page's content, or null when the page never drew (no screen). */
const ready = async (app: App, kind: Kind, asked: number): Promise<number | null> => {
  const at = await within(app.eval<number>(`__op.ready("${kind}")`), 40_000, "ready").catch((e) => { console.error(String(e)); return null; });
  return at === null ? null : Math.round(at - asked);
};

async function onePage(app: App, kind: Kind): Promise<object> {
  await sleep(SETTLE);
  const before = round(app.use());
  const asked = await app.open(kind);
  const openMs = await ready(app, kind, asked);
  console.log(`${kind}: open in ${openMs} ms`);
  if (LINUX) { // the window at 0,0 with the size both apps get
    const env = { ...process.env };
    await Bun.spawn(["swaymsg", "[all]", "floating enable, resize set 1400 940, move absolute position 0 0"], { env, stdout: "ignore", stderr: "ignore" }).exited;
  }
  await sleep(4000);
  if (kind === "creator") await app.eval(START_DESIGN);
  if (kind === "trainer") { await app.eval(START_TRAINER); await sleep(1500); }
  if (BEFORE) await app.eval(`(${BEFORE}, true)`);
  const stage = await area(app, kind);
  const cpu0 = app.use().cpuSeconds, t0 = Date.now();
  await app.eval("(__op.start(), 1)");
  if (LINUX) await realUse(app, kind, SECONDS); else if (kind === "game" || kind === "guide" || kind === "trainer") await sleep(SECONDS * 1000); else await app.eval(scriptedUse(kind, SECONDS));
  await shot(`${target}-${kind}`);
  const frames = await app.eval("__op.stop()");
  const open = round(app.use()), wall = (Date.now() - t0) / 1000;
  const cpuPercent = cpu0 === null || open.cpuSeconds === null ? null : Math.round(((open.cpuSeconds - cpu0) / wall) * 100);
  const facts = await app.eval("__op.facts()"), routes = await app.eval("__op.routes()");
  const rights = argv.includes("--rights") ? await app.eval("__op.rights()") : null;
  await app.close(kind);
  await sleep(REST);
  const after = round(app.use());
  console.log(`${kind}: ${before.mb} -> ${open.mb} -> ${after.mb} MB`, JSON.stringify(frames));
  // `--watch <seconds>`: what each process still holds, every 10 seconds after the window is gone.
  for (let s = 0; s < Number(arg("watch", "0")); s += 10) {
    const u = round(app.use());
    console.log(`${kind}, ${Math.round(REST / 1000) + s} s after closing: ${u.processes} processes, ${u.mb} MB`, JSON.stringify(u.names));
    await sleep(10_000);
  }
  const cycles: { openMs: number | null; openMb: number; closedMb: number; closedGpuMb: number | null; processes: number }[] = [];
  for (let i = 0; i < CYCLES; i++) {
    const t = await app.open(kind);
    const ms = await ready(app, kind, t);
    await sleep(2000);
    const o = app.use();
    await app.close(kind);
    await sleep(3000);
    const c = app.use();
    cycles.push({ openMs: ms, openMb: Math.round(o.mb), closedMb: Math.round(c.mb), closedGpuMb: c.gpuMb === null ? null : Math.round(c.gpuMb), processes: c.processes });
  }
  await sleep(CYCLES ? REST : 0);
  return { kind, openMs, before, open, after, cpuPercent, frames, stage, facts, routes, rights, cycles, end: round(app.use()), load: loadavg()[0] };
}

// A hard end, also for a page that hangs: what was measured is written, and the apps go.
const MINUTES = Number(arg("minutes", "0"));
const hurry = MINUTES ? setTimeout(() => { console.error(`stopped after ${MINUTES} minutes`); over = true; void current?.stop(); }, MINUTES * 60_000) : undefined;
let over = false, current: App | null = null;
const root = mkdtempSync(join(tmpdir(), "old-pages-"));
const results: object[] = [];
let failed = false;
const engine = target === "rust" ? await startEngine(root, PORT) : null;
try {
  for (const kind of PAGES) {
    if (over) break;
    // Each page in an app of its own, so "before" has seen no page yet.
    const app = engine ? await rustApp(BIN, engine, root) : await electronApp(BIN, PORT, root);
    current = app;
    try { results.push(await onePage(app, kind)); }
    catch (e) { failed = true; await shot(`${target}-${kind}-failed`); results.push({ kind, error: String(e) }); console.error(`${kind}: ${e}`); }
    finally { await app.stop(); }
  }
} finally {
  clearTimeout(hurry);
  await engine?.stop();
  writeFileSync(OUT, JSON.stringify({ target, platform: process.platform, arch: process.arch, date: new Date().toISOString(), results }, null, 1));
  rmSync(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 300 });
}
process.exit(failed ? 1 : 0);
