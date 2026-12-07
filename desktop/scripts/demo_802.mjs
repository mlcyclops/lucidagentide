// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_802.mjs
//
// #802: real-browser regression for the Engineering Reports form. Before the fix every .goal-row label sized to its
// own text, so "Report for", "Audio", "Voice" and "Recent work from" selects started at different x, and #rpSince
// (.rp-repo-sort) was narrow. For each viewport and theme this script opens the panel with a real click and proves:
//   1. #rpRole, #rpProvider, #rpVoice (shown by picking ElevenLabs) and #rpSince share one left edge (1px);
//   2. #rpRole/#rpProvider/#rpVoice share a width and #rpSince ends within 10px of them;
//   3. labels sit on one line, unclipped, and each select is the topmost element at its center;
//   4. auditBoxes (demo_p_spacing_1.mjs) finds no spacing violation in .rp-gen;
//   5. collapsing Repositories hides the period row, and #rpSince still takes a new value.
// The caller owns the engine; run against an isolated QA engine, never a user's working session.
//
// Run: LUCID_DEMO_URL=http://127.0.0.1:8058/ [LUCID_DEMO_CDP_URL=ws://...] node desktop/scripts/demo_802.mjs
//      (no CDP URL: launches headless Chrome from LUCID_DEMO_CHROME or the macOS default path)

import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

export const SIZES = [[1440, 900], [960, 640], [940, 600]];
export const THEMES = ["lucid-dark", "lucid-light", "contrast"];

const pause = (ms) => new Promise((r) => setTimeout(r, ms));

