// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Electron-side backend: the renderer in managed headless Chromium against an isolated QA engine. Both modes run on the
// vendored virtual clock and demo overlay (page_clock.mjs, vclock.js, overlay.js): stills mode, the default, steps the
// clock and captures no frame, and runs from a fresh clone. --video takes go through the external frame-step.mjs
// (external_video.mjs), which is not vendored and off by owner order of 2026-12-21.
import { spawn, execFile } from "node:child_process";
import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { rm } from "node:fs/promises";
import { basename, join } from "node:path";
import { createRequire } from "node:module";
import { promisify } from "node:util";
import { fileURLToPath } from "node:url";
import { pointIn, runStep, runSteps } from "./driver.mjs";
import { childEnv } from "./env.mjs";
import { loadFrameStep } from "./external_video.mjs";
import { installPageClock, isPageClockScript } from "./page_clock.mjs";
import { assertPortFree, clearStaleProfileLock, track, untrack } from "./lifecycle.mjs";

const execFileP = promisify(execFile);
const sh = (file, args, opts) => execFileP(file, args, { ...opts, env: childEnv() });
const REPO = join(fileURLToPath(import.meta.url), "..", "..", "..", "..");
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
// The external frame-stepped-capture init scripts (vclock.js, overlay.js, a --video run) both open with this header line.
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

// In-page scrolling, run with `this` = the resolved element (Runtime.callFunctionOn). Scroll offsets only, no DOM writes.
const SCROLLABLE = "(n) => /auto|scroll|overlay/.test(getComputedStyle(n).overflowY) && n.scrollHeight > n.clientHeight + 1";
/** Walks the scroll containers from the element outward. A container whose visible box does not hold the element's
 *  center needs a scroll: with apply false the first one is returned as { css (null: the page), dy } and nothing
 *  moves; with apply true every one is scrolled at once and { applied: true } is returned. null: already in view. */
export const SCROLL_PLAN = `function (apply) {
  const cssPath = ${CSS_PATH.toString()}, scrollable = ${SCROLLABLE}, root = document.scrollingElement;
  let moved = false;
  if (getComputedStyle(this).position === "fixed") return null; // laid out against the viewport: no pane scroll moves it
  for (let n = this.parentElement; n; n = n.parentElement) {
    const isRoot = n === root;
    if (!isRoot && !scrollable(n)) continue;
    const r = this.getBoundingClientRect();
    const top = isRoot ? 0 : n.getBoundingClientRect().top + n.clientTop, h = isRoot ? innerHeight : n.clientHeight;
    const mid = r.top + r.height / 2;
    if (mid >= top && mid < top + h) continue;
    const dy = Math.round(Math.max(-n.scrollTop, Math.min(n.scrollHeight - n.clientHeight - n.scrollTop, mid - (top + h / 2))));
    if (!dy) continue;
    if (!apply) return { css: isRoot ? null : cssPath(n), dy };
    n.scrollTo({ top: n.scrollTop + dy, behavior: "instant" });
    moved = true;
  }
  return moved ? { applied: true } : null;
}`;
/** The scroll container a `scroll` step's container target names: the element itself when it scrolls, else its nearest
 *  scrolling ancestor, else the page. dy null: returns its css path (null: the page). dy a number: scrolls it by dy. */
export const SCROLLER = `function (dy) {
  const cssPath = ${CSS_PATH.toString()}, scrollable = ${SCROLLABLE}, root = document.scrollingElement;
  let n = this;
  while (n && n !== root && !scrollable(n)) n = n.parentElement;
  n = n ?? root;
  if (dy === null) return n === root ? null : cssPath(n);
  n.scrollTo({ top: n.scrollTop + dy, behavior: "instant" });
  return null;
}`;

/** Resolves a target and scrolls until it is in view: plan(resolved) names the next scroll or null, scroll(step)
 *  performs it, then the target is resolved again (its rect moved). Returns the last resolution. */
export async function revealTarget(resolve, plan, scroll, max = 6) {
  let r = await resolve();
  for (let i = 0; i < max; i++) {
    const step = await plan(r);
    if (!step) break;
    await scroll(step);
    r = await resolve();
  }
  return r;
}

