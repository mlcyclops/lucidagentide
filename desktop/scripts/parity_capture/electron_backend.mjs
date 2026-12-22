// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Electron-side backend: the renderer in managed headless Chromium against an isolated QA engine. Frame-stepped takes
// go through the frame-stepped-capture engine (frame-step.mjs) behind a small tab shim over the Puppeteer page.
import { spawn, execFile } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { rm } from "node:fs/promises";
import { homedir } from "node:os";
import { basename, join } from "node:path";
import { createRequire } from "node:module";
import { promisify } from "node:util";
import { fileURLToPath } from "node:url";
import { runStep } from "./driver.mjs";

const sh = promisify(execFile);
const REPO = join(fileURLToPath(import.meta.url), "..", "..", "..", "..");
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const FSC_DIR = () => process.env.LUCID_FSC_DIR ?? join(homedir(), ".agents/skills/frame-stepped-capture/scripts");
// The frame-stepped-capture init scripts (vclock.js, overlay.js) both open with this header line; nothing else is ours.
export const isOverlayScript = (src) => /^\/\/ (?:Virtual clock|Demo overlay) for frame-stepped capture\b/.test(src);
const CHROMIUM = process.env.LUCID_PARITY_CHROMIUM ?? "/usr/bin/chromium";

// In-page, no DOM writes: a unique CSS path for the element.
const CSS_PATH = (el) => {
  const esc = (s) => CSS.escape(s);
  if (el.id && document.querySelectorAll(`#${esc(el.id)}`).length === 1) return `#${esc(el.id)}`;
  const parts = [];
  for (let n = el; n && n.nodeType === 1 && n !== document.documentElement; n = n.parentElement) {
    if (n.id && document.querySelectorAll(`#${esc(n.id)}`).length === 1) { parts.unshift(`#${esc(n.id)}`); break; }
    const sibs = [...n.parentElement.children].filter((c) => c.tagName === n.tagName);
    parts.unshift(`${n.tagName.toLowerCase()}${sibs.length > 1 ? `:nth-of-type(${sibs.indexOf(n) + 1})` : ""}`);
  }
  return parts.join(" > ");
};

const TV = "scale=in_range=pc:out_range=tv,format=yuv420p"; // jpeg frames are full range; the contract is limited-range yuv420p, converted in one place
const KEY_ALIASES = { Ctrl: "Control", Cmd: "Meta", Esc: "Escape", Return: "Enter" };
const MODS = new Set(["Control", "Shift", "Alt", "Meta"]);
function parseKeys(keys) {
  const parts = keys.split("+").map((k) => KEY_ALIASES[k] ?? k);
  const key = parts.pop();
  return { mods: parts.filter((m) => MODS.has(m)), key };
}

