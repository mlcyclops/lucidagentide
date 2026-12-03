// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_toast_2.mjs
//
// P-TOAST.2: real-UI proof of the toast stack (ui.ts showToast, toast_stack.ts, the .toast rules in styles.css),
// against an isolated QA engine, in a dark and a light theme, with the Provider Hub open. The toasts are real ones:
// the hub's Save with no key typed answers with a "Nothing to save" warn toast that lives 2 seconds, so a few clicks
// give a stack and one click gives a toast to watch expire. Per theme:
//   1. stack, collapsed: three toasts overlap, each older one peeking about 9 px lower, smaller and dimmer; the
//      newest is on top; text and title meet 4.5:1 contrast on the card; role=alert and an accessible dismiss name;
//   2. #675: at the newest toast's center, document.elementsFromPoint lists the toast BEFORE the Provider Hub's
//      backdrop, so the toast is above the modal scrim;
//   3. stack, hovered: the pointer opens the stack into a column with at least 10 px between toasts, at full size;
//      holding it past the 2 second timeout keeps every toast and freezes the progress hairline; leaving collapses it
//      and the countdown resumes (the toasts expire);
//   4. the cap: six toasts leave five alive, four showing and the oldest waiting invisible; hovering shows all five;
//   5. the fade: an expiring toast's opacity drops with NO translate (its slot's translate and its card's center do
//      not move); the pointer entering it mid-fade brings it back to full opacity and it stays, sticky, past the
//      timeout until dismissed; in the "still" motion tier the fade also has no blur or scale.
// After both themes, Escape on a focused toast dismisses it.
// Screenshots of the open stack land in the OS temp folder (paths are printed).
//
// Setup (never a user's session): bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811, then the QA page open in a
// browser with remote debugging.
// Run: LUCID_DEMO_CDP_URL=ws://... (or LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp>) LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_toast_2.mjs

import { tmpdir } from "node:os";
import { join } from "node:path";

const THEMES = [{ name: "dark", attr: "midnight" }, { name: "light", attr: "lucid-light" }];
const SIZE = { width: 1600, height: 1000 };
const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip]";
const TILE = '#provHub [data-hub-tile="perplexity"]';
const SAVE = '#provHub [data-hub-item="perplexity"] [data-savekey]';
const NEUTRAL = { x: 24, y: 520 }; // a point on the scrim far from the stack
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (c, m) => { if (!c) throw new Error(m); };
/** A measurement that missed its window on a slow machine (a toast expired first): retried, not failed. */
class Timing extends Error {}
const timing = (c, m) => { if (!c) throw new Timing(`timing: ${m}`); };

// ── in the page (serialized by puppeteer: no outer variables) ───────────────────────────────────────

/** Every toast that is not being dismissed, newest first (the DOM order). */
function snapToasts() {
  return [...document.querySelectorAll("#toasts .toast:not(.closing)")].map((n) => {
    const r = n.getBoundingClientRect();
    const card = n.querySelector(".toast-card");
    const cs = getComputedStyle(card);
    const c = card.getBoundingClientRect();
    const prog = n.querySelector(".toast-prog");
    return {
      title: (n.querySelector(".h")?.firstChild?.textContent ?? "").trim(),
      role: n.getAttribute("role"),
      label: n.querySelector(".h button")?.getAttribute("aria-label") ?? "",
      left: r.left, right: r.right, top: r.top, bottom: r.bottom, width: r.width,
      cx: (r.left + r.right) / 2, cy: (r.top + r.bottom) / 2,
      cardCx: (c.left + c.right) / 2, cardCy: (c.top + c.bottom) / 2,
      opacity: Number.parseFloat(getComputedStyle(n).opacity) * Number.parseFloat(cs.opacity),
      translate: getComputedStyle(n).translate,
      hidden: n.hasAttribute("data-hidden"),
      fading: n.classList.contains("fading"),
      sticky: n.classList.contains("sticky"),
      prog: prog ? new DOMMatrix(getComputedStyle(prog).transform).a : null,
      open: document.querySelector("#toasts")?.hasAttribute("data-expanded") ?? false,
    };
  });
}

/** What is stacked at a point, topmost first, as short names. */
function layersAt(x, y) {
  return document.elementsFromPoint(x, y).map((e) => (e.closest(".toast") ? "toast" : e.closest("#provHub") ? "provHub" : e.closest(".modal-ov") ? "modal-ov" : e.tagName.toLowerCase()));
}

