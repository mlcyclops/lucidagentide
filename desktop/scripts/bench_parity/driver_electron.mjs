// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Electron driver for the parity bench: drives the packaged app over the Chromium DevTools protocol, using
// real input (Input.dispatchKeyEvent, Input.dispatchMouseEvent) for everything a user does. Contract and the
// meaning of every signal: desktop/scripts/bench_parity/DRIVER.md.

import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { VIEWS, vizStateError } from "./views_electron.mjs";

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const withTimeout = (p, ms, what) => Promise.race([p, new Promise((_, rej) => setTimeout(() => rej(new Error(`timeout after ${ms} ms: ${what}`)), ms))]);

/** A deterministic transcript: alternating user and assistant messages, prose plus a fenced code block per answer. */
export function defaultTranscript(count = 520) {
  const out = [];
  for (let i = 0; i < count; i++) {
    if (i % 2 === 0) out.push({ role: "user", text: `Question ${i / 2 + 1}: how does module ${i} handle retries and back-off when the upstream is slow?` });
    else out.push({ role: "assistant", text: `Answer ${(i + 1) / 2}. The retry loop doubles the delay up to a cap and gives up after three tries.\n\n\`\`\`ts\nexport function retry${i}(attempt: number): number {\n  return attempt < 3 ? retry${i}(attempt + 1) : attempt;\n}\n\`\`\`\n\nMore prose about item ${i}: the caller owns the budget and the loop never sleeps past it.` });
  }
  return out;
}

// What the page shows while a first-run flow is up. Runs in the page; returns the centre of the control to press.
function firstRunGate() {
  const shown = (e) => e && e.offsetParent !== null;
  const centre = (name, e) => { const r = e.getBoundingClientRect(); return { name, x: r.left + r.width / 2, y: r.top + r.height / 2 }; };
  let e = document.querySelector("#roleGateSkip");
  if (shown(e)) return centre("role", e);
  e = document.querySelector("#emailGateSkip");
  if (shown(e)) return centre("email", e);
  e = [...document.querySelectorAll(".modal .gov-choice")].find((b) => /No - standard use/.test(b.innerText));
  if (shown(e)) return centre("cui", e);
  e = document.querySelector("[data-prov=later]");
  if (shown(e)) return centre("provider", e);
  e = document.querySelector("[data-coach-skip]");
  if (shown(e)) return centre("tour", e);
  return null;
}

// Runs in the page, at document start. Stamps window.__fmp = { at: epoch ms of the first animation frame after the main view
// was held, late: true when the view was already held when the hook ran (the stamp would then be the driver's first look) }.
function installFmpHook(origin) {
  if (location.origin !== origin || window.__fmp !== undefined) return;
  window.__fmp = null;
  const held = () => { const i = document.querySelector("#input"); return !!i && i.offsetParent !== null && document.querySelectorAll(".rail-btn").length >= 5 && !!document.querySelector("#sessList"); };
  const late = held();
  let armed = false;
  const look = () => {
    if (window.__fmp || armed || !held()) return;
    armed = true;
    mo.disconnect();
    requestAnimationFrame((t) => { window.__fmp = { at: performance.timeOrigin + t, late }; });
  };
  const mo = new MutationObserver(look);
  mo.observe(document, { subtree: true, childList: true, attributes: true });
  look();
}

