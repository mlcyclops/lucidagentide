// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_spoke_banner_dock_1.mjs
//
// P-FLEET.BANNER1: real-UI proof that the "On agent" banner (the composer is driving a spoke) never covers another
// header or menu. Driven with real mouse input in a wide (1600x1000) and a narrow (1100x800) window, the composer
// attached to a fleet agent:
//   1. on the chat the banner floats at the top of the chat column, inside it; with Knowledge open beside the chat
//      the banner stays left of the panel and every Knowledge header control is topmost at its center;
//   2. with the Fleet Orbit open the banner is docked in the Orbit header: every header button (the banner's own
//      included) is topmost, and its Switch menu opens with a real click; Esc closes the Orbit, the banner returns
//      to the chat column and the menu does not stay behind;
//   3. with Visualize open the banner is docked in the Visualize header and every header button is topmost.
// LUCID_DEMO_SHOTS=<folder> also saves a screenshot at each check.
// Before this change step 1 or 2 fails: the banner was fixed at the top center of the window, over the Orbit and
// Visualize header buttons and over the Knowledge header.
//
// Setup (never a user's session): bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811, then
// bun desktop/scripts/fleet_demo/seed_fleet.mjs http://127.0.0.1:7811/ --lanes 3 --no-main, the QA page open in a
// browser with remote debugging, past the first-run gates.
// Run: LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_spoke_banner_dock_1.mjs

import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const SIZES = [{ name: "wide", width: 1600, height: 1000 }, { name: "narrow", width: 1100, height: 800 }];
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (c, m) => { if (!c) throw new Error(m); };

