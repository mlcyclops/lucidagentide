// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// Attach only to an isolated QA engine and a browser using a disposable profile.
// Start engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7833
// Run: LUCID_DEMO_ISOLATED=1 LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9222
//      LUCID_DEMO_URL=http://127.0.0.1:7833/ node desktop/scripts/demo_p_worlds_3.mjs
// Optional: LUCID_DEMO_OUTPUT_DIR, LUCID_DEMO_CDP_URL (instead of BROWSER_URL).
// No API interception, fixture injection, catalog mutation or purchase requests.

import { mkdir, writeFile } from "node:fs/promises";
import { resolve, join } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

export const STATES_3 = ["New York", "Pennsylvania", "Illinois", "Ohio", "Georgia", "North Carolina", "Michigan", "New Jersey", "Virginia", "Washington"];
const RETIRED = "All 50 current Agent Worlds, unlocked instantly";
const SIZES = [{ name: "wide", width: 1600, height: 1000 }, { name: "narrow", width: 1100, height: 800 }];
const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip]";
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (ok, message) => { if (!ok) throw new Error(message); };
const idFor = (name) => `world-${name.toLowerCase().replaceAll(" ", "-")}`;

/** Proves `states` are Coming next release cards among `total` world cards, or with `released` (ADR-0738) cards on sale. P-WORLDS.4 and P-WORLDS.5 reuse it for their ten. */
export async function verifyComingWorlds(page, base, outputDir, { states = STATES_3, total = 70, released = true } = {}) {
  const STATES = states;
  await mkdir(outputDir, { recursive: true });
  const results = [];
  const errors = [];
  const onError = (e) => errors.push(e.message);
  page.on("pageerror", onError);
  const cdp = await page.target().createCDPSession();
  let originalTheme;
  let label = "startup";
  const until = async (read, message) => {
    for (const deadline = Date.now() + 15000; ; await pause(150)) {
      if (await read()) return;
      assert(Date.now() < deadline, `${label}: ${message}; URL ${page.url()}`);
    }
  };
  // Check real center hit targets even for disabled Coming soon buttons.
  const center = async (selector) => {
    await page.waitForSelector(selector, { visible: true, timeout: 10000 });
    for (let attempt = 0; attempt < 4; attempt++) {
      await page.$eval(selector, (e) => e.scrollIntoView({ block: "center", inline: "nearest" }));
      await pause(250);
      const hit = await page.$eval(selector, (e) => {
        const r = e.getBoundingClientRect(), x = r.left + r.width / 2, y = r.top + r.height / 2;
        const top = document.elementFromPoint(x, y);
        const toast = top?.closest("#toasts .toast");
        const dismiss = toast?.querySelector(".h button[aria-label^=dismiss i]"); // P-TOAST.2: "Dismiss notification"
        let notification = null;
        if (dismiss) {
          const box = dismiss.getBoundingClientRect(), dx = box.left + box.width / 2, dy = box.top + box.height / 2;
          notification = { x: dx, y: dy, ok: box.width > 0 && box.height > 0 && dismiss.contains(document.elementFromPoint(dx, dy)), title: toast.querySelector(".h")?.textContent.trim() };
        }
        return { x, y, ok: r.width > 0 && r.height > 0 && !!top && e.contains(top), notification, top: top?.outerHTML.slice(0, 300) };
      });
      if (hit.ok) return hit;
      if (!hit.notification || attempt === 3) assert(false, `${label}: ${selector} center covered or clipped by ${hit.top}`);
      assert(hit.notification.ok, `${label}: blocking notification dismiss control is itself covered: ${hit.notification.title}`);
      await page.mouse.click(hit.notification.x, hit.notification.y);
      await pause(400);
    }
  };
  const click = async (selector) => { const p = await center(selector); await page.mouse.click(p.x, p.y); };
  const audit = async (selector) => {
    const issues = await page.evaluate(auditBoxes, selector, MIN_GAP);
    assert(!issues.length, `${label}: auditBoxes(${selector}): ${issues.join(" | ")}`);
  };
  const search = async (value) => {
    await click(".plg-drawer .plg-search");
    await page.keyboard.press("Home");
    await page.keyboard.down("Shift");
    await page.keyboard.press("End");
    await page.keyboard.up("Shift");
    await page.keyboard.press("Backspace");
    if (value) await page.keyboard.type(value);
    await until(() => page.$eval(".plg-search", (e, v) => e.value === v, value), `search did not accept ${value}`);
    await pause(350);
  };
  try {
    await page.goto(base, { waitUntil: "domcontentloaded" });
    await page.waitForSelector("#railMarket", { timeout: 60000 });
    for (let n = 0, idle = 0; n < 50 && idle < 6; n++) {
      const target = await page.evaluate((selectors) => {
        for (const gate of document.querySelectorAll(selectors)) {
          const r = gate.getBoundingClientRect();
          const style = getComputedStyle(gate);
          if (!r.width || !r.height || style.visibility === "hidden" || style.display === "none" || gate.disabled) continue;
          const x = r.left + r.width / 2, y = r.top + r.height / 2;
          if (gate.contains(document.elementFromPoint(x, y))) return { x, y };
        }
        return null;
      }, GATES);
      if (!target) { idle++; await pause(350); continue; }
      idle = 0; await page.mouse.click(target.x, target.y); await pause(350);
    }
    originalTheme = await page.evaluate(() => document.documentElement.getAttribute("data-theme"));
    // Read the actual served renderer, not local source: a stale built bundle must fail.
    const bundle = await page.evaluate(async () => {
      const src = [...document.scripts].map((s) => s.src).find((s) => /\/app\.js(?:[?#]|$)/.test(s));
      if (!src) throw new Error("No served app.js script found; check engine renderer build");
      const response = await fetch(src, { cache: "no-store" });
      if (!response.ok) throw new Error(`app.js returned HTTP ${response.status}: ${src}`);
      return { url: src, text: await response.text() };
    });
    for (const state of STATES) assert(bundle.text.includes(idFor(state)), `Stale served bundle ${bundle.url}: missing ${idFor(state)}. Rebuild renderer and restart isolated engine.`);
    assert(!bundle.text.includes(RETIRED), `Stale served bundle ${bundle.url}: retired Patron claim: ${RETIRED}`);
    for (const size of SIZES) for (const theme of ["lucid-dark", "lucid-light"]) {
      label = `${size.name}-${theme}`;
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 1, mobile: false });
      // Exercise the production CSS palettes without mutating persisted user preferences.
      await page.evaluate((t) => document.documentElement.setAttribute("data-theme", t), theme);
      await pause(400);
      await click("#railMarket");
      await page.waitForSelector(".plg-drawer", { visible: true });
      assert(await page.$('.plg-drawer [data-plg-tier="premium"][aria-selected="true"]'), `${label}: Plugins did not open on PREMIUM`);
      await search("");
      await click("[data-plg-worlds-more]");
      await until(() => page.$eval("[data-plg-worlds-more]", (e) => e.getAttribute("aria-expanded") === "true"), "Show all did not expand");
      const expanded = await page.$eval("#plgWorldsGrid", (grid) => ({ total: grid.children.length, shown: [...grid.children].filter((e) => e.getClientRects().length > 0).length }));
      assert(expanded.total === total && expanded.shown === total, `${label}: Show all expected ${total} visible worlds, got ${JSON.stringify(expanded)}`);
      assert(!await page.evaluate((text) => document.querySelector(".plg-drawer")?.textContent.includes(text), RETIRED), `${label}: retired Patron claim still visible`);
      for (const state of STATES) {
        const selector = `[data-plg-card="${idFor(state)}"]`;
        assert(await page.$(selector), `${label}: Show all missing ${state}`);
        const info = await page.$eval(selector, (e) => ({ name: e.querySelector(".plg-name")?.textContent.trim(), kicker: e.querySelector(".plg-kind")?.textContent.trim(), action: e.querySelector(".plg-act")?.textContent.trim(), disabled: e.querySelector(".plg-act")?.disabled, kind: e.querySelector(".plg-act")?.getAttribute("data-kind"), purchases: e.querySelectorAll('[data-plg-checkout], [data-plg-act]:not(:disabled), a[href]').length }));
        if (released) assert(info.name === state && info.kicker === "Lucid Agent World" && !info.disabled && info.kind !== "coming-soon", `${label}: ${state} is not on sale: ${JSON.stringify(info)}`);
        else assert(info.name === state && info.kicker === "Coming next release" && info.action === "Coming soon" && info.disabled && info.kind === "coming-soon" && info.purchases === 0, `${label}: ${state} is not safely coming soon: ${JSON.stringify(info)}`);
        await center(`${selector} .plg-act`);
        await audit(selector);
      }
      await click("[data-plg-worlds-more]");
      await until(() => page.$eval("[data-plg-worlds-more]", (e) => e.getAttribute("aria-expanded") === "false"), "Show fewer did not collapse");
      for (const state of STATES) {
        await search(state);
        const selector = `[data-plg-card="${idFor(state)}"]`;
        await center(`${selector} .plg-act`);
        assert(!await page.$("[data-plg-worlds-more]"), `${label}: search ${state} incorrectly folds results`);
        await audit(selector);
        await center(".plg-drawer .plg-search");
        const drawer = await page.$(".plg-drawer");
        await drawer.screenshot({ path: join(outputDir, `${label}-${idFor(state)}.png`) });
      }
      await search("");
      await center(".plg-drawer .plg-search");
      await (await page.$(".plg-drawer")).screenshot({ path: join(outputDir, `${label}-plugins.png`) });
      await page.keyboard.press("Escape");
      await until(async () => !await page.$(".plg-drawer"), "Escape did not close Plugins");
      results.push({ viewport: size, theme, states: STATES.length, status: "passed" });
    }
    assert(!errors.length, `Renderer page errors: ${errors.join(" | ")}`);
    await writeFile(join(outputDir, "results.json"), JSON.stringify({ bundle: bundle.url, results }, null, 2));
    return results;
  } catch (error) {
    await page.screenshot({ path: join(outputDir, "failure.png"), fullPage: true }).catch(() => {});
    await writeFile(join(outputDir, "failure.json"), JSON.stringify({ label, url: page.url(), error: error.stack, errors, completed: results }, null, 2));
    throw new Error(`${label}: ${error.message}. Evidence: ${outputDir}`, { cause: error });
  } finally {
    page.off("pageerror", onError);
    await page.keyboard.press("Escape").catch(() => {});
    if (originalTheme !== undefined) await page.evaluate((theme) => { if (theme === null) document.documentElement.removeAttribute("data-theme"); else document.documentElement.setAttribute("data-theme", theme); }, originalTheme).catch(() => {});
    await cdp.send("Emulation.clearDeviceMetricsOverride").catch(() => {});
    await cdp.detach().catch(() => {});
  }
}

async function main() {
  const base = process.env.LUCID_DEMO_URL;
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const browserURL = process.env.LUCID_DEMO_BROWSER_URL;
  assert(base && (endpoint || browserURL), "Set LUCID_DEMO_URL and LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL). Start the isolated start_qa_fleet.mjs engine first.");
  assert(process.env.LUCID_DEMO_ISOLATED === "1", "Refusing a potentially live user session. Use a disposable browser profile and isolated QA engine, then set LUCID_DEMO_ISOLATED=1.");
  assert(["127.0.0.1", "localhost", "[::1]"].includes(new URL(base).hostname), "QA engine URL must be loopback, never production.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ ...(endpoint ? { browserWSEndpoint: endpoint } : { browserURL }), defaultViewport: null, protocolTimeout: 120000 });
  const page = await browser.newPage();
  try {
    console.log(JSON.stringify(await verifyComingWorlds(page, base, resolve(process.env.LUCID_DEMO_OUTPUT_DIR || "out/demo-p-worlds-3")), null, 2));
  } finally { await page.close(); await browser.disconnect(); }
}
if (process.argv[1]?.endsWith("demo_p_worlds_3.mjs")) main().catch((error) => { console.error(error.stack); process.exitCode = 1; });
