// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_803.mjs
//
// #803: real-browser regression for the palette's inspector commands. Before the fix, "Open AI-authored code
// ledger" (and "Open Security panel") with a docked right-edge view open (Skills, Trainer, Knowledge, Agent Builder)
// lit the Memory/Security rail button but left the docked view on screen, so the inspector never showed.
// For each viewport and each docked view this script opens the view through its rail button with real mouse input,
// runs the palette command by typing it, and proves:
//   1. the docked view is gone;
//   2. exactly one .rail-btn is active, and it is the one for the opened inspector tab;
//   3. the AI-authored code section is open, and document.elementFromPoint at its header center hits it;
//   4. "Open Security panel" from Skills shows the security inspector with only Security lit;
//   5. a second click on the Skills rail button still closes Skills (rail toggle unchanged);
//   6. auditBoxes (demo_p_spacing_1.mjs) finds no spacing problems in the inspector.
// It launches its own headless Chrome against an already-running isolated QA engine, never a user's session.
//
// Run: HOME=$(mktemp -d) PORT=8060 bun run desktop/dev.ts   (in another shell)
//      LUCID_DEMO_URL=http://127.0.0.1:8060/ bun desktop/scripts/demo_803.mjs
// Optional: LUCID_DEMO_SHOTS=<dir> writes one frame per viewport and theme of the ledger-open state.

import { MIN_GAP, auditBoxes } from "./demo_p_spacing_1.mjs";

export const VIEWS = { skills: "#skillsDir", trainer: "#trainerPanel", knowledge: "#knowledge", agentBuilder: "#agentBuilder" };
export const SIZES = [[1440, 900], [960, 640], [940, 600]];
const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

const shown = (page, sel) => page.evaluate((s) => { const n = document.querySelector(s); return !!n && !n.hidden && n.getBoundingClientRect().width > 0; }, sel);
const activeRails = (page) => page.$$eval(".rail-btn.active", (bs) => bs.map((b) => b.dataset.rail));

async function clickRail(page, rail) {
  const b = await page.$(`.rail-btn[data-rail="${rail}"]`);
  const box = await b?.boundingBox();
  if (!box) throw new Error(`rail button ${rail} is not on screen`);
  await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
  await pause(500);
}

async function runCommand(page, title) {
  const box = await (await page.$("#railCmd"))?.boundingBox();
  if (!box) throw new Error("the Commands rail button is not on screen");
  await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
  await page.waitForSelector(".palette.show input", { visible: true, timeout: 3000 })
    .catch(async (e) => { await page.screenshot({ path: "/tmp/demo_803_nopalette.png" }); throw e; });
  await pause(60);
  await page.keyboard.type(title);
  await pause(120);
  const first = await page.$eval(".palette .pal-item.sel .t", (n) => n.textContent);
  if (first !== title) throw new Error(`palette picked "${first}" for "${title}"`);
  await page.keyboard.press("Enter");
  await pause(600);
}

/** The ledger section, scrolled into view: is it open, and is it the topmost thing at its header center? */
const ledger = (page) => page.evaluate(() => {
  const acc = document.querySelector('#inspector .acc[data-acc="mem.ailoc"]');
  if (!acc || acc.getBoundingClientRect().width === 0) return { found: false };
  const head = acc.querySelector(".acc-head");
  head.scrollIntoView({ block: "nearest" });
  const r = head.getBoundingClientRect();
  const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
  return { found: true, open: acc.classList.contains("open"), hits: acc.contains(hit), hit: hit ? `${hit.tagName}.${hit.className}` : "nothing" };
});