/** The URL a navigate step may open: `to` resolved against the run's engine URL, refused unless it stays on that origin. */
export function engineHref(to, engineUrl) {
  const base = new URL(engineUrl);
  let u;
  try { u = new URL(to, base); } catch { throw new Error(`navigate: ${JSON.stringify(to)} is not a URL or path`); }
  if (u.origin !== base.origin) throw new Error(`navigate refused: ${JSON.stringify(to)} is outside this run's engine origin ${base.origin}`);
  return u.href;
}

const TV = "scale=in_range=pc:out_range=tv,format=yuv420p"; // jpeg frames are full range; the contract is limited-range yuv420p, converted in one place
const KEY_ALIASES = { Ctrl: "Control", Cmd: "Meta", Esc: "Escape", Return: "Enter" };
const MODS = new Set(["Control", "Shift", "Alt", "Meta"]);
function parseKeys(keys) {
  const parts = keys.split("+").map((k) => KEY_ALIASES[k] ?? k);
  const key = parts.pop();
  return { mods: parts.filter((m) => MODS.has(m)), key };
}

// ---- targets: role+name through the browser's accessibility tree (CDP Accessibility.queryAXTree), selector only as a fallback ----
async function infoOf(send, node) {
  const { object } = await send("DOM.resolveNode", { backendNodeId: node });
  try {
    const r = await send("Runtime.callFunctionOn", {
      objectId: object.objectId, returnByValue: true,
      functionDeclaration: `function () { const css = (${CSS_PATH.toString()})(this); const b = this.getBoundingClientRect(); return { css, rect: { x: b.x, y: b.y, w: b.width, h: b.height } }; }`,
    });
    return { ...r.result.value, node };
  } finally { await send("Runtime.releaseObject", { objectId: object.objectId }).catch(() => {}); }
}

// CDP's answers for a node id the page has since replaced (a streaming block re-renders between two calls).
const STALE_NODE = /(Could not find|No) node with given id/;

/** A target {role, name, nth?, selector?} as { css, rect, node }, over a CDP session's send(method, params). A name
 *  equal to the target's (ignoring case and outer space) wins; substrings count only when none is. With optional, no
 *  match is null, and a node replaced mid-lookup is undefined: not found, but not known to be gone either. */
export async function resolveTarget(send, t, { optional = false } = {}) {
  const { root } = await send("DOM.getDocument", { depth: 0 });
  const { nodes } = await send("Accessibility.queryAXTree", { backendNodeId: root.backendNodeId, role: t.role });
  const norm = (s) => s.trim().toLowerCase();
  const want = norm(t.name);
  const named = nodes.filter((n) => !n.ignored && n.backendDOMNodeId && typeof n.name?.value === "string");
  const exact = named.filter((n) => norm(n.name.value) === want);
  const hits = (exact.length || t.exact ? exact : named.filter((n) => n.name.value.toLowerCase().includes(want))).map((n) => n.backendDOMNodeId);
  const found = [];
  for (const id of hits) { const i = await infoOf(send, id).catch(() => null); if (i && i.rect.w > 0 && i.rect.h > 0) found.push(i); }
  let pick = found[t.nth ?? 0], stale = false;
  if (!pick && !found.length && t.selector) { // the CSS fallback honors nth too (0-based), so a selector-only control is still addressable among several matches
    try {
      const { nodeIds } = await send("DOM.querySelectorAll", { nodeId: root.nodeId, selector: t.selector });
      const nodeId = nodeIds?.[t.nth ?? 0];
      if (nodeId) { const { node } = await send("DOM.describeNode", { nodeId }); pick = await infoOf(send, node.backendNodeId); }
    } catch (e) {
      if (!STALE_NODE.test(e.message)) throw e;
      stale = true;
    }
  }
  if (!pick) { if (optional) return stale ? undefined : null; throw new Error(`target not found: ${JSON.stringify({ role: t.role, name: t.name, nth: t.nth })}`); }
  return pick;
}

/** Polls resolve(t) until the target is visible, or gone; tick() passes the time between two looks. */
export async function pollTarget(resolve, t, state, timeoutS, tick) {
  const end = Date.now() + timeoutS * 1000;
  for (;;) {
    const h = await resolve(t, { optional: true });
    if (state === "visible" ? !!h : h === null) return; // undefined (replaced mid-lookup) settles neither state
    if (Date.now() > end) throw new Error(`wait_for ${state} timed out after ${timeoutS}s: ${JSON.stringify({ role: t.role, name: t.name })}`);
    await tick();
  }
}

