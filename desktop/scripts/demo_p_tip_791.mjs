// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_tip_791.mjs
//
// #791: a tooltip must not come back after its trigger is clicked. Before the fix, pointerdown hid the tip but
// reset `cur`, so the next mouseover inside the same trigger (a child, or the re-rendered node under the pointer)
// scheduled it again ~340ms later, over the card text or composer. With real mouse input (page.mouse) this proves:
//   1. Settings nav "Knowledge": hover 600ms shows the tip; click; 800ms of small moves inside the row: no #tip.show,
//      and elementFromPoint where the tip stood hits page content, not the tip.
//   2. The same for rail Commands, composer Fleet and a composer button (Timeline; Send is disabled when empty).
//   3. Leaving and re-entering the trigger shows the tip again after the delay.
//   4. Hovering a different trigger after the click shows its tip.
//   5. Keyboard Tab focus still shows the tip.
// Every check runs per theme (default, lucid-light, contrast) and per window size (1440x900, 960x640, 940x600).
//
// Run: node desktop/scripts/demo_p_tip_791.mjs http://localhost:8036/
//   (launches headless Chrome; set LUCID_DEMO_CHROME to another binary; LUCID_DEMO_CDP_URL to reuse a browser)

const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const assert = (cond, msg) => { if (!cond) throw new Error(msg); };
const tipShown = (page) => page.evaluate(() => { const t = document.getElementById("tip"); return !!t && t.classList.contains("show"); });
// Hover shows the tip after its 340ms delay. Wait up to 1.5s for it: moving between a trigger's own children
// (or the layout pass when the tip appears) restarts the delay, which is older behavior than #791.
const tipWithin = async (page) => { for (let t = 0; t < 1500; t += 100) { await pause(100); if (t >= 300 && await tipShown(page)) return true; } return false; };
const tipRect = (page) => page.evaluate(() => { const r = document.getElementById("tip").getBoundingClientRect(); return { x: r.left, y: r.top, w: r.width, h: r.height }; });

async function box(page, sel) {
  const el = await page.$(sel);
  assert(el, `no ${sel}`);
  const b = await el.boundingBox();
  assert(b && b.width > 0, `${sel} is hidden`);
  return b;
}

async function hoverAway(page) { await page.mouse.move(700, 5); await pause(150); }

