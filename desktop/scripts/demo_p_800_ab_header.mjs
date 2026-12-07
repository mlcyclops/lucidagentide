// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_800_ab_header.mjs
//
// Issue #800: real-browser acceptance check for the Agent Builder header. Before the fix the "Agent Builder"
// title wrapped to two lines and its toolbar wrapped to three rows at 960 and 940 px wide. For each window size
// this script opens Agent Builder and proves, in what the user sees:
//   1. the title is one line (its text has a single line box);
//   2. every visible toolbar control sits on one row, and the header is one row tall (<= 64px);
//   3. Save and Run stay visible in the bar; every other action is either visible in the bar or listed in ONE
//      "More" menu, whose items are the topmost element at their own centers (document.elementFromPoint);
//   4. Escape closes the More menu; auditBoxes (P-SPACING.1) passes on the header.
// The caller owns the page, engine and browser; run it against an isolated QA engine, never a user's session.
//
// Run: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/ node desktop/scripts/demo_p_800_ab_header.mjs

import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

export const SIZES = [[1440, 900], [960, 640], [940, 600]];
const ACTION_IDS = ["abConnect", "abToolsBtn", "abRunsBtn", "abScheduleBtn", "abHistoryBtn", "abTemplatesBtn", "abValidate", "abSave", "abSecrets", "abRun", "abExport", "abShare", "abImportBtn", "abN8n", "abN8nPush"];
const HEAD = "#agentBuilder .set-head";

