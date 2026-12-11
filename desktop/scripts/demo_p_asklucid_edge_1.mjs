// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_asklucid_edge_1.mjs
//
// P-ASKLUCID.EDGE1: real-UI proof that Ask Lucid docked right never hides the right end of the view under him. Driven
// with real mouse input in a wide (1600x1000) and a narrow (1100x800) window, Ask Lucid docked right:
//   1. on the chat, he still flies out left of the right rail and nothing is pushed (ADR-0671's contract);
//   2. with Knowledge open (it hides the rail) he takes the window's edge and the panel shrinks beside him: every
//      control in the Knowledge header (search, Kind / Trust, Flat / Orbit, World, performance, the views menu, Data,
//      Packs, close) is topmost at its center, Flat and then Orbit switch the graph engine with a real click, and
//      auditBoxes passes on the header; closing Knowledge brings the fly-out back;
//   3. with the Fleet Orbit open (it covers the rail) he takes the edge and the Orbit shrinks beside him: every
//      button in its header (Grid, the default-view pin, close and the rest) is topmost, and its close button closes
//      it with a real click; the fly-out comes back.
// LUCID_DEMO_SHOTS=<folder> also saves a screenshot at each check.
// Before this change step 2 fails: the right end of the Knowledge header (World, the views menu, Data, Packs, close,
// and in a narrow window Flat / Orbit) sits under Ask Lucid.
//
// Setup (never a user's session): bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811, the QA page open in a browser
// with remote debugging, past the first-run gates.
// Run: LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_asklucid_edge_1.mjs

import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const SIZES = [{ name: "wide", width: 1600, height: 1000 }, { name: "narrow", width: 1100, height: 800 }];
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (c, m) => { if (!c) throw new Error(m); };