export async function verify803(page, { shots, theme = "" } = {}) {
  const fails = [];
  const check = (cond, msg) => { if (!cond) fails.push(msg); };
  const results = [];
  for (const [w, h] of SIZES) {
    await page.setViewport({ width: w, height: h });
    await pause(400);
    const at = `${w}x${h}`;
    for (const [view, sel] of Object.entries(VIEWS)) {
      await clickRail(page, view);
      check(await shown(page, sel), `${at} ${view}: rail click did not open ${sel}`);
      await runCommand(page, "Open AI-authored code ledger");
      const stillOpen = await shown(page, sel);
      const active = await activeRails(page);
      const l = await ledger(page);
      check(!stillOpen, `${at} ${view}: ${sel} still on screen after "Open AI-authored code ledger"`);
      check(active.length === 1 && active[0] === "memory", `${at} ${view}: active rail buttons ${JSON.stringify(active)}, want ["memory"]`);
      check(l.found && l.open, `${at} ${view}: AI-authored code section not visible and open (${JSON.stringify(l)})`);
      check(l.hits, `${at} ${view}: elementFromPoint at the ledger header hits ${l.hit}`);
      results.push({ at, from: view, docked: stillOpen, active, ledger: l.hits });
      if (view === "skills") {
        const problems = await page.evaluate(auditBoxes, "#inspector", MIN_GAP);
        for (const p of problems) fails.push(`${at} inspector spacing: ${p}`);
        if (shots) await page.screenshot({ path: `${shots}/after-${theme || "default"}-${at}.png` });
      }
    }
    // Security from Skills
    await clickRail(page, "skills");
    await runCommand(page, "Open Security panel");
    const secActive = await activeRails(page);
    check(!(await shown(page, "#skillsDir")), `${at} security: Skills still on screen`);
    check(secActive.length === 1 && secActive[0] === "security", `${at} security: active rail buttons ${JSON.stringify(secActive)}`);
    check(await shown(page, "#inspector"), `${at} security: inspector hidden`);
    // Rail toggle unchanged: a second click closes the docked view, switching swaps them
    await clickRail(page, "skills");
    await clickRail(page, "trainer");
    check(!(await shown(page, "#skillsDir")) && (await shown(page, "#trainerPanel")), `${at} toggle: Skills -> Trainer did not swap views`);
    await clickRail(page, "trainer");
    check(!(await shown(page, "#trainerPanel")), `${at} toggle: second Trainer click did not close it`);
    await clickRail(page, "skills");
    await clickRail(page, "skills");
    check(!(await shown(page, "#skillsDir")), `${at} toggle: second Skills click did not close it`);
    results.push({ at, security: secActive, toggle: "checked" });
  }
  return { results, fails };
}

/** Dismiss the first-launch dialogs of a fresh QA engine (role gate, work email, personalization card). */
export async function firstRun(page) {
  await pause(4000);
  let quiet = 0;
  for (let i = 0; i < 20 && quiet < 3; i++) {
    const hit = await page.$$eval("button", (bs) => {
      const b = bs.find((x) => x.getBoundingClientRect().width > 0 && /^(Skip|No - standard use|I'll do it later|Later$)/.test(x.textContent.trim()));
      b?.click();
      return !!b;
    });
    quiet = hit ? 0 : quiet + 1;
    await pause(800);
  }
}

if (process.argv[1]?.endsWith("demo_803.mjs")) {
  const url = process.env.LUCID_DEMO_URL ?? "http://127.0.0.1:8060/";
  const shots = process.env.LUCID_DEMO_SHOTS;
  const chrome = process.env.CHROME_PATH ?? (process.platform === "darwin" ? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" : "google-chrome");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.launch({ executablePath: chrome, headless: true, args: ["--force-color-profile=srgb", "--hide-scrollbars"] });
  let failed = 0;
  try {
    const page = await browser.newPage();
    await page.setViewport({ width: 1440, height: 900 });
    await page.goto(url, { waitUntil: "domcontentloaded" });
    await firstRun(page);
    for (const theme of shots ? ["", "lucid-light", "contrast"] : [""]) {
      await page.evaluate((t) => { if (t) document.documentElement.dataset.theme = t; else delete document.documentElement.dataset.theme; }, theme);
      const { results, fails } = await verify803(page, { shots, theme });
      console.log(JSON.stringify({ theme: theme || "default", results }));
      for (const f of fails) console.log(`  x ${f}`);
      failed += fails.length;
    }
  } finally { await browser.close(); }
  if (failed) { console.error(`#803 FAILED: ${failed} problems.`); process.exitCode = 1; }
  else console.log("#803 passed: palette inspector commands close Skills, Trainer, Knowledge and Agent Builder, light only the matching rail button, and show the ledger on top at 1440x900, 960x640 and 940x600.");
}
