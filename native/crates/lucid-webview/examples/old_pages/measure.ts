// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Old-pages trial: opens each page, uses it, closes it, and writes the numbers.
//
//   bun measure.ts rust --bin <lucid-old-pages> [--pages world,viz,game,creator,guide,trainer] [--seconds 30] [--cycles 20] [--out r.json]
//   bun measure.ts electron --bin <unpacked app>/lucidagentide-desktop ...
//
// Linux: run it with DISPLAY of a private X server that draws with the graphics card, and without WAYLAND_DISPLAY; the
// use is real mouse and keyboard input (xdotool). Windows and macOS: the use is a script inside the page.

import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { loadavg, tmpdir } from "node:os";
import { join } from "node:path";
import { cleanEnv, GUIDE, HERE, seedHome, startEngine, type Engine } from "./engine.ts";
import { measure, webkitPids, type Use } from "./processes.ts";

type Kind = "world" | "viz" | "game" | "creator" | "guide" | "trainer";
const [target, ...argv] = process.argv.slice(2);
const arg = (name: string, or: string): string => { const i = argv.indexOf(`--${name}`); return i < 0 ? or : argv[i + 1]!; };
const LINUX = process.platform === "linux";
const PAGES = arg("pages", "world,viz,game,creator,guide,trainer").split(",") as Kind[];
const SECONDS = Number(arg("seconds", "30")), CYCLES = Number(arg("cycles", "20")), PORT = Number(arg("port", "7823"));
const SETTLE = Number(arg("settle", "30")) * 1000;
const BIN = arg("bin", ""), OUT = arg("out", "old-pages.json"), SHOTS = arg("shots", ""), WHOLE = argv.includes("--whole-app");
const sleep = Bun.sleep;

/** One app under test. */
interface App {
  pid: number;
  /** Open the page and return the moment (ms) the driver asked for it. */
  open(kind: Kind): Promise<number>;
  close(kind: Kind): Promise<void>;
  eval<T>(js: string): Promise<T>;
  use(): Use;
  /** The page's top left corner in window pixels. */
  origin: { x: number; y: number };
  stop(): Promise<void>;
}

/** The page area Electron gives each page in a 1400 x 940 window, in pixels (null: the whole area under the title bar). */
const SIZE: Record<Kind, [number, number] | null> = { world: null, viz: null, game: [690, 770], creator: [1036, 900], guide: [690, 770], trainer: null };
const OPEN_IN_APP: Record<Kind, string> = {
  world: `document.getElementById("kgWorld").click()`,
  viz: `document.getElementById("ctViz").click()`,
  game: `(document.getElementById("prevGames").click(), document.querySelector('[data-arcade="deck-guard"][data-where="preview"]').click())`,
  guide: `(document.querySelector('[data-rail="preview"]').click(), document.getElementById("prevPath").value = window.__opGuide, document.getElementById("prevOpen").click())`,
  trainer: `document.querySelector('[data-rail="trainer"]').click()`,
  creator: `(document.getElementById("railStudio").click(), document.querySelector('[data-studio-tab="design"]').click())`,
};
const CLOSE_IN_APP: Record<Kind, string> = {
  world: `document.querySelector("[data-kgw-close]").click()`, viz: `document.querySelector("[data-viz-close]").click()`,
  game: `document.getElementById("prevClose").click()`, guide: `document.getElementById("prevClose").click()`,
  trainer: `document.querySelector('[data-rail="chat"]').click()`, creator: `document.getElementById("studioClose").click()`,
};

function within<T>(p: Promise<T>, ms: number, what: string): Promise<T> {
  const late = Promise.withResolvers<never>();
  const timer = setTimeout(() => late.reject(new Error(`no answer in ${ms} ms: ${what}`)), ms);
  return Promise.race([p, late.promise]).finally(() => clearTimeout(timer));
}