/** The first toast's moment of fading, or false until it fades: opacity, whether anything moved, blur and scale. */
function fadeSample() {
  const t = document.querySelector("#toasts .toast.fading");
  if (!t) return false;
  const card = t.querySelector(".toast-card");
  const cs = getComputedStyle(card);
  const opacity = Number.parseFloat(cs.opacity);
  if (opacity > 0.95) return false;
  const c = card.getBoundingClientRect();
  const m = new DOMMatrix(cs.transform === "none" ? undefined : cs.transform);
  return {
    opacity, cardCx: (c.left + c.right) / 2, cardCy: (c.top + c.bottom) / 2, translate: getComputedStyle(t).translate,
    tx: m.m41, ty: m.m42, filter: cs.filter, transform: cs.transform, motion: document.documentElement.dataset.pchipMotion ?? "",
  };
}

/** WCAG contrast of the newest toast's title and description against its card, over the page color. */
function contrastOf() {
  const cv = document.createElement("canvas");
  cv.width = cv.height = 1;
  const ctx = cv.getContext("2d", { willReadFrequently: true });
  const rgba = (css) => {
    ctx.clearRect(0, 0, 1, 1);
    ctx.fillStyle = "#000";
    ctx.fillStyle = css;
    ctx.fillRect(0, 0, 1, 1);
    const d = ctx.getImageData(0, 0, 1, 1).data;
    return [d[0], d[1], d[2], d[3] / 255];
  };
  const lum = (c) => c.slice(0, 3).map((v) => { const s = v / 255; return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4; }).reduce((a, v, i) => a + v * [0.2126, 0.7152, 0.0722][i], 0);
  const ratio = (a, b) => { const [hi, lo] = [lum(a), lum(b)].sort((p, q) => q - p); return (hi + 0.05) / (lo + 0.05); };
  const t = document.querySelector("#toasts .toast:not(.closing)");
  const page = rgba(getComputedStyle(document.body).backgroundColor);
  const fill = rgba(getComputedStyle(t.querySelector(".toast-card")).backgroundColor);
  const bg = [0, 1, 2].map((i) => fill[i] * fill[3] + page[i] * (1 - fill[3]));
  return {
    title: ratio(rgba(getComputedStyle(t.querySelector(".h")).color), bg),
    desc: ratio(rgba(getComputedStyle(t.querySelector(".d")).color), bg),
  };
}

// ── the check ───────────────────────────────────────────────────────────────────────────────────────

