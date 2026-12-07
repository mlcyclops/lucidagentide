// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_782.mjs
//
// #782: real-browser regression for the Ask Lucid welcome suggestions. Docked bottom at 1440x900 they sat in an
// auto-fill grid of 228px tracks: labels ellipsized while about 480px of the row stayed empty. For each dock mode
// (right, bottom, floating) and each window size (1440x900, 960x640, 940x600) and theme (lucid-dark, lucid-light, contrast) this script proves that:
//   1. no .al-sug label is cut (scrollWidth > clientWidth) while its row still has room for it;
//   2. each .al-sug is the topmost element at its own center (document.elementFromPoint);
//   3. auditBoxes (demo_p_spacing_1.mjs) finds no touching boxes in .al-sugs.
// The caller owns the page, engine and browser; run it against an isolated QA engine, never a user's session.
// Ask Lucid's dock mode, the <html> data-theme (what applyTheme in app.ts paints) and the viewport are restored afterwards.
//
// Run: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/ node desktop/scripts/demo_p_782.mjs

import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

export async function verifyAskSuggestions(page) {
  const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const problems = [];
  const results = [];
  const panelOpen = () => page.evaluate(() => { const d = document.querySelector(".ald"); return !!d && !d.hidden && getComputedStyle(d).display !== "none" && d.getBoundingClientRect().width > 0; });
  if (!(await panelOpen())) await page.$eval("#tbAskLucid", (b) => b.click()); // may sit under a first-run overlay
  await page.waitForFunction(() => { const d = document.querySelector(".ald"); return d && d.getBoundingClientRect().width > 0; }, { timeout: 5000 });
  const startMode = await page.evaluate(() => document.querySelector(".ald [aria-pressed=\"true\"].ald-tool")?.getAttribute("aria-label") ?? null);
  const startTheme = await page.evaluate(() => document.documentElement.getAttribute("data-theme"));
  const startViewport = page.viewport();
  try {
    for (const [width, height] of [[1440, 900], [960, 640], [940, 600]]) {
     await page.setViewport({ width, height });
     for (const theme of ["lucid-dark", "lucid-light", "contrast"]) {
      await page.evaluate((t) => { document.documentElement.dataset.theme = t; }, theme);
      for (const mode of ["Dock right", "Dock bottom", "Float"]) {
        await page.click(`.ald .ald-tool[aria-label="${mode}"]`);
        await pause(450); // the dock animates into its new place
        const where = `${mode} ${width}x${height} ${theme}`;
        const r = await page.evaluate(() => {
          const row = document.querySelector(".al-sugs");
          if (!row) return null;
          const rowBox = row.getBoundingClientRect();
          const gap = parseFloat(getComputedStyle(row).columnGap) || 0;
          const sugs = [...row.querySelectorAll(".al-sug")].filter((s) => s.getBoundingClientRect().width > 0);
          const out = { sugs: sugs.length, cut: [], covered: [] };
          // free space on each line of the row, so a cut label only counts when there was room to show it
          const lines = new Map();
          for (const s of sugs) { const b = s.getBoundingClientRect(); const k = Math.round(b.top); const l = lines.get(k) ?? { used: 0, n: 0 }; l.used += b.width; l.n += 1; lines.set(k, l); }
          for (const s of sugs) {
            const b = s.getBoundingClientRect();
            const l = lines.get(Math.round(b.top));
            const free = rowBox.width - l.used - gap * (l.n - 1);
            const need = s.scrollWidth - s.clientWidth;
            if (need > 0 && (free >= need || b.width < rowBox.width - 1)) out.cut.push(`"${s.textContent.trim().slice(0, 30)}" needs ${s.scrollWidth}px, has ${s.clientWidth}px (row ${Math.round(rowBox.width)}px, ${Math.round(free)}px free)`);
            const hit = document.elementFromPoint(b.left + b.width / 2, b.top + b.height / 2);
            if (!hit?.closest(".al-sug")?.isSameNode(s)) out.covered.push(`"${s.textContent.trim().slice(0, 30)}" under ${hit ? `${hit.tagName}.${hit.className}` : "nothing"}`);
          }
          return out;
        });
        if (!r) { problems.push(`${where}: no .al-sugs row`); continue; }
        for (const c of r.cut) problems.push(`${where}: cut ${c}`);
        for (const c of r.covered) problems.push(`${where}: covered ${c}`);
        for (const f of await page.evaluate(auditBoxes, ".al-sugs", MIN_GAP)) problems.push(`${where}: ${f}`);
        results.push({ where, suggestions: r.sugs, cut: r.cut.length, covered: r.covered.length });
      }
     }
    }
  } finally {
    if (startMode) { await page.click(`.ald .ald-tool[aria-label="${startMode}"]`).catch(() => {}); await pause(300); }
    await page.evaluate((t) => { if (t === null) document.documentElement.removeAttribute("data-theme"); else document.documentElement.dataset.theme = t; }, startTheme).catch(() => {});
    await page.setViewport(startViewport).catch(() => {});
  }
  if (problems.length) throw new Error(`#782 failed:\n${problems.join("\n")}`);
  return results;
}

if (import.meta.main || (typeof process !== "undefined" && process.argv[1]?.endsWith("demo_p_782.mjs"))) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const url = process.env.LUCID_DEMO_URL;
  if (!endpoint || !url) throw new Error("Set LUCID_DEMO_CDP_URL and LUCID_DEMO_URL to an already-running isolated QA browser and engine.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ browserWSEndpoint: endpoint, defaultViewport: null });
  try {
    const page = (await browser.pages()).find((p) => p.url() === url);
    if (!page) throw new Error(`No existing QA page at ${url}`);
    console.log(JSON.stringify(await verifyAskSuggestions(page), null, 2));
    console.log("#782 passed: Ask Lucid suggestions use the row and show their labels docked right, docked bottom and floating.");
  } finally { await browser.disconnect(); }
}