export async function verifySpokeBannerDock(page) {
  const cdp = await page.target().createCDPSession();
  const results = [];
  const until = async (read, what, ms = 10_000, every = 150) => {
    for (const end = Date.now() + ms; ; await pause(every)) {
      const v = await read();
      if (v) return v;
      assert(Date.now() < end, what);
    }
  };
  /** Every shown control under `sel` that is NOT topmost at its center. */
  const covered = (sel) => page.evaluate((s) => [...document.querySelectorAll(s)].filter((n) => !n.hidden && n.getBoundingClientRect().width > 0).map((n) => {
    const r = n.getBoundingClientRect();
    const at = document.elementFromPoint(Math.min(innerWidth - 1, r.left + r.width / 2), r.top + r.height / 2);
    return { name: (n.id || n.textContent.trim() || n.getAttribute("data-tip")?.split("|")[0] || n.className).slice(0, 24), ok: !!at && (at === n || n.contains(at)), under: at ? String(at.closest("[class]")?.className ?? at.tagName).slice(0, 30) : "off screen" };
  }).filter((x) => !x.ok), sel);
  const clickReal = async (sel, what) => {
    const c = await page.evaluate((s) => {
      const n = document.querySelector(s);
      const r = n?.getBoundingClientRect();
      if (!r || r.width === 0) return null;
      const at = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
      return { x: r.left + r.width / 2, y: r.top + r.height / 2, top: !!at && (at === n || n.contains(at)) };
    }, sel);
    assert(c?.top, `${what}: not on top at its center (${sel})`);
    await page.mouse.click(c.x, c.y);
    await pause(300);
  };
  const where = () => page.evaluate(() => {
    const b = document.querySelector("#spokeBanner");
    if (!b) return null;
    const r = b.getBoundingClientRect();
    return { host: b.parentElement?.matches("main.center") ? "chat" : b.closest("#orbitView") ? "orbit" : b.closest("#vizView") ? "viz" : String(b.parentElement?.className), docked: b.classList.contains("docked"), left: r.left, right: r.right };
  });
  const shot = async (name) => { if (process.env.LUCID_DEMO_SHOTS) await page.screenshot({ path: `${process.env.LUCID_DEMO_SHOTS}/banner-${name}.png` }); };
  const spacing = async (sel, what) => {
    const boxes = await page.evaluate(auditBoxes, sel, MIN_GAP);
    assert(boxes.length === 0, `${what}: auditBoxes on ${sel}:\n${boxes.join("\n")}`);
  };
  const dismissToasts = () => page.evaluate(() => document.querySelectorAll("#toasts .toast .h button").forEach((b) => b.click()));
  const closeOverlays = async () => {
    for (let i = 0; i < 3 && (await page.$("#vizView:not([hidden]), #orbitView:not([hidden])")); i++) { await page.keyboard.press("Escape"); await pause(500); }
    if (await page.$("#knowledge:not([hidden])")) await page.evaluate(() => document.querySelector("#kgClose")?.click());
    await pause(300);
  };

  try {
    // Attach the composer to the first fleet agent, from its grid card.
    if (await page.$("#turnReconnect button")) await clickReal("#turnReconnect button", "Reconnect"); // a reload while driving an agent
    if (!(await page.$("#spokeBanner"))) {
      if (!(await page.$('#fleetDock [data-fleet-promote]'))) await clickReal("#ctFleet", "the Fleet button");
      const talk = '#fleetDock [data-fleet-promote][aria-label="Talk to this agent from the main chat"]';
      await until(() => page.$(talk), "no fleet agent card to attach to (seed the fleet first)");
      await clickReal(talk, "Talk to this agent from the main chat");
    }
    await until(() => page.$("#spokeBanner.show"), "attaching the composer to an agent showed no banner");
    if (await page.$("#fleetDock:not([hidden])")) await page.evaluate(() => document.querySelector("#fleetDock [data-fleet-close], #fleetDock .fleet-close")?.click());
    for (const size of SIZES) {
      const label = size.name;
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 0, mobile: false });
      await pause(600);
      const vw = await page.evaluate(() => innerWidth);
      assert(vw === size.width, `${label}: the window is ${vw}px wide, not ${size.width}px (another client overrides the viewport)`);
      await closeOverlays();
      await dismissToasts();
      // 1. the chat, then Knowledge beside it
      const chat = await until(async () => { const w = await where(); return w && !w.docked ? w : null; }, `${label}: no banner on the chat (${JSON.stringify(await where())})`);
      const col = await page.$eval("main.center", (n) => { const r = n.getBoundingClientRect(); return { left: r.left, right: r.right }; });
      assert(chat.left >= col.left - 1 && chat.right <= col.right + 1, `${label}: the banner leaves the chat column (${JSON.stringify({ chat, col })})`);
      await spacing("#spokeBanner", `${label}: the banner on the chat`);
      await clickReal('.rail-btn[data-rail="knowledge"]', `${label}: the Knowledge rail button`);
      await until(() => page.$("#knowledge:not([hidden]) .kg-tools"), `${label}: Knowledge did not open`);
      await pause(600);
      const kgLeft = await page.$eval("#knowledge", (n) => n.getBoundingClientRect().left);
      const beside = await where();
      assert(beside.right <= kgLeft + 1, `${label}: the banner runs over the Knowledge panel (${beside.right} > ${kgLeft})`);
      const kgHidden = await covered("#knowledge .kg-tools > *, #knowledge [data-kg-engine] button, #knowledge #kgClose, #spokeBanner button");
      assert(kgHidden.length === 0, `${label}: with Knowledge open, controls are covered: ${JSON.stringify(kgHidden)}`);
      await shot(`${label}-knowledge`);
      await clickReal("#kgClose", `${label}: close Knowledge`);
      // 2. the Fleet Orbit
      await page.keyboard.down("Control"); await page.keyboard.down("Alt"); await page.keyboard.press("ArrowDown");
      await page.keyboard.up("Alt"); await page.keyboard.up("Control");
      await until(() => page.$("#orbitView:not([hidden]) .orbit-head"), `${label}: Ctrl+Alt+Down did not open the Fleet Orbit`);
      await pause(700);
      const orbHidden = await covered("#orbitView .orbit-head button, #spokeBanner button");
      assert(orbHidden.length === 0, `${label}: Fleet Orbit header buttons are covered: ${JSON.stringify(orbHidden)}`);
      await spacing("#orbitView .orbit-head", `${label}: the Orbit header with the banner docked`);
      await shot(`${label}-orbit`);
      await clickReal("#spokeBanner .spoke-menu-btn", `${label}: the banner's Switch button`);
      await until(() => page.$(".popover.show .spoke-switch"), `${label}: Switch did not open its menu`);
      await page.keyboard.press("Escape");
      await until(() => page.$("#orbitView[hidden]"), `${label}: Esc did not close the Fleet Orbit`);
      const inCol = (w) => !!w && !w.docked && w.left >= col.left - 1 && w.right <= col.right + 1;
      await until(async () => inCol(await where()), `${label}: after the Orbit closed the banner is not back in the chat column (${JSON.stringify({ back: await where(), col })})`, 3000);
      assert(!(await page.$(".popover.show .spoke-switch")), `${label}: the Switch menu stayed open after the banner left the Orbit`);
      // 3. Visualize, from the Orbit header
      await page.keyboard.down("Control"); await page.keyboard.down("Alt"); await page.keyboard.press("ArrowDown");
      await page.keyboard.up("Alt"); await page.keyboard.up("Control");
      await until(() => page.$("#orbitView:not([hidden]) [data-orbit-viz]"), `${label}: the Fleet Orbit did not reopen`);
      await pause(400);
      await clickReal("#orbitView [data-orbit-viz]", `${label}: the Orbit's Visualize button`);
      await until(() => page.$("#vizView:not([hidden]) .viz-head"), `${label}: Visualize did not open`);
      await pause(1000);
      const vizHidden = await covered("#vizView .viz-head button, #spokeBanner button");
      assert(vizHidden.length === 0, `${label}: Visualize header buttons are covered: ${JSON.stringify(vizHidden)}`);
      await spacing("#vizView .viz-head", `${label}: the Visualize header with the banner docked`);
      await shot(`${label}-visualize`);
      await closeOverlays();
      results.push({ size: label, chat: "in the chat column, beside Knowledge", orbit: "docked, header clear, menu closes with it", visualize: "docked, header clear" });
    }
  } finally {
    await cdp.send("Emulation.clearDeviceMetricsOverride").catch(() => {});
    await cdp.detach().catch(() => {});
  }
  return results;
}

if (import.meta.main || (typeof process !== "undefined" && process.argv[1]?.endsWith("demo_p_spoke_banner_dock_1.mjs"))) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const browserURL = process.env.LUCID_DEMO_BROWSER_URL;
  const url = process.env.LUCID_DEMO_URL;
  if ((!endpoint && !browserURL) || !url) throw new Error("Set LUCID_DEMO_CDP_URL (or LUCID_DEMO_BROWSER_URL) and LUCID_DEMO_URL.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ ...(endpoint ? { browserWSEndpoint: endpoint } : { browserURL }), defaultViewport: null, protocolTimeout: 180_000 });
  try {
    const page = (await browser.pages()).find((p) => p.url().startsWith(url));
    if (!page) throw new Error(`No page at ${url}`);
    console.log(JSON.stringify(await verifySpokeBannerDock(page), null, 2));
    console.log("P-FLEET.BANNER1 passed: the On agent banner floats in the chat column beside any side panel and docks into the Fleet Orbit and Visualize headers, so no header control is ever under it, wide and narrow.");
  } finally { await browser.disconnect(); }
}
