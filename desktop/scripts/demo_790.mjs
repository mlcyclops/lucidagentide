// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_790.mjs
//
// #790: real-browser regression for the collapsed inspector rail's metrics/Agents toggle. For each theme
// (default, light, contrast) and window size (1440x900, 960x640, 940x600) it drives the toggle with real mouse
// input and asserts what the user sees:
//   1. the uncounted lines tile reads "count" (a click-to-count call to action, owner ruling 2026-12-07) and is the topmost element at its center (still clickable);
//   2. the quarantine tile label reads "quarantined" on one line, not clipped;
//   3. the toggle is the topmost element at its center, and once the pointer leaves it no tooltip is showing;
//   4. the main column keeps the same left/right edges in the metrics view and the Agents view;
//   5. auditBoxes (demo_p_spacing_1.mjs) passes on #railTiles.
// Before the fix the Agents view pinned the rail to a width read in JS, which jumped about 8px (zoomed rect read
// back as CSS px), then 1.5px plus layout rounding jitter; now the hidden metric tiles stay in flow at zero height.
//
// Run against an isolated QA engine, never a user's working session:
//   node desktop/scripts/demo_790.mjs                       (launches Chrome, http://127.0.0.1:8034/)
//   LUCID_DEMO_URL=http://127.0.0.1:8035/ node desktop/scripts/demo_790.mjs
//   LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=... node desktop/scripts/demo_790.mjs

import puppeteer from "puppeteer-core";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const THEMES = ["lucid-dark", "lucid-light", "contrast"];
const SIZES = [[1440, 900], [960, 640], [940, 600]];

export async function verify790(page) {
  const fails = [];
  const check = (ok, msg) => { if (!ok) fails.push(msg); };
  const center = (sel) => page.$eval(sel, (n) => { const r = n.getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2 }; });
  const hits = (sel) => page.evaluate((s) => { const n = document.querySelector(s); if (!n) return `no ${s}`; const r = n.getBoundingClientRect(); const e = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2); return n.contains(e) ? true : `under ${e ? `${e.tagName}#${e.id}.${e.className}` : "nothing"}`; }, sel);
  const mainEdges = () => page.$eval("main", (n) => { const r = n.getBoundingClientRect(); return [r.left, r.right]; });
  const tipShowing = () => page.$eval("#tip", (t) => t.classList.contains("show") || Number(getComputedStyle(t).opacity) > 0);
  const agentsView = () => page.$eval("#inspector", (n) => n.classList.contains("agents-view"));
  const away = async () => { const c = await center("main"); await page.mouse.move(c.x, c.y, { steps: 6 }); await pause(700); };
  const flip = async () => { const c = await center("#railAgents"); await page.mouse.move(c.x, c.y, { steps: 4 }); await pause(450); await page.mouse.click(c.x, c.y); await pause(500); await away(); };

  for (const theme of THEMES) for (const [w, h] of SIZES) {
    const at = `${theme} ${w}x${h}`;
    await page.setViewport({ width: w, height: h });
    await page.evaluate((t) => { document.documentElement.dataset.theme = t; }, theme);
    if (!(await page.$eval("#inspector", (n) => n.classList.contains("rail")))) { await page.click("#inspCollapse"); await pause(600); }
    if (await agentsView()) await flip();
    await away();

    const lines = await page.$eval('#railTiles [data-tile="lines"] .n', (n) => n.textContent);
    check(lines === "count" || lines.startsWith("+"), `${at}: lines tile value is "${lines}", want "count" (or a counted "+N")`);
    if (lines !== "count") console.log(`!!! ${at}: lines tile shows counted "${lines}", the "count" call to action was NOT exercised`);
    const linesHit = await hits('#railTiles [data-tile="lines"]');
    check(linesHit === true, `${at}: lines tile is covered: ${linesHit}`);
    const q = await page.$eval('#railTiles [data-tile="quarantined"] .l', (n) => ({ text: n.textContent, clipped: n.scrollWidth > n.clientWidth + 0.5 || n.scrollWidth > n.parentElement.clientWidth })).catch(() => null);
    check(q && q.text === "quarantined" && !q.clipped, `${at}: quarantine label ${JSON.stringify(q)}`);
    const audit = await page.evaluate(auditBoxes, "#railTiles", MIN_GAP);
    check(audit.length === 0, `${at}: auditBoxes #railTiles: ${audit.join("; ")}`);
    const toggleHit = await hits("#railAgents");
    check(toggleHit === true, `${at}: the toggle is covered: ${toggleHit}`);

    // Several flips: each view must land on the metrics view's edges every time, not just the first round trip.
    const before = await mainEdges();
    const seen = [];
    for (let k = 0; k < 4; k++) {
      await flip();
      const want = k % 2 === 0;
      check((await agentsView()) === want, `${at}: flip ${k + 1} did not open the ${want ? "Agents" : "metrics"} view`);
      check(!(await tipShowing()), `${at}: a tooltip is still showing after leaving the toggle (flip ${k + 1})`);
      seen.push(await mainEdges());
    }
    // Exact (spec: +-0px). The old JS width pin moved 1.5px to 8px, then jittered 0.016px from layout rounding.
    const same = (a, b) => Math.abs(a[0] - b[0]) < 0.001 && Math.abs(a[1] - b[1]) < 0.001;
    check(seen.every((e) => same(before, e)), `${at}: main column moved: metrics ${before} then ${seen.map((e) => e.join(",")).join(" / ")}`);
    console.log(`${at}: lines "${lines}", quarantine ${JSON.stringify(q?.text)}, main right ${before[1]} -> ${seen.map((e) => e[1]).join(" -> ")}`);
  }
  return fails;
}

if (import.meta.url === `file://${process.argv[1]}`) {
  const url = process.env.LUCID_DEMO_URL || "http://127.0.0.1:8034/";
  const browser = process.env.LUCID_DEMO_CDP_URL
    ? await puppeteer.connect({ browserWSEndpoint: process.env.LUCID_DEMO_CDP_URL })
    : await puppeteer.launch({ executablePath: process.env.CHROME_PATH || "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", headless: true });
  let fails = ["did not run"];
  try {
    const page = await browser.newPage();
    await page.setViewport({ width: 1440, height: 900 });
    await page.goto(url, { waitUntil: "networkidle2" });
    await page.waitForSelector("#railAgents", { timeout: 30000 });
    // First-run gates (role, email, gov mode, provider, coach cards): take the "not now" choice until none is left.
    const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], .toast .h button[aria-label^=dismiss i]";
    for (let i = 0; i < 12; i++) {
      await page.evaluate((g) => [...document.querySelectorAll(g)].find((n) => n.getBoundingClientRect().width > 0)?.click(), GATES);
      await pause(500);
    }
    fails = await verify790(page);
  } finally {
    if (process.env.LUCID_DEMO_CDP_URL) browser.disconnect(); else await browser.close();
  }
  if (fails.length) { console.error(`FAIL (${fails.length})\n${fails.join("\n")}`); process.exit(1); }
  console.log("PASS demo_790");
}
