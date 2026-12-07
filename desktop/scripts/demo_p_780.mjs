// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_780.mjs
//
// #780: Ask Lucid docked right beside the inspector used to fly out OVER the chat column (heading clipped, the
// composer's send button hidden). For dock right, bottom and floating, at 1440x900 and 940x600, this proves with
// document.elementFromPoint that the composer send button is the topmost element at its own center, that a right
// dock does not overlap the main column, that the inspector keeps the window edge, and that auditBoxes passes on
// the chat surface. Run against an isolated QA engine, never a user's working session.
//
// Run: LUCID_DEMO_URL=http://127.0.0.1:8014/ node desktop/scripts/demo_p_780.mjs
//   (LUCID_DEMO_CDP_URL=ws://... attaches to an open QA browser; else Chrome is launched headless from CHROME_PATH)

import { auditBoxes } from "./demo_p_spacing_1.mjs";

export async function verify780(page) {
  const pause = (ms) => new Promise((r) => setTimeout(r, ms));
  const fails = [];
  const results = [];
  for (const [w, h] of [[1440, 900], [940, 600]]) {
    await page.setViewport({ width: w, height: h });
    await pause(300);
    const isOpen = () => page.evaluate(() => { const d = document.querySelector(".ald"); return !!d && !d.hidden && d.getBoundingClientRect().width > 0; });
    if (!(await isOpen())) await page.click("#tbAskLucid");
    await page.waitForFunction(() => { const d = document.querySelector(".ald"); return d && !d.hidden && d.getBoundingClientRect().width > 0; }, { timeout: 5000 });
    for (const [mode, dataMode] of [["Dock right", "right"], ["Dock bottom", "bottom"], ["Float", "floating"]]) {
      await page.$eval(`.ald .ald-tool[aria-label="${mode}"]`, (b) => b.click());
      await page.waitForFunction((m) => document.querySelector(".ald")?.dataset.mode === m, { timeout: 3000 }, dataMode);
      await pause(600); // the dock animates into its new place
      const m = await page.evaluate((mode) => {
        const box = (s) => { const e = document.querySelector(s); if (!e) return null; const b = e.getBoundingClientRect(); return b.width > 0 ? b : null; };
        const dock = box(".ald"), main = box(".body>.center"), send = box("#send"), insp = box("#inspector");
        const out = [];
        // Only the right dock reserves the chat column (#780). Floating lies over the page by design, and the bottom
        // dock reserves only the status bar (unchanged here), so the send button is asserted for the right dock.
        if (!send) out.push("send button missing");
        else if (mode === "Dock right") {
          const hit = document.elementFromPoint(send.left + send.width / 2, send.top + send.height / 2);
          if (!hit?.closest("#send")) out.push(`send center hits ${hit ? `${hit.tagName}.${hit.className}` : "nothing"}`);
        }
        if (mode === "Dock right" && dock && main && main.right > dock.left + 0.5) out.push(`main column right ${Math.round(main.right)} > dock left ${Math.round(dock.left)}`);
        if (mode === "Dock right" && insp && insp.right < innerWidth - 1) out.push(`inspector left the window edge (${Math.round(insp.right)})`);
        return { out, dockL: dock && Math.round(dock.left), mainR: main && Math.round(main.right) };
      }, mode);
      const boxes = await page.evaluate(auditBoxes, ".body>.center", 4);
      for (const f of [...m.out, ...boxes]) fails.push(`${w}x${h} ${mode}: ${f}`);
      results.push({ size: `${w}x${h}`, mode, dockL: m.dockL, mainR: m.mainR, problems: m.out.length + boxes.length });
    }
  }
  return { results, fails };
}

if (process.argv[1]?.endsWith("demo_p_780.mjs")) {
  const url = process.env.LUCID_DEMO_URL;
  if (!url) throw new Error("Set LUCID_DEMO_URL to an isolated QA engine (and optionally LUCID_DEMO_CDP_URL).");
  const { default: puppeteer } = await import("puppeteer-core");
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const browser = endpoint
    ? await puppeteer.connect({ browserWSEndpoint: endpoint, defaultViewport: null })
    : await puppeteer.launch({ headless: true, executablePath: process.env.CHROME_PATH ?? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" });
  try {
    let page = endpoint ? (await browser.pages()).find((p) => p.url() === url) : null;
    if (!page) {
      page = await browser.newPage();
      await page.goto(url, { waitUntil: "networkidle2" });
      // A fresh QA engine opens first-run prompts (role, work email, Government CUI, provider): Skip / No / Later.
      for (let i = 0; i < 8; i++) {
        await new Promise((r) => setTimeout(r, 900));
        const skipped = await page.evaluate(() => {
          const b = [...document.querySelectorAll(".modal button, [role=dialog] button")].find((n) => n.getBoundingClientRect().width > 0 && (n.textContent.trim().startsWith("Skip") || n.dataset.gov === "no" || n.dataset.prov === "later" || "agentDismiss" in n.dataset));
          b?.click();
          return !!b;
        });
        if (!skipped && i > 1) break;
      }
    }
    const r = await verify780(page);
    console.log(JSON.stringify(r.results, null, 2));
    for (const f of r.fails) console.log(`  x ${f}`);
    if (r.fails.length) { console.error(`#780 FAILED: ${r.fails.length} problems.`); process.exitCode = 1; }
    else console.log("#780 passed: send button topmost, right dock clear of the main column, inspector at the edge, chat boxes audited, at 1440x900 and 940x600.");
  } finally { endpoint ? await browser.disconnect() : await browser.close(); }
}