async function rustApp(engine: Engine): Promise<App> {
  const known = new Set(webkitPids());
  const env: Record<string, string> = LINUX ? { ...(process.env as Record<string, string>), GDK_BACKEND: "x11" } : (process.env as Record<string, string>);
  if (LINUX) delete env.WAYLAND_DISPLAY;
  const child = Bun.spawn([BIN], { env, stdin: "pipe", stdout: "pipe", stderr: "inherit" });
  const send = (o: unknown): void => { child.stdin.write(`${JSON.stringify(o)}\n`); child.stdin.flush(); };
  type Ev = { ev: string; started?: boolean; why?: string; value?: { id: number; v?: unknown; error?: string } };
  const waiting = new Set<{ match: (e: Ev) => boolean; done: (e: Ev) => void }>();
  void (async () => {
    let rest = "";
    for await (const chunk of child.stdout.pipeThrough(new TextDecoderStream())) {
      const lines = (rest + chunk).split("\n");
      rest = lines.pop()!;
      for (const l of lines) {
        if (!l.startsWith("EV ")) continue;
        const e = JSON.parse(l.slice(3)) as Ev;
        if (argv.includes("--log") && e.ev !== "answer") console.log(l);
        for (const w of waiting) if (w.match(e)) { waiting.delete(w); w.done(e); }
      }
    }
  })();
  const next = (match: (e: Ev) => boolean, what: string, ms = 60_000): Promise<Ev> => {
    const p = Promise.withResolvers<Ev>();
    waiting.add({ match, done: p.resolve });
    return within(p.promise, ms, what);
  };
  const up = next((e) => e.ev === "window", "window");
  send({ engine: engine.url, token: engine.token });
  await up;
  let id = 0;
  const app: App = {
    pid: child.pid, origin: { x: 0, y: 40 },
    async open(kind) {
      const query = kind === "world" ? "?kgwDemo=1" : kind === "viz" ? "?vizDemo=1" : "";
      const at = Date.now();
      const committed = next((e) => (e.ev === "load" && !!e.started) || e.ev === "open-failed", "load");
      send({
        cmd: "open", url: WHOLE ? `${engine.url}/${query}` : `${engine.url}/old-pages/${kind}.html${query}`, token: WHOLE || (kind !== "game" && kind !== "guide"), size: WHOLE ? null : SIZE[kind],
        frames: WHOLE ? [] : kind === "trainer" ? [`${engine.url}/trainer.html`] : kind === "game" || kind === "guide" ? [`${engine.url}/old-pages/${kind}-frame.html`] : [],
      });
      const e = await committed;
      if (e.ev === "open-failed") throw new Error(e.why);
      if (WHOLE) {
        for (const end = Date.now() + 60_000; Date.now() < end && !(await app.eval<boolean>(`!!document.getElementById("ctViz")`)); ) await sleep(20);
        await app.eval(`(${OPEN_IN_APP[kind]}, true)`);
      }
      return at;
    },
    async close() { const done = next((e) => e.ev === "closed", "closed"); send({ cmd: "close" }); await done; },
    async eval<T>(js: string) {
      const mine = ++id;
      const answer = next((e) => e.ev === "answer" && e.value?.id === mine, js.slice(0, 60));
      send({ cmd: "eval", id: mine, js });
      const { value } = await answer;
      if (value?.error) throw new Error(value.error);
      return value?.v as T;
    },
    use: () => measure(child.pid, { notWebkit: known }),
    async stop() { send({ cmd: "quit" }); await within(child.exited, 10_000, "quit").catch(() => child.kill()); },
  };
  return app;
}

async function electronApp(root: string): Promise<App> {
  const home = join(root, "electron-home");
  seedHome(home);
  const debug = PORT + 1;
  const env = { ...cleanEnv(home), LUCID_PORT: String(PORT), LUCID_JOB_OS_TASKS: "0" } as Record<string, string>;
  if (LINUX) delete env.WAYLAND_DISPLAY;
  const child = Bun.spawn([BIN, `--remote-debugging-port=${debug}`, "--password-store=basic", ...(LINUX ? ["--ozone-platform=x11"] : [])], {
    env, stdin: "ignore", stdout: Bun.file(join(root, "electron.log")), stderr: Bun.file(join(root, "electron.err")),
  });
  let ws = "";
  for (const end = Date.now() + 120_000; !ws; await sleep(500)) {
    if (child.exitCode !== null || Date.now() > end) { child.kill(); throw new Error("Electron did not show its page"); }
    const list = await fetch(`http://127.0.0.1:${debug}/json/list`).then((r) => r.json() as Promise<{ type: string; url: string; webSocketDebuggerUrl: string }[]>).catch(() => []);
    ws = list.find((t) => t.type === "page" && t.url.startsWith("http://"))?.webSocketDebuggerUrl ?? "";
  }
  const sock = new WebSocket(ws);
  await new Promise((r) => sock.addEventListener("open", r, { once: true }));
  let id = 0;
  const calls = new Map<number, PromiseWithResolvers<any>>();
  const call = (method: string, params: object = {}, sessionId?: string): Promise<any> => {
    const p = Promise.withResolvers<any>();
    calls.set(++id, p);
    sock.send(JSON.stringify({ id, method, params, ...(sessionId ? { sessionId } : {}) }));
    return within(p.promise, 90_000, method);
  };
  const meter = readFileSync(join(HERE, "pages", "meter.js"), "utf8");
  sock.addEventListener("message", (m) => {
    const e = JSON.parse(String(m.data));
    if (e.id) { const p = calls.get(e.id); calls.delete(e.id); if (e.error) p?.reject(new Error(e.error.message)); else p?.resolve(e.result); return; }
    if (e.method === "Target.attachedToTarget") { // a frame in a process of its own gets the meter before its scripts run
      const s = e.params.sessionId as string;
      void Promise.allSettled([call("Page.enable", {}, s), call("Page.addScriptToEvaluateOnNewDocument", { source: meter }, s), call("Runtime.evaluate", { expression: meter }, s), call("Runtime.runIfWaitingForDebugger", {}, s)]);
    }
  });
  await call("Page.enable");
  await call("Target.setAutoAttach", { autoAttach: true, waitForDebuggerOnStart: true, flatten: true });
  await call("Page.addScriptToEvaluateOnNewDocument", { source: meter });
  const base = new URL((await call("Runtime.evaluate", { expression: "location.href", returnByValue: true })).result.value).origin;
  await call("Page.navigate", { url: `${base}/?kgwDemo=1&vizDemo=1` });
  await sleep(12_000);
  await call("Runtime.evaluate", { expression: `fetch("/api/guides", { headers: { "x-lucid-token": window.lucid.token() } }).then((r) => r.json()).then((r) => { window.__opGuide = r.data[${JSON.stringify(GUIDE)}]; })`, awaitPromise: true });
  const app: App = {
    pid: child.pid, origin: { x: 0, y: 0 },
    async open(kind) { await app.eval("(__op.reset(), 1)"); const at = Date.now(); await app.eval(`(${OPEN_IN_APP[kind]}, 1)`); return at; },
    async close(kind) { await app.eval(`(${CLOSE_IN_APP[kind]}, 1)`); },
    async eval<T>(js: string) {
      const r = await call("Runtime.evaluate", { expression: js, awaitPromise: true, returnByValue: true, userGesture: true });
      if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text);
      return r.result.value as T;
    },
    use: () => measure(child.pid, LINUX ? { onlyExe: BIN } : {}),
    async stop() { sock.close(); child.kill(); await within(child.exited, 15_000, "quit").catch(() => child.kill("SIGKILL")); },
  };
  return app;
}

