// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_hub_853.mjs
//
// #853 (ADR-0803): real-browser proof that the classic terminal hub has no entry point left in Fleet or Orbit.
// For a wide and a narrow window, in a dark and a light theme, with real mouse input:
//   1. the Fleet grid's More menu opens and has no "Classic hub" item;
//   2. Orbit view opens from it, and the Orbit header has no [data-orbit-hubterm] button;
//   3. elementFromPoint at the center of every visible Orbit header button hits that button;
//   4. auditBoxes passes on the Orbit header (no touching boxes, even gaps where the button was).
// The caller owns the page (first-run done, an isolated QA engine) and the browser.
//
// Run: LUCID_DEMO_CDP_URL=ws://... (or LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp>) LUCID_DEMO_URL=http://127.0.0.1:<port>/ node desktop/scripts/demo_p_hub_853.mjs

import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const SIZES = [{ name: "wide", width: 1440, height: 900 }, { name: "narrow", width: 940, height: 600 }];
const THEMES = ["lucid-dark", "lucid-light"];

export async function verifyNoHub(page) {
  const assert = (condition, message) => { if (!condition) throw new Error(message); };
  const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const until = async (read, what, ms = 5000) => {
    const end = Date.now() + ms;
    for (;;) {
      const v = await read();
      if (v) return v;
      if (Date.now() > end) throw new Error(what);
      await pause(50);
    }
  };
  const clickCenter = async (sel) => {
    const box = await until(() => page.evaluate((s) => {
      const el = document.querySelector(s);
      if (!el || !el.offsetParent) return null;
      const r = el.getBoundingClientRect();
      const x = r.x + r.width / 2, y = r.y + r.height / 2, hit = document.elementFromPoint(x, y);
      return hit && (hit === el || el.contains(hit)) ? { x, y } : null;
    }, sel), `${sel} is not visible and on top`);
    await page.mouse.click(box.x, box.y);
  };
  const shown = (sel) => page.evaluate((s) => !!document.querySelector(s)?.offsetParent, sel);
  const cdp = await page.createCDPSession();
  const themeBefore = await page.evaluate(() => document.documentElement.dataset.theme ?? null);
  const results = [];
  try {
    for (const size of SIZES) {
      for (const theme of THEMES) {
        await cdp.send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 1, mobile: false });
        await page.evaluate((t) => { document.documentElement.dataset.theme = t; }, theme);
        await page.keyboard.press("Escape");
        await pause(300);
        if (!(await shown("[data-orbit-grid]")) && !(await shown("[data-fleet-more]"))) await clickCenter("#ctFleet");
        if (await shown("[data-orbit-grid]")) { await clickCenter("[data-orbit-grid]"); await pause(600); }
        await clickCenter("[data-fleet-more]");
        const menu = await until(() => page.evaluate(() => {
          const items = [...document.querySelectorAll("button,[role=menuitem]")].filter((b) => b.offsetParent && /Orbit view/.test(b.textContent ?? ""));
          return items.length ? [...items[0].parentElement.children].map((c) => (c.textContent ?? "").trim()) : null;
        }), "the More menu did not open");
        assert(!menu.some((t) => /classic hub|terminal/i.test(t)), `${size.name}/${theme}: the More menu still offers the hub: ${menu.join(", ")}`);
        const orbitItem = await page.evaluateHandle(() => [...document.querySelectorAll("button,[role=menuitem]")].find((b) => b.offsetParent && /Orbit view/.test(b.textContent ?? "")));
        await orbitItem.asElement().click();
        await until(() => shown("[data-orbit-grid]"), "Orbit view did not open");
        await pause(800);
        assert(!(await page.$("[data-orbit-hubterm]")), `${size.name}/${theme}: the Orbit header still has the Classic hub button`);
        const missed = await page.evaluate(() => [...document.querySelectorAll(".orbit-head button")].filter((b) => b.offsetParent).filter((b) => {
          const r = b.getBoundingClientRect(), hit = document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2);
          return !(hit && (hit === b || b.contains(hit)));
        }).map((b) => (b.textContent ?? "").trim() || b.outerHTML.slice(0, 60)));
        assert(!missed.length, `${size.name}/${theme}: Orbit header buttons covered: ${missed.join(", ")}`);
        const spacing = await page.evaluate(auditBoxes, ".orbit-head", MIN_GAP);
        assert(!spacing.length, `${size.name}/${theme}: auditBoxes on .orbit-head: ${spacing.join(" | ")}`);
        results.push({ size: size.name, theme, moreMenu: menu.length, orbitHeadOk: true });
      }
    }
  } finally {
    await page.evaluate((t) => { if (t === null) delete document.documentElement.dataset.theme; else document.documentElement.dataset.theme = t; }, themeBefore).catch(() => {});
    await cdp.send("Emulation.clearDeviceMetricsOverride").catch(() => {});
    await cdp.detach().catch(() => {});
  }
  return results;
}

if (import.meta.main || (typeof process !== "undefined" && process.argv[1]?.endsWith("demo_p_hub_853.mjs"))) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const browserURL = process.env.LUCID_DEMO_BROWSER_URL;
  const url = process.env.LUCID_DEMO_URL;
  if ((!endpoint && !browserURL) || !url) throw new Error("Set LUCID_DEMO_CDP_URL (or LUCID_DEMO_BROWSER_URL) and LUCID_DEMO_URL.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ ...(endpoint ? { browserWSEndpoint: endpoint } : { browserURL }), defaultViewport: null, protocolTimeout: 120_000 });
  try {
    const page = (await browser.pages()).find((p) => p.url().startsWith(url));
    if (!page) throw new Error(`No page at ${url}`);
    console.log(JSON.stringify(await verifyNoHub(page), null, 2));
    console.log("#853 passed: no Classic hub entry in the Fleet More menu or the Orbit header, every Orbit header button is on top, and the header spacing audits clean, wide and narrow, dark and light.");
  } finally { await browser.disconnect(); }
}
