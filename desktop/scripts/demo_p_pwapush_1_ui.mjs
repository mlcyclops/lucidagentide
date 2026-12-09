// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_pwapush_1_ui.mjs
//
// P-PWAPUSH.1 (ADR-0793): real-browser proof of the Phone push switch in Settings -> Appearance -> Notifications, against
// an isolated QA engine. In a wide (1600x1000) and a narrow (1100x800) window:
//   1. the card shows the Phone push switch and the honest limits note (desktop running and online; iPhone Home Screen,
//      iOS 16.4 or later); document.elementFromPoint at the switch's center hits the switch;
//   2. a real click flips it, and the engine keeps it (/api/attention prefs.phone), auditBoxes passes on the card, and a
//      second click puts it back;
//   3. /api/phone-push answers (UI token) with a list and never an endpoint.
// The paired phone rows and their Remove button need a phone on a live share; phone_push.test.ts covers the route and
// demo_p_pwapush_1.ts the whole push path.
//
// Setup (an isolated QA engine and browser, never a user's session):
//   bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7843
//   chrome --remote-debugging-port=9353 --user-data-dir=<fresh temp dir> http://127.0.0.1:7843/   (past the first-run gates)
// Run: LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9353 LUCID_DEMO_URL=http://127.0.0.1:7843/ node desktop/scripts/demo_p_pwapush_1_ui.mjs

import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const SIZES = [{ name: "wide", width: 1600, height: 1000 }, { name: "narrow", width: 1100, height: 800 }];
const pause = (ms) => new Promise((r) => setTimeout(r, ms));

export async function verifyPhonePush(page) {
  const assert = (c, m) => { if (!c) throw new Error(m); };
  const base = new URL(page.url()).origin + "/";
  const token = await page.$eval('meta[name="lucid-token"]', (m) => m.content);
  const headers = { "x-lucid-token": token, "content-type": "application/json" };
  const api = async (path) => { const j = await (await fetch(new URL(path, base), { headers })).json(); return j?.data ?? j; };
  const results = [];
  const cdp = await page.target().createCDPSession();
  const topmost = (sel) => page.$eval(sel, (n) => { const b = n.getBoundingClientRect(); return b.width > 0 && n.contains(document.elementFromPoint(b.left + b.width / 2, b.top + b.height / 2)); });
  const center = (sel) => page.$eval(sel, (n) => { const b = n.getBoundingClientRect(); return { x: b.left + b.width / 2, y: b.top + b.height / 2, w: b.width }; });
  const clickReal = async (sel, what) => {
    const c = await center(sel);
    assert(c.w > 0, `${what} is not visible`);
    assert(await topmost(sel), `${what} is covered (elementFromPoint at its center hits something else)`);
    await page.mouse.click(c.x, c.y);
  };
  const waitFor = async (fn, what, ms = 8000) => {
    for (const deadline = Date.now() + ms; Date.now() < deadline; await pause(300)) if (await fn()) return;
    throw new Error(`timed out: ${what}`);
  };
  const card = '#settings .set-coll[data-sec="notifications"]';
  const box = `${card} input#attnPhone`;
  const wasOpen = await page.evaluate(() => document.body.classList.contains("set-open"));

  try {
    const list = await api("/api/phone-push");
    assert(Array.isArray(list?.phones), "/api/phone-push answers with a list");
    assert(!JSON.stringify(list).includes("endpoint"), "/api/phone-push never shows an endpoint");
    results.push({ pairedPhones: list.phones.length });
    const before = (await api("/api/attention"))?.prefs?.phone;
    assert(typeof before === "boolean", "/api/attention carries prefs.phone");

    for (const size of SIZES) {
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 0, mobile: false });
      await pause(500);
      if (!(await page.evaluate(() => document.body.classList.contains("set-open")))) await clickReal('.rail-btn[data-rail="settings"]', "the Settings rail button");
      await page.waitForSelector('#settings .set-nav-it[data-set-cat="appearance"]', { visible: true, timeout: 5000 });
      await clickReal('#settings .set-nav-it[data-set-cat="appearance"]', "the Appearance category");
      await pause(400);
      if (!(await page.$eval(card, (c) => c.classList.contains("open")))) {
        await page.$eval(`${card} > .set-coll-h`, (h) => h.scrollIntoView({ block: "center" }));
        await pause(150);
        await clickReal(`${card} > .set-coll-h`, "the Notifications card header");
        await pause(450);
      }
      const text = await page.$eval(card, (c) => c.textContent ?? "");
      assert(text.includes("Phone push"), `${size.name}: the card names Phone push`);
      assert(text.includes("running and online") && text.includes("iOS 16.4"), `${size.name}: the card states the limits`);
      await page.$eval(box, (b) => b.scrollIntoView({ block: "center" }));
      await pause(150);
      const on = await page.$eval(box, (b) => b.checked);
      await clickReal(box, `${size.name}: the Phone push switch`);
      await waitFor(async () => (await api("/api/attention"))?.prefs?.phone === !on, `${size.name}: the engine keeps Phone push ${!on ? "on" : "off"}`);
      const found = await page.evaluate(auditBoxes, card, MIN_GAP);
      assert(found.length === 0, `${size.name} Notifications card spacing: ${found.join("; ")}`);
      await page.$eval(box, (b) => b.scrollIntoView({ block: "center" }));
      await pause(150);
      await clickReal(box, `${size.name}: the Phone push switch (put back)`);
      await waitFor(async () => (await api("/api/attention"))?.prefs?.phone === on, `${size.name}: Phone push is put back`);
      results.push({ layout: size.name, phonePush: `${on ? "on -> off -> on" : "off -> on -> off"}, kept by the engine`, spacing: "ok" });
    }
  } finally {
    if (!wasOpen) await page.keyboard.press("Escape").catch(() => {});
    await cdp.send("Emulation.clearDeviceMetricsOverride").catch(() => {});
    await cdp.detach().catch(() => {});
  }
  return results;
}

if (process.argv[1]?.endsWith("demo_p_pwapush_1_ui.mjs")) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const browserURL = process.env.LUCID_DEMO_BROWSER_URL;
  const url = process.env.LUCID_DEMO_URL;
  if ((!endpoint && !browserURL) || !url) throw new Error("Set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to an already-running isolated QA browser and engine.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ ...(endpoint ? { browserWSEndpoint: endpoint } : { browserURL }), defaultViewport: null });
  try {
    const page = (await browser.pages()).find((p) => p.url().startsWith(url));
    if (!page) throw new Error(`No existing QA page at ${url}`);
    console.log(JSON.stringify(await verifyPhonePush(page), null, 2));
    console.log("P-PWAPUSH.1 real-UI passed: Settings -> Notifications shows Phone push with its limits, a real click flips it and the engine keeps it, in a wide and a narrow window, evenly spaced.");
  } finally { await browser.disconnect(); }
}