// ---------------------------------------------------------------------------------------------- use

const xdo = async (...a: (string | number)[]): Promise<void> => { await Bun.spawn(["xdotool", ...a.map(String)], { stdout: "ignore", stderr: "ignore" }).exited; };
const FRAME = "iframe[src]:not([hidden])";
const STAGE: Record<Kind, string> = { world: ".kgw-canvas", viz: "#vizView canvas", game: FRAME, guide: FRAME, trainer: FRAME, creator: "[data-dsn-overlay]" };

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
    } else if (kind === "guide" || kind === "trainer") {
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
  const doc = document.querySelector("iframe[src*=trainer]").contentDocument;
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
  const stage = await area(app, kind);
  const cpu0 = app.use().cpuSeconds, t0 = Date.now();
  await app.eval("(__op.start(), 1)");
  if (LINUX) await realUse(app, kind, SECONDS); else if (STAGE[kind] === FRAME) await sleep(SECONDS * 1000); else await app.eval(scriptedUse(kind, SECONDS));
  await shot(`${target}-${kind}`);
  const frames = await app.eval("__op.stop()");
  const open = round(app.use()), wall = (Date.now() - t0) / 1000;
  const cpuPercent = cpu0 === null || open.cpuSeconds === null ? null : Math.round(((open.cpuSeconds - cpu0) / wall) * 100);
  const facts = await app.eval("__op.facts()"), routes = await app.eval("__op.routes()");
  const rights = argv.includes("--rights") ? await app.eval("__op.rights()") : null;
  await app.close(kind);
  await sleep(30_000);
  const after = round(app.use());
  console.log(`${kind}: ${before.mb} -> ${open.mb} -> ${after.mb} MB`, JSON.stringify(frames));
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
  await sleep(CYCLES ? 30_000 : 0);
  return { kind, openMs, before, open, after, cpuPercent, frames, stage, facts, routes, rights, cycles, end: round(app.use()), load: loadavg()[0] };
}

const root = mkdtempSync(join(tmpdir(), "old-pages-"));
const results: object[] = [];
let failed = false;
const engine = target === "rust" ? await startEngine(root, PORT) : null;
try {
  for (const kind of PAGES) { // each page in an app of its own, so "before" has seen no page yet
    const app = engine ? await rustApp(engine) : await electronApp(root);
    try { results.push(await onePage(app, kind)); }
    catch (e) { failed = true; await shot(`${target}-${kind}-failed`); results.push({ kind, error: String(e) }); console.error(`${kind}: ${e}`); }
    finally { await app.stop(); }
  }
} finally {
  await engine?.stop();
  writeFileSync(OUT, JSON.stringify({ target, wholeApp: WHOLE, platform: process.platform, arch: process.arch, date: new Date().toISOString(), results }, null, 1));
  rmSync(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 300 });
}
process.exit(failed ? 1 : 0);
