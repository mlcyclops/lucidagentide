// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_780.mjs
//
// #780: Ask Lucid docked right beside the inspector used to fly out OVER the chat column (heading clipped, the
// composer's send button hidden). For dock right, bottom and floating, at 1440x900, 960x640, 940x600 (sidebar open)
// and 1440x900 with Preview open, this proves that a reserving right dock leaves the send button topmost at its
// center, clears the main column, keeps the composer input >= 160px and the heading inside the column; that below a
// usable column (480px) it falls back to the fly-out; that the inspector keeps the window edge; and that auditBoxes
// passes on the chat surface. Run against an isolated QA engine, never a user's working session.
//
// Run: LUCID_DEMO_URL=http://127.0.0.1:8014/ node desktop/scripts/demo_p_780.mjs
//   (LUCID_DEMO_CDP_URL=ws://... attaches to an open QA browser; else Chrome is launched headless from CHROME_PATH)

import { auditBoxes } from "./demo_p_spacing_1.mjs";

export async function verify780(page) {
  const pause = (ms) => new Promise((r) => setTimeout(r, ms));
  const fails = [];
  const results = [];
  const setPreview = (on) => page.evaluate((on) => {
    const p = document.getElementById("preview");
    if (!!p && !p.hidden !== on) document.querySelector('.rail-btn[data-rail="preview"]')?.click();
  }, on);
  // [width, height, Preview open]. The sessions sidebar is open in every case (the default).
  for (const [w, h, preview] of [[1440, 900, false], [960, 640, false], [940, 600, false], [1440, 900, true]]) {
    await page.setViewport({ width: w, height: h });
    await setPreview(preview);
    await pause(300);
    const isOpen = () => page.evaluate(() => { const d = document.querySelector(".ald"); return !!d && !d.hidden && d.getBoundingClientRect().width > 0; });
    if (!(await isOpen())) await page.click("#tbAskLucid");
    await page.waitForFunction(() => { const d = document.querySelector(".ald"); return d && !d.hidden && d.getBoundingClientRect().width > 0; }, { timeout: 5000 });
    const modes = preview ? [["Dock right", "right"]] : [["Dock right", "right"], ["Dock bottom", "bottom"], ["Float", "floating"]];
    for (const [mode, dataMode] of modes) {
      await page.$eval(`.ald .ald-tool[aria-label="${mode}"]`, (b) => b.click());
      await page.waitForFunction((m) => document.querySelector(".ald")?.dataset.mode === m, { timeout: 3000 }, dataMode);
      await pause(600); // the dock animates into its new place
      const m = await page.evaluate((mode) => {
        const box = (s) => { const e = document.querySelector(s); if (!e) return null; const b = e.getBoundingClientRect(); return b.width > 0 ? b : null; };
        const dock = box(".ald"), main = box(".body>.center"), send = box("#send"), insp = box("#inspector");
        const input = box("#input"), head = box("#chatHint .h");
        const reserved = document.documentElement.classList.contains("ask-rc") || document.documentElement.classList.contains("ask-r");
        const out = [];
        if (!send) out.push("send button missing");
        // Only a reserving right dock owes the column its space (#780). Below a usable column width it falls back to
        // the fly-out (no reserve), which must then be because the column really is too narrow.
        if (mode === "Dock right" && reserved) {
          if (send) {
            const hit = document.elementFromPoint(send.left + send.width / 2, send.top + send.height / 2);
            if (!hit?.closest("#send")) out.push(`send center hits ${hit ? `${hit.tagName}.${hit.className}` : "nothing"}`);
          }
          if (dock && main && main.right > dock.left + 0.5) out.push(`main column right ${Math.round(main.right)} > dock left ${Math.round(dock.left)}`);
          if (!input || input.width < 160) out.push(`composer input ${input ? Math.round(input.width) : 0}px wide (< 160)`);
          if (head && main && head.top < main.top - 0.5) out.push(`heading top ${Math.round(head.top)} above column top ${Math.round(main.top)}`);
        } else if (mode === "Dock right" && dock && main && main.width - dock.width >= 480) {
          out.push(`no reserve although the column (${Math.round(main.width)}px) has room for the dock (${Math.round(dock.width)}px)`);
        }
        if (mode === "Dock right" && insp && insp.right < innerWidth - 1) out.push(`inspector left the window edge (${Math.round(insp.right)})`);
        return { out, reserved, dockL: dock && Math.round(dock.left), mainR: main && Math.round(main.right), mainW: main && Math.round(main.width) };
      }, mode);
      const boxes = await page.evaluate(auditBoxes, ".body>.center", 4);
      const tag = `${w}x${h}${preview ? "+preview" : ""}`;
      for (const f of [...m.out, ...boxes]) fails.push(`${tag} ${mode}: ${f}`);
      results.push({ size: tag, mode, reserved: m.reserved, dockL: m.dockL, mainR: m.mainR, mainW: m.mainW, problems: m.out.length + boxes.length });
    }
  }
  await setPreview(false);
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
    else console.log("#780 passed: send button topmost, right dock clear of the main column, inspector at the edge, chat boxes audited, at 1440x900, 960x640, 940x600 and 1440x900 with Preview; reserved only with a usable column.");
  } finally { endpoint ? await browser.disconnect() : await browser.close(); }
}
