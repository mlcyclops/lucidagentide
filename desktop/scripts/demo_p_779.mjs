// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_779.mjs
//
// #779: real-browser regression for the first-run coach tour card. Before the fix the card was pinned beside its
// target at the bottom of the window and landed on the composer and the Mini Lucid mascot tile. For every theme in
// THEMES and every window size in SIZES this script opens the tour from About ("Take the tour") and walks each
// step with real mouse clicks on Next, asserting at every step:
//   1. the card does not intersect .composer-wrap, the spotlit target or the mascot tile;
//   2. document.elementFromPoint at the Next button's center hits the Next button;
//   3. the card sits inside the window with >= 8px margins;
//   4. a target in the top half of the window keeps its beside-target placement (card top = target top - 4,
//      clamped to the window);
//   5. auditBoxes (demo_p_spacing_1.mjs) finds no spacing violation inside the card.
// The caller owns the page, first-run setup, engine and browser lifecycle; run it against an isolated QA engine.
//
// Run: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:8012/ node desktop/scripts/demo_p_779.mjs

import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

export const THEMES = ["", "lucid-light", "contrast"];
export const SIZES = [[1440, 900], [960, 640], [940, 600]];

export async function verifyCoachTour(page, { themes = THEMES, sizes = SIZES, shot } = {}) {
  const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const failures = [];
  const results = [];
  for (const theme of themes) {
    for (const [width, height] of sizes) {
      await page.setViewport({ width, height });
      // Theme is staged off camera, the same as the Appearance picker writes it.
      await page.evaluate((t) => { if (t) document.documentElement.dataset.theme = t; else delete document.documentElement.dataset.theme; }, theme);
      await pause(300);
      if (await page.$(".coach-card")) { await page.keyboard.press("Escape"); await pause(300); }
      await page.click("#railAbout");
      await page.waitForSelector("[data-about-tour]", { visible: true, timeout: 5000 });
      await page.click("[data-about-tour]");
      await page.waitForSelector(".coach-card.show", { timeout: 5000 });
      for (let step = 1; step < 30; step++) {
        await pause(350);
        const m = await page.evaluate(() => {
          const box = (n) => { if (!n) return null; const r = n.getBoundingClientRect(); return r.width > 0 && r.height > 0 ? { left: r.left, top: r.top, right: r.right, bottom: r.bottom } : null; };
          const card = document.querySelector(".coach-card");
          const spot = document.querySelector(".coach-spot");
          const next = card.querySelector("[data-coach-next]");
          const nb = next.getBoundingClientRect();
          const mascot = [...document.querySelectorAll(".abd-host, .composer-mascot-hit:not([hidden])")].find((n) => n.getBoundingClientRect().width > 0);
          const hit = document.elementFromPoint(nb.left + nb.width / 2, nb.top + nb.height / 2);
          return {
            title: card.querySelector("b, strong, h3, h4, .coach-title")?.textContent.trim() ?? card.textContent.trim().slice(0, 30),
            last: next.textContent.trim() === "Done",
            card: box(card), spot: spot.hidden ? null : box(spot),
            composers: [...document.querySelectorAll(".composer-wrap")].map(box).filter(Boolean),
            mascot: box(mascot), nextHit: !!hit?.closest("[data-coach-next]"),
            nextCenter: [nb.left + nb.width / 2, nb.top + nb.height / 2], vw: innerWidth, vh: innerHeight,
          };
        });
        const tag = `${theme || "default"} ${width}x${height} step ${step} "${m.title}"`;
        const cross = (a, b) => a && b && a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom;
        const c = m.card;
        const errs = [];
        m.composers.forEach((b, i) => { if (cross(c, b)) errs.push(`covers .composer-wrap[${i}]`); });
        if (m.spot) {
          const inner = { left: m.spot.left + 6, top: m.spot.top + 6, right: m.spot.right - 6, bottom: m.spot.bottom - 6 };
          if (cross(c, inner)) errs.push("covers its target");
          const h = c.bottom - c.top;
          if (inner.top < m.vh / 2 && !m.composers.some((b) => cross({ ...c, top: inner.top - 4, bottom: inner.top - 4 + h }, b))) {
            const want = Math.max(8, Math.min(inner.top - 4, m.vh - h - 8));
            if (Math.abs(c.top - want) > 2) errs.push(`top-anchored step moved (top ${c.top}, want ${want})`);
          }
        }
        if (cross(c, m.mascot)) errs.push("covers the mascot tile");
        if (!m.nextHit) errs.push("Next is covered");
        if (c.left < 8 || c.top < 8 || c.right > m.vw - 8 || c.bottom > m.vh - 8) errs.push(`outside 8px margins ${JSON.stringify(c)}`);
        const spacing = await page.evaluate(auditBoxes, ".coach-card", MIN_GAP);
        spacing.forEach((s) => errs.push(`spacing: ${s}`));
        if (shot) await shot(page, { theme: theme || "default", width, height, step });
        results.push({ tag, ok: errs.length === 0, errs });
        failures.push(...errs.map((e) => `${tag}: ${e}`));
        await page.mouse.click(...m.nextCenter);
        if (m.last) break;
        await page.waitForSelector(".coach-card.show", { timeout: 3000 }).catch(() => {});
      }
      await pause(300);
      if (await page.$(".coach-card")) await page.keyboard.press("Escape");
      await page.waitForFunction(() => !document.querySelector(".coach-card"), { timeout: 3000 }).catch(() => failures.push(`${theme} ${width}x${height}: tour did not close`));
    }
  }
  return { results, failures };
}

if (import.meta.main || (typeof process !== "undefined" && process.argv[1]?.endsWith("demo_p_779.mjs"))) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const url = process.env.LUCID_DEMO_URL;
  if (!endpoint || !url) throw new Error("Set LUCID_DEMO_CDP_URL and LUCID_DEMO_URL to an already-running isolated QA browser and engine.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ browserWSEndpoint: endpoint, defaultViewport: null });
  try {
    const page = (await browser.pages()).find((p) => p.url() === url);
    if (!page) throw new Error(`No existing QA page at ${url}`);
    const { results, failures } = await verifyCoachTour(page);
    console.log(JSON.stringify(results, null, 2));
    if (failures.length) { console.error(failures.join("\n")); process.exitCode = 1; }
    else console.log("#779 passed: the coach card clears the composer, its target and the mascot tile, and Next is clickable, at every step, theme and size.");
  } finally { await browser.disconnect(); }
}
