// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Electron driver for the parity bench: drives the packaged app over the Chromium DevTools protocol, using
// real input (Input.dispatchKeyEvent, Input.dispatchMouseEvent) for everything a user does. Contract and the
// meaning of every signal: desktop/scripts/bench_parity/DRIVER.md.

import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { VIEWS } from "./views_electron.mjs";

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

export function createDriver(options = {}) {
  let paths = null;
  let cold = true;
  const driver = {
    name: "electron",
    capabilities: { paint: true, interactive: true, views: true, frames: true, input: true, scroll: true },

    launchSpec({ appCmd, workDir, port, cdpPort, cold: isCold }) {
      cold = !!isCold;
      paths = { work: workDir, home: join(workDir, "home"), config: join(workDir, "xdg", "config"), data: join(workDir, "xdg", "data"), cache: join(workDir, "xdg", "cache"), userData: join(workDir, "userdata") };
      for (const d of Object.values(paths)) mkdirSync(d, { recursive: true });
      const env = {};
      for (const [k, v] of Object.entries(process.env)) if (v !== undefined && !/^(LUCID_|PI_|OMP_|FAKE_)/i.test(k)) env[k] = v;
      Object.assign(env, { HOME: paths.home, USERPROFILE: paths.home, XDG_CONFIG_HOME: paths.config, XDG_DATA_HOME: paths.data, XDG_CACHE_HOME: paths.cache, LUCID_PORT: String(port) });
      const args = [...appCmd.slice(1), `--remote-debugging-port=${cdpPort}`, `--user-data-dir=${paths.userData}`];
      if (options.ozonePlatform) args.push(`--ozone-platform=${options.ozonePlatform}`);
      return { cmd: appCmd[0], args, env };
    },

    async attach({ port, cdpPort }) {
      const { default: puppeteer } = await import("puppeteer-core");
      const base = `http://127.0.0.1:${cdpPort}`;
      let wsUrl = null;
      for (const end = Date.now() + 60_000; !wsUrl && Date.now() < end;) {
        try { wsUrl = (await (await fetch(`${base}/json/version`)).json()).webSocketDebuggerUrl; } catch { await sleep(20); }
      }
      if (!wsUrl) throw new Error(`no DevTools endpoint on ${base} within 60 s (does the build refuse --remote-debugging-port?)`);
      const browser = await puppeteer.connect({ browserWSEndpoint: wsUrl, defaultViewport: null });
      const origin = `http://127.0.0.1:${port}`;

      const state = { page: null, frameTarget: null, seedTitle: null, keyHook: false, seeded: false };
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

        /** Epoch ms of the first frame in which the main view shows real content. */
        async firstMeaningfulPaint() {
          for (let attempt = 0; ; attempt++) {
            try {
              state.page = await findPage();
              return await withTimeout(page().evaluate(() => new Promise((res) => {
                const tick = (ts) => {
                  const i = document.querySelector("#input");
                  if (i && i.offsetParent !== null && document.querySelectorAll(".rail-btn").length >= 5 && document.querySelector("#sessList")) res(performance.timeOrigin + ts);
                  else requestAnimationFrame(tick);
                };
                requestAnimationFrame(tick);
              })), 60_000, "first meaningful paint");
            } catch (e) {
              if (attempt > 40 || /timeout/.test(String(e.message))) throw e;
              await sleep(25); // the document was replaced while waiting (load, reload)
            }
          }
        },

        /** Epoch ms at which a real key press, dispatched over CDP, landed in the main composer. */
        async interactive() {
          const t0 = Date.now();
          const gates = [];
          for (;;) {
            if (Date.now() - t0 > 90_000) throw new Error("the composer never accepted a key press in 90 s");
            if (cold) gates.push(...(await s.dismissFirstRun()));
            const ready = await page().evaluate(() => { const i = document.querySelector("#input"); return !!i && i.offsetParent !== null && !document.querySelector(".modal"); }).catch(() => false);
            if (!ready) { await sleep(30); continue; }
            await s.click("#input");
            await page().evaluate(() => { window.__landed = null; document.querySelector("#input").addEventListener("input", (e) => { window.__landed ??= performance.timeOrigin + e.timeStamp; }, { once: true }); });
            await page().keyboard.press("x");
            const at = await page().evaluate(() => (document.querySelector("#input").value.endsWith("x") ? window.__landed : null));
            await page().keyboard.press("Backspace");
            if (at) { s.firstRun = gates; return at; }
            await sleep(100); // a late dialog took the key; run the gates again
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
        async seedTranscript(messages) {
          const given = Array.isArray(messages) && messages.length >= 400 ? messages : defaultTranscript();
          // Mixed prose and code: every fourth message of the assistant gets a fenced block unless it already has one (deterministic).
          const msgs = given.map((m, i) => (m.role === "assistant" && i % 4 === 3 && !m.text.includes("```") ? { ...m, text: `${m.text}\n\n\`\`\`ts\nexport function step${i}(input: string): string {\n  return input.trim().toLowerCase();\n}\n\`\`\`` } : m));
          const ws = await page().evaluate(() => JSON.parse(localStorage.getItem("lucid.workspace") || "{}").current);
          if (!ws) throw new Error("the page has no current workspace yet");
          const slug = `--${ws.replace(/^[\\/]+|[\\/]+$/g, "").replace(/[\\/:]+/g, "-")}--`;
          const dir = join(paths.home, ".omp", "agent", "sessions", slug);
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

        /** Frame intervals while the chat is wheel-scrolled upward at 1500 px/s with real wheel events. */
        async scrollFrames(seconds) {
          const box = await page().evaluate(() => { const r = document.querySelector("#chat").getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2 }; });
          const client = await page().createCDPSession();
          try {
            const frames = page().evaluate((sec) => new Promise((res) => {
              const a = []; let last = null; const end = performance.now() + sec * 1000;
              const f = (ts) => { if (last != null) a.push(ts - last); last = ts; if (ts < end) requestAnimationFrame(f); else res(a); };
              requestAnimationFrame(f);
            }), seconds);
            const start = Date.now(); let sent = 0;
            while (Date.now() - start < seconds * 1000) {
              const want = Math.round(((Date.now() - start) / 1000) * 1500);
              if (want > sent) { await client.send("Input.dispatchMouseEvent", { type: "mouseWheel", x: box.x, y: box.y, deltaX: 0, deltaY: -(want - sent) }); sent = want; }
              await sleep(8);
            }
            return await withTimeout(frames, seconds * 1000 + 10_000, "no frame callbacks while scrolling");
          } finally { await client.detach().catch(() => {}); }
        },

        async quit() {
          try { await browser.close(); } catch { /* Core kills the tree after 10 s */ }
        },
      };
      return s;
    },
  };
  return driver;
}
