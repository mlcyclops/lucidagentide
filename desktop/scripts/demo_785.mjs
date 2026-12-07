// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_785.mjs
//
// #785: the Ask Lucid header status line must fit on one line, unclipped, in every dock mode (right, bottom,
// float), theme (default, lucid-light, contrast) and window size. For each combination it asserts:
//   1. .al-state scrollWidth <= clientWidth for the live idle line, and for the working/done/error strings
//      (written into the same element as a width probe, then restored);
//   2. the "Ask Lucid" title is not clipped;
//   3. every dock tool button is the topmost element at its own center (elementFromPoint);
//   4. auditBoxes (demo_p_spacing_1.mjs) finds no spacing problem in the header.
// Launches its own headless Chrome against an isolated QA engine; never a user's session.
//
// Run: LUCID_DEMO_URL=http://127.0.0.1:8026/ [LUCID_DEMO_SHOTS=/tmp/dir] node desktop/scripts/demo_785.mjs

import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const STATES = ["Reading screen, fleet and graph", "Answered", "Something went wrong"];
const THEMES = ["", "lucid-light", "contrast"];
const SIZES = [[1440, 900], [960, 640], [940, 600]];
const MODES = ["Dock right", "Float", "Dock bottom"];

// A fresh QA HOME shows first-run dialogs and news toasts. Answer each dialog with its standard default and
// dismiss each toast, by clicking, so neither sits over the header being measured.
export async function clearOverlays(page) {
  const DEFAULTS = ["Skip - use", "No - standard use", "I'll do it later"];
  for (let i = 0; i < 12; i++) {
    const hit = await page.$$("button").then(async (bs) => {
      for (const b of bs) {
        const t = await b.evaluate((n) => (n.offsetParent ? (n.getAttribute("aria-label") === "Dismiss notification" ? "@toast" : n.textContent.trim()) : "")).catch(() => "");
        if (t === "@toast" || DEFAULTS.some((d) => t.startsWith(d))) return b;
      }
      return null;
    });
    if (!hit) return;
    await hit.click().catch(() => {}); // a dialog that re-rendered between the scan and the click is found again next pass
    await new Promise((r) => setTimeout(r, 700));
  }
}

export async function verify785(page, shots) {
  const pause = (ms) => new Promise((r) => setTimeout(r, ms));
  const problems = [];
  let checked = 0;
  for (const [w, h] of SIZES) {
    await page.setViewport({ width: w, height: h });
    await pause(300);
    for (let tries = 0; tries < 4; tries++) {
      const open = await page.evaluate(() => document.querySelector(".ald")?.getBoundingClientRect().width > 0);
      if (open) break;
      await clearOverlays(page);
      await page.click("#tbAskLucid");
      await page.waitForFunction(() => document.querySelector(".ald")?.getBoundingClientRect().width > 0, { timeout: 3000 }).catch(() => {});
    }
    for (const mode of MODES) {
      await clearOverlays(page);
      await page.click(`.ald .ald-tool[aria-label="${mode}"]`);
      await pause(500);
      await clearOverlays(page);
      for (const theme of THEMES) {
        await page.evaluate((t) => { if (t) document.documentElement.dataset.theme = t; else delete document.documentElement.dataset.theme; }, theme);
        await pause(150);
        const where = `${w}x${h} ${mode} ${theme || "default"}`;
        const r = await page.evaluate((states) => {
          const s = document.querySelector(".ald .al-state"), t = s?.previousElementSibling;
          const fit = (el) => el.scrollWidth <= el.clientWidth && el.getClientRects().length === 1;
          const out = { idle: s?.textContent, idleFit: s ? fit(s) : false, sw: s?.scrollWidth, cw: s?.clientWidth, titleFit: t ? fit(t) : false, states: {}, covered: [] };
          const keep = s.textContent;
          for (const txt of states) { s.textContent = txt; out.states[txt] = fit(s) ? null : `${s.scrollWidth}>${s.clientWidth}`; }
          s.textContent = keep;
          for (const b of document.querySelectorAll(".ald .ald-tool")) {
            const bb = b.getBoundingClientRect();
            if (!bb.width) continue;
            const hit = document.elementFromPoint(bb.left + bb.width / 2, bb.top + bb.height / 2);
            if (!b.contains(hit)) out.covered.push(`${b.getAttribute("aria-label")} under ${hit?.tagName}.${hit?.className}`);
          }
          return out;
        }, STATES);
        checked++;
        if (!r.idleFit) problems.push(`${where}: idle "${r.idle}" clipped ${r.sw}>${r.cw}`);
        if (!r.titleFit) problems.push(`${where}: title clipped`);
        for (const [k, v] of Object.entries(r.states)) if (v) problems.push(`${where}: "${k}" clipped ${v}`);
        for (const c of r.covered) problems.push(`${where}: button ${c}`);
        const head = (await page.$(".ald .ald-tool")) ? await page.evaluate(() => { const t = document.querySelector(".ald .ald-tool"); let n = t; while (n && !n.contains(document.querySelector(".ald .al-head"))) n = n.parentElement; n?.setAttribute("data-demo785", "1"); return !!n; }) : false;
        for (const f of await page.evaluate(auditBoxes, head ? "[data-demo785]" : ".ald .al-head", MIN_GAP)) problems.push(`${where}: audit ${f}`);
        if (shots) {
          const el = await page.$("[data-demo785]") ?? await page.$(".ald");
          await el.screenshot({ path: `${shots}/${w}x${h}-${mode.replace(" ", "")}-${theme || "default"}.png` });
        }
      }
    }
  }
  return { checked, problems };
}

if (process.argv[1]?.endsWith("demo_785.mjs")) {
  const url = process.env.LUCID_DEMO_URL;
  if (!url) throw new Error("Set LUCID_DEMO_URL to an isolated QA engine.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.launch({ executablePath: process.env.CHROME ?? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", headless: true });
  try {
    const page = await browser.newPage();
    await page.goto(url, { waitUntil: "networkidle2" });
    await page.waitForSelector("#tbAskLucid", { timeout: 20000 });
    await clearOverlays(page);
    const r = await verify785(page, process.env.LUCID_DEMO_SHOTS).catch(async (e) => { if (process.env.LUCID_DEMO_SHOTS) await page.screenshot({ path: `${process.env.LUCID_DEMO_SHOTS}/fail.png` }); throw e; });
    for (const p of r.problems) console.log(`  x ${p}`);
    if (r.problems.length) { console.error(`#785 FAILED: ${r.problems.length} problems in ${r.checked} states.`); process.exitCode = 1; }
    else console.log(`#785 passed: ${r.checked} states, every status line fits, title unclipped, dock buttons topmost, header spacing clean.`);
  } finally { await browser.close(); }
}
