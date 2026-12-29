// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Start: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7845
// Run: CHROME_PATH=<chrome> LUCID_DEMO_URL=http://127.0.0.1:7845/ node desktop/scripts/demo_p_compact_main.mjs
import assert from "node:assert/strict";
import { join } from "node:path";
import puppeteer from "puppeteer-core";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const url = process.env.LUCID_DEMO_URL;
assert(url, "Use an isolated QA engine, not a working session");
const browser = await puppeteer.launch({ executablePath: process.env.CHROME_PATH, headless: true });
try {
  const page = await browser.newPage();
  await page.emulateMediaFeatures([{ name: "prefers-color-scheme", value: process.env.LUCID_DEMO_THEME === "light" ? "light" : "dark" }]);
  const pause = ms => new Promise(resolve => setTimeout(resolve, ms));
  const hit = async selector => {
    const result = await page.waitForFunction(sel => {
      const el = document.querySelector(sel);
      if (!el) return false;
      const r = el.getBoundingClientRect();
      return r.width > 0 && r.height > 0 && el.contains(document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2));
    }, { timeout: 1200 }, selector).catch(() => null);
    await result?.dispose();
    return !!result;
  };
  const click = async selector => {
    assert(await hit(selector), `${selector} is covered or out of the window`);
    await page.click(selector);
  };
  const compact = async on => page.waitForFunction(expected => {
    const root = document.querySelector("#app-inner");
    const left = document.querySelector("#compactLeft");
    return root?.classList.contains("compact-main") === expected && left?.hidden === !expected;
  }, { timeout: 3000 }, on);
  const open = async (side, expected) => page.waitForFunction((side, expected) => {
    const button = document.querySelector(side === "left" ? "#compactLeft" : "#compactRight");
    const panel = document.querySelector(side === "left" ? "#sidebar" : "#inspector");
    if (!panel || button?.getAttribute("aria-expanded") !== String(expected) || panel.inert === expected) return false;
    const rect = panel.getBoundingClientRect();
    return expected ? getComputedStyle(panel).transform === "none" : rect.right <= 1 || rect.left >= innerWidth - 1;
  }, { timeout: 3000 }, side, expected);
  const width = () => page.$eval(".center", el => el.getBoundingClientRect().width);
  const gutter = () => page.$eval("main.center > .composer-wrap", el => [getComputedStyle(el).paddingLeft, getComputedStyle(el).paddingRight]);
  const audit = async root => assert.deepEqual(await page.evaluate(auditBoxes, root, MIN_GAP), [], root);
  const skip = ".modal-ov button[id$='GateSkip'], .modal-ov [data-gov='no'], .modal-ov [data-prov='later'], [data-coach-skip], .toast-card .h button";

  await page.setViewport({ width: 1240, height: 800 });
  await page.goto(url, { waitUntil: "domcontentloaded" });
  await page.waitForSelector("#input");
  // Clear any first-run questions using their actual controls.
  for (let quiet = 0, tries = 0; quiet < 12; await pause(250)) {
    assert(++tries < 64, "a first-run question did not close");
    const point = await page.$$eval(skip, nodes => {
      for (const n of nodes) {
        const r = n.getBoundingClientRect(), x = r.x + r.width / 2, y = r.y + r.height / 2;
        if (r.width && n.contains(document.elementFromPoint(x, y))) return { x, y };
      }
    });
    if (point) { await page.mouse.click(point.x, point.y); quiet = 0; }
    else if (await page.evaluate(() => !!document.querySelector(".modal-ov"))) await page.keyboard.press("Escape");
    else quiet++;
  }
  if (process.env.LUCID_DEMO_THEME === "light") await page.evaluate(() => { document.documentElement.dataset.theme = "lucid-light"; });
  await compact(false);
  assert.deepEqual(await gutter(), ["12px", "12px"]);
  await page.keyboard.press("Escape");
  if (await page.$eval("#sidebar", el => el.classList.contains("collapsed"))) await click("#sideToggle");
  const sidebar = await page.$eval("#sidebar", el => el.getBoundingClientRect().width);
  const inspectorMetrics = await page.$eval("#inspector", el => el.classList.contains("rail"));
  assert(sidebar > 150);

  for (const [w, h] of [[940, 600], [939, 600], [940, 599], [540, 768], [432, 600], [420, 340], [400, 600], [384, 340]]) {
    await page.setViewport({ width: w, height: h });
    const isCompact = w < 940 || h < 600;
    await compact(isCompact);
    if (!isCompact) continue;
    const narrow = w < 420;
    const pad = narrow ? "6px" : "8px";
    await page.waitForFunction(expected => getComputedStyle(document.querySelector(".composer-wrap")).paddingLeft === expected, { timeout: 3000 }, pad);
    await open("left", false);
    await open("right", false);
    assert.deepEqual(await gutter(), [pad, pad], `composer gutters at ${w}x${h}`);
    if (narrow) {
      const promptWidth = await page.$eval(".composer-row", el => el.getBoundingClientRect().width);
      assert(Math.abs(promptWidth - (w - 12)) <= 1, `prompt width at ${w}x${h}: ${promptWidth}`);
      const thread = await page.$eval("#thread", el => [getComputedStyle(el).paddingLeft, getComputedStyle(el).paddingRight]);
      assert.deepEqual(thread, [pad, pad], `chat gutters at ${w}x${h}`);
    }
    assert(Math.abs(await width() - w) <= 2, `rails still occupy the ${w}px canvas`);
    if (w > 540) continue;
    await page.mouse.move(1, 200);
    await page.mouse.move(w - 1, 200);
    await open("left", false);
    await open("right", false);
    for (const selector of ["#input", "#send", "#compactLeft", "#compactRight", "#winClose"]) {
      assert(await hit(selector), `${selector} is unreachable at ${w}x${h}`);
    }
    await audit(".titlebar");
    await audit(".composer-wrap");
    if (h === 340) assert(await hit("#chatHint .h"), "the welcome heading is clipped at minimum height");
    await click("#compactLeft");
    await open("left", true);
    assert(await hit("#sessSearch"), `sessions search is covered at ${w}x${h}`);
    assert(await hit('#activityRail [data-rail="memory"]'), "activity rail is covered");
    await audit(".side-head");
    await click('#activityRail [data-rail="memory"]');
    await open("left", false);
    await open("right", true);
    assert(Math.abs(await width() - w) <= 2, "open drawer resized the composer");
    assert(await hit("#inspCollapse"), "Inspector controls are covered");
    await audit(".insp-tabs");
    await click("#inspCollapse");
    await click("#railExpand");
    await page.keyboard.press("Escape");
    await open("right", false);
    await page.focus("#compactRight");
    await page.keyboard.press("Enter");
    await open("right", true);
    assert(await page.$eval("#inspector", el => el.contains(document.activeElement)), "keyboard focus did not enter inspector");
    await page.keyboard.press("Escape");
    await open("right", false);
    assert.equal(await page.evaluate(() => document.activeElement?.id), "compactRight");
    await click("#compactRight");
    await open("right", true);
    await page.mouse.click(20, 90);
    await open("right", false);
    if (process.env.LUCID_DEMO_SHOTS) await page.screenshot({ path: join(process.env.LUCID_DEMO_SHOTS, `lucid-compact-${process.env.LUCID_DEMO_THEME ?? "dark"}-${w}.png`) });
  }
  await click("#compactRight");
  await open("right", true);
  await page.setViewport({ width: 1240, height: 800 });
  await compact(false);
  await page.waitForFunction(() => getComputedStyle(document.querySelector(".composer-wrap")).paddingLeft === "12px");
  assert.equal(await page.$eval("#inspector", el => el.classList.contains("rail")), inspectorMetrics);
  assert.equal(await page.$eval("#sidebar", el => el.classList.contains("collapsed")), false);
  assert.deepEqual(await gutter(), ["12px", "12px"]);
  console.log("PASS: live composer at 540×768, 432×600, 420×340, 400×600 and 384×340; boundaries, both drawers, hit targets, spacing and desktop restoration");
} finally {
  await browser.close();
}