export async function verifyToasts(page, base) {
  const until = async (read, what, ms = 8000) => {
    for (const end = Date.now() + ms; ; await pause(100)) {
      const v = await read();
      if (v) return v;
      assert(Date.now() < end, what);
    }
  };
  const rect = (sel) => page.evaluate((s) => {
    const e = document.querySelector(s);
    if (!e || e.closest("[hidden]")) return null;
    const r = e.getBoundingClientRect();
    return r.width > 0 && r.height > 0 ? { left: r.left, top: r.top, right: r.right, bottom: r.bottom } : null;
  }, sel);
  const shown = (sel) => rect(sel).then((r) => !!r);
  const snap = () => page.evaluate(snapToasts);
  const skipGates = async () => {
    for (let i = 0, idle = 0; i < 40 && idle < 6; i++) {
      const skip = await page.$(GATES);
      if (!skip) { idle++; await pause(400); continue; }
      idle = 0;
      await skip.click().catch(() => {});
      await pause(400);
    }
  };
  /** Move the pointer off the stack and dismiss every toast. */
  const clearToasts = async () => {
    await page.mouse.move(NEUTRAL.x, NEUTRAL.y);
    await page.evaluate(() => document.querySelectorAll("#toasts .toast .h button").forEach((b) => b.click()));
    await until(() => page.evaluate(() => !document.querySelector("#toasts .toast")), "the toasts did not clear", 4000);
  };
  /** The hub's Save with no key typed raises a 2 second warn toast. A DOM click, so the pointer stays where it was put. */
  const raise = async (n) => {
    for (let i = 0; i < n; i++) { await page.$eval(SAVE, (b) => b.click()); await pause(60); }
  };
  /** Runs a timing-sensitive scenario that adds to `notes`; a missed window clears the toasts and tries again. */
  const retry = async (notes, fn, tries = 3) => {
    const mark = notes.length;
    for (let i = 1; ; i++) {
      try { return await fn(); } catch (e) {
        if (!(e instanceof Timing) || i === tries) throw e;
        notes.length = mark;
        await clearToasts();
      }
    }
  };
  /** The space between each toast and the one above it (a column, newest first). */
  const gapsOf = (col) => col.slice(1).map((t, i) => t.top - col[i].bottom);
  const shot = async (theme, state, files) => {
    const path = join(tmpdir(), `p-toast-2-${theme}-${state}.png`);
    await page.screenshot({ path, clip: { x: SIZE.width - 400, y: 44, width: 400, height: 520 } });
    files.push(path);
  };

  const cdp = await page.target().createCDPSession();
  const originalTheme = await page.evaluate(() => document.documentElement.getAttribute("data-theme"));
  const originalMotion = await page.evaluate(() => document.documentElement.dataset.pchipMotion ?? null);
  const results = [];
  const shots = [];
  try {
    await cdp.send("Emulation.setDeviceMetricsOverride", { width: SIZE.width, height: SIZE.height, deviceScaleFactor: 0, mobile: false });
    await page.goto(new URL("?vizScript=1", base).href, { waitUntil: "domcontentloaded" });
    await page.waitForSelector("#ctViz", { timeout: 30_000 });
    await skipGates();
    await clearToasts();
    await pause(500);

    // The Provider Hub (its modal scrim is the layer the toasts must clear: #675), open for the whole run.
    const palette = '.palette.show input[name="command-search"]';
    const cmd = await rect("#railCmd");
    assert(cmd, "the rail's command button is not on screen");
    await page.mouse.click((cmd.left + cmd.right) / 2, (cmd.top + cmd.bottom) / 2);
    await until(() => page.$(palette).then((h) => !!h), "the command button did not open the palette", 4000);
    await pause(100);
    await page.focus(palette);
    await page.keyboard.type("Connect a provider");
    await page.keyboard.press("Enter");
    await until(() => shown(TILE), "the palette did not open the Provider Hub", 6000);
    await clearToasts();
    await (await page.$(TILE)).click();
    await until(() => shown(SAVE), "the provider card did not open", 4000);

    for (const theme of THEMES) {
      await page.evaluate((t) => document.documentElement.setAttribute("data-theme", t), theme.attr);
      await pause(400);
      const done = [];

      // 1 + 2 + 3. the stack: collapsed, over the hub's backdrop, hovered, held, released
      await retry(done, async () => {
        await clearToasts();
        await raise(3);
        timing((await snap()).length === 3, "three toasts were not up");
        await pause(700); // entrances and the older toasts' slide into their peeks
        const col = await snap();
        timing(col.length === 3 && !col.some((t) => t.fading), "a toast expired before the collapsed measurement");
        const front = col[0];
        assert(front.title === "Nothing to save", `the newest toast is "${front.title}"`);
        assert(front.role === "alert", `a warn toast has role ${front.role}, not alert`);
        assert(front.label.length > 3, "the dismiss button has no accessible name");
        assert(front.opacity > 0.95, `the newest toast is dimmed (${front.opacity})`);
        for (let i = 1; i < col.length; i++) {
          const t = col[i];
          assert(t.top < front.bottom - 4, `toast ${i} does not overlap the newest (top ${t.top}, newest bottom ${front.bottom})`);
          const peek = t.bottom - front.bottom;
          assert(Math.abs(peek - 9 * i) < 1.6, `toast ${i} peeks ${peek.toFixed(1)} px below the newest, not about ${9 * i}`);
          assert(t.width < col[i - 1].width - 1, `toast ${i} is not smaller than the one in front of it`);
          assert(t.opacity < col[i - 1].opacity - 0.05, `toast ${i} is not dimmer than the one in front of it`);
        }
        const cr = await page.evaluate(contrastOf);
        assert(cr.title >= 4.5 && cr.desc >= 4.5, `${theme.name}: toast text contrast is title ${cr.title.toFixed(2)}, description ${cr.desc.toFixed(2)} (4.5 needed)`);
        done.push(`collapsed: ${col.length} overlapping, peeks ${col.slice(1).map((t) => (t.bottom - front.bottom).toFixed(1)).join("/")} px, contrast ${cr.title.toFixed(1)}/${cr.desc.toFixed(1)}`);

        // #675: the toast is above the hub's backdrop
        const layers = await page.evaluate(layersAt, front.cx, front.cy);
        const scrim = layers.findIndex((l) => l === "provHub" || l === "modal-ov");
        assert(layers[0] === "toast", `${theme.name}: at the newest toast's center the topmost thing is ${layers[0]}`);
        assert(scrim > 0, `${theme.name}: the Provider Hub's backdrop is not under the toast (stack: ${layers.join(" > ")})`);
        done.push(`above the Provider Hub (${layers.slice(0, scrim + 1).join(" > ")})`);

        // hovered: a column with gaps, full size
        const prog0 = (await snap())[2]?.prog;
        await page.mouse.move(front.cx, front.cy, { steps: 4 });
        await pause(700);
        const open = await snap();
        timing(open.length === 3 && !open.some((t) => t.fading), "a toast expired before the hover measurement");
        assert(open[0].open, "the stack did not open under the pointer");
        const gaps = gapsOf(open);
        assert(gaps.every((g) => g >= 9.9 && g < 12), `${theme.name}: gaps in the open stack are ${gaps.map((g) => g.toFixed(1)).join("/")} px, not 10 or more`);
        assert(open.every((t) => Math.abs(t.width - open[0].width) < 0.6 && t.opacity > 0.95), "the open stack's toasts are not all full size and full strength");
        for (const t of open) assert((await page.evaluate(layersAt, t.cx, t.cy))[0] === "toast", `${theme.name}: an open toast's center is covered`);
        done.push(`hovered: gaps ${gaps.map((g) => g.toFixed(1)).join("/")} px`);
        await shot(theme.name, "open", shots);

        // held past the 2 s timeout: nothing expires and the hairline stands still
        const p1 = (await snap())[2].prog;
        await pause(2400);
        const held = await snap();
        assert(held.length === 3 && !held.some((t) => t.fading), `${theme.name}: ${3 - held.length} toast(s) expired while the stack was hovered`);
        assert(Math.abs(held[2].prog - p1) < 0.02, `${theme.name}: the progress hairline moved while hovered (${p1} to ${held[2].prog})`);
        assert(prog0 === null || prog0 >= p1 - 0.001, "the progress hairline grew");
        done.push("held: timers paused past the timeout, hairline frozen");

        // released: it closes and the countdown resumes
        await page.mouse.move(NEUTRAL.x, NEUTRAL.y);
        await pause(550);
        const shut = await snap();
        if (shut.length === 3 && !shut.some((t) => t.fading)) {
          assert(!shut[0].open, "the stack stayed open after the pointer left");
          assert(Math.abs(shut[1].bottom - shut[0].bottom - 9) < 1.6, "the stack did not collapse after the pointer left");
        }
        await until(() => page.evaluate(() => !document.querySelector("#toasts .toast")), `${theme.name}: the toasts never expired after the pointer left`, 6000);
        done.push("released: collapsed again, timers resumed, toasts expired");
      });

      // 4. the cap
      await retry(done, async () => {
        await clearToasts();
        await raise(6);
        await pause(700);
        const col = await snap();
        timing(col.length >= 5 && !col.some((t) => t.fading), "a toast expired before the cap measurement");
        assert(col.length === 5, `${theme.name}: six toasts raised, ${col.length} alive (the cap is 5)`);
        const hidden = col.filter((t) => t.hidden);
        assert(hidden.length === 1 && hidden[0].opacity < 0.05, `${theme.name}: collapsed, exactly the oldest should wait invisible (hidden ${hidden.length})`);
        assert(col.filter((t) => !t.hidden).every((t) => t.opacity > 0.3), "a peeking toast is invisible");
        await page.mouse.move(col[0].cx, col[0].cy, { steps: 4 });
        await pause(700);
        const open = await snap();
        timing(open.length === 5 && !open.some((t) => t.fading), "a toast expired before the open-cap measurement");
        assert(open.every((t) => !t.hidden && t.opacity > 0.95), "the open stack still hides a toast");
        const gaps = gapsOf(open);
        assert(gaps.every((g) => g >= 9.9 && g < 12), `${theme.name}: gaps are ${gaps.map((g) => g.toFixed(1)).join("/")} px`);
        done.push("cap: 6 raised, 5 alive (4 showing, the oldest invisible); open shows all 5");
      });

      // 5. the fade, and the rescue
      for (const motion of theme.name === "dark" ? ["", "still"] : [""]) {
        await retry(done, async () => {
          await clearToasts();
          await page.evaluate((m, o) => {
            const v = m || o; // "" means the app's own tier
            if (v === null) delete document.documentElement.dataset.pchipMotion; else document.documentElement.dataset.pchipMotion = v;
          }, motion, originalMotion);
          await raise(1);
          await until(async () => (await snap()).length === 1, "the toast did not appear", 3000);
          await pause(650);
          const rest = (await snap())[0];
          timing(rest && !rest.fading && rest.opacity > 0.99, "the toast was not at rest before it expired");
          const during = await page.waitForFunction(fadeSample, { timeout: 6000, polling: "raf" }).then((h) => h.jsonValue());
          if (motion) timing(during.motion === "still", "the app reset the motion tier mid-run");
          assert(during.opacity < 0.95, "the fade did not lower the opacity");
          assert(during.translate === rest.translate, `${theme.name}${motion ? " still" : ""}: the toast's slot moved while fading (${rest.translate} to ${during.translate})`);
          assert(Math.abs(during.tx) < 0.01 && Math.abs(during.ty) < 0.01, `${theme.name}: the card translated while fading (${during.transform})`);
          assert(Math.abs(during.cardCx - rest.cardCx) < 0.8 && Math.abs(during.cardCy - rest.cardCy) < 0.8, `${theme.name}: the card's center moved while fading`);
          if (motion) assert(during.filter === "none" && during.transform === "none", `still: the fade is not opacity only (filter ${during.filter}, transform ${during.transform})`);
          // the pointer enters it mid-fade
          await page.mouse.move(rest.cx, rest.cy, { steps: 2 });
          await pause(550);
          const saved = (await snap())[0];
          assert(saved && !saved.fading && saved.sticky && saved.opacity > 0.99, `${theme.name}: hovering mid-fade did not bring the toast back (fading ${saved?.fading}, sticky ${saved?.sticky}, opacity ${saved?.opacity})`);
          // and it stays past the timeout, pointer gone, until dismissed
          await page.mouse.move(NEUTRAL.x, NEUTRAL.y);
          await pause(3200);
          const kept = (await snap())[0];
          assert(kept && kept.sticky && !kept.fading && kept.opacity > 0.99, `${theme.name}: the rescued toast did not stay`);
          await page.$eval("#toasts .toast .h button", (b) => b.click());
          await until(() => page.evaluate(() => !document.querySelector("#toasts .toast")), "the rescued toast did not dismiss", 3000);
          done.push(`fade${motion ? " (still tier)" : ""}: opacity ${during.opacity.toFixed(2)} with no translate, hover rescued it, it stayed past the timeout, then dismissed`);
        });
      }
      results.push({ theme: theme.name, checks: done });
    }

    // Escape dismisses the focused toast (last: the hub may also take the Escape).
    await clearToasts();
    await raise(1);
    await until(async () => (await snap()).length === 1, "the toast did not appear", 3000);
    await page.focus("#toasts .toast .h button");
    await page.keyboard.press("Escape");
    await until(() => page.evaluate(() => !document.querySelector("#toasts .toast")), "Escape did not dismiss the focused toast", 3000);
    results.push({ escape: "dismissed the focused toast", hubStillOpen: await shown("#provHub") });
  } finally {
    await page.evaluate((t) => { if (t === null) document.documentElement.removeAttribute("data-theme"); else document.documentElement.setAttribute("data-theme", t); }, originalTheme).catch(() => {});
    await page.evaluate((m) => { if (m === null) delete document.documentElement.dataset.pchipMotion; else document.documentElement.dataset.pchipMotion = m; }, originalMotion).catch(() => {});
    if (await shown("#provHub").catch(() => false)) await page.$eval("#provHubClose", (b) => b.click()).catch(() => {});
    await clearToasts().catch(() => {});
    await cdp.send("Emulation.clearDeviceMetricsOverride").catch(() => {});
    await cdp.detach().catch(() => {});
  }
  return { results, shots };
}

if (import.meta.main || (typeof process !== "undefined" && process.argv[1]?.endsWith("demo_p_toast_2.mjs"))) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const browserURL = process.env.LUCID_DEMO_BROWSER_URL;
  const url = process.env.LUCID_DEMO_URL;
  if ((!endpoint && !browserURL) || !url) throw new Error("Set LUCID_DEMO_CDP_URL (or LUCID_DEMO_BROWSER_URL) and LUCID_DEMO_URL to an already-running isolated QA browser and engine.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ ...(endpoint ? { browserWSEndpoint: endpoint } : { browserURL }), defaultViewport: null, protocolTimeout: 120_000 });
  try {
    const page = (await browser.pages()).find((p) => p.url().startsWith(url));
    if (!page) throw new Error(`No page at ${url}`);
    const r = await verifyToasts(page, url);
    console.log(JSON.stringify(r.results, null, 2));
    for (const s of r.shots) console.log(`  screenshot: ${s}`);
    console.log("P-TOAST.2 passed: toasts stack with overlap and open into a column with gaps on hover, timers pause while hovered, they fade (never slide) and a hover mid-fade keeps one until dismissed, above the Provider Hub's backdrop, in a dark and a light theme.");
  } finally { await browser.disconnect(); }
}
