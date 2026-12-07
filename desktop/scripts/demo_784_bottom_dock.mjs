// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_784_bottom_dock.mjs
//
// #784: real-browser regression for Ask Lucid docked at the bottom. Before the fix the left rail's 40px buttons
// were flex items that shrank (pitch 44px -> about 31px) when the bottom dock took height, and the status bar was
// pushed up by a margin so it floated mid-window between the app and the dock. For each window size this script
// switches the dock with its own mode buttons (real clicks) and proves, with geometry and document.elementFromPoint:
//   A1 rail button pitch docked bottom equals the pitch docked right / floating; a short rail scrolls instead;
//   A2 the status bar's bottom edge is the window's bottom edge;
//   A3 the dock's bottom edge is the status bar's top edge and the body ends where the dock begins
//      (below RESERVE_MIN_H the dock floats over the body but still sits above the status bar);
//   A4 elementFromPoint hits the status bar, a rail button and the dock header at their centers;
//   A5 docked right and floating keep the status bar at the bottom and the right reserve;
//   auditBoxes (demo_p_spacing_1.mjs) passes on the dock and on the status bar;
//   with Visualize open the view ends at the dock's top edge; the minimized pill (bottom and right) clears the status bar.
// The caller owns the page, engine and browser lifecycle; run it against an isolated QA engine, never a user's
// working session. Ask Lucid's dock mode and the viewport are restored afterwards.
//
// Run: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:5329/ node desktop/scripts/demo_784_bottom_dock.mjs

import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

export const SIZES = [[1440, 900], [960, 640], [940, 600], [940, 520]];
const RESERVE_MIN_H = 560; // dock.ts: below this the bottom dock floats over the body

