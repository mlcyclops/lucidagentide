// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Old-pages trial: the two apps under test, driven alike: the old window inside the Rust window, and Electron.

import { mkdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { cleanEnv, GUIDE, HERE, seedHome, type Engine } from "./engine.ts";
import { measure, webkitPids, type Use } from "./processes.ts";

export type Kind = "world" | "viz" | "game" | "creator" | "guide" | "trainer" | "reports";
const LINUX = process.platform === "linux", LOG = process.argv.includes("--log");
const sleep = Bun.sleep;

/** One app under test. */
export interface App {
  pid: number;
  /** Open the page and return the moment (ms) the driver asked for it. */
  open(kind: Kind): Promise<number>;
  close(kind: Kind): Promise<void>;
  eval<T>(js: string): Promise<T>;
  use(): Use;
  /** The page's top left corner in window pixels. */
  origin: { x: number; y: number };
  stop(): Promise<void>;
  /** The Rust window's own events so far (empty for Electron). */
  events: { ev: string; [k: string]: unknown }[];
  /** A command to the Rust window. */
  send(command: object): void;
}

/** Where the old window opens itself (desktop/renderer/companion.ts); the driver does the rest of the way. */
export const PLACE: Record<Kind, string> = { world: "world", viz: "viz", creator: "design", trainer: "trainer", reports: "reports", game: "preview", guide: "preview" };
const OPEN_IN_APP: Record<Kind, string> = {
  world: `document.getElementById("kgWorld").click()`,
  viz: `document.getElementById("ctViz").click()`,
  game: `(document.getElementById("prevGames").click(), document.querySelector('[data-arcade="deck-guard"][data-where="preview"]').click())`,
  guide: `(document.querySelector('[data-rail="preview"]').click(), document.getElementById("prevPath").value = window.__opGuide, document.getElementById("prevOpen").click())`,
  reports: `document.getElementById("railReports").click()`,
  trainer: `document.querySelector('[data-rail="trainer"]').click()`,
  creator: `(document.getElementById("railStudio").click(), (function tab() { const t = document.querySelector('[data-studio-tab="design"]'); if (t) t.click(); else setTimeout(tab, 10); })())`,
};
const CLOSE_IN_APP: Record<Kind, string> = {
  reports: `document.getElementById("railReports").click()`,
  world: `document.querySelector("[data-kgw-close]").click()`, viz: `document.querySelector("[data-viz-close]").click()`,
  game: `document.getElementById("prevClose").click()`, guide: `document.getElementById("prevClose").click()`,
  trainer: `document.querySelector('[data-rail="chat"]').click()`, creator: `document.getElementById("studioClose").click()`,
};

/** The guide's file, for the Preview panel's path field. */
const GUIDE_PATH = `fetch("/api/guides", { headers: { "x-lucid-token": window.lucid.token() } }).then((r) => r.json()).then((r) => { window.__opGuide = r.data[${JSON.stringify(GUIDE)}]; return true; })`;

export function within<T>(p: Promise<T>, ms: number, what: string): Promise<T> {
  const late = Promise.withResolvers<never>();
  const timer = setTimeout(() => late.reject(new Error(`no answer in ${ms} ms: ${what}`)), ms);
  return Promise.race([p, late.promise]).finally(() => clearTimeout(timer));
}

export async function rustApp(bin: string, engine: Engine, root: string): Promise<App> {
  const known = new Set(webkitPids());
  const env: Record<string, string> = LINUX ? { ...(process.env as Record<string, string>), GDK_BACKEND: "x11" } : (process.env as Record<string, string>);
  if (LINUX) delete env.WAYLAND_DISPLAY;
  if (LINUX) { env.HOME = join(root, "app-home"); mkdirSync(env.HOME, { recursive: true }); } // where its downloads go
  const child = Bun.spawn([bin], { env, stdin: "pipe", stdout: "pipe", stderr: "inherit" });
  const send = (o: unknown): void => { child.stdin.write(`${JSON.stringify(o)}\n`); child.stdin.flush(); };
  const events: App["events"] = [];
  type Ev = { ev: string; why?: string; value?: { id: number; v?: unknown; error?: string } };
  const waiting = new Set<{ match: (e: Ev) => boolean; done: (e: Ev) => void }>();
  void (async () => {
    let rest = "";
    for await (const chunk of child.stdout.pipeThrough(new TextDecoderStream())) {
      const lines = (rest + chunk).split("\n");
      rest = lines.pop()!;
      for (const l of lines) {
        if (!l.startsWith("EV ")) continue;
        const e = JSON.parse(l.slice(3)) as Ev;
        if (e.ev !== "answer") events.push(e as unknown as App["events"][number]);
        if (LOG && e.ev !== "answer") console.log(l);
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
  send({ engine: engine.url, token: engine.token, store: join(root, "old-window") });
  await up;
  let id = 0;
  const app: App = {
    pid: child.pid, origin: { x: 0, y: 40 }, events, send,
    async open(kind) {
      const at = Date.now();
      const committed = next((e) => e.ev === "load" || e.ev === "open-failed", "load");
      send({ cmd: "open", place: PLACE[kind] });
      const e = await committed;
      if (e.ev === "open-failed") throw new Error(e.why);
      if (PLACE[kind] === "preview") {
        for (const end = Date.now() + 60_000; Date.now() < end && !(await app.eval<boolean>(`document.getElementById("preview")?.hidden === false`)); ) await sleep(20);
        await app.eval(GUIDE_PATH);
        await app.eval(`(${OPEN_IN_APP[kind].replace(/document\.querySelector\('\[data-rail="preview"\]'\)\.click\(\), /, "")}, true)`);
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

export async function electronApp(bin: string, port: number, root: string): Promise<App> {
  const home = join(root, "electron-home");
  seedHome(home);
  const debug = port + 1;
  const env = { ...cleanEnv(home), LUCID_PORT: String(port), LUCID_JOB_OS_TASKS: "0" } as Record<string, string>;
  if (LINUX) delete env.WAYLAND_DISPLAY;
  const child = Bun.spawn([bin, `--remote-debugging-port=${debug}`, "--password-store=basic", ...(LINUX ? ["--ozone-platform=x11"] : [])], {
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
  await call("Runtime.evaluate", { expression: GUIDE_PATH, awaitPromise: true });
  const app: App = {
    pid: child.pid, origin: { x: 0, y: 0 }, events: [], send: () => {},
    async open(kind) { await app.eval("(__op.reset(), 1)"); const at = Date.now(); await app.eval(`(${OPEN_IN_APP[kind]}, 1)`); return at; },
    async close(kind) { await app.eval(`(${CLOSE_IN_APP[kind]}, 1)`); },
    async eval<T>(js: string) {
      const r = await call("Runtime.evaluate", { expression: js, awaitPromise: true, returnByValue: true, userGesture: true });
      if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text);
      return r.result.value as T;
    },
    use: () => measure(child.pid, LINUX ? { onlyExe: bin } : {}),
    async stop() { sock.close(); child.kill(); await within(child.exited, 15_000, "quit").catch(() => child.kill("SIGKILL")); },
  };
  return app;
}

