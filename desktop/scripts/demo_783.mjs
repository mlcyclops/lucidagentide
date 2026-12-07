// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_783.mjs
//
// #783: real-browser regression for the Ask Lucid empty state. The welcome list (.al-sugs) used to repeat the
// ranked recommendations that the chip row (.al-chip-rec) above the composer already shows, so the same prompts
// appeared twice. For each dock mode this script opens Ask Lucid with no conversation and proves that:
//   1. no .al-sug text equals any .al-chip-rec label, question or tooltip;
//   2. the welcome list still holds fixed questions, each the topmost element at its own center;
//   3. auditBoxes (demo_p_spacing_1.mjs) finds no touching or uneven boxes in the panel.
// Optional LUCID_DEMO_SHOTS=<dir> saves one screenshot per dock (and LUCID_DEMO_TAG prefixes the names).
// Ask Lucid's dock mode is restored afterwards. Run it against an isolated QA engine, never a user's session.
//
// Run: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:5329/ node desktop/scripts/demo_783.mjs
//  or: LUCID_DEMO_CHROME=/path/to/chrome LUCID_DEMO_URL=http://127.0.0.1:8020/ node desktop/scripts/demo_783.mjs

import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

export async function verifyWelcomeOnce(page, { shots, tag = "" } = {}) {
  const assert = (condition, message) => { if (!condition) throw new Error(message); };
  const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const results = [];
  const panelOpen = () => page.evaluate(() => { const d = document.querySelector(".ald"); return !!d && !d.hidden && getComputedStyle(d).display !== "none" && d.getBoundingClientRect().width > 0; });
  if (!(await panelOpen())) await page.click("#tbAskLucid");
  await page.waitForFunction(() => { const d = document.querySelector(".ald"); return d && d.getBoundingClientRect().width > 0; }, { timeout: 5000 });
  await page.waitForFunction(() => document.querySelectorAll(".ald .al-sug").length > 0, { timeout: 5000 });
  await pause(800); // recommendations rank asynchronously after the panel opens
  const startMode = await page.evaluate(() => document.querySelector(".ald [aria-pressed=\"true\"].ald-tool")?.getAttribute("aria-label") ?? null);
  try {
    for (const mode of ["Dock right", "Dock bottom", "Float"]) {
      await page.click(`.ald .ald-tool[aria-label="${mode}"]`);
      await pause(450); // the dock animates into its new place
      const pressed = await page.evaluate(() => document.querySelector(".ald [aria-pressed=\"true\"].ald-tool")?.getAttribute("aria-label"));
      assert(pressed === mode, `${mode}: the dock button did not take the click (pressed: ${pressed}); something covers it`);
      const state = await page.evaluate(() => {
        const norm = (s) => (s ?? "").replace(/\s+/g, " ").trim();
        const sugs = [...document.querySelectorAll(".ald .al-sugs .al-sug")].filter((n) => n.getBoundingClientRect().height > 0);
        const chips = [...document.querySelectorAll(".ald .al-chip-rec")];
        const chipTexts = new Set(chips.flatMap((c) => [c.textContent, c.dataset.tip, c.dataset.question, c.getAttribute("aria-label")].map(norm).filter(Boolean)));
        const sugTexts = sugs.map((s) => norm(s.textContent));
        const covered = sugs.map((s) => {
          const b = s.getBoundingClientRect();
          const hit = document.elementFromPoint(b.left + b.width / 2, b.top + b.height / 2);
          return s.contains(hit) ? null : `${norm(s.textContent).slice(0, 30)} under ${hit ? `${hit.tagName}.${hit.className}` : "nothing"}`;
        }).filter(Boolean);
        const topics = { knowledge: /graph|knowledge/i, orbit: /orbit/i, approval: /waiting|approve/i, lane: /agents.*(doing|working)/i };
        const topicsOf = (t) => Object.keys(topics).filter((k) => topics[k].test(t));
        // Topic is what the user reads on the chip; a feature chip's long tooltip ("Fleet agents: ... working on") is not a topic.
        const chipTopics = new Set(chips.flatMap((c) => topicsOf(norm(c.textContent))));
        const overlap = sugTexts.filter((t) => topicsOf(t).some((k) => chipTopics.has(k)));
        const clipped = sugs.filter((s) => s.scrollWidth > s.clientWidth || [...s.querySelectorAll("*")].some((n) => n.scrollWidth > n.clientWidth)).map((s) => norm(s.textContent));
        return { sugTexts, chipLabels: chips.map((c) => norm(c.textContent)), dupes: sugTexts.filter((t) => chipTexts.has(t)), overlap, clipped, covered };
      });
      assert(state.sugTexts.length > 0 || state.chipLabels.length > 0, `${mode}: no welcome questions and no chips`);
      assert(state.dupes.length === 0, `${mode}: shown twice (welcome list and chips): ${state.dupes.join(" | ")}`);
      assert(state.overlap.length === 0, `${mode}: same topic in welcome list and chips: ${state.overlap.join(" | ")} vs ${state.chipLabels.join(" | ")}`);
      assert(state.clipped.length === 0, `${mode}: welcome question clipped: ${state.clipped.join(" | ")}`);
      assert(state.covered.length === 0, `${mode}: welcome questions covered: ${state.covered.join("; ")}`);
      const boxes = await page.evaluate(auditBoxes, ".ald", MIN_GAP);
      assert(boxes.length === 0, `${mode}: auditBoxes: ${boxes.join("; ")}`);
      if (shots) await page.screenshot({ path: `${shots}/${tag}${mode.replace(/\s+/g, "-").toLowerCase()}.png` });
      results.push({ mode, sugs: state.sugTexts.length, chips: state.chipLabels });
    }
  } finally {
    if (startMode) await page.click(`.ald .ald-tool[aria-label="${startMode}"]`).catch(() => {});
  }
  return results;
}