// An isolated HOME has no provider and no first-run answers: take each modal's plain default (gov gate: standard
// use; role gate and work email: Skip; provider prompt, which a Fleet click also opens: I'll do it later).
async function dismissFirstRun(page) {
  for (let i = 0; i < 8; i++) {
    const skipped = await page.evaluate(() => { const b = [...document.querySelectorAll(".modal-ov button")].find((n) => n.getBoundingClientRect().width > 0 && /^(Skip|No - standard|I'll do it later)/.test(n.textContent.trim())); b?.click(); return !!b; });
    if (!skipped) break;
    await pause(600);
  }
}

const at = (page, x, y) => page.evaluate((x, y) => { const h = document.elementFromPoint(x, y); return h ? `${h.tagName}#${h.id}.${String(h.className).slice(0, 40)}` : "nothing"; }, x, y);
// LUCID_DEMO_SHOTS=<dir> keeps a screenshot of each failed hover check
const shot = (page, label) => process.env.LUCID_DEMO_SHOTS ? page.screenshot({ path: `${process.env.LUCID_DEMO_SHOTS}/fail-${label.replace(/\W+/g, "_")}.png` }) : null;

// Criteria 1-4 for one trigger. `after` closes whatever the click opened, `other` is a second trigger.
async function checkTrigger(page, name, sel, other, after) {
  await hoverAway(page);
  const b = await box(page, sel);
  const cx = b.x + b.width / 2, cy = b.y + b.height / 2;
  await page.mouse.move(cx, cy, { steps: 4 });
  const shown = await tipWithin(page);
  if (!shown) await shot(page, `c1-${name}`);
  assert(shown, `${name}: hover did not show the tip within 1.5s`);
  const tr = await tipRect(page);
  await page.mouse.down(); await page.mouse.up();
  // small moves inside the trigger (crosses child nodes, like a resting hand), sampling #tip every 50ms for 900ms
  const xs = [b.x + 4, b.x + b.width / 2, b.x + b.width - 4];
  let seen = 0;
  for (let i = 0; i < 18; i++) {
    if (i < 4) {
      const nb = (await page.$(sel)) ? await box(page, sel) : b;
      await page.mouse.move(Math.min(xs[i % 3], nb.x + nb.width - 2), nb.y + nb.height / 2 + ((i % 2) ? 2 : -2));
    }
    await pause(50);
    if (await tipShown(page)) seen++;
  }
  assert(!seen, `${name}: tip re-appeared after the click (${seen}/18 samples over 900ms)`);
  const hit = await page.evaluate((x, y) => { const h = document.elementFromPoint(x, y); return h ? (h.closest("#tip") ? "TIP" : `${h.tagName}.${h.className}`.slice(0, 60)) : "nothing"; }, tr.x + tr.w / 2, tr.y + tr.h / 2);
  assert(hit !== "TIP", `${name}: the tip still covers its spot`);
  if (after) await after();
  // 3. off and back on: tip shows again
  await hoverAway(page);
  const b2 = await box(page, sel);
  await page.mouse.move(b2.x + b2.width / 2, b2.y + b2.height / 2, { steps: 4 });
  const shownAgain = await tipWithin(page);
  if (!shownAgain) await shot(page, `c3-${name}`);
  assert(shownAgain, `${name}: tip did not come back after leaving and re-entering (pointer on ${await at(page, b2.x + b2.width / 2, b2.y + b2.height / 2)})`);
  // 4. click, then a different trigger shows its tip
  await page.mouse.down(); await page.mouse.up();
  await pause(100);
  if (after) await after();
  const o = await box(page, other);
  await page.mouse.move(o.x + o.width / 2, o.y + o.height / 2, { steps: 4 });
  const shownOther = await tipWithin(page);
  if (!shownOther) await shot(page, `c4-${name}`);
  assert(shownOther, `${name}: hovering ${other} after the click showed no tip (pointer on ${await at(page, o.x + o.width / 2, o.y + o.height / 2)})`);
  if (after) await after();
  return { name, under: hit };
}

export async function verifyTipDismiss(page) {
  const results = [];
  // Escape closes the palette and views; the Fleet dock (Fleet opens it as a floating panel in a narrow window)
  // only minimizes, through its own button
  const esc = async () => {
    await page.keyboard.press("Escape"); await pause(250);
    const min = await page.$("#fleetDock [data-dock-min]");
    const mb = min && await min.boundingBox();
    if (mb && mb.width > 0) { await page.mouse.click(mb.x + mb.width / 2, mb.y + mb.height / 2); await pause(300); }
    await dismissFirstRun(page);
  };
  // Settings nav Knowledge
  // the first click on a fresh HOME can be spent skipping the guided tour, so try twice
  for (let i = 0; i < 2 && !(await page.evaluate(() => document.body.classList.contains("set-open"))); i++) { await page.click('.rail-btn[data-rail="settings"]'); await pause(500); }
  await page.waitForSelector("#settings .set-nav-it", { visible: true, timeout: 8000 });
  const kn = await page.$$eval("#settings .set-nav-it[data-set-cat]", (bs) => bs.find((b) => /knowledge/i.test(b.textContent))?.dataset.setCat);
  assert(kn, "no Knowledge row in the Settings nav");
  const knSel = `#settings .set-nav-it[data-set-cat="${kn}"]`;
  assert(await page.$eval(knSel, (n) => !!n.closest("[data-tip]")), "Knowledge row has no data-tip");
  const otherNav = await page.$$eval("#settings .set-nav-it[data-set-cat]", (bs, k) => bs.find((b) => b.dataset.setCat !== k && b.closest("[data-tip]"))?.dataset.setCat, kn);
  results.push(await checkTrigger(page, "Settings Knowledge", knSel, `#settings .set-nav-it[data-set-cat="${otherNav}"]`));
  await esc();
  if (await page.evaluate(() => document.body.classList.contains("set-open"))) await page.click('.rail-btn[data-rail="chat"]');
  await pause(300);
  results.push(await checkTrigger(page, "Rail Commands", "#railCmd", '.rail-btn[data-rail="memory"]', esc));
  results.push(await checkTrigger(page, "Composer Fleet", "#ctFleet", "#ctTimeline", esc));
  results.push(await checkTrigger(page, "Composer Timeline", "#ctTimeline", "#ctFleet", esc));
  await page.click('.rail-btn[data-rail="chat"]').catch(() => {});
  await hoverAway(page);
  // 5. keyboard focus
  await page.evaluate(() => { document.activeElement?.blur(); document.querySelector('.rail-btn[data-rail="chat"]')?.setAttribute("data-k791", "1"); });
  await page.focus('.rail-btn[data-rail="chat"]');
  let kb = false;
  for (let i = 0; i < 4 && !kb; i++) { await page.keyboard.press("Tab"); await pause(120); kb = await page.evaluate(() => !!document.activeElement?.closest("[data-tip]") && document.getElementById("tip").classList.contains("show")); }
  assert(kb, "keyboard Tab focus on a [data-tip] trigger showed no tip");
  results.push({ name: "Keyboard Tab", under: "tip shown" });
  return results;
}

if (process.argv[1]?.endsWith("demo_p_tip_791.mjs")) {
  const url = process.argv[2] ?? process.env.LUCID_DEMO_URL;
  if (!url) throw new Error("usage: node demo_p_tip_791.mjs <base url>");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = process.env.LUCID_DEMO_CDP_URL
    ? await puppeteer.connect({ browserWSEndpoint: process.env.LUCID_DEMO_CDP_URL, defaultViewport: null })
    : await puppeteer.launch({ executablePath: process.env.LUCID_DEMO_CHROME ?? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", headless: true });
  let failed = 0;
  try {
    const page = await browser.newPage();
    for (const [w, h] of [[1440, 900], [960, 640], [940, 600]]) {
      for (const theme of ["", "lucid-light", "contrast"]) {
        await page.setViewport({ width: w, height: h });
        await page.goto(url, { waitUntil: "networkidle2" });
        await page.waitForSelector("#railCmd", { visible: true, timeout: 15000 });
        await pause(2500); // the provider prompt arrives a beat after load
        await dismissFirstRun(page);
        await page.evaluate((t) => { if (t) document.documentElement.dataset.theme = t; else delete document.documentElement.dataset.theme; }, theme);
        await pause(300);
        const tag = `${w}x${h} ${theme || "default"}`;
        try {
          const r = await verifyTipDismiss(page);
          console.log(`  ok ${tag}: ${r.map((x) => `${x.name} [${x.under}]`).join("; ")}`);
        } catch (e) { failed++; console.log(`  x ${tag}: ${e.message}`); }
      }
    }
  } finally { if (process.env.LUCID_DEMO_CDP_URL) await browser.disconnect(); else await browser.close(); }
  if (failed) { console.error(`#791 FAILED in ${failed}/9 theme x size runs.`); process.exitCode = 1; }
  else console.log("#791 passed: no tooltip returns after a click, re-hover and other triggers still tip, keyboard focus tips, 9/9 runs.");
}
