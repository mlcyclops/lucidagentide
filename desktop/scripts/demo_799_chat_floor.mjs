// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_799_chat_floor.mjs
//
// #799: opening the Knowledge graph or Agent Builder must not crush the chat column. For each window size
// (1440x900, 960x640, 940x600), each panel, each Ask Lucid layout (docked right, floating) and the sessions
// sidebar collapsed or expanded, this script measures what the user sees and asserts:
//   1. the panel is visible and at least 360px wide (its drag minimum);
//   2. the chat column keeps about 450px, unless the panel is already at that 360px floor (window too narrow
//      for both, the panel the user asked for wins over a wider chat).
// The caller owns the page, engine and browser; run it against an isolated QA engine, never a user's session.
//
// Run: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/ node desktop/scripts/demo_799_chat_floor.mjs

export async function verifyChatFloor(page, sizes = [[1440, 900], [960, 640], [940, 600]]) {
  const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const results = [], failures = [];
  const askOpen = () => page.evaluate(() => { const d = document.querySelector(".ald"); return !!d && !d.hidden && d.getBoundingClientRect().width > 0; });
  for (const [width, height] of sizes) {
    await page.setViewport({ width, height });
    await pause(300);
    for (const panel of ["knowledge", "agentBuilder"]) {
      for (const ask of ["Dock right", "Float"]) {
        for (const sidebar of ["collapsed", "expanded"]) {
          await page.click(`.rail-btn[data-rail="${panel}"]`);
          await page.waitForFunction((id) => { const p = document.getElementById(id); return p && !p.hidden; }, { timeout: 5000 }, panel);
          if (!(await askOpen())) await page.click("#tbAskLucid");
          await page.waitForFunction(() => document.querySelector(".ald")?.getBoundingClientRect().width > 0, { timeout: 5000 });
          await page.click(`.ald .ald-tool[aria-label="${ask}"]`);
          const wantCollapsed = sidebar === "collapsed";
          if (await page.evaluate(() => document.getElementById("sidebar").classList.contains("collapsed")) !== wantCollapsed) await page.click("#sideToggle");
          await pause(450);
          const m = await page.evaluate((id) => {
            // Headless falls back to CSS zoom on #app (the Electron shell zooms natively, zoom 1 there): report CSS px.
            const z = parseFloat(getComputedStyle(document.getElementById("app")).zoom) || 1;
            const p = document.getElementById(id).getBoundingClientRect(), c = document.getElementById("chat").getBoundingClientRect();
            return { panel: Math.round(p.width / z), chat: Math.round(c.width / z), zoom: z };
          }, panel);
          const entry = { width, height, panel, ask, sidebar, ...m };
          results.push(entry);
          if (m.panel < 359) failures.push(`${JSON.stringify(entry)}: panel under its 360px minimum`);
          else if (m.chat < 440 && m.panel > 361) failures.push(`${JSON.stringify(entry)}: chat column crushed while the panel could shrink`);
          await page.click(`.rail-btn[data-rail="${panel}"]`).catch(() => {}); // the rail button toggles the panel closed
          await pause(150);
        }
      }
    }
  }
  if (failures.length) throw new Error(`#799 chat floor failed:\n${failures.join("\n")}`);
  return results;
}

if (import.meta.main || (typeof process !== "undefined" && process.argv[1]?.endsWith("demo_799_chat_floor.mjs"))) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const url = process.env.LUCID_DEMO_URL;
  if (!endpoint || !url) throw new Error("Set LUCID_DEMO_CDP_URL and LUCID_DEMO_URL to an already-running isolated QA browser and engine.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ browserWSEndpoint: endpoint, defaultViewport: null });
  try {
    const page = (await browser.pages()).find((p) => p.url() === url);
    if (!page) throw new Error(`No existing QA page at ${url}`);
    console.log(JSON.stringify(await verifyChatFloor(page), null, 2));
    console.log("#799 passed: Knowledge graph and Agent Builder keep a chat floor at every size, dock and sidebar state.");
  } finally { await browser.disconnect(); }
}