export async function verifyAbHeader(page, sizes = SIZES) {
  const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const results = [];
  const failures = [];
  for (const [width, height] of sizes) {
    const where = `${width}x${height}`;
    const fail = (m) => failures.push(`${where}: ${m}`);
    await page.setViewport({ width, height });
    await pause(300);
    const open = await page.evaluate(() => { const v = document.querySelector("#agentBuilder"); return !!v && !v.hidden && v.getBoundingClientRect().width > 0; });
    if (!open) await page.click('.rail-btn[data-rail="agentBuilder"]');
    await page.waitForFunction((s) => document.querySelector(s)?.getBoundingClientRect().width > 0, { timeout: 5000 }, HEAD);
    await pause(400);

    const m = await page.evaluate((head, ids) => {
      const h = document.querySelector(head);
      const shown = (e) => { const r = e.getBoundingClientRect(); return r.width > 0 && r.height > 0 && getComputedStyle(e).visibility !== "hidden"; };
      const title = h.querySelector(".set-title");
      const range = document.createRange(); range.selectNodeContents(title);
      const lineTops = new Set([...range.getClientRects()].filter((r) => r.width > 0).map((r) => Math.round(r.top)));
      const bar = [...h.querySelectorAll("button, select")].filter((b) => shown(b) && b !== title && !title.contains(b) && !b.closest("[role=menu], .markup-pop"));
      const rows = new Set(bar.map((b) => { const r = b.getBoundingClientRect(); return Math.round((r.top + r.bottom) / 2 / 6); }));
      const visibleIds = ids.filter((id) => { const e = document.getElementById(id); return e && shown(e) && h.contains(e); });
      const hiddenActions = [...ids.map((id) => document.getElementById(id)).filter((e) => e && !(shown(e) && h.contains(e))), ...h.querySelectorAll("[data-ab-add]")].filter((e) => !shown(e))
        .map((e) => ({ id: e.id || e.dataset.abAdd, text: (e.textContent || e.getAttribute("aria-label") || e.title || "").trim().replace(/\s+/g, " ") }));
      const more = bar.find((b) => /\bmore\b/i.test(`${b.textContent} ${b.getAttribute("aria-label") ?? ""} ${b.title}`));
      return { titleLines: lineTops.size, titleText: title.textContent.trim(), rows: rows.size, headH: Math.round(h.getBoundingClientRect().height), visibleIds, hiddenActions, hasMore: !!more };
    }, HEAD, ACTION_IDS);
    const entry = { size: where, ...m, hiddenActions: m.hiddenActions.length };
    if (m.titleLines !== 1) fail(`title "${m.titleText}" spans ${m.titleLines} lines`);
    if (m.rows !== 1) fail(`toolbar spans ${m.rows} rows`);
    if (m.headH > 64) fail(`header is ${m.headH}px tall, not one row`);
    for (const id of ["abSave", "abRun"]) if (!m.visibleIds.includes(id)) fail(`${id} is not visible in the bar`);
    const audit = await page.evaluate(auditBoxes, HEAD, MIN_GAP);
    for (const a of audit) fail(`auditBoxes: ${a}`);

    if (m.hiddenActions.length) {
      if (!m.hasMore) fail(`${m.hiddenActions.length} actions are hidden and there is no More button`);
      else {
        const box = await page.evaluate((head) => {
          const b = [...document.querySelector(head).querySelectorAll("button")].find((x) => x.getBoundingClientRect().width > 0 && /\bmore\b/i.test(`${x.textContent} ${x.getAttribute("aria-label") ?? ""} ${x.title}`));
          b.focus(); const r = b.getBoundingClientRect();
          return { x: r.left + r.width / 2, y: r.top + r.height / 2, focused: document.activeElement === b };
        }, HEAD);
        if (!box.focused) fail("More button is not focusable");
        await page.mouse.click(box.x, box.y);
        await pause(300);
        const menu = await page.evaluate((hidden) => {
          const pops = [...document.querySelectorAll(".popover.show, .markup-pop, [role=menu]")].filter((p) => p.getBoundingClientRect().width > 0 && getComputedStyle(p).visibility !== "hidden");
          const pop = pops.at(-1);
          if (!pop) return null;
          const items = [...pop.querySelectorAll("[role=menuitem], button")].filter((n) => n.getBoundingClientRect().height > 0);
          const covered = items.map((row) => {
            const b = row.getBoundingClientRect();
            const hit = document.elementFromPoint(b.left + b.width / 2, b.top + b.height / 2);
            return pop.contains(hit) ? null : `${row.textContent.trim().slice(0, 30)} under ${hit ? `${hit.tagName}.${hit.className}` : "nothing"}`;
          }).filter(Boolean);
          const texts = items.map((n) => `${n.textContent} ${n.getAttribute("aria-label") ?? ""} ${n.dataset.abMore ?? ""} ${n.id}`.toLowerCase());
          const missing = hidden.filter((a) => !texts.some((t) => (a.text && t.includes(a.text.toLowerCase())) || t.includes(a.id.toLowerCase()))).map((a) => a.text || a.id);
          const r = pop.getBoundingClientRect();
          return { items: items.length, covered, missing, onScreen: r.top >= 0 && r.left >= 0 && r.right <= innerWidth && r.bottom <= innerHeight };
        }, m.hiddenActions);
        if (!menu) fail("More did not open a menu");
        else {
          entry.menuItems = menu.items;
          if (menu.covered.length) fail(`More items covered: ${menu.covered.join("; ")}`);
          if (menu.missing.length) fail(`hidden actions not in More: ${menu.missing.join(", ")}`);
          if (!menu.onScreen) fail("More menu runs off screen");
          await page.keyboard.press("Escape");
          await pause(250);
          const still = await page.evaluate(() => [...document.querySelectorAll(".popover.show, .markup-pop, [role=menu]")].some((p) => p.getBoundingClientRect().width > 0 && getComputedStyle(p).visibility !== "hidden"));
          if (still) { fail("Escape did not close the More menu"); await page.mouse.click(box.x, box.y); await pause(250); }
        }
      }
    }
    results.push(entry);
  }
  return { results, failures };
}

if (process.argv[1]?.endsWith("demo_p_800_ab_header.mjs")) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const url = process.env.LUCID_DEMO_URL;
  if (!endpoint || !url) throw new Error("Set LUCID_DEMO_CDP_URL and LUCID_DEMO_URL to an already-running isolated QA browser and engine.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ browserWSEndpoint: endpoint, defaultViewport: null });
  try {
    const page = (await browser.pages()).find((p) => p.url().startsWith(url));
    if (!page) throw new Error(`No existing QA page at ${url}`);
    const { results, failures } = await verifyAbHeader(page);
    console.log(JSON.stringify(results, null, 2));
    if (failures.length) { console.error(`#800 FAILED:\n  ${failures.join("\n  ")}`); process.exitCode = 1; }
    else console.log("#800 passed: Agent Builder title is one line and its toolbar one row at every size; More items are reachable and on top.");
  } finally { await browser.disconnect(); }
}