export async function verifyAskLucidEdge(page) {
  const cdp = await page.target().createCDPSession();
  const results = [];
  const until = async (read, what, ms = 10_000, every = 150) => {
    for (const end = Date.now() + ms; ; await pause(every)) {
      const v = await read();
      if (v) return v;
      assert(Date.now() < end, what);
    }
  };
  /** Every shown control under `sel`, with whether it is topmost at its center. */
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
  const place = () => page.evaluate(() => {
    const d = document.querySelector(".ald.al-dock").getBoundingClientRect();
    const ins = document.querySelector("#inspector");
    const ir = ins && !ins.hidden ? ins.getBoundingClientRect() : null;
    return { dockLeft: d.left, dockRight: d.right, insLeft: ir?.left ?? null, vw: innerWidth, reserved: document.documentElement.classList.contains("ask-r") };
  });
  const flyOut = async (label, when) => {
    const p = await until(async () => { const v = await place(); return v.insLeft !== null && Math.abs(v.dockRight - v.insLeft) <= 2 && !v.reserved ? v : null; }, `${label} ${when}: Ask Lucid is not flying out left of the right rail, or he pushes the page (${JSON.stringify(await place())})`);
    return p;
  };
  const atEdge = async (label, when) => until(async () => { const v = await place(); return Math.abs(v.dockRight - v.vw) <= 2 && v.reserved ? v : null; }, `${label} ${when}: Ask Lucid did not take the window's edge with the view beside him (${JSON.stringify(await place())})`);
  const dismissToasts = () => page.evaluate(() => document.querySelectorAll("#toasts .toast .h button").forEach((b) => b.click()));

  try {
    for (const size of SIZES) {
      const label = size.name;
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 0, mobile: false });
      await pause(600);
      if (await page.$("#orbitView:not([hidden])")) await page.keyboard.press("Escape");
      if (await page.$("#knowledge:not([hidden])")) await page.evaluate(() => document.querySelector("#kgClose")?.click());
      await pause(400);
      if (!(await page.$(".ald.al-dock:not([hidden])"))) await clickReal("#tbAskLucid", `${label}: the Ask Lucid button`);
      await page.waitForSelector(".ald.al-dock textarea", { visible: true, timeout: 8000 });
      await page.evaluate(() => document.querySelector('.ald.al-dock [data-mode="right"]')?.click());
      await pause(500);
      await dismissToasts();
      // 1. the chat: the fly-out stands
      await flyOut(label, "on the chat");
      // 2. Knowledge
      await clickReal('.rail-btn[data-rail="knowledge"]', `${label}: the Knowledge rail button`);
      await until(() => page.$("#knowledge:not([hidden]) .kg-tools"), `${label}: Knowledge did not open`);
      const kg = await atEdge(label, "with Knowledge open");
      const kgRight = await page.$eval("#knowledge", (n) => n.getBoundingClientRect().right);
      assert(kgRight <= kg.dockLeft + 1, `${label}: the Knowledge panel runs under Ask Lucid (${kgRight} > ${kg.dockLeft})`);
      await pause(500);
      const hidden = await covered("#knowledge .kg-tools > *, #knowledge [data-kg-engine] button");
      assert(hidden.length === 0, `${label}: Knowledge header controls are covered: ${JSON.stringify(hidden)}`);
      await clickReal('#knowledge [data-kg-engine] button[data-engine="flat"]', `${label}: Flat`);
      await until(() => page.$('#knowledge [data-kg-engine] button[data-engine="flat"].on'), `${label}: Flat did not switch the view`);
      await clickReal('#knowledge [data-kg-engine] button[data-engine="orbit"]', `${label}: Orbit`);
      await until(() => page.$('#knowledge [data-kg-engine] button[data-engine="orbit"].on'), `${label}: Orbit did not switch the view`);
      if (process.env.LUCID_DEMO_SHOTS) await page.screenshot({ path: `${process.env.LUCID_DEMO_SHOTS}/edge-${label}-knowledge.png` });
      const boxes = await page.evaluate(auditBoxes, "#knowledge .set-head", MIN_GAP);
      assert(boxes.length === 0, `${label}: auditBoxes on the Knowledge header:\n${boxes.join("\n")}`);
      await clickReal("#kgClose", `${label}: close Knowledge`);
      await flyOut(label, "after Knowledge closed");
      // 3. the Fleet Orbit: opened with Ask Lucid closed, then Ask Lucid from the Orbit's own header button
      await clickReal('.ald.al-dock [aria-label="Close"], .ald.al-dock [data-act="close"], .ald.al-dock .ald-close', `${label}: close Ask Lucid`);
      await until(() => page.$(".ald.al-dock[hidden]"), `${label}: Ask Lucid did not close`);
      const moreVisible = () => page.$eval("#fleetDock [data-fleet-more]", (n) => n.getBoundingClientRect().width > 0).catch(() => false);
      if (!(await moreVisible())) await clickReal("#ctFleet", `${label}: the Fleet button`);
      await until(async () => (await page.$("#orbitView:not([hidden])")) || (await moreVisible()), `${label}: the Fleet button opened neither the grid nor the Orbit`);
      if (!(await page.$("#orbitView:not([hidden])"))) {
        await clickReal("#fleetDock [data-fleet-more]", `${label}: Fleet More`);
        const item = await until(async () => (await page.$$("xpath/.//*[normalize-space(text())='Orbit view']"))[0], `${label}: no Orbit view item`);
        await item.click();
      }
      await until(() => page.$("#orbitView:not([hidden]) .orbit-head"), `${label}: the Fleet Orbit did not open`);
      await pause(400);
      await clickReal("#orbitView [data-ask-lucid]", `${label}: the Orbit's Ask Lucid button`);
      await page.waitForSelector(".ald.al-dock textarea", { visible: true, timeout: 8000 });
      await atEdge(label, "with the Fleet Orbit open");
      await pause(500);
      if (process.env.LUCID_DEMO_SHOTS) await page.screenshot({ path: `${process.env.LUCID_DEMO_SHOTS}/edge-${label}-orbit.png` });
      const orbHidden = await covered("#orbitView .orbit-head button");
      assert(orbHidden.length === 0, `${label}: Fleet Orbit header buttons are covered: ${JSON.stringify(orbHidden)}`);
      await clickReal("#orbitView [data-orbit-close]", `${label}: close the Fleet Orbit`);
      await until(() => page.$("#orbitView[hidden]"), `${label}: the Fleet Orbit did not close`);
      if (await page.$("#fleetDock:not([hidden])")) await page.evaluate(() => document.querySelector("#fleetDock [data-fleet-close], #fleetDock .fleet-close")?.click());
      results.push({ size: label, knowledge: "edge, header clear, Flat/Orbit switch", orbit: "edge, header clear, closes" });
    }
  } finally {
    await cdp.send("Emulation.clearDeviceMetricsOverride").catch(() => {});
    await cdp.detach().catch(() => {});
  }
  return results;
}

if (import.meta.main || (typeof process !== "undefined" && process.argv[1]?.endsWith("demo_p_asklucid_edge_1.mjs"))) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const browserURL = process.env.LUCID_DEMO_BROWSER_URL;
  const url = process.env.LUCID_DEMO_URL;
  if ((!endpoint && !browserURL) || !url) throw new Error("Set LUCID_DEMO_CDP_URL (or LUCID_DEMO_BROWSER_URL) and LUCID_DEMO_URL.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ ...(endpoint ? { browserWSEndpoint: endpoint } : { browserURL }), defaultViewport: null, protocolTimeout: 180_000 });
  try {
    const page = (await browser.pages()).find((p) => p.url().startsWith(url));
    if (!page) throw new Error(`No page at ${url}`);
    console.log(JSON.stringify(await verifyAskLucidEdge(page), null, 2));
    console.log("P-ASKLUCID.EDGE1 passed: docked right, Ask Lucid flies out beside the rail on the chat, and takes the window's edge with the view shrinking beside him while Knowledge or the Fleet Orbit is open; every header control stays reachable, wide and narrow.");
  } finally { await browser.disconnect(); }
}
