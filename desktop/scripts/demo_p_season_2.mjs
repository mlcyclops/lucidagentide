// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_season_2.mjs
//
// P-SEASON.2 (ADR-0835): real-browser proof that picking a theme in Settings > Theme switches to it even while a
// special (holiday) theme is pinned. Before, the pinned holiday kept painting over the pick while the picked tile
// showed as active, until the user found the Special themes dropdown and set it back to None.
// With real mouse input, at a wide and a narrow window, it proves:
//   1. pinning Christmas from the Special themes dropdown paints its palette (data-theme=evergreen, data-season);
//   2. clicking the Lucid Light tile (on top at its center) paints Lucid Light at once, drops data-season, shows
//      the dropdown at "None", marks only that tile active, and says "Christmas theme turned off";
//   3. clicking Lucid Dark then paints Lucid Dark with no second notice (nothing special was left to turn off);
//   4. the Theme card passes the spacing audit (auditBoxes, ADR-0633) in light and in dark.
// Every check runs and is reported; the demo fails at the end if any did. LUCID_DEMO_SHOTS=<folder> saves stills:
// season2-<wide|narrow>-{pinned,picked-light,picked-dark}.png.
//
// Run: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811, open the URL in a browser with remote debugging, then
//   LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_season_2.mjs

import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const SIZES = [{ name: "wide", width: 1440, height: 840 }, { name: "narrow", width: 1000, height: 720 }];
const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], #toasts .toast .h button";
const CARD = '#settings .set-coll[data-sec="theme"]';

