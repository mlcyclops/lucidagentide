// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_804.mjs
//
// #804: the Meetings header scope label ("Hub not running") must stay on ONE line at narrow windows. Before the
// fix it stacked onto two lines and squeezed the search box. For each theme x window size this opens Meetings,
// forces each scope label the app can show, and asserts:
//   1. #meetScopeLbl is one line (one client rect, height under 1.5 line-heights) and ellipsizes if it cannot fit;
//   2. .set-head is one row; the search box shows its whole placeholder or is no narrower than at 1440x900;
//   3. #meetRefresh and #meetClose are the topmost element at their centers;
//   4. auditBoxes (demo_p_spacing_1.mjs) finds nothing in #meetings .set-head.
// Also re-checks a narrow panel (--meetings-w: 360px).
//
// Run: LUCID_DEMO_URL=http://127.0.0.1:8062/ [LUCID_DEMO_SHOTS=/tmp/dir] node desktop/scripts/demo_p_804.mjs
//      (LUCID_DEMO_CDP_URL=ws://... reuses a browser; else Chrome is launched headless via CHROME_PATH)

import puppeteer from "puppeteer-core";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const THEMES = ["", "lucid-light", "contrast"]; // "" = default (no data-theme)
const SIZES = [[1440, 900], [960, 640], [940, 600]];
const LABELS = ["Hub not running", "Hub address refused", "locked - metadata only", "12 meetings"];