/** Opens Engineering Reports on `page` (already at the app URL) and returns every failed criterion. */
export async function verifyReportsForm(page, label) {
  const fails = [];
  // A fresh QA home shows first-run gates (role, work email), sometimes after load settles: press their visible
  // "Skip" buttons with real mouse clicks, then open the rail panel.
  for (let i = 0; i < 20 && !(await page.$("#rpRole")); i++) {
    const skip = await page.evaluate(() => {
      const b = [...document.querySelectorAll(".modal-ov button, .modal-ov [role=button]")].find((n) => /^(Skip|No - standard use|I'll do it later)/.test(n.textContent.trim()) && n.getBoundingClientRect().width > 0);
      if (!b) return null;
      const r = b.getBoundingClientRect();
      return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
    });
    if (skip) { await page.mouse.click(skip.x, skip.y); await pause(600); continue; }
    await page.click("#railReports").catch(() => {});
    await pause(700);
  }
  if (!(await page.$("#rpRole")) && process.env.LUCID_DEMO_FAILSHOT) await page.screenshot({ path: process.env.LUCID_DEMO_FAILSHOT });
  const check = (ok, msg) => { if (!ok) fails.push(`${label}: ${msg}`); };
  await page.waitForSelector("#rpRole", { visible: true, timeout: 8000 });
  await page.select("#rpProvider", "elevenlabs");
  await page.waitForFunction(() => !document.querySelector("#rpVoiceRow").hidden, { timeout: 3000 });
  await pause(300);
  const m = await page.evaluate(() => {
    const ids = ["rpRole", "rpProvider", "rpVoice", "rpSince"];
    const out = {};
    for (const id of ids) {
      const el = document.getElementById(id);
      el.scrollIntoView({ block: "nearest" }); // the user scrolls a short window's panel to reach "Recent work from"
      const r = el.getBoundingClientRect();
      const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
      const lbl = document.querySelector(`label[for="${id}"]`);
      const lr = lbl.getBoundingClientRect();
      const lh = parseFloat(getComputedStyle(lbl).lineHeight) || parseFloat(getComputedStyle(lbl).fontSize) * 1.4;
      out[id] = { left: r.left, right: r.right, width: r.width, hit: hit === el || el.contains(hit), lblLines: Math.round(lr.height / lh), lblClipped: lbl.scrollWidth > lbl.clientWidth + 1 };
    }
    return out;
  });
  const lefts = Object.values(m).map((v) => v.left);
  check(Math.max(...lefts) - Math.min(...lefts) <= 1, `left edges differ ${JSON.stringify(lefts)}`);
  const w = ["rpRole", "rpProvider", "rpVoice"].map((id) => m[id].width);
  check(Math.max(...w) - Math.min(...w) <= 1, `widths differ ${JSON.stringify(w)}`);
  check(Math.abs(m.rpSince.right - m.rpRole.right) <= 10, `#rpSince right ${m.rpSince.right} vs ${m.rpRole.right}`);
  for (const [id, v] of Object.entries(m)) {
    check(v.hit, `#${id} covered at its center`);
    check(v.lblLines <= 1, `label of #${id} wraps (${v.lblLines} lines)`);
    check(!v.lblClipped, `label of #${id} clipped`);
  }
  const audit = await page.evaluate(auditBoxes, ".rp-gen", MIN_GAP);
  check(audit.length === 0, `auditBoxes: ${audit.join("; ")}`);
  // Collapse Repositories: the period row must hide; expand again; #rpSince must still take a value.
  await page.click("#rpReposH");
  await pause(250);
  const hidden = await page.evaluate(() => { const r = document.querySelector(".rp-period").getBoundingClientRect(); return r.height === 0 || getComputedStyle(document.querySelector(".rp-period")).display === "none"; });
  check(hidden, "period row still visible with Repositories collapsed");
  await page.click("#rpReposH");
  await pause(250);
  await page.select("#rpSince", "14");
  check(await page.$eval("#rpSince", (e) => e.value) === "14", "#rpSince did not take a new value");
  await page.select("#rpSince", "7");
  await page.select("#rpProvider", "script-only");
  return { fails, metrics: m, audit };
}

/** Every size x theme against `url`; returns failures (empty = pass). */
export async function runAll(browser, url, { sizes = SIZES, themes = THEMES, shotDir = null } = {}) {
  const fails = [];
  for (const theme of themes) {
    for (const [width, height] of sizes) {
      const page = await browser.newPage();
      await page.setViewport({ width, height });
      // Pick the theme the way the theme picker persists it (POST /api/settings, same token), then reload.
      await page.goto(url, { waitUntil: "networkidle2" });
      await page.evaluate(async (t) => {
        const token = document.querySelector('meta[name="lucid-token"]')?.content ?? "";
        await fetch("/api/settings", { method: "POST", headers: { "content-type": "application/json", ...(token ? { "x-lucid-token": token } : {}) }, body: JSON.stringify({ theme: t }) });
        localStorage.setItem("lucid.theme", t);
      }, theme);
      await page.reload({ waitUntil: "networkidle2" });
      await page.waitForSelector("#railReports", { visible: true, timeout: 15000 });
      const label = `${theme} ${width}x${height}`;
      try {
        const applied = await page.evaluate(() => document.documentElement.dataset.theme ?? "");
        if (!applied.includes(theme.replace("lucid-", ""))) fails.push(`${label}: theme not applied (data-theme="${applied}")`);
        const r = await verifyReportsForm(page, label);
        fails.push(...r.fails);
        console.log(`${r.fails.length ? "FAIL" : "PASS"} ${label} ${JSON.stringify(Object.fromEntries(Object.entries(r.metrics).map(([k, v]) => [k, [Math.round(v.left), Math.round(v.width)]])))}`);
        if (shotDir) {
          await page.select("#rpProvider", "elevenlabs");
          await page.mouse.move(width - 5, height - 5); // park the pointer so no tooltip covers the form
          await page.evaluate(() => document.querySelector(".rp-gen").scrollIntoView({ block: "start" }));
          await pause(600);
          await page.screenshot({ path: `${shotDir}/${theme}-${width}x${height}.png` });
        }
      } catch (e) { fails.push(`${label}: ${e.message}`); console.log(`FAIL ${label} ${e.message}`); }
      await page.close();
    }
  }
  return fails;
}

if (process.argv[1]?.endsWith("demo_802.mjs")) {
  const url = process.env.LUCID_DEMO_URL;
  if (!url) throw new Error("Set LUCID_DEMO_URL to an isolated QA engine.");
  const { default: puppeteer } = await import("puppeteer-core");
  const cdp = process.env.LUCID_DEMO_CDP_URL;
  const browser = cdp
    ? await puppeteer.connect({ browserWSEndpoint: cdp, defaultViewport: null })
    : await puppeteer.launch({ headless: true, executablePath: process.env.LUCID_DEMO_CHROME ?? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" });
  try {
    const fails = await runAll(browser, url, { shotDir: process.env.LUCID_DEMO_SHOTS ?? null });
    if (fails.length) { console.error(fails.join("\n")); process.exitCode = 1; } else console.log("demo_802: PASS");
  } finally { cdp ? await browser.disconnect() : await browser.close(); }
}