export function createDriver(options = {}) {
  let emptyProfile = true;
  const driver = {
    name: "electron",
    definitions: {
      frameSource: "requestAnimationFrame callback timestamps in the document that owns the view (main-thread frame start at vsync while the page is visible; not display presentation time); intervals between consecutive callbacks.",
      keyToPaint: "From the keydown event timestamp (browser process, created from the CDP key event) to a MessageChannel message posted inside the next animation frame, so after that frame's main-thread work; excludes raster, GPU and scan-out; checks the character was in the textarea.",
      firstMeaningfulPaint: "Page clock: requestAnimationFrame timestamp of the first animation frame after the main view (composer visible, five rail buttons, session list) was first present, caught by a DOM observer installed at document start; main-thread frame start, not display presentation; independent of when the driver attached.",
      interactive: "Timestamp of the input event produced by a real key press (CDP Input.dispatchKeyEvent after a real click) in the main composer on a primed profile; the driver polls every 10 ms and then needs a click and a key dispatch, so it can read late by the poll interval plus a few CDP round trips (single-digit to low tens of ms); no first-run dialogs are in a measured launch.",
    },
    capabilities: { paint: true, interactive: true, views: true, frames: true, input: true, scroll: true },

    // The caller (Core) owns HOME and the XDG directories and gives the app an allowlisted environment: this spec only adds.
    launchSpec({ appCmd, workDir, port, cdpPort }) {
      const userData = join(workDir, "userdata");
      // main.ts:123 makes Electron write to <user-data-dir>-<port>; absent means the priming launch on an empty profile.
      emptyProfile = !existsSync(`${userData}-${port}`);
      const args = [...appCmd.slice(1), `--remote-debugging-port=${cdpPort}`, `--user-data-dir=${userData}`];
      if (options.ozonePlatform) args.push(`--ozone-platform=${options.ozonePlatform}`);
      return { cmd: appCmd[0], args, env: { LUCID_PORT: String(port) } };
    },

    async attach({ pid, port, cdpPort, logPath, workDir }) {
      let appHome = "";
      for (const end = Date.now() + 5000; !appHome && Date.now() < end; await sleep(20)) { // empty until the child has exec'd
        try { appHome = (readFileSync(`/proc/${pid}/environ`, "utf8").split("\0").find((e) => e.startsWith("HOME=")) ?? "").slice(5); } catch { /* not readable yet */ }
      }
      if (!appHome) appHome = workDir; // Core sets HOME to the data dir; Electron can overwrite its own environ block, which then reads back empty
      const { default: puppeteer } = await import("puppeteer-core");
      const base = `http://127.0.0.1:${cdpPort}`;
      let wsUrl = null;
      for (const end = Date.now() + 60_000; !wsUrl && Date.now() < end;) {
        try { wsUrl = (await (await fetch(`${base}/json/version`)).json()).webSocketDebuggerUrl; } catch { await sleep(20); }
      }
      if (!wsUrl) throw new Error(`no DevTools endpoint on ${base} within 60 s (does the build refuse --remote-debugging-port?)${logPath ? `; app log: ${logPath}` : ""}`);
      const browser = await puppeteer.connect({ browserWSEndpoint: wsUrl, defaultViewport: null });
      const origin = `http://127.0.0.1:${port}`;

      const state = { page: null, frameTarget: null, seedTitle: null, keyHook: false, seeded: false, detached: false, emptyProfile };
      const hooked = new WeakSet();
      const hook = async (p) => {
        if (hooked.has(p)) return;
        hooked.add(p);
        await p.evaluateOnNewDocument(installFmpHook, origin); // every later document of this page (load, reload) from its first line
        await p.evaluate(installFmpHook, origin); // the current document, in case it already exists
      };
      // Before anything navigates to the app: hook every page that exists and every one created later.
      for (const p of await browser.pages()) await hook(p);
      browser.on("targetcreated", (t) => { t.page().then((p) => p && hook(p)).catch(() => {}); });
      const findPage = async () => {
        for (const end = Date.now() + 60_000; Date.now() < end;) {
          const p = (await browser.pages()).find((x) => x.url().startsWith(origin));
          if (p) return p;
          await sleep(10);
        }
        throw new Error(`no window showing ${origin} within 60 s`);
      };
      state.page = await findPage();
      const page = () => state.page;

      const s = {
        get page() { return state.page; },
        sleep,

        // A real mouse click at the centre of the element.
        async click(sel, timeout = 15_000) {
          await s.clearToasts(); // a toast sits over the top-right controls and takes the click
          for (let attempt = 0; ; attempt++) {
            const h = await page().waitForSelector(sel, { visible: true, timeout });
            try { await h.click(); return; } catch (e) {
              if (attempt >= 5 || !/not clickable|detached|no box/i.test(String(e.message))) throw e; // re-rendered under us
              await sleep(100);
            } finally { await h.dispose().catch(() => {}); }
          }
        },
        async clickText(sel, text) {
          const h = await page().evaluateHandle((q, t) => [...document.querySelectorAll(q)].find((e) => e.offsetParent !== null && e.innerText.trim() === t), sel, text);
          const el = h.asElement();
          if (!el) throw new Error(`no visible ${sel} with text ${text}`);
          await el.click();
          await h.dispose();
        },
        async waitSel(sel, timeout = 15_000) { await page().waitForSelector(sel, { visible: true, timeout }); },
        async pressKey(key) { await page().keyboard.press(key); },
        async setSearch(q) { await page().evaluate((x) => history.replaceState(null, "", `/${x}`), q); },
        async clearToasts() {
          for (let i = 0; i < 5; i++) {
            const closes = await page().evaluateHandle(() => [...document.querySelectorAll("#toasts button")].filter((b) => b.offsetParent !== null && b.innerText.trim() === ""));
            const props = await closes.getProperties();
            const els = [...props.values()].map((x) => x.asElement()).filter(Boolean);
            if (!els.length) { await closes.dispose(); return; }
            await els[0].click().catch(() => {});
            await closes.dispose();
            await sleep(250);
          }
        },

        /** The first-run chain on an empty profile: role, work email, CUI question, provider, tour. Real clicks. */
        async dismissFirstRun() {
          const handled = [];
          let last = { name: "", t: 0 };
          let quietSince = null;
          const t0 = Date.now();
          for (;;) {
            if (Date.now() - t0 > 60_000) throw new Error(`first-run flow did not settle in 60 s (handled: ${handled.join(",")})`);
            const g = await page().evaluate(firstRunGate).catch(() => null);
            if (g) {
              if (!(last.name === g.name && Date.now() - last.t < 700)) {
                await page().mouse.click(g.x, g.y);
                last = { name: g.name, t: Date.now() };
                handled.push(g.name);
              }
              quietSince = null;
              await sleep(30);
              continue;
            }
            quietSince ??= Date.now();
            // Cold: the tour is the last step of the chain; warm profiles have none of it.
            if (handled.includes("tour") || Date.now() - quietSince > (handled.length ? 4000 : 1500)) return handled;
            await sleep(40);
          }
        },

        /**
         * Epoch ms of the first frame that shows the main view, from the page's own clock. The hook installed at document
         * start (installFmpHook) watches DOM changes; the frame it stamps is the first requestAnimationFrame after the
         * content test (composer visible, five rail buttons, session list) first held. Paint Timing and Largest Contentful
         * Paint are not used: Chromium stamps them from compositor presentation feedback, which Hyprland on a headless
         * (FALLBACK) output does not send, so they never exist on such a host (DRIVER.md section 4).
         */
        async firstMeaningfulPaint() {
          const end = Date.now() + 60_000;
          for (;;) {
            if (Date.now() > end) throw new Error("timeout after 60000 ms: first meaningful paint (the main view never showed a frame)");
            try {
              state.page = await findPage();
              await hook(state.page);
              const r = await state.page.evaluate(() => window.__fmp ?? null);
              if (r) {
                if (r.late) throw Object.assign(new Error("the driver attached after the main view was already shown, so its first frame is unknown"), { lateAttach: true });
                return r.at;
              }
            } catch (e) {
              if (e.lateAttach) throw e;
              // the document was replaced while waiting (load, reload)
            }
            await sleep(15);
          }
        },

        /**
         * Epoch ms at which a real key press, dispatched over CDP, landed in the main composer (the input event's own
         * timestamp). Primed profile: no bench-side waiting, a 10 ms poll then click and key. Empty profile (the one
         * unmeasured priming launch): the first-run chain runs first, with its quiet waits.
         */
        async interactive() {
          const t0 = Date.now();
          const gates = [];
          if (state.emptyProfile) gates.push(...(await s.dismissFirstRun()));
          for (;;) {
            if (Date.now() - t0 > 90_000) throw new Error("the composer never accepted a key press in 90 s");
            const r = await page().evaluate(() => { const i = document.querySelector("#input"); if (!i || i.offsetParent === null || document.querySelector(".modal")) return null; const b = i.getBoundingClientRect(); return { x: b.left + b.width / 2, y: b.top + b.height / 2 }; }).catch(() => null);
            if (!r) { if (state.emptyProfile) gates.push(...(await s.dismissFirstRun())); else await sleep(10); continue; }
            await page().evaluate(() => { window.__landed = null; document.querySelector("#input").addEventListener("input", (e) => { window.__landed ??= performance.timeOrigin + e.timeStamp; }, { once: true }); });
            await page().mouse.click(r.x, r.y);
            await page().keyboard.press("x");
            const at = await page().evaluate(() => (document.querySelector("#input").value.endsWith("x") ? window.__landed : null));
            await page().keyboard.press("Backspace");
            if (at) { s.firstRun = gates; return at; }
            await sleep(100); // a late dialog or toast took the key; look again
          }
        },

        listViews: () => VIEWS.map(({ id, label, evidence }) => ({ id, label, evidence })),

        /** t0 = pointerdown of the opening click (browser event time); t1 = first frame (rAF) with the view ready. */
        async timedOpen(view) {
          await view.prepare?.(s);
          await s.clearToasts();
          await sleep(300);
          let t0; let t1;
          if (view.frame) {
            await page().evaluate(() => { window.__t0 = null; addEventListener("pointerdown", (e) => { window.__t0 = performance.timeOrigin + e.timeStamp; }, { capture: true, once: true }); });
            await view.trigger(s);
            for (const end = Date.now() + 30_000; ;) {
              if (Date.now() > end) throw new Error(`${view.id}: no document in ${view.frame.iframe}`);
              try {
                const f = page().frames().find((x) => x.url().includes("/api/preview/serve") && decodeURIComponent(x.url()).includes(view.frame.match));
                if (f) {
                  t1 = await withTimeout(f.evaluate(() => new Promise((res) => {
                    // The game document is sandboxed (opaque origin), so the Paint Timing API reports nothing: take the
                    // first animation frame in which its body has a box and its canvas (when it has one) is sized.
                    const tick = (ts) => {
                      const b = document.body; const c = document.querySelector("canvas");
                      if (b && b.getBoundingClientRect().height > 0 && (!c || c.width > 0)) res(performance.timeOrigin + ts);
                      else requestAnimationFrame(tick);
                    };
                    requestAnimationFrame(tick);
                  })), 20_000, "game frame");
                  state.frameTarget = f;
                  break;
                }
              } catch { /* frame replaced while loading */ }
              await sleep(10);
            }
            t0 = await page().evaluate(() => window.__t0);
          } else {
            await page().evaluate((cfg) => {
              const o = (window.__ov = { t0: null });
              addEventListener("pointerdown", (e) => { o.t0 ??= performance.timeOrigin + e.timeStamp; }, { capture: true, once: true });
              const vis = (e) => !!e && !e.hidden && e.getBoundingClientRect().width > 0 && e.getBoundingClientRect().height > 0;
              const ok = () => {
                if (cfg.min ? document.querySelectorAll(cfg.sel).length < cfg.min : !vis(document.querySelector(cfg.sel))) return false;
                if (cfg.canvas) { const c = document.querySelector(cfg.canvas); if (!vis(c) || !(c.width > 0)) return false; }
                if (cfg.gone) { const g = document.querySelector(cfg.gone); if (g && !g.hidden && g.offsetParent !== null) return false; }
                return true;
              };
              o.p = new Promise((res, rej) => {
                const dl = performance.now() + 30_000;
                const tick = (ts) => {
                  if (o.t0 != null && ok()) return res(performance.timeOrigin + ts);
                  if (performance.now() > dl) return rej(new Error("view never became ready"));
                  requestAnimationFrame(tick);
                };
                requestAnimationFrame(tick);
              });
            }, view.ready);
            await view.trigger(s);
            t1 = await withTimeout(page().evaluate(() => window.__ov.p), 35_000, `${view.id} ready`);
            t0 = await page().evaluate(() => window.__ov.t0);
          }
          if (t0 == null) throw new Error(`${view.id}: the opening click was not seen by the page`);
          if (view.viz) {
            const reported = await page().evaluate(() => ({
              view: document.querySelector("#vizView [data-viz-view][aria-pressed=true]")?.dataset.vizView ?? null,
              style: document.querySelector("#vizView [data-viz-style][aria-pressed=true]")?.dataset.vizStyle ?? null,
            }));
            const err = vizStateError(view, reported);
            if (err) throw new Error(err);
          }
          return { openMs: t1 - t0 };
        },

        async openView(id) {
          const v = VIEWS.find((x) => x.id === id);
          if (!v) throw new Error(`unknown view ${id}`);
          return v.open(s);
        },
        async closeView(id) {
          const v = VIEWS.find((x) => x.id === id);
          if (!v) throw new Error(`unknown view ${id}`);
          await v.close(s);
          state.frameTarget = null;
        },

        /** Frame intervals (ms between requestAnimationFrame callbacks) in the document that owns the open view. */
        async sampleFrames(seconds) {
          const target = state.frameTarget ?? page();
          return withTimeout(target.evaluate((sec) => new Promise((res) => {
            const a = []; let last = null; const end = performance.now() + sec * 1000;
            const f = (ts) => { if (last != null) a.push(ts - last); last = ts; if (ts < end) requestAnimationFrame(f); else res(a); };
            requestAnimationFrame(f);
          }), seconds), seconds * 1000 + 10_000, "no frame callbacks (window hidden or occluded?)");
        },

        /** Write a transcript into the isolated HOME's omp session store, then open it by a real click on its row. */
        async seedTranscript(count = 520) {
          if (!(count >= 400)) throw new Error(`seedTranscript needs at least 400 messages (the chat renders a tail page of 400), got ${count}`);
          // Mixed prose and code: every fourth message of the assistant gets a fenced block unless it already has one (deterministic).
          const msgs = defaultTranscript(count).map((m, i) => (m.role === "assistant" && i % 4 === 3 && !m.text.includes("```") ? { ...m, text: `${m.text}\n\n\`\`\`ts\nexport function step${i}(input: string): string {\n  return input.trim().toLowerCase();\n}\n\`\`\`` } : m));
          const ws = await page().evaluate(() => JSON.parse(localStorage.getItem("lucid.workspace") || "{}").current);
          if (!ws) throw new Error("the page has no current workspace yet");
          const slug = `--${ws.replace(/^[\\/]+|[\\/]+$/g, "").replace(/[\\/:]+/g, "-")}--`;
          const dir = join(appHome, ".omp", "agent", "sessions", slug);
          mkdirSync(dir, { recursive: true });
          const id = "benchseed00000001";
          const t = new Date("2026-12-21T00:00:00.000Z").getTime();
          const lines = [JSON.stringify({ type: "session", version: 3, id, timestamp: new Date(t).toISOString(), cwd: ws })];
          let parent = null;
          msgs.forEach((m, i) => {
            const mid = (i + 1).toString(16).padStart(8, "0");
            lines.push(JSON.stringify({ type: "message", id: mid, parentId: parent, timestamp: new Date(t + i * 1000).toISOString(), message: { role: m.role, content: [{ type: "text", text: m.text }], timestamp: t + i * 1000 } }));
            parent = mid;
          });
          writeFileSync(join(dir, `2026-12-21T00-00-00-000Z_${id}.jsonl`), `${lines.join("\n")}\n`);
          state.seedTitle = msgs.find((m) => m.role === "user").text.slice(0, 24);
          await s.reloadMain();
          await s.openSeededSession();
          for (let attempt = 0; ; attempt++) {
            try { await page().waitForFunction(() => document.querySelectorAll("#chat .msg").length >= 400, { timeout: 10_000 }); break; } catch (e) {
              if (attempt >= 3) throw e;
              await s.openSeededSession(); // the click can land before the session list settles; clicking again is what a user does
            }
          }
          state.seeded = true;
          return { messages: msgs.length };
        },
        async reloadMain() {
          await page().reload();
          await s.firstMeaningfulPaint();
          await s.dismissFirstRun();
          await s.clearToasts();
        },
        async ensureSeeded() { if (!state.seeded) await s.seedTranscript(); },
        async openSeededSession() {
          if (await page().evaluate(() => document.querySelector("#sidebar")?.classList.contains("collapsed"))) await s.click("#sideToggle");
          const h = await page().waitForFunction((title) => [...document.querySelectorAll("#sessList .sess")].find((e) => e.innerText.includes(title)), { timeout: 30_000 }, state.seedTitle);
          const el = h.asElement();
          // The sidebar slides open: a click at a moving row misses, so wait until the row stops moving.
          let prev = "";
          for (let i = 0; i < 40; i++) {
            const r = JSON.stringify(await el.boundingBox());
            if (r === prev) break;
            prev = r;
            await sleep(100);
          }
          await el.click();
          await h.dispose();
        },

        /** Per key press: ms from the browser receiving the CDP key event to the end of the frame that shows the character. */
        async keyToPaint(count) {
          await s.clearToasts();
          await s.click("#input");
          if (!state.keyHook) {
            await page().evaluate(() => {
              window.__ktp = [];
              addEventListener("keydown", (e) => {
                if (e.target?.id !== "input") return;
                const t = e.timeStamp;
                requestAnimationFrame(() => { const c = new MessageChannel(); c.port1.onmessage = () => window.__ktp.push({ ms: performance.now() - t, shown: document.querySelector("#input").value.length }); c.port2.postMessage(0); });
              }, true);
            });
            state.keyHook = true;
          }
          await page().evaluate(() => { window.__ktp.length = 0; });
          const letters = "abcdefghijklmnopqrstuvwxyz";
          for (let i = 0; i < count; i++) {
            await page().keyboard.press(letters[i % 26]);
            await sleep(120);
          }
          const res = await page().evaluate(() => window.__ktp.slice());
          await page().keyboard.down("Control"); await page().keyboard.press("a"); await page().keyboard.up("Control");
          await page().keyboard.press("Backspace");
          if (res.length < count) throw new Error(`only ${res.length} of ${count} key presses were painted`);
          if (res.some((r, i) => r.shown !== i + 1)) throw new Error("a character was not shown in the frame measured");
          return res.map((r) => r.ms);
        },

        /**
         * Frame intervals while the chat is wheel-scrolled at 1500 px/s with real wheel events. Starts upward; the
         * direction reverses whenever the scroll position (re-read every 250 ms) is within 50 px of either end, so the
         * window never runs out of content and no idle frames are counted, however long the window or short the transcript.
         */
        async scrollFrames(seconds) {
          const box = await page().evaluate(() => { const r = document.querySelector("#chat").getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2 }; });
          const pos = () => page().evaluate(() => { const c = document.querySelector("#chat"); return { top: c.scrollTop, max: c.scrollHeight - c.clientHeight }; });
          const client = await page().createCDPSession();
          try {
            const frames = page().evaluate((sec) => new Promise((res) => {
              const a = []; let last = null; const end = performance.now() + sec * 1000;
              const f = (ts) => { if (last != null) a.push(ts - last); last = ts; if (ts < end) requestAnimationFrame(f); else res(a); };
              requestAnimationFrame(f);
            }), seconds);
            const start = Date.now(); let sent = 0; let dir = -1; let lastLook = 0;
            while (Date.now() - start < seconds * 1000) {
              if (Date.now() - lastLook > 250) {
                lastLook = Date.now();
                const p = await pos();
                if (p.max < 300) throw new Error(`the transcript is only ${Math.round(p.max)} px taller than its viewport; nothing to scroll`);
                if (p.top <= 50) dir = 1; else if (p.top >= p.max - 50) dir = -1;
              }
              const want = Math.round(((Date.now() - start) / 1000) * 1500);
              if (want > sent) { await client.send("Input.dispatchMouseEvent", { type: "mouseWheel", x: box.x, y: box.y, deltaX: 0, deltaY: dir * (want - sent) }); sent = want; }
              await sleep(8);
            }
            return await withTimeout(frames, seconds * 1000 + 10_000, "no frame callbacks while scrolling");
          } finally { await client.detach().catch(() => {}); }
        },

        /** Drop the CDP client connection (Core calls this before the idle sample window). The app keeps its debugging port open. */
        async detach() {
          if (state.detached) return;
          state.detached = true;
          await browser.disconnect();
        },

        async quit() {
          try {
            const b = state.detached ? await puppeteer.connect({ browserWSEndpoint: wsUrl, defaultViewport: null }) : browser;
            await b.close();
          } catch { /* Core kills the tree after 10 s */ }
        },
      };
      return s;
    },
  };
  return driver;
}