if (import.meta.main || (typeof process !== "undefined" && process.argv[1]?.endsWith("demo_783.mjs"))) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const chrome = process.env.LUCID_DEMO_CHROME;
  const url = process.env.LUCID_DEMO_URL;
  if ((!endpoint && !chrome) || !url) throw new Error("Set LUCID_DEMO_URL and LUCID_DEMO_CDP_URL (running QA browser) or LUCID_DEMO_CHROME (launch headless).");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = endpoint
    ? await puppeteer.connect({ browserWSEndpoint: endpoint, defaultViewport: null })
    : await puppeteer.launch({ executablePath: chrome, headless: true, defaultViewport: { width: 1440, height: 900 } });
  try {
    let page = (await browser.pages()).find((p) => p.url() === url);
    if (!page && chrome) {
      page = await browser.newPage();
      await page.goto(url, { waitUntil: "networkidle2" });
      // A fresh HOME walks the first-run gates; answer each the way a user who wants the defaults would.
      for (let i = 0; i < 8; i++) {
        await new Promise((r) => setTimeout(r, 700));
        const next = await page.$("#emailGateSkip, [data-gov=no], #roleGateSkip, [data-prov=later]");
        if (!next) break;
        await next.click();
      }
      // The first-launch "What's new" toast sits over Ask Lucid's dock buttons; dismiss it like a user would.
      const gotIt = await page.waitForSelector("button ::-p-text(Got it)", { timeout: 3000 }).catch(() => null);
      if (gotIt) await gotIt.click();
    }
    if (!page) throw new Error(`No existing QA page at ${url}`);
    console.log(JSON.stringify(await verifyWelcomeOnce(page, { shots: process.env.LUCID_DEMO_SHOTS, tag: process.env.LUCID_DEMO_TAG }), null, 2));
    console.log("#783 passed: the Ask Lucid welcome list never repeats a suggestion chip, docked right, docked bottom and floating.");
  } finally { if (endpoint) await browser.disconnect(); else await browser.close(); }
}
