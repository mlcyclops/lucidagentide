// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// Native (Linux) parity backend: own Xvfb + session bus + AT-SPI bus, targets by AT-SPI role+name, input by xdotool.
// Stills mode walks the steps and takes X screenshots; --video adds a live x11grab recording at fps. Never reads
// target.selector. Not frame-stepped.
import { spawn, execFile } from "node:child_process";
import { closeSync, existsSync, mkdirSync, openSync, statSync } from "node:fs";
import path from "node:path";
import { promisify } from "node:util";
import { createAtspi, startSession } from "./atspi.mjs";
import { pointIn, runSteps } from "./driver.mjs";
import { childEnv } from "./env.mjs";
import { loadRecordSlot } from "./external_video.mjs";
import { spawnGroup, stopStarted, track, untrack } from "./lifecycle.mjs";

const exec = promisify(execFile);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
// record-slot.mjs is loaded from external_video.mjs only on a --video run, which is off by owner order of 2026-12-21.

const KEYMAP = { control: "ctrl", ctrl: "ctrl", escape: "Escape", esc: "Escape", enter: "Return", return: "Return", meta: "super", cmd: "super", command: "super", arrowup: "Up", arrowdown: "Down", arrowleft: "Left", arrowright: "Right", backspace: "BackSpace", delete: "Delete", tab: "Tab", space: "space", alt: "alt", shift: "shift", home: "Home", end: "End", pageup: "Page_Up", pagedown: "Page_Down" };
export function xdoKeys(keys) {
  return String(keys).split("+").map((k) => KEYMAP[k.toLowerCase()] ?? (k.length === 1 ? k.toLowerCase() : k)).join("+");
}