export async function verifySeason2(page) {
  const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const failures = [];
  const check = (condition, message) => { if (!condition) failures.push(message); return !!condition; };
  const errors = [];
  const onError = (e) => errors.push(String(e?.message ?? e));
  page.on("pageerror", onError);
  const cdp = await page.createCDPSession();
  const until = async (read, ms = 8_000) => {
    const end = Date.now() + ms;
    for (;;) {
      const v = await read();
      if (v || Date.now() > end) return v;
      await pause(100);
    }
  };
  const passGates = async () => {
    for (let i = 0; i < 6; i++) {
      const box = await page.evaluate((sel) => {
        const b = [...document.querySelectorAll(sel)].find((x) => x.getBoundingClientRect().width > 0);
        if (!b) return null;
        const r = b.getBoundingClientRect();
        return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
      }, GATES);
      if (!box) return;
      await page.mouse.click(box.x, box.y);
      await pause(300);
    }
  };
  // The control's center, after scrolling it into view, and whether the control is what a click there hits.
  const center = (sel) => page.$eval(sel, (b) => {
    b.scrollIntoView({ block: "center" });
    const r = b.getBoundingClientRect();
    const x = r.left + r.width / 2, y = r.top + r.height / 2;
    const hit = document.elementFromPoint(x, y);
    return { x, y, onTop: !!hit && b.contains(hit), text: b.textContent.replace(/\s+/g, " ").trim() };
  });
  const click = async (sel, what) => {
    await page.waitForSelector(sel, { visible: true, timeout: 8000 });
    const c = await center(sel);
    check(c.onTop, `${what}: the control is covered at its center`);
    await page.mouse.click(c.x, c.y);
    await pause(400);
  };
  const painted = () => page.evaluate(() => ({ theme: document.documentElement.dataset.theme ?? "", season: document.documentElement.dataset.season ?? "" }));
  const toasts = () => page.$$eval("#toasts .toast", (ts) => ts.map((t) => t.textContent.replace(/\s+/g, " ").trim()));
  const dismissToasts = () => page.$$eval("#toasts .toast .h button", (bs) => bs.forEach((b) => b.click()));
  const shot = async (name) => { if (process.env.LUCID_DEMO_SHOTS) await page.screenshot({ path: `${process.env.LUCID_DEMO_SHOTS}/season2-${name}.png` }); };
  const openThemeCard = async () => {
    // A first-run card can still be arriving after the reload: clear it and click again until Settings is open.
    for (let i = 0; i < 4 && !(await page.$("#settings .set-nav-it")); i++) {
      await passGates();
      await click('.rail-btn[data-rail="settings"]', "Settings rail button");
      await page.waitForSelector("#settings .set-nav-it", { visible: true, timeout: 5000 }).catch(() => null);
    }
    await page.waitForSelector("#settings .set-nav-it", { visible: true, timeout: 8000 });
    const cats = await page.$$eval("#settings .set-nav-it[data-set-cat]", (bs) => bs.map((b) => b.dataset.setCat));
    for (const cat of cats) {
      await page.click(`#settings .set-nav-it[data-set-cat="${cat}"]`);
      await pause(200);
      if (await page.evaluate((s) => (document.querySelector(s)?.getClientRects().length ?? 0) > 0, CARD)) break;
    }
    if (!(await page.$eval(CARD, (c) => c.classList.contains("open")))) await click(`${CARD} .set-coll-h`, "Theme card header");
    await page.waitForSelector("#seasonTrigger", { visible: true, timeout: 8000 });
  };
  const pickSeason = async (id) => {
    await click("#seasonTrigger", "Special themes dropdown");
    await click(`[data-season-pick="${id}"]`, `Special themes row "${id || "None"}"`);
  };
  const results = [];
  try {
    for (const size of SIZES) {
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 1, mobile: false });
      await page.reload({ waitUntil: "domcontentloaded" });
      await page.waitForSelector("#input", { visible: true, timeout: 20000 });
      await passGates();
      await openThemeCard();
      // A known start, through the controls: no calendar, no pin, Lucid Dark.
      if (await page.$eval("#seasonAuto", (c) => c.checked)) await click("#seasonAuto", "holiday calendar switch");
      await pickSeason("");
      await click('[data-theme-pick="lucid-dark"]', "Lucid Dark tile");
      await dismissToasts();
      check((await painted()).theme === "lucid-dark", `${size.name}: Lucid Dark did not paint at the start`);

      // 1. pin Christmas
      await pickSeason("christmas");
      const pinned = await until(async () => { const p = await painted(); return p.season === "christmas" ? p : null; });
      check(pinned && pinned.theme === "evergreen", `${size.name}: pinning Christmas did not paint its palette (${JSON.stringify(await painted())})`);
      await shot(`${size.name}-pinned`);

      // 2. pick Lucid Light: it paints, the pin is gone, the dropdown says None, one notice
      await dismissToasts();
      await click('[data-theme-pick="lucid-light"]', "Lucid Light tile");
      const light = await until(async () => { const p = await painted(); return p.theme === "lucid-light" ? p : null; }, 4000);
      const after = await painted();
      check(light && !after.season, `${size.name}: picking Lucid Light with Christmas pinned did not switch (painted ${JSON.stringify(after)})`);
      const state = await page.evaluate(() => ({
        trigger: document.querySelector("#seasonTrigger")?.textContent.replace(/\s+/g, " ").trim() ?? "",
        active: [...document.querySelectorAll("[data-theme-pick].on")].map((b) => b.dataset.themePick),
      }));
      check(state.trigger.startsWith("None"), `${size.name}: the Special themes dropdown still shows "${state.trigger}" after the pick`);
      check(state.active.length === 1 && state.active[0] === "lucid-light", `${size.name}: active tiles after the pick: ${JSON.stringify(state.active)}`);
      const notice = await until(async () => (await toasts()).find((t) => /Christmas theme turned off/.test(t)) ?? null, 3000);
      check(notice, `${size.name}: no "Christmas theme turned off" notice (toasts: ${JSON.stringify(await toasts())})`);
      await page.$eval(CARD, (c) => c.scrollIntoView({ block: "start" }));
      await shot(`${size.name}-picked-light`);
      const spacingLight = await page.evaluate(auditBoxes, CARD, MIN_GAP);
      check(!spacingLight.length, `${size.name} light: Theme card spacing: ${spacingLight.slice(0, 4).join("; ")}`);

      // 3. pick Lucid Dark: it paints, and there is nothing left to announce
      await dismissToasts();
      await click('[data-theme-pick="lucid-dark"]', "Lucid Dark tile");
      const dark = await until(async () => (await painted()).theme === "lucid-dark", 4000);
      check(dark, `${size.name}: picking Lucid Dark did not paint it (${JSON.stringify(await painted())})`);
      await pause(600);
      check(!(await toasts()).some((t) => /turned off/.test(t)), `${size.name}: a second "turned off" notice with no special theme on screen`);
      await page.$eval(CARD, (c) => c.scrollIntoView({ block: "start" }));
      await shot(`${size.name}-picked-dark`);
      const spacingDark = await page.evaluate(auditBoxes, CARD, MIN_GAP);
      check(!spacingDark.length, `${size.name} dark: Theme card spacing: ${spacingDark.slice(0, 4).join("; ")}`);
      results.push({ size: size.name, pinned, afterLight: after, dropdown: state.trigger, active: state.active, notice });
    }
    check(!errors.length, `page errors: ${errors.join(" | ")}`);
  } finally {
    page.off("pageerror", onError);
    await cdp.send("Emulation.clearDeviceMetricsOverride").catch(() => {});
    await cdp.detach().catch(() => {});
  }
  return { results, failures };
}

if (import.meta.main || (typeof process !== "undefined" && process.argv[1]?.endsWith("demo_p_season_2.mjs"))) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const browserURL = process.env.LUCID_DEMO_BROWSER_URL;
  const url = process.env.LUCID_DEMO_URL;
  if ((!endpoint && !browserURL) || !url) throw new Error("Set LUCID_DEMO_CDP_URL (or LUCID_DEMO_BROWSER_URL) and LUCID_DEMO_URL.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ ...(endpoint ? { browserWSEndpoint: endpoint } : { browserURL }), defaultViewport: null, protocolTimeout: 120_000 });
  try {
    const page = (await browser.pages()).find((p) => p.url().startsWith(url));
    if (!page) throw new Error(`No page at ${url}`);
    const { results, failures } = await verifySeason2(page);
    console.log(JSON.stringify(results, null, 2));
    if (failures.length) throw new Error(`P-SEASON.2 failed:\n- ${failures.join("\n- ")}`);
    console.log("P-SEASON.2 passed: picking a theme while a holiday theme is pinned switches to it at once, unpins the holiday (the dropdown shows None), and says so once.");
  } finally { await browser.disconnect(); }
}