export function createElectronBackend(opts = {}) {
  let browser, page, chrome, ctx, cdp, primed = false;
  let ids = new Map(); // init-script id -> source
  let mode = null; // "stepped" | "live": which init scripts the page carries

  const tab = {
    async initScripts() { return [...ids].map(([id, source]) => ({ id, source })); },
    async addInitScript(source) { const r = await page.evaluateOnNewDocument(source); ids.set(r.identifier, source); return r.identifier; },
    async removeInitScript(id) { await page.removeScriptToEvaluateOnNewDocument(id); ids.delete(id); },
    async goto(url) { await page.goto(url, { waitUntil: "load" }); },
    async reload() { await page.reload({ waitUntil: "load" }); },
    async evaluate(expr) { return page.evaluate(expr); },
    async run(fn, { args = [] } = {}) { return fn({ page }, ...args); },
  };

  async function installBase() {
    const fixed = Date.parse(ctx.fixedTime);
    await tab.addInitScript(`(() => {
      const R = Date, off = ${fixed} - Math.floor(R.now() / 1000) * 1000;
      function F(...a) { return new.target ? (a.length ? new R(...a) : new R(R.now() + off)) : new R(R.now() + off).toString(); }
      F.prototype = R.prototype; F.now = () => R.now() + off; F.parse = R.parse; F.UTC = R.UTC; window.Date = F;
    })();`);
    const theme = ctx.theme === "light" ? "lucid-light" : "lucid-dark";
    await tab.addInitScript(`try { localStorage.setItem("lucid.theme", ${JSON.stringify(theme)}); } catch {}`);
  }

  async function setMode(live) {
    const want = live ? "live" : "stepped";
    if (mode === want) return;
    if (mode) for (const [id, src] of [...ids]) if (isOverlayScript(src)) await tab.removeInitScript(id);
    if (!live) await (await import(join(FSC_DIR(), "frame-step.mjs"))).prepare(tab, "", { width: ctx.width, height: ctx.height });
    mode = want;
  }

  // ---- targets: role+name through the browser's accessibility tree (CDP Accessibility.queryAXTree), selector only as a fallback ----
  async function infoOf(send, node) {
    const { object } = await send("DOM.resolveNode", { backendNodeId: node });
    try {
      const r = await send("Runtime.callFunctionOn", {
        objectId: object.objectId, returnByValue: true,
        functionDeclaration: `function () { const css = (${CSS_PATH.toString()})(this); const b = this.getBoundingClientRect(); return { css, rect: { x: b.x, y: b.y, w: b.width, h: b.height } }; }`,
      });
      return r.result.value;
    } finally { await send("Runtime.releaseObject", { objectId: object.objectId }).catch(() => {}); }
  }
  async function resolve(t, { optional = false } = {}) {
    const send = (m, p) => cdp.send(m, p);
    const { root } = await send("DOM.getDocument", { depth: 0 });
    const { nodes } = await send("Accessibility.queryAXTree", { backendNodeId: root.backendNodeId, role: t.role });
    const want = t.name.toLowerCase();
    const named = nodes.filter((n) => !n.ignored && n.backendDOMNodeId && typeof n.name?.value === "string");
    const exact = named.filter((n) => n.name.value === t.name);
    const hits = (exact.length || t.exact ? exact : named.filter((n) => n.name.value.toLowerCase().includes(want))).map((n) => n.backendDOMNodeId);
    const found = [];
    for (const id of hits) { const i = await infoOf(send, id).catch(() => null); if (i && i.rect.w > 0 && i.rect.h > 0) found.push(i); }
    let pick = found[t.nth ?? 0];
    if (!pick && !found.length && t.selector) {
      const { nodeId } = await send("DOM.querySelector", { nodeId: root.nodeId, selector: t.selector });
      if (nodeId) { const { node } = await send("DOM.describeNode", { nodeId }); pick = await infoOf(send, node.backendNodeId).catch(() => null); }
    }
    if (!pick) { if (optional) return null; throw new Error(`target not found: ${JSON.stringify({ role: t.role, name: t.name, nth: t.nth })}`); }
    return pick;
  }
  const cssOf = (r) => r.css;
  const rectOf = async (t) => (await resolve(t, { optional: true }))?.rect ?? null;
  const center = (r) => [r.rect.x + r.rect.w / 2, r.rect.y + r.rect.h / 2];

  async function pressKeys(keys) {
    const { mods, key } = parseKeys(keys);
    for (const m of mods) await page.keyboard.down(m);
    await page.keyboard.press(key);
    for (const m of mods.reverse()) await page.keyboard.up(m);
  }
  async function stillTo(out) { // no demo cursor or ring in a still; the clip keeps them
    const c = await page.evaluate(() => { const d = window.__demo; if (!d) return null; const c = d.cursor(); d.hideCursor(); d.clearRing(); window.__vclock?.step(0); return c; });
    writeFileSync(out, await page.screenshot({ type: "png", captureBeyondViewport: false }));
    if (c?.shown) await page.evaluate((c) => window.__demo.cursorTo(c.x, c.y, 1), c);
  }
  async function pollFor(t, state, timeoutS, tick) {
    const end = Date.now() + timeoutS * 1000;
    for (;;) {
      const h = await resolve(t, { optional: true });
      if (state === "visible" ? !!h : !h) return;
      if (Date.now() > end) throw new Error(`wait_for ${state} timed out after ${timeoutS}s: ${JSON.stringify({ role: t.role, name: t.name })}`);
      await tick();
    }
  }

  const common = (extra) => ({
    rect: rectOf,
    still: stillTo,
    async navigate(to) { await page.goto(new URL(to, ctx.engineUrl).href, { waitUntil: "load" }); },
    async key(keys) { await pressKeys(keys); },
    ...extra,
  });

  // One app launch, off camera: load, dismiss first-run dialogs and toasts through the app's own controls.
  async function launch(extraMs = 0) {
    for (let attempt = 0; ; attempt++) {
      try { return await launchOnce(extraMs); }
      catch (e) { if (attempt >= 2 || !/detached Frame|Execution context was destroyed|Target closed/.test(String(e.message))) throw e; ctx.log?.(`launch retry after: ${e.message}`); } // the app navigated under us
    }
  }
  async function launchOnce(extraMs) {
    await page.goto(ctx.engineUrl, { waitUntil: "load" });
    await page.waitForSelector("#input", { timeout: 30_000 });
    await sleep(1500 + extraMs); // first paint plus the app's own startup fetches (real time; the clock is not stepping yet)
    let gates = 0;
    for (let i = 0; i < 8; i++) { // role picker, work-email prompt and friends: each has a "Skip" button; stop once none shows up
      const skip = await page.waitForFunction(() => { const b = [...document.querySelectorAll(".modal-ov button, .coach-card [data-coach-skip]")].find((x) => /^(skip|no - standard use|i.ll do it later|not now)/i.test(x.textContent.trim())); if (b) b.click(); return !!b; }, { timeout: 3000 }).catch(() => null);
      if (!skip) break;
      gates++;
      await sleep(1000);
    }
    let quiet = 0; // toasts: the app's own Dismiss control; done after 1.6 s with none showing
    let suggestions = 0; // Lucid's one-time suggestion toasts seen (and dismissed) in this launch
    for (let i = 0; i < 40 && quiet < 4; i++) {
      const left = await page.evaluate(() => {
        const t = [...document.querySelectorAll(".toast")];
        const s = t.filter((n) => /^(New:|Lucid suggests)/.test(n.querySelector(".h")?.textContent?.trim() ?? "")).length;
        t.forEach((n) => n.querySelector("button[aria-label=\"Dismiss notification\"]")?.click());
        return { n: t.length, s };
      });
      suggestions += left.s;
      quiet = left.n ? 0 : quiet + 1;
      await sleep(400);
    }
    await sleep(500);
    return suggestions + gates; // anything dismissed means the next launch may show something new (suggestions wait for the tour)
  }

  const backend = {
    name: "electron",
    frameStepped: true,
    async open(c) {
      ctx = { ...c, engineUrl: c.engineUrl ?? `http://127.0.0.1:${c.port ?? 7841}/` };
      const cdpPort = (c.port ?? 7841) + 1500;
      const profile = join(c.workDir, "chromium-profile");
      mkdirSync(profile, { recursive: true });
      chrome = spawn(CHROMIUM, [
        "--headless=new", `--remote-debugging-port=${cdpPort}`, `--user-data-dir=${profile}`, `--window-size=${c.width},${c.height}`,
        "--no-first-run", "--no-default-browser-check", "--hide-scrollbars", "--force-color-profile=srgb", "--disable-gpu", "--disable-dev-shm-usage",
        "--force-prefers-color-scheme=" + (c.theme === "light" ? "light" : "dark"), "about:blank",
      ], { stdio: ["ignore", "ignore", "ignore"] });
      const puppeteer = createRequire(join(c.repoRoot ?? REPO, "package.json"))("puppeteer-core");
      for (let i = 0; ; i++) {
        try { browser = await puppeteer.connect({ browserURL: `http://127.0.0.1:${cdpPort}`, defaultViewport: null }); break; }
        catch (e) { if (i > 60) throw new Error(`chromium CDP never came up on ${cdpPort}: ${e.message}`); await sleep(250); }
      }
      page = (await browser.pages())[0] ?? (await browser.newPage());
      cdp = await page.createCDPSession();
      await cdp.send("DOM.enable"); await cdp.send("Accessibility.enable");
      await page.emulateMediaFeatures([{ name: "prefers-color-scheme", value: c.theme === "light" ? "light" : "dark" }]);
      await page.setViewport({ width: c.width, height: c.height, deviceScaleFactor: 1 });
      await installBase();
    },
    async reset(entry) {
      if (!primed) { // real clock for the priming launches: the app's suggestion timers never fire under the frozen virtual clock
        await setMode(true); // first reset of a run: each launch shows at most one one-time suggestion (what's new, holiday theme) and the app marks it seen on show; launch until one shows none
        for (let i = 0; i < 10; i++) { const n = await launch(3000); ctx.log?.(`prime launch ${i}: ${n} dismissal(s)`); if (!n) break; }
        primed = true;
        await ctx.engine?.snapshot(); // the state every entry starts from: first-run things remembered, no chat, no sessions
      } else await ctx.engine?.restore(); // an earlier entry's chat and sessions must not leak into this one
      await setMode(!!entry.live);
      await launch();
    },
    async runSetup(steps) {
      const real = common({
        async click(t) { await page.mouse.click(...center(await resolve(t))); await sleep(200); },
        async hover(t) { await page.mouse.move(...center(await resolve(t))); await sleep(200); },
        async type(t, text) { await page.mouse.click(...center(await resolve(t))); await page.keyboard.type(text); },
        async waitFor(t, state, s) { await pollFor(t, state, s, () => sleep(100)); },
        async settle(s) { await sleep(s * 1000); },
      });
      for (const s of steps) await runStep(real, s);
    },
    async record(outMp4, o, script) {
      if (o.live) return liveRecord(outMp4, o, script);
      const fsc = await import(join(FSC_DIR(), "frame-step.mjs"));
      let s0;
      const raw = join(ctx.workDir, basename(outMp4) + ".raw.mp4"); // scratch (raw take, jpeg frames) stays under <out>/.work, never in the evidence dir
      const take = await fsc.frameStepRecord(tab, raw, { fps: o.fps, width: ctx.width, height: ctx.height, review: false, label: `parity-${ctx.side ?? "x"}` }, async (s) => {
        s0 = s;
        const stage = common({
          async click(t) { await s.click(await cssOf(await resolve(t))); },
          async hover(t) { await s.hover(await cssOf(await resolve(t))); },
          async type(t, text) { await s.type(await cssOf(await resolve(t)), text, 16); },
          async waitFor(t, state, sec) { await pollFor(t, state, sec, () => sleep(100)); }, // real-time poll, no frames: a wait on the network or the agent must not change the clip length
          async settle(sec) { await s.hold(sec); },
        });
        await script(stage);
        await s.hold(0.5); // tail so the last action's effect is on camera
      });
      // The engine encodes full-range jpeg frames as yuvj420p. A retag (-c copy plus a range flag) would relabel full-range pixel values as limited and shift the levels, so this is the one re-encode that converts them.
      await sh("ffmpeg", ["-v", "error", "-y", "-i", raw, "-vf", TV, "-c:v", "libx264", "-crf", "17", "-r", String(o.fps), "-movflags", "+faststart", outMp4]);
      await rm(raw, { force: true });
      return { frames: take.frames, fps: take.fps, seconds: take.seconds, frameStepped: true };
    },
    async close() {
      try { await browser?.close(); } catch { /* already gone */ }
      browser?.disconnect?.();
      if (chrome && chrome.exitCode === null) { chrome.kill("SIGTERM"); await sleep(300); if (chrome.exitCode === null) chrome.kill("SIGKILL"); }
    },
  };

  // Live take: wall-clock screenshots stitched at 30 fps with their real timestamps. frame_stepped is false.
  async function liveRecord(outMp4, o, script) {
    const dir = join(ctx.workDir, `${basename(outMp4)}.frames`);
    mkdirSync(dir, { recursive: true });
    const shots = [];
    let on = true;
    const t0 = Date.now();
    const loop = (async () => {
      while (on) {
        const t = Date.now();
        const buf = await page.screenshot({ type: "jpeg", quality: 90, optimizeForSpeed: true });
        const f = join(dir, `${String(shots.length).padStart(6, "0")}.jpg`);
        writeFileSync(f, buf);
        shots.push({ f, t: t - t0 });
        await sleep(Math.max(0, 1000 / o.fps - (Date.now() - t)));
      }
    })();
    const stage = common({
      async click(t) { const b = await rectOf(t); if (!b) throw new Error("target not found"); await page.mouse.click(b.x + b.w / 2, b.y + b.h / 2); },
      async hover(t) { const b = await rectOf(t); if (!b) throw new Error("target not found"); await page.mouse.move(b.x + b.w / 2, b.y + b.h / 2); },
      async type(t, text) { const b = await rectOf(t); if (!b) throw new Error("target not found"); await page.mouse.click(b.x + b.w / 2, b.y + b.h / 2); await page.keyboard.type(text, { delay: 60 }); },
      async waitFor(t, state, sec) { await pollFor(t, state, sec, () => sleep(100)); },
      async settle(sec) { await sleep(sec * 1000); },
    });
    try { await script(stage); await sleep(500); } finally { on = false; await loop; }
    const end = Date.now() - t0;
    const list = shots.map((s, i) => `file '${s.f}'\nduration ${(((shots[i + 1]?.t ?? end) - s.t) / 1000).toFixed(4)}`).join("\n");
    writeFileSync(join(dir, "list.txt"), list + `\nfile '${shots.at(-1).f}'\n`);
    await sh("ffmpeg", ["-v", "error", "-y", "-f", "concat", "-safe", "0", "-i", join(dir, "list.txt"), "-vf", "fps=" + o.fps + ",pad=ceil(iw/2)*2:ceil(ih/2)*2," + TV,
      "-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "18", "-r", String(o.fps), "-movflags", "+faststart", outMp4], { maxBuffer: 1 << 24 });
    await sh("rm", ["-rf", dir]);
    return { frames: 0, fps: o.fps, seconds: end / 1000, frameStepped: false };
  }

  return backend;
}