// Split a --cmd string into argv without a shell: single or double quotes group words, nothing expands.
// Unquoted shell operators are refused; argv[0] comes back as the absolute path of an existing file (searched on PATH
// when it has no slash). A POSIX shell with -c is refused: it would interpret the next word as shell code.
// ponytail: the -c check stops a mistake, not the operator, who can name any program (env sh -c still runs one).
export function parseCommand(cmd, pathEnv = process.env.PATH ?? "") {
  const argv = []; let cur = null, q = null;
  for (const ch of String(cmd)) {
    if (q) { if (ch === q) q = null; else cur += ch; continue; }
    if (ch === '"' || ch === "'") { q = ch; cur ??= ""; continue; }
    if (/\s/.test(ch)) { if (cur !== null) argv.push(cur); cur = null; continue; }
    if (/[;&|<>`$(){}\\*?!#~]/.test(ch)) throw new Error(`--cmd: shell syntax ${JSON.stringify(ch)} is not supported, pass a plain command`);
    cur = (cur ?? "") + ch;
  }
  if (q) throw new Error("--cmd: unterminated quote");
  if (cur !== null) argv.push(cur);
  if (!argv.length) throw new Error("--cmd is empty");
  const [f, ...args] = argv;
  const candidates = f.includes("/") || path.isAbsolute(f) ? [f] : pathEnv.split(path.delimiter).filter(Boolean).map((d) => path.join(d, f));
  const found = candidates.map((p) => path.resolve(p)).find(isFile);
  if (!found) throw new Error(`--cmd: program not found: ${f}`);
  if (/^(ba|da|z|k|a)?sh$|^fish$/.test(path.basename(found))) {
    for (const a of args) {
      if (!/^[-+]/.test(a)) break; // the script file: what follows belongs to it
      if (/^-[A-Za-z]*c/.test(a)) throw new Error(`--cmd: a shell with ${a} is not supported, pass a script file or the program itself`);
    }
  }
  return [found, ...args];
}

function isFile(p) {
  try { return statSync(p).isFile(); } catch { return false; }
}

export function createNativeBackend({ cmd, hookUrl, env: extraEnv = {} } = {}) {
  let ctx, xvfb, sess, at, app, display, win = null, recordingEnv;
  const log = (m) => ctx?.log?.(`[native] ${m}`);
  const xdo = (args) => exec("xdotool", args, { env: recordingEnv });

  async function startXvfb() {
    for (let n = 90; n < 190; n++) {
      if (existsSync(`/tmp/.X11-unix/X${n}`) || existsSync(`/tmp/.X${n}-lock`)) continue;
      const x = track(spawn("Xvfb", [`:${n}`, "-screen", "0", `${ctx.width}x${ctx.height}x24`, "-nolisten", "tcp"], { stdio: "ignore", env: childEnv() }));
      let dead = false; x.once("exit", () => { dead = true; untrack(x); });
      for (let i = 0; i < 50 && !dead && !existsSync(`/tmp/.X11-unix/X${n}`); i++) await sleep(100);
      if (dead || !existsSync(`/tmp/.X11-unix/X${n}`)) { try { x.kill(); } catch {} continue; }
      await sleep(300); // a concurrent run on the same N makes ours exit while the other run socket still exists
      if (dead) continue;
      xvfb = x; display = `:${n}`; return;
    }
    throw new Error("no free X display in :90-:189");
  }

  async function killApp() {
    const a = app;
    app = null; win = null;
    await stopStarted(a); // its whole process group; a no-op when it already exited (spawnGroup killed the group then)
  }

  async function findWindow(timeoutMs = 20000) {
    const end = Date.now() + timeoutMs;
    while (Date.now() < end) {
      if (!app) throw new Error(`the app exited before it showed a window; see ${path.join(ctx.workDir, "app.log")}`);
      try {
        const { stdout } = await xdo(["search", "--onlyvisible", "--pid", String(app.pid)]);
        const id = stdout.trim().split("\n").filter(Boolean).pop();
        if (id) return id;
      } catch {}
      // some apps spawn children: fall back to any visible top-level window
      try {
        const { stdout } = await xdo(["search", "--onlyvisible", "--name", "."]);
        const id = stdout.trim().split("\n").filter(Boolean).pop();
        if (id) return id;
      } catch {}
      await sleep(250);
    }
    throw new Error("app window did not appear");
  }

  async function launch() {
    await killApp();
    const logFd = openSync(path.join(ctx.workDir, "app.log"), "a");
    const e = { ...sess.env, DISPLAY: display, GDK_BACKEND: "x11", GSK_RENDERER: "cairo", ...(ctx.engineUrl ? { LUCID_ENGINE_URL: ctx.engineUrl } : {}), ...extraEnv, ...(ctx.env ?? {}) };
    // Its own process group, tracked: the group is signalled at teardown, and right away when the app exits by itself,
    // so nothing the app started (an engine, a helper) outlives it. The command must stay in the foreground.
    const [file, ...args] = parseCommand(cmd, e.PATH);
    const a = app = spawnGroup(file, args, { env: e, stdio: ["ignore", logFd, logFd] });
    closeSync(logFd);
    a.once("exit", () => { if (app === a) app = null; });
    win = await findWindow();
    await xdo(["windowmove", win, "0", "0"]);
    await xdo(["windowsize", win, String(ctx.width), String(ctx.height)]);
    await xdo(["windowfocus", win]).catch(() => {});
    await sleep(600);
  }

  async function postHook(step) {
    if (!hookUrl) return false;
    try {
      const r = await fetch(hookUrl, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ step }) });
      return r.status === 200;
    } catch { return false; }
  }

  async function locate(target) {
    const n = await at.find(target);
    if (!n) return null;
    return n;
  }
  async function origin() {
    // window-relative -> screen: window is moved to 0,0 but read it so it stays correct if the app repositions.
    try {
      const { stdout } = await xdo(["getwindowgeometry", "--shell", win]);
      const m = Object.fromEntries(stdout.trim().split("\n").map((l) => l.split("=")));
      return { x: +m.X || 0, y: +m.Y || 0 };
    } catch { return { x: 0, y: 0 }; }
  }
  // GTK4 (4.2) reports (0,0) screen extents and parent-relative window extents that miss layout padding, so its
  // rects are approximate (n.trusted false): click and focus then go through AT-SPI actions instead of pointer input.
  async function rectOf(target) {
    const n = await locate(target);
    return n?.rect ? nodeRect(n) : null;
  }
  async function nodeRect(n) {
    if (n.trusted) return { ...n.rect }; // real screen extents
    const o = await origin();
    // GTK4 4.2 omits layout padding and CSD margins: real box is off by 20-45 px, not derivable from AT-SPI
    return { x: n.rect.x + o.x, y: n.rect.y + o.y, w: n.rect.w, h: n.rect.h, approximate: true };
  }
  async function mustNode(target, timeoutS = 10) {
    const end = Date.now() + timeoutS * 1000;
    for (;;) {
      const n = await locate(target);
      if (n) return n;
      if (Date.now() > end) throw new Error(`target not found: ${target.role} "${target.name}"`);
      await sleep(250);
    }
  }
  const center = (r, at) => pointIn(r, at).map((v) => String(Math.round(v)));

  // Stage methods take no step flags: runStep in driver.mjs handles `optional`, on camera and in setup.
  const stage = {
    async navigate(to) {
      if (await postHook({ do: "navigate", to })) return;
      throw new Error(`navigate unsupported on native until the Rust app defines routes (to=${to})`);
    },
    async scroll({ target, container, dy, seconds }) {
      if (await postHook({ do: "scroll", target, container, dy, seconds })) return;
      if (!target) throw new Error(`scroll by a delta is unsupported on native: AT-SPI has no scroll-by (dy=${dy}); name a scroll target instead`);
      const end = Date.now() + 10_000; // a control scrolled out of view is usually not "showing", so look among hidden nodes too
      let n;
      while (!(n = await at.find(target, { hidden: true }))) {
        if (Date.now() > end) throw new Error(`target not found: ${target.role} "${target.name}"`);
        await sleep(250);
      }
      if (!(await at.scrollTo(n.ref))) throw new Error(`scroll unsupported on native: the toolkit offers no AT-SPI ScrollTo for ${target.role} "${target.name}"`);
      await sleep(300);
    },
    async click(target, pt) {
      if (await postHook({ do: "click", target, at: pt })) return;
      const n = await mustNode(target);
      if (pt) { // a point inside the box (canvas, 3D): pointer input at the extents, approximate where the extents are
        const r = await nodeRect(n);
        const [x, y] = center(r, pt);
        if (r.approximate) log(`click at ${x},${y}: the target's extents are approximate`);
        await xdo(["mousemove", x, y]); await sleep(80); await xdo(["click", "1"]);
        return;
      }
      if (!n.trusted) {
        const actionable = n.role.includes("button") || n.role.includes("item") || (n.role.includes("box") && n.role !== "text box");
        await (actionable ? at.doAction(n.ref) : at.grabFocus(n.ref));
        await sleep(100);
        return;
      }
      const [x, y] = center(await nodeRect(n));
      await xdo(["mousemove", x, y]); await sleep(80); await xdo(["click", "1"]);
    },
    async hover(target, pt) {
      if (await postHook({ do: "hover", target, at: pt })) return;
      const [x, y] = center(await nodeRect(await mustNode(target)), pt);
      await xdo(["mousemove", x, y]);
    },
    async drag(target, pt, to, seconds, button = "left") {
      if (await postHook({ do: "drag", target, at: pt, to, seconds, button })) return;
      const b = { left: "1", middle: "2", right: "3" }[button] ?? "1";
      const r = await nodeRect(await mustNode(target));
      const [x0, y0] = pointIn(r, pt), [x1, y1] = pointIn(r, to);
      if (r.approximate) log(`drag in ${target.role} "${target.name}": the target's extents are approximate`);
      const n = Math.max(1, Math.round(seconds * 20));
      await xdo(["mousemove", String(Math.round(x0)), String(Math.round(y0))]); await sleep(80);
      await xdo(["mousedown", b]);
      try {
        for (let i = 1; i <= n; i++) { await xdo(["mousemove", String(Math.round(x0 + ((x1 - x0) * i) / n)), String(Math.round(y0 + ((y1 - y0) * i) / n))]); await sleep(50); }
      } finally { await xdo(["mouseup", b]); }
    },
    async wheel(target, { dy, dx = 0, at }) {
      if (await postHook({ do: "wheel", target, dy, dx, at })) return;
      const [x, y] = center(await nodeRect(await mustNode(target)), at);
      await xdo(["mousemove", x, y]); await sleep(80);
      const clicks = (delta, down, up) => delta === 0 ? [] : Array.from({ length: Math.max(1, Math.round(Math.abs(delta) / 40)) }, () => (delta > 0 ? down : up));
      for (const btn of [...clicks(dy, "5", "4"), ...clicks(dx, "7", "6")]) await xdo(["click", btn]);
    },
    async upload(target, files) { if (await postHook({ do: "upload", target, files })) return; throw new Error("upload unsupported on native until the Rust app exposes a file input through a hook"); },
    async drop(target, file) { if (await postHook({ do: "drop", target, file })) return; throw new Error("drop unsupported on native until the Rust app exposes a drop target through a hook"); },
    async paste(target, data) { if (await postHook({ do: "paste", target, ...data })) return; throw new Error("paste unsupported on native until the Rust app exposes a paste path through a hook"); },
    async resize(width, height) {
      if (await postHook({ do: "resize", width, height })) return;
      if (win) await xdo(["windowsize", win, String(width), String(height)]);
    },
    async type(target, text) {
      if (await postHook({ do: "type", target, text })) return;
      const n = await mustNode(target);
      if (n.trusted) await stage.click(target); else await at.grabFocus(n.ref);
      await sleep(150);
      await xdo(["type", "--delay", "60", "--", text]);
    },
    async key(keys) {
      if (await postHook({ do: "key", keys })) return;
      await xdo(["key", "--delay", "60", "--", xdoKeys(keys)]);
    },
    async keyDown(keys) {
      if (await postHook({ do: "key_down", keys })) return;
      await xdo(["keydown", "--", xdoKeys(keys)]);
    },
    async keyUp(keys) {
      if (await postHook({ do: "key_up", keys })) return;
      await xdo(["keyup", "--", xdoKeys(keys)]);
    },
    async waitFor(target, state = "visible", timeoutS = 10) {
      if (await postHook({ do: "wait_for", target, state, timeout_s: timeoutS })) return;
      const end = Date.now() + timeoutS * 1000;
      for (;;) {
        const n = await locate(target).catch(() => null);
        if (state === "gone" ? !n : n) return;
        if (Date.now() > end) throw new Error(`wait_for ${state} timed out: ${target.role} "${target.name}"`);
        await sleep(250);
      }
    },
    async settle(seconds) { await sleep(seconds * 1000); },
    rect: rectOf,
    async still(outPng) { // one X screenshot (ImageMagick import), without the pointer
      await exec("import", ["-silent", "-window", "root", outPng], { env: recordingEnv });
    },
  };

  return {
    name: "native",
    frameStepped: false,
    async open(c) {
      ctx = { cmd, ...c }; cmd = cmd ?? c.cmd;
      if (!cmd) throw new Error("native backend needs a command");
      mkdirSync(ctx.workDir, { recursive: true });
      await startXvfb();
      sess = await startSession(path.join(ctx.workDir, "native"), display);
      recordingEnv = childEnv({ DISPLAY: display });
      at = createAtspi(sess.a11y);
      log(`display ${display}`);
    },
    async reset(entry) {
      if (entry?.skip?.native) throw new Error(`skipped on native: ${entry.skip.native}`);
      await launch();
    },
    async runSetup(steps = [], ctx = {}) { await runSteps(stage, steps, undefined, console.error, ctx); },
    /** Stills mode: runs the script against the app and records nothing (no x11grab, no record slot). */
    async walk(_opts, script) { await script(stage); },
    async record(outMp4, opts = {}, script) {
      const fps = opts.fps ?? ctx.fps ?? 30;
      const { acquire, release } = await loadRecordSlot();
      const slot = await acquire({ label: "parity native capture" });
      let ff;
      try {
        mkdirSync(path.dirname(outMp4), { recursive: true });
        ff = spawn("ffmpeg", ["-y", "-loglevel", "error", "-f", "x11grab", "-framerate", String(fps), "-video_size", `${ctx.width}x${ctx.height}`, "-i", `${display}.0`,
          "-vf", "format=yuv420p", "-r", String(fps), "-fps_mode", "cfr", "-c:v", "libx264", "-preset", "veryfast", "-crf", "23", "-movflags", "+faststart", outMp4], { stdio: ["pipe", "ignore", "pipe"], env: recordingEnv });
        let err = ""; ff.stderr.on("data", (d) => { err += d; });
        const done = new Promise((res) => ff.once("exit", res));
        await sleep(500);
        const t0 = Date.now();
        try { await script(stage); await sleep(400); }
        finally { ff.stdin.write("q"); ff.stdin.end(); const code = await done; if (code !== 0) throw new Error(`ffmpeg exited ${code}: ${err.slice(-300)}`); }
        const seconds = (Date.now() - t0) / 1000;
        const { stdout } = await exec("ffprobe", ["-v", "error", "-count_frames", "-select_streams", "v:0", "-show_entries", "stream=nb_read_frames", "-of", "csv=p=0", outMp4], { env: recordingEnv });
        const frames = parseInt(stdout, 10);
        return { frames, fps, seconds: frames / fps, frameStepped: false };
      } finally { if (ff?.exitCode === null) ff.kill("SIGKILL"); release(slot); }
    },
    get __at() { return at; },
    get __stage() { return stage; },
    async dumpTree() { return at.dump(); },
    async close() {
      await killApp();
      await sess?.stop();
      await stopStarted(xvfb);
    },
  };
}