export async function verifyMeetingsHeader(page, shots) {
  const pause = (ms) => new Promise((r) => setTimeout(r, ms));
  const fails = [];
  const rows = [];
  for (const theme of THEMES) {
    for (const [w, h] of SIZES) {
      await page.setViewport({ width: w, height: h });
      await page.evaluate((t) => { if (t) document.documentElement.dataset.theme = t; else delete document.documentElement.dataset.theme; }, theme);
      for (let t = 0; t < 4 && await page.$eval("#meetings", (m) => m.hidden); t++) { await page.click('.rail-btn[data-rail="meetings"]'); await pause(800); }
      await page.waitForFunction(() => document.querySelector("#meetings").getBoundingClientRect().width > 0, { timeout: 5000 })
        .catch(async (e) => { await page.screenshot({ path: "/tmp/demo_p_804_fail.png" }); throw new Error(`Meetings never opened (screenshot /tmp/demo_p_804_fail.png): ${e.message}`); });
      await pause(400);
      // startup toasts sit over the header's right edge; dismiss them the way a user would
      for (let t = 0; t < 6; t++) {
        const x = await page.$('#toasts button[aria-label="Dismiss notification"]');
        if (!x || !(await x.boundingBox())) break;
        await x.click(); await pause(450);
      }
      for (const narrow of [false, true]) {
        await page.evaluate((n) => { const m = document.querySelector("#meetings"); if (n) m.style.setProperty("--meetings-w", "360px"); else m.style.removeProperty("--meetings-w"); }, narrow);
        for (const label of LABELS) {
          const tag = `${theme || "default"} ${w}x${h}${narrow ? " w360" : ""} "${label}"`;
          const r = await page.evaluate((lbl) => {
            const s = document.querySelector("#meetScopeLbl");
            s.textContent = lbl;
            const cs = getComputedStyle(s);
            const lh = parseFloat(cs.lineHeight) || parseFloat(cs.fontSize) * 1.4;
            const head = document.querySelector("#meetings .set-head");
            const kids = [...head.children].filter((c) => c.getBoundingClientRect().height > 0 && !c.classList.contains("resizer"));
            const tops = kids.map((c) => { const b = c.getBoundingClientRect(); return b.top + b.height / 2; });
            const hit = (sel) => { const b = document.querySelector(sel).getBoundingClientRect(); const e = document.elementFromPoint(b.left + b.width / 2, b.top + b.height / 2); return e && e.closest(sel) && b.width > 0 && b.right <= innerWidth ? true : `hit ${e ? [e, e.parentElement, e.parentElement?.parentElement, e.closest("[id]")].map((n) => n && `${n.tagName}#${n.id}.${n.className?.baseVal ?? n.className}`).join(" < ") : "nothing"} at ${Math.round(b.left)},${Math.round(b.top)} ${Math.round(b.width)}w`; };
            return {
              rects: s.getClientRects().length, h: s.getBoundingClientRect().height, lh,
              ellipsis: s.scrollWidth > s.clientWidth + 1 ? cs.textOverflow : "fits",
              oneRow: Math.max(...tops) - Math.min(...tops) < 8,
              search: Math.round(document.querySelector("#meetSearch").getBoundingClientRect().width),
              placeholderFits: (() => { const i = document.querySelector("#meetSearch"), c = getComputedStyle(i), x = document.createElement("canvas").getContext("2d"); x.font = `${c.fontWeight} ${c.fontSize} ${c.fontFamily}`; return x.measureText(i.placeholder).width <= i.clientWidth - parseFloat(c.paddingLeft) - parseFloat(c.paddingRight) + 1; })(),
              refresh: hit("#meetRefresh"), close: hit("#meetClose"),
            };
          }, label);
          await pause(50);
          const audit = await page.evaluate(auditBoxes, "#meetings .set-head", MIN_GAP);
          const bad = [];
          if (r.rects !== 1 || r.h >= r.lh * 1.5) bad.push(`label ${r.rects} rects, ${r.h}px tall (line ${r.lh}px)`);
          if (r.ellipsis !== "fits" && r.ellipsis !== "ellipsis") bad.push(`overflowing label not ellipsized (${r.ellipsis})`);
          if (!r.oneRow) bad.push("header not one row");
          if (r.refresh !== true) bad.push(`#meetRefresh ${r.refresh}`);
          if (r.close !== true) bad.push(`#meetClose ${r.close}`);
          for (const a of audit) bad.push(`auditBoxes: ${a}`);
          rows.push({ tag, ...r, audit: audit.length });
          if (bad.length) fails.push(`${tag}: ${bad.join("; ")}`);
          if (shots && label === "Hub not running" && !narrow) {
            const b = await page.$eval("#meetings", (m) => { const r = m.getBoundingClientRect(); return { x: r.x, y: r.y, width: r.width, height: 90 }; });
            await page.screenshot({ path: `${shots}/meet-${theme || "default"}-${w}x${h}.png`, clip: { x: Math.max(0, b.x - 4), y: b.y, width: Math.min(b.width + 8, w - Math.max(0, b.x - 4)), height: b.height } });
          }
        }
      }
      // search must not be narrower than the 1440 baseline for the same theme ("Hub not running")
    }
  }
  for (const theme of THEMES) {
    const t = theme || "default";
    const base = rows.find((x) => x.tag === `${t} 1440x900 "Hub not running"`)?.search ?? 0;
    for (const x of rows.filter((y) => y.tag.startsWith(`${t} `) && !y.tag.includes("w360") && y.tag.includes('"Hub not running"')))
      if (x.search + 1 < base && !x.placeholderFits) fails.push(`${x.tag}: search ${x.search}px clips its placeholder and is narrower than the 1440 baseline ${base}px`);
  }
  await page.evaluate(() => document.querySelector("#meetings").style.removeProperty("--meetings-w"));
  return { fails, rows };
}

if (import.meta.main ?? process.argv[1]?.endsWith("demo_p_804.mjs")) {
  const url = process.env.LUCID_DEMO_URL ?? "http://127.0.0.1:8062/";
  const browser = process.env.LUCID_DEMO_CDP_URL
    ? await puppeteer.connect({ browserWSEndpoint: process.env.LUCID_DEMO_CDP_URL })
    : await puppeteer.launch({ headless: true, executablePath: process.env.CHROME_PATH ?? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" });
  const page = await browser.newPage();
  await page.goto(url, { waitUntil: "networkidle2" });
  await page.waitForSelector('.rail-btn[data-rail="meetings"]', { timeout: 15000 });
  // first run: gates (role, email, CUI) cover the window; dismiss each with its skip / standard-use button
  for (let i = 0, misses = 0; i < 12 && misses < 2; i++) {
    await new Promise((r) => setTimeout(r, 1200));
    const btn = await page.evaluateHandle(() => [...document.querySelectorAll(".modal-ov button")].find((b) => b.getBoundingClientRect().width > 0 && /^(Skip|No - standard|I'll do it later|Not now)/.test(b.textContent.trim())));
    if (!btn.asElement()) { misses++; continue; }
    misses = 0;
    await btn.asElement().click();
  }
  const { fails, rows } = await verifyMeetingsHeader(page, process.env.LUCID_DEMO_SHOTS);
  for (const r of rows.filter((x) => !x.tag.includes("w360") && x.tag.includes('"Hub not running"'))) console.log(`  ${r.tag}: rects=${r.rects} h=${r.h} search=${r.search}px placeholderFits=${r.placeholderFits} refresh=${r.refresh} close=${r.close}`);
  if (process.env.LUCID_DEMO_CDP_URL) await page.close(); else await browser.close();
  if (fails.length) { console.error(`FAIL #804 (${fails.length}/${rows.length} states)\n  ${fails.join("\n  ")}`); process.exit(1); }
  console.log(`PASS #804: ${rows.length} states (3 themes x 3 sizes x 2 widths x ${LABELS.length} labels)`);
}