export function createElectronBackend(opts = {}) {
  let browser, page, chrome, ctx, cdp, primed = false;
  let ids = new Map(); // init-script id -> source
  let primedStorage = []; // the app origin's localStorage as the priming launches left it: [key, value]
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
    if (mode) for (const [id, src] of [...ids]) if (isPageClockScript(src) || isOverlayScript(src)) await tab.removeInitScript(id);
    if (!live) await installPageClock(tab, { width: ctx.width, height: ctx.height });
    mode = want;
  }

  async function callOn(r, fn, ...args) {
    const { object } = await cdp.send("DOM.resolveNode", { backendNodeId: r.node });
    try {
      const res = await cdp.send("Runtime.callFunctionOn", { objectId: object.objectId, returnByValue: true, functionDeclaration: fn, arguments: args.map((value) => ({ value })) });
      if (res.exceptionDetails) throw new Error(res.exceptionDetails.exception?.description ?? res.exceptionDetails.text);
      return res.result.value;
    } finally { await cdp.send("Runtime.releaseObject", { objectId: object.objectId }).catch(() => {}); }
  }
  const resolve = (t, o) => resolveTarget((m, p) => cdp.send(m, p), t, o);
  const cssOf = (r) => r.css;
  const rectOf = async (t) => (await resolve(t, { optional: true }))?.rect ?? null;
  const center = (r) => pointIn(r.rect);
  const mark = ([x, y]) => `${Math.round(x)},${Math.round(y)}`;
  // The MIME type of a fixture, from its extension, for a dropped or pasted file.
  const MIME = { png: "image/png", jpg: "image/jpeg", jpeg: "image/jpeg", gif: "image/gif", webp: "image/webp", svg: "image/svg+xml", pdf: "application/pdf", txt: "text/plain", json: "application/json", csv: "text/csv" };
  const mimeOf = (f) => MIME[f.slice(f.lastIndexOf(".") + 1).toLowerCase()] ?? "application/octet-stream";
  // Real-time drag (setup and live takes): press at one point of the target's box, move in steps, release at another.
  async function dragReal(t, at, to, seconds, pace, button = "left") {
    const r = await reveal(t);
    const [x0, y0] = pointIn(r.rect, at), [x1, y1] = pointIn(r.rect, to);
    const n = Math.max(1, Math.round(seconds * 30));
    await page.mouse.move(x0, y0);
    await page.mouse.down({ button });
    try {
      for (let i = 1; i <= n; i++) { await page.mouse.move(x0 + ((x1 - x0) * i) / n, y0 + ((y1 - y0) * i) / n); if (pace) await sleep(1000 / 30); }
    } finally { await page.mouse.up({ button }); }
  }
  // A DataTransfer carrying one fixture file, built in-page from its bytes. `this` is the target element.
  const FILE_TRANSFER = `function (b64, name, type) {
    const bin = atob(b64), arr = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) arr[i] = bin.charCodeAt(i);
    const dt = new DataTransfer(); dt.items.add(new File([arr], name, { type }));
    return dt;
  }`;
  // Drops a fixture file onto the target by dispatching the drag-and-drop data transfer. No host drag.
  async function dropFile(r, file) {
    const buf = readFileSync(file);
    await callOn(r, `function (b64, name, type) {
      const dt = (${FILE_TRANSFER}).call(this, b64, name, type);
      const b = this.getBoundingClientRect(), cx = b.left + b.width / 2, cy = b.top + b.height / 2;
      for (const kind of ["dragenter", "dragover", "drop"]) {
        const ev = new DragEvent(kind, { bubbles: true, cancelable: true, clientX: cx, clientY: cy });
        Object.defineProperty(ev, "dataTransfer", { value: dt });
        this.dispatchEvent(ev);
      }
      return true;
    }`, buf.toString("base64"), basename(file), mimeOf(file));
  }
  // Pastes text or a fixture image into the target through a synthetic clipboard event. Never the host clipboard.
  // A browser inserts nothing for a synthetic event, so text nobody cancels is then inserted into the focused target.
  async function pasteInto(r, data) {
    if (data.file) {
      const buf = readFileSync(data.file);
      await callOn(r, `function (b64, name, type) {
        const dt = (${FILE_TRANSFER}).call(this, b64, name, type);
        this.focus?.();
        const ev = new ClipboardEvent("paste", { bubbles: true, cancelable: true });
        Object.defineProperty(ev, "clipboardData", { value: dt });
        this.dispatchEvent(ev);
        return true;
      }`, buf.toString("base64"), basename(data.file), mimeOf(data.file));
    } else {
      const outcome = await callOn(r, `function (text) {
        this.focus?.();
        const dt = new DataTransfer(); dt.setData("text/plain", text);
        const ev = new ClipboardEvent("paste", { bubbles: true, cancelable: true });
        Object.defineProperty(ev, "clipboardData", { value: dt });
        if (!this.dispatchEvent(ev)) return "handled";
        return this.contains(this.getRootNode().activeElement) ? "insert" : "unfocused";
      }`, data.text);
      if (outcome === "unfocused") throw new Error("paste: the target did not take focus, so its text cannot be inserted");
      if (outcome === "insert") await cdp.send("Input.insertText", { text: data.text });
    }
  }
  const eachKey = (keys) => { const { mods, key } = parseKeys(keys); return [...mods, key]; };
  // A target below the fold or scrolled out of its pane is brought into view before the pointer goes to it.
  // film(css, dy, seconds) records one container scroll; without it the scrolls are applied at once (setup, live takes).
  const reveal = (t, film, seconds = 0.6) => revealTarget(() => resolve(t), (r) => callOn(r, SCROLL_PLAN, !film), film ? (st) => film(st.css, st.dy, seconds) : async () => {});
  async function scrollStep({ target, container, dy, seconds = 0.6 }, film) {
    if (target) return void (await reveal(target, film, seconds));
    if (film) return film(container ? await callOn(await resolve(container), SCROLLER, null) : null, dy, seconds);
    if (container) await callOn(await resolve(container), SCROLLER, dy);
    else await page.evaluate((d) => document.scrollingElement.scrollTo({ top: document.scrollingElement.scrollTop + d, behavior: "instant" }), dy);
  }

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
  const pollFor = (t, state, timeoutS, tick) => pollTarget(resolve, t, state, timeoutS, tick);

  // A flat accessible-tree snapshot for `inspect`: every role-bearing element with its accessible name and whether it
  // is visible and in the viewport. Approximate (it reads ARIA and the obvious name sources, not the full name
  // algorithm), which is enough to steer a fix; reduceTree filters and caps it.
  async function snapshotTree() {
    return page.evaluate(() => {
      const roleOf = (el) => {
        const explicit = el.getAttribute("role");
        if (explicit) return explicit.trim().split(/\s+/)[0];
        const t = el.tagName, it = (el.getAttribute("type") || "text").toLowerCase();
        if (t === "BUTTON") return "button";
        if (t === "A") return el.hasAttribute("href") ? "link" : "";
        if (t === "SELECT") return "combobox";
        if (t === "TEXTAREA") return "textbox";
        if (t === "INPUT") return ({ search: "searchbox", checkbox: "checkbox", radio: "radio", range: "slider", button: "button", submit: "button", number: "spinbutton" })[it] ?? (["hidden"].includes(it) ? "" : "textbox");
        if (/^H[1-6]$/.test(t)) return "heading";
        if (t === "NAV") return "navigation"; if (t === "MAIN") return "main"; if (t === "HEADER") return "banner";
        if (t === "ASIDE") return "complementary"; if (t === "FOOTER") return "contentinfo"; if (t === "FORM") return "form";
        return "";
      };
      const nameOf = (el) => (el.getAttribute("aria-label") || el.getAttribute("placeholder") || el.getAttribute("alt") || el.getAttribute("title") || el.textContent || "").trim().replace(/\s+/g, " ").slice(0, 120);
      const out = [];
      for (const el of document.querySelectorAll("*")) {
        const role = roleOf(el);
        if (!role) continue;
        const r = el.getBoundingClientRect(), cs = getComputedStyle(el);
        const visible = r.width > 0 && r.height > 0 && cs.visibility !== "hidden" && cs.display !== "none";
        const inViewport = visible && r.bottom > 0 && r.right > 0 && r.top < innerHeight && r.left < innerWidth;
        out.push({ role, name: nameOf(el), visible, inViewport });
        if (out.length >= 3000) break; // reduceTree caps the kept nodes; this only bounds the raw walk
      }
      return out;
    });
  }

  const common = (extra) => ({
    rect: rectOf,
    still: stillTo,
    async navigate(to) { await page.goto(engineHref(to, ctx.engineUrl), { waitUntil: "load" }); },
    async key(keys) { await pressKeys(keys); },
    async keyDown(keys) { for (const k of eachKey(keys)) await page.keyboard.down(k); },
    async keyUp(keys) { for (const k of eachKey(keys).reverse()) await page.keyboard.up(k); },
    // Shared across stages; a following settle advances the clock in stepped mode so the still catches the result.
    async upload(t, files) { await cdp.send("DOM.setFileInputFiles", { files, backendNodeId: (await resolve(t)).node }); },
    async drop(t, file) { await dropFile(await reveal(t), file); },
    async paste(t, data) { await pasteInto(await reveal(t), data); },
    async wheel(t, { dy, dx = 0, at }) { const r = await reveal(t); const [x, y] = pointIn(r.rect, at); await cdp.send("Input.dispatchMouseEvent", { type: "mouseWheel", x, y, deltaX: dx, deltaY: dy }); },
    async resize(width, height) { await page.setViewport({ width, height, deviceScaleFactor: 1 }); await sleep(200); },
    ...extra,
  });

  // Puts the app origin's web storage back to what the priming left, so no entry sees what another one stored. Done on a
  // page of that origin that runs no app code: a running app would write its own state back.
  async function restoreStorage() {
    await page.goto(new URL("/__parity_blank", ctx.engineUrl).href, { waitUntil: "load" });
    await page.evaluate((items) => { localStorage.clear(); sessionStorage.clear(); for (const [k, v] of items) localStorage.setItem(k, v); }, primedStorage);
  }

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
      clearStaleProfileLock(profile); // a killed run's lock; throws naming the PID when that Chromium is still alive
      rmSync(profile, { recursive: true, force: true }); // an earlier run's web storage must not leak into this one
      mkdirSync(profile, { recursive: true });
      await assertPortFree(cdpPort, "Chromium debugging");
      chrome = track(spawn(CHROMIUM, [
        "--headless=new", `--remote-debugging-port=${cdpPort}`, `--user-data-dir=${profile}`, `--window-size=${c.width},${c.height}`,
        "--no-first-run", "--no-default-browser-check", "--hide-scrollbars", "--force-color-profile=srgb", "--disable-gpu", "--disable-dev-shm-usage",
        "--force-prefers-color-scheme=" + (c.theme === "light" ? "light" : "dark"), "about:blank",
      ], { stdio: ["ignore", "ignore", "ignore"], env: childEnv() })); // allow list only (env.mjs)
      chrome.once("exit", () => untrack(chrome));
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
        primedStorage = await page.evaluate(() => Object.entries(localStorage));
        await ctx.engine?.snapshot(); // the state every entry starts from: first-run things remembered, no chat, no sessions
      } else await ctx.engine?.restore(); // an earlier entry's chat and sessions must not leak into this one
      await setMode(!!entry.live);
      await restoreStorage();
      await page.setViewport({ width: ctx.width, height: ctx.height, deviceScaleFactor: 1 }); // a prior entry's resize must not leak into this one
      await launch();
    },
    async runSetup(steps, ctx = {}) {
      const real = common({
        async click(t, at) { await page.mouse.click(...pointIn((await reveal(t)).rect, at)); await sleep(200); },
        async hover(t, at) { await page.mouse.move(...pointIn((await reveal(t)).rect, at)); await sleep(200); },
        async drag(t, at, to, seconds, button) { await dragReal(t, at, to, seconds, false, button); },
        async type(t, text) { await page.mouse.click(...center(await reveal(t))); await page.keyboard.type(text); },
        async scroll(o) { await scrollStep(o); },
        async waitFor(t, state, s) { await pollFor(t, state, s, () => sleep(100)); },
        async settle(s) { await sleep(s * 1000); },
      });
      await runSteps(real, steps, undefined, console.error, ctx);
    },
    /** Stills mode: runs the script against the page and records nothing (no frames, no ffmpeg, no record slot). */
    async walk(o, script) {
      if (o.live) { await script(liveStage()); await sleep(500); return; }
      if (!(await page.evaluate(() => !!(window.__vclock && window.__demo)))) throw new Error("stills: the page has no virtual clock (reset must run before walk)");
      await script(steppedStage(clockOnly(o.fps), o.fps));
    },
    /** Read-only: runs the entry's steps up to `upto` (default: until one fails, or all), then dumps the reduced tree.
     *  Takes no still. Returns { failed: { index, step, error } | null, tree: [{ role, name, visible, inViewport }] }. */
    async inspectEntry({ steps, upto, fixtureDir, live }) {
      const stage = live ? liveStage() : steppedStage(clockOnly(ctx.fps), ctx.fps); // as walk: a live entry's page has no virtual clock
      const limit = upto === undefined ? steps.length : Math.min(upto, steps.length);
      let failed = null;
      for (let i = 0; i < limit; i++) {
        try { await runStep(stage, steps[i], () => {}, { fixtureDir }); }
        catch (e) { failed = { index: i, step: steps[i], error: String(e?.message ?? e).split("\n")[0] }; break; }
      }
      return { failed, tree: await snapshotTree() };
    },
    async record(outMp4, o, script) {
      if (o.live) return liveRecord(outMp4, o, script);
      const fsc = await loadFrameStep();
      let s0;
      const raw = join(ctx.workDir, basename(outMp4) + ".raw.mp4"); // scratch (raw take, jpeg frames) stays under <out>/.work, never in the evidence dir
      const take = await fsc.frameStepRecord(tab, raw, { fps: o.fps, width: ctx.width, height: ctx.height, review: false, label: `parity-${ctx.side ?? "x"}` }, async (s) => {
        s0 = s;
        const stage = steppedStage(s, o.fps);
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
    const stage = liveStage();
    try { await script(stage); await sleep(500); } finally { on = false; await loop; }
    const end = Date.now() - t0;
    const list = shots.map((s, i) => `file '${s.f}'\nduration ${(((shots[i + 1]?.t ?? end) - s.t) / 1000).toFixed(4)}`).join("\n");
    writeFileSync(join(dir, "list.txt"), list + `\nfile '${shots.at(-1).f}'\n`);
    await sh("ffmpeg", ["-v", "error", "-y", "-f", "concat", "-safe", "0", "-i", join(dir, "list.txt"), "-vf", "fps=" + o.fps + ",pad=ceil(iw/2)*2:ceil(ih/2)*2," + TV,
      "-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "18", "-r", String(o.fps), "-movflags", "+faststart", outMp4], { maxBuffer: 1 << 24 });
    await rm(dir, { recursive: true, force: true });
    return { frames: 0, fps: o.fps, seconds: end / 1000, frameStepped: false };
  }
  function liveStage() {
    return common({
      async click(t, at) { await page.mouse.click(...pointIn((await reveal(t)).rect, at)); },
      async hover(t, at) { await page.mouse.move(...pointIn((await reveal(t)).rect, at)); },
      async drag(t, at, to, seconds, button) { await dragReal(t, at, to, seconds, true, button); },
      async type(t, text) { await page.mouse.click(...center(await reveal(t))); await page.keyboard.type(text, { delay: 60 }); },
      async scroll(o) { await scrollStep(o); if (!o.target) await sleep((o.seconds ?? 0.6) * 1000); },
      async waitFor(t, state, sec) { await pollFor(t, state, sec, () => sleep(100)); },
      async settle(sec) { await sleep(sec * 1000); },
    });
  }

  // The stage of a take on the virtual clock. s is the frame-stepped-capture session (every clock step is a frame of the
  // clip) or clockOnly() (stills mode: the same clock steps, no frames).
  function steppedStage(s, fps) {
    const film = (css, dy, seconds) => { ctx.log?.(`scroll ${css ?? "page"} by ${dy} px`); return s.scroll(dy, seconds, css); }; // the clock is stepped while the container scrolls
    // Pointer actions at a point of the target's box (canvas, 3D): the demo cursor glides there while the clock is stepped, then real CDP input lands.
    const glide = async ([x, y], seconds = 0.8) => { await page.evaluate((x, y, ms) => window.__demo.cursorTo(x, y, ms), x, y, seconds * 1000); await s.hold(seconds); };
    return common({
      async click(t, at) {
        const r = await reveal(t, film);
        if (!at) return s.click(cssOf(r));
        const p = pointIn(r.rect, at);
        ctx.log?.(`click at ${mark(p)}`);
        await glide(p);
        await page.evaluate((x, y) => window.__demo.ripple(x, y), ...p);
        await page.mouse.click(...p);
      },
      async hover(t, at) {
        const r = await reveal(t, film);
        if (!at) return s.hover(cssOf(r));
        const p = pointIn(r.rect, at);
        await glide(p);
        await page.mouse.move(...p);
      },
      async drag(t, at, to, seconds, button = "left") {
        const r = await reveal(t, film);
        const [x0, y0] = pointIn(r.rect, at), [x1, y1] = pointIn(r.rect, to);
        const n = Math.max(1, Math.round(seconds * fps));
        ctx.log?.(`drag ${mark([x0, y0])} to ${mark([x1, y1])} with the ${button} button in ${n} steps`);
        await glide([x0, y0]);
        await page.mouse.move(x0, y0);
        await page.mouse.down({ button });
        try {
          for (let i = 1; i <= n; i++) { // one pointer move per clock step
            const p = [x0 + ((x1 - x0) * i) / n, y0 + ((y1 - y0) * i) / n];
            await page.mouse.move(...p);
            await page.evaluate((x, y) => window.__demo.cursorTo(x, y, 1), ...p);
            await s.hold(1 / fps);
          }
        } finally { await page.mouse.up({ button }); }
      },
      async type(t, text) { await s.type(await cssOf(await reveal(t, film)), text, 16); },
      async scroll(o) { await scrollStep(o, film); },
      async waitFor(t, state, sec) { await pollFor(t, state, sec, async () => { await page.evaluate((ms) => window.__vclock.step(ms), 1000 / fps); await sleep(1000 / fps); }); }, // the page clock advances one frame per poll so a timer-driven panel can satisfy the wait
      async settle(sec) { await s.hold(sec); },
    });
  }

  // Stills mode: the virtual clock advances in the same 1/fps steps as a frame-stepped take, and no frame is captured.
  // Each step is followed by a real 1/fps pause, so the engine's replies and the compositor get the wall time the
  // manifest's settles name, while animations and timers stand at the same virtual instant on every run.
  function clockOnly(fps) {
    const ms = 1000 / fps, MOVE_MS = 800; // pointer travel, as in frame-step.mjs, so a still sits at the same virtual time as the clip's did
    const steps = async (n) => { for (let i = 0; i < n; i++) { await page.evaluate((ms) => window.__vclock.step(ms), ms); await sleep(ms); } };
    const nFor = (t) => Math.max(1, Math.ceil(t / ms - 1e-9));
    const moveTo = async (sel) => {
      const p = await page.evaluate((sel) => window.__demo.center(sel), sel);
      if (!p) throw new Error(`${sel}: not found or outside the viewport (scroll to it first)`);
      await steps(nFor(MOVE_MS));
      return p;
    };
    const click = async (sel) => { const p = await moveTo(sel); await page.mouse.click(p.x, p.y); };
    return {
      hold: (seconds) => steps(Math.round(seconds * fps)),
      click,
      async hover(sel) { const p = await moveTo(sel); await page.mouse.move(p.x, p.y); },
      async type(sel, text, cps = 12) {
        await click(sel);
        let owed = 0;
        for (const ch of String(text)) { await page.keyboard.type(ch); owed += fps / cps; const n = Math.floor(owed); owed -= n; await steps(n); }
      },
      async scroll(dy, seconds = 1, sel = null) {
        await page.evaluate((sel, dy) => { const n = sel ? document.querySelector(sel) : document.scrollingElement; n.scrollTo({ top: n.scrollTop + dy, behavior: "instant" }); }, sel, dy);
        await steps(nFor(seconds * 1000));
      },
    };
  }

  return backend;
}

