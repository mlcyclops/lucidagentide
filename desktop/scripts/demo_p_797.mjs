// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_797.mjs
//
// #797: Settings > Voice > ElevenLabs card. Before the fix the "Which plan do I need? Open the guide" link
// rendered at button size (~15px) next to an 11.5px note, its info icon sat on the cap line, and the note's
// inline links ("Create an account", "API keys") and "air-gap/DoD" broke across lines in a narrow window.
// At each window size this script opens the real card and proves:
//   1. the guide link's computed font-size equals the note's, and its icon is vertically centered on the text;
//   2. every link in the note stays on one line (one client rect), and "air-gap/DoD" is not split;
//   3. document.elementFromPoint at the guide link's center hits the link (nothing covers it);
//   4. auditBoxes (demo_p_spacing_1.mjs) finds no spacing problem in the Voice card.
// The caller owns the page, engine and browser; run it against an isolated QA engine, never a working session.
//
// Run: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/ node desktop/scripts/demo_p_797.mjs

import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

export const SIZES = [[1440, 900], [960, 640], [940, 600]];
const CARD = '#settings .set-coll[data-sec="voice"]';

async function openVoice(page) {
  const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  if (!(await page.evaluate(() => document.body.classList.contains("set-open")))) await page.click('.rail-btn[data-rail="settings"]');
  await page.waitForSelector("#settings .set-nav-it", { visible: true, timeout: 5000 });
  await page.click('#settings .set-nav-it[data-set-cat="voice"]');
  await page.mouse.move(page.viewport().width - 2, page.viewport().height - 2); // park the pointer so the nav tooltip does not cover the card
  await pause(400);
  await page.$eval(`${CARD} > .set-coll-h`, (h) => { if (!h.parentElement.classList.contains("open")) h.click(); });
  await page.waitForSelector(`${CARD} [data-guide="elevenlabs"]`, { visible: true, timeout: 8000 });
  await page.$eval(`${CARD} [data-guide="elevenlabs"]`, (g) => g.closest(".prov").scrollIntoView({ block: "center" }));
  await pause(300);
}

export async function verify797(page, sizes = SIZES) {
  const problems = [];
  for (const [width, height] of sizes) {
    await page.setViewport({ width, height });
    await new Promise((resolve) => setTimeout(resolve, 400));
    await openVoice(page);
    const at = `${width}x${height}`;
    const m = await page.$eval(`${CARD} [data-guide="elevenlabs"]`, (guide) => {
      const prov = guide.closest(".prov");
      const note = prov.querySelector(".prov-hint > span") ?? prov.querySelector(".prov-hint");
      const g = guide.getBoundingClientRect();
      const svg = guide.querySelector("svg")?.getBoundingClientRect();
      const range = document.createRange();
      range.selectNodeContents(guide);
      const textRects = [...range.getClientRects()].filter((r) => r.width > 0);
      // the guide's text line (excluding the icon) to compare centers against
      const txt = [...guide.childNodes].filter((n) => n.nodeType === 3 && n.textContent.trim());
      const tr = txt.length ? (() => { const r = document.createRange(); r.setStart(txt[0], 0); r.setEnd(txt.at(-1), txt.at(-1).length); return r.getBoundingClientRect(); })() : g;
      const hit = document.elementFromPoint(g.left + g.width / 2, g.top + g.height / 2);
      const links = [...note.querySelectorAll("a")].map((a) => ({ text: a.textContent.trim(), lines: a.getClientRects().length }));
      let airgap = null;
      const walker = document.createTreeWalker(note, NodeFilter.SHOW_TEXT);
      for (let n = walker.nextNode(); n; n = walker.nextNode()) {
        const hitAt = /air[-\u2011]gap\/DoD/.exec(n.textContent);
        if (!hitAt) continue;
        const r = document.createRange(); r.setStart(n, hitAt.index); r.setEnd(n, hitAt.index + hitAt[0].length);
        airgap = new Set([...r.getClientRects()].map((q) => Math.round(q.top))).size;
      }
      if (airgap === null) airgap = -1; // the phrase vanished: a copy change, not a pass
      return {
        guideFont: getComputedStyle(guide).fontSize, noteFont: getComputedStyle(note).fontSize,
        iconOff: svg ? Math.abs((svg.top + svg.bottom) / 2 - (tr.top + tr.bottom) / 2) : 0,
        guideLines: new Set(textRects.map((r) => Math.round(r.top))).size,
        hit: guide.contains(hit), hitName: hit ? `${hit.tagName}.${hit.className}` : "nothing", links, airgap,
      };
    });
    if (m.guideFont !== m.noteFont) problems.push(`${at}: guide link font-size ${m.guideFont} != note font-size ${m.noteFont}`);
    if (m.iconOff > 1.5) problems.push(`${at}: guide icon center is ${m.iconOff.toFixed(1)}px off the text center`);
    if (!m.hit) problems.push(`${at}: elementFromPoint at the guide link center hits ${m.hitName}`);
    for (const l of m.links) if (l.lines !== 1) problems.push(`${at}: note link "${l.text}" spans ${l.lines} lines`);
    if (m.airgap !== null && m.airgap !== 1) problems.push(`${at}: "air-gap/DoD" is split across ${m.airgap} lines`);
    for (const f of await page.evaluate(auditBoxes, CARD, MIN_GAP)) problems.push(`${at}: auditBoxes: ${f}`);
  }
  return problems;
}

if (process.argv[1]?.endsWith("demo_p_797.mjs")) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const url = process.env.LUCID_DEMO_URL;
  if (!endpoint || !url) throw new Error("Set LUCID_DEMO_CDP_URL and LUCID_DEMO_URL to an already-running isolated QA browser and engine.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ browserWSEndpoint: endpoint, defaultViewport: null });
  try {
    const page = (await browser.pages()).find((p) => p.url() === url);
    if (!page) throw new Error(`No existing QA page at ${url}`);
    const problems = await verify797(page);
    for (const p of problems) console.log(`  x ${p}`);
    if (problems.length) { console.error(`#797 FAILED: ${problems.length} problems.`); process.exitCode = 1; }
    else console.log(`#797 passed at ${SIZES.map((s) => s.join("x")).join(", ")}: guide link matches the note size, links stay on one line, guide is clickable, card spacing clean.`);
  } finally { await browser.disconnect(); }
}