export async function verifyBottomDock(page, sizes = SIZES) {
  const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const failures = [];
  const results = [];
  const check = (ok, message) => { if (!ok) failures.push(message); return ok; };

  // First-run chrome that would cover the shell (role picker, work email, CUI question, provider prompt,
  // personalization card, toasts over the dock's own buttons) arrives one after another: keep declining until
  // none shows for 2.5 s.
  for (let idle = 0, i = 0; idle < 5 && i < 40; i++) {
    const skip = await page.evaluateHandle(() => [...document.querySelectorAll("button")]
      .find((b) => b.getBoundingClientRect().width > 0 && (/^(Skip\b|Later$|No - standard use|I'll do it later)/.test(b.textContent.trim()) || b.getAttribute("aria-label") === "Dismiss notification")) ?? null);
    const el = skip.asElement();
    if (el) { idle = 0; await el.click().catch(() => {}); } else idle++;
    await pause(500);
  }
  const panelOpen = () => page.evaluate(() => { const d = document.querySelector(".ald"); return !!d && !d.hidden && d.getBoundingClientRect().width > 0; });
  if (!(await panelOpen())) await page.click("#tbAskLucid");
  await page.waitForFunction(() => { const d = document.querySelector(".ald"); return d && d.getBoundingClientRect().width > 0; }, { timeout: 5000 });
  const startMode = await page.evaluate(() => document.querySelector(".ald [aria-pressed=\"true\"].ald-tool")?.getAttribute("aria-label") ?? null);
  const startViewport = page.viewport();

  const measure = () => page.evaluate(() => {
    const box = (e) => { if (!e) return null; const r = e.getBoundingClientRect(); return { top: r.top, bottom: r.bottom, left: r.left, right: r.right, width: r.width, height: r.height }; };
    const rail = document.querySelector(".rail");
    // The app root is drawn at a CSS zoom: a 40px button with a 4px gap measures 40z and 44z on screen. Compare the
    // top group only (buttons before the rail's flex spacer); the spacer's own height changes with the window.
    const zoom = Number(getComputedStyle(document.querySelector("#app")).zoom) || 1;
    const kids = [...rail.children];
    const cut = kids.findIndex((k) => k.classList.contains("spacer"));
    const btns = kids.slice(0, cut < 0 ? kids.length : cut).filter((b) => b.classList.contains("rail-btn") && b.getBoundingClientRect().height > 0);
    const heights = btns.map((b) => Math.round(b.getBoundingClientRect().height / zoom * 10) / 10);
    const pitches = btns.slice(1).map((b, i) => Math.round((b.getBoundingClientRect().top - btns[i].getBoundingClientRect().top) / zoom * 10) / 10);
    const sb = document.querySelector(".statusbar"), dock = document.querySelector(".ald"), body = document.querySelector(".body");
    const hit = (r, want, x) => { if (!r) return false; const e = document.elementFromPoint(x ?? r.left + r.width / 2, r.top + r.height / 2); return !!e && !!want(e); };
    const head = dock.querySelector(".ald-head") ?? dock.querySelector(".ald-tools");
    const visBtn = btns.find((b) => { const r = b.getBoundingClientRect(); const rr = rail.getBoundingClientRect(); return r.top >= rr.top && r.bottom <= rr.bottom; });
    return {
      vw: innerWidth, vh: innerHeight, zoom, heights, pitches, reserveR: document.documentElement.classList.contains("ask-r"),
      railScroll: rail.scrollHeight > rail.clientHeight + 1, railOverflowY: getComputedStyle(rail).overflowY,
      sb: box(sb), dock: box(dock), body: box(body),
      hitSb: hit(box(sb), (e) => e.closest(".statusbar")),
      hitSbLeft: hit(box(sb), (e) => e.closest(".statusbar"), 24), // the part no right or floating dock reaches
      hitRail: hit(box(visBtn), (e) => e.closest(".rail-btn") === visBtn),
      hitHead: hit(box(head), (e) => e.closest(".ald")),
    };
  });
  const near = (a, b) => Math.abs(a - b) <= 1;

  try {
    for (const [w, h] of sizes) {
      await page.setViewport({ width: w, height: h });
      await pause(500);
      const tag = `${w}x${h}`;
      const modes = {};
      for (const mode of ["Float", "Dock right", "Dock bottom"]) {
        await page.click(`.ald .ald-tool[aria-label="${mode}"]`);
        await pause(500); // the dock animates into its new place
        modes[mode] = await measure();
      }
      const base = modes.Float, right = modes["Dock right"], bot = modes["Dock bottom"];
      // A1: same 40px buttons and same pitch as when nothing is docked at the bottom.
      check(bot.heights.every((x) => near(x, 40)), `${tag} A1: rail buttons not 40px docked bottom: ${bot.heights.join(",")}`);
      check(bot.pitches.length > 0 && bot.pitches.every((p) => near(p, 44)) && base.pitches.every((p) => near(p, 44)),
        `${tag} A1: rail pitch docked bottom ${bot.pitches.join(",")} / undocked ${base.pitches.join(",")}, want 44`);
      if (bot.railScroll) check(bot.railOverflowY === "auto" || bot.railOverflowY === "scroll", `${tag} A1: rail overflows but does not scroll (${bot.railOverflowY})`);
      // A2: the status bar keeps the window's bottom edge in every mode.
      for (const [m, s] of Object.entries(modes)) check(near(s.sb.bottom, s.vh), `${tag} A2/A5 ${m}: status bar bottom ${s.sb.bottom} != window ${s.vh}`);
      // A3: the dock sits on the status bar; the body gives way when the reserve is on.
      check(near(bot.dock.bottom, bot.sb.top), `${tag} A3: dock bottom ${bot.dock.bottom} != status bar top ${bot.sb.top}`);
      if (h >= RESERVE_MIN_H) check(bot.body.bottom <= bot.dock.top + 1, `${tag} A3: body bottom ${bot.body.bottom} runs under dock top ${bot.dock.top}`);
      // A4: what the user can see and click.
      check(bot.hitSb, `${tag} A4: status bar center is covered`);
      check(bot.hitRail, `${tag} A4: rail button center is covered`);
      check(bot.hitHead, `${tag} A4: dock header center is covered`);
      // A5: docked right still reserves its width when the right reserve is on, and the status bar stays reachable.
      if (right.reserveR) check(right.body.right <= right.dock.left + 1, `${tag} A5: body right ${right.body.right} runs under the right dock ${right.dock.left}`);
      check(right.hitSbLeft && base.hitSbLeft, `${tag} A5: status bar covered docked right or floating`);
      // auditBoxes on the bottom dock and the status bar.
      for (const root of [".ald", ".statusbar"]) {
        const found = await page.evaluate(auditBoxes, root, MIN_GAP);
        check(found.length === 0, `${tag} auditBoxes ${root}: ${found.slice(0, 4).join("; ")}`);
      }
      // Visualize (a fixed full view) ends at the dock's top edge, never under it (round 2, D1).
      const vizBtn = await page.$("#ctViz");
      if (h >= RESERVE_MIN_H && check(!!vizBtn, `${tag} viz: #ctViz not found`)) { // below RESERVE_MIN_H the dock floats over every view by design
        await vizBtn.click();
        await pause(700);
        const v = await page.evaluate(() => { const e = document.querySelector(".viz-view"), d = document.querySelector(".ald"); const r = e?.getBoundingClientRect(); return r && r.height > 0 ? { vizBottom: r.bottom, dockTop: d.getBoundingClientRect().top } : null; });
        if (check(!!v, `${tag} viz: Visualize view did not open`)) check(v.vizBottom <= v.dockTop + 1, `${tag} viz: .viz-view bottom ${v.vizBottom} runs under dock top ${v.dockTop}`);
        await page.click("[data-viz-close]").catch(() => {}); // the open view covers #ctViz; close it with its own button
        await pause(400);
      }
      // The minimized pill sits above the status bar in bottom and right modes (round 2, D2).
      for (const mode of ["Dock bottom", "Dock right"]) {
        await page.click(`.ald .ald-tool[aria-label="${mode}"]`);
        await pause(400);
        await page.click(`.ald .ald-tool[aria-label="Minimize"]`);
        await pause(500);
        const p = await page.evaluate(() => { const e = document.querySelector(".ald-pill"); const r = e?.getBoundingClientRect(); return r && r.height > 0 ? { pillBottom: r.bottom, sbTop: document.querySelector(".statusbar").getBoundingClientRect().top, edge: e.dataset.edge } : null; });
        if (check(!!p, `${tag} pill ${mode}: no visible pill after Minimize`)) check(p.pillBottom <= p.sbTop + 1, `${tag} pill ${mode} (edge ${p.edge}): pill bottom ${p.pillBottom} covers status bar top ${p.sbTop}`);
        await page.click(".ald-pill").catch(() => {});
        await pause(500);
      }
      results.push({ size: tag, zoom: bot.zoom, pitch: bot.pitches[0], heights: [...new Set(bot.heights)], railScroll: bot.railScroll, sbBottom: bot.sb.bottom, sbTop: bot.sb.top, dockBottom: bot.dock.bottom, dockTop: bot.dock.top, bodyBottom: bot.body.bottom,
        right: { reserveR: right.reserveR, dock: right.dock, bodyRight: right.body.right, sbBottom: right.sb.bottom }, float: { dock: base.dock, sbBottom: base.sb.bottom } });
    }
  } finally {
    if (startMode) await page.click(`.ald .ald-tool[aria-label="${startMode}"]`).catch(() => {});
    if (startViewport) await page.setViewport(startViewport).catch(() => {});
  }
  return { results, failures };
}

if (import.meta.main || (typeof process !== "undefined" && process.argv[1]?.endsWith("demo_784_bottom_dock.mjs"))) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const url = process.env.LUCID_DEMO_URL;
  if (!endpoint || !url) throw new Error("Set LUCID_DEMO_CDP_URL and LUCID_DEMO_URL to an already-running isolated QA browser and engine.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ browserWSEndpoint: endpoint, defaultViewport: null });
  try {
    const page = (await browser.pages()).find((p) => p.url() === url);
    if (!page) throw new Error(`No existing QA page at ${url}`);
    const { results, failures } = await verifyBottomDock(page);
    console.log(JSON.stringify(results, null, 2));
    if (failures.length) { console.error(failures.join("\n")); process.exitCode = 1; }
    else console.log("#784 passed: docked bottom, Ask Lucid sits on the status bar at the window's bottom edge and the rail keeps its 44px pitch.");
  } finally { await browser.disconnect(); }
}
