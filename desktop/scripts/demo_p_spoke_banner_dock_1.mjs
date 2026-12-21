// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_spoke_banner_dock_1.mjs
//
// P-FLEET.BANNER1 (ADR-0823): real-UI proof that the "On agent" banner (the composer is driving a spoke) never covers
// another header or menu. Driven with real mouse input in a wide (1440x840) and a narrow (1000x720) window, the
// composer attached to an agent this script starts with a 60-character name in a temp git repo that pushes to GitHub
// (so the banner also shows its repo chip):
//   1. on the chat the banner floats at the top of the chat column, inside it; with Knowledge open beside the chat
//      the banner stays inside the narrowed column (left of the panel, right of the sidebar), its name ellipsizes,
//      and every Knowledge header control is topmost at its center;
//   2. with the CUI notice shown at the narrow column (it wraps onto two lines) the banner sits below it, never on
//      its second line;
//   3. the Knowledge World opened from Knowledge: the banner is docked in its header and every header button is
//      topmost;
//   4. the repo details card opened from the banner's chip closes when the banner docks into the Fleet Orbit;
//   5. with the Fleet Orbit open every header button (the banner's own included) is topmost, and its Switch menu
//      opens with a real click; Esc closes the Orbit, the banner returns to the chat column and the menu does not
//      stay behind;
//   6. with Visualize open the banner is docked in the Visualize header and every header button is topmost.
// auditBoxes passes on the floating banner and on every header it docks into.
// LUCID_DEMO_SHOTS=<folder> also saves a screenshot at each check. The agent is stopped and removed and the temp
// repo deleted at the end.
//
// The CUI notice shows only under AskSage lockdown, which the QA engine never has: step 2 unhides `#cuiBanner` as a
// fixture (its real markup and CSS, nothing else changed) and restores it afterwards.
//
// Setup (never a user's session): bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811, then
// bun desktop/scripts/fleet_demo/seed_fleet.mjs http://127.0.0.1:7811/ --lanes 3 --no-main, the QA page open in a
// browser with remote debugging, past the first-run gates.
// Run: LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_spoke_banner_dock_1.mjs

import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const SIZES = [{ name: "wide", width: 1440, height: 840 }, { name: "narrow", width: 1000, height: 720 }];
const LONG_NAME = "Billing Reconciliation and Ledger Migration Long Agent Name"; // 60 characters
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (c, m) => { if (!c) throw new Error(m); };

/** A repo with one commit whose origin is a GitHub URL, so the lane gets a hosted-repo chip. Nothing is pushed. */
function makeRepo() {
  const dir = mkdtempSync(join(tmpdir(), "lucid-banner-demo-"));
  const git = (...args) => execFileSync("git", args, { cwd: dir, encoding: "utf8" }).trim();
  git("init", "-q", "-b", "main");
  git("config", "user.name", "Lucid QA");
  git("config", "user.email", "qa@example.invalid");
  git("config", "commit.gpgsign", "false");
  writeFileSync(join(dir, "README.md"), "banner demo\n");
  git("add", "-A");
  git("commit", "-q", "-m", "init");
  git("remote", "add", "origin", "https://github.com/lucid-qa/a-deliberately-long-repository-name-for-the-banner.git");
  return dir;
}

/** The engine's UI token (injected into the page for a browser-run engine) and a JSON caller. */
async function engineApi(base) {
  const html = await (await fetch(base)).text();
  const token = /<meta name="lucid-token" content="([^"]+)"/.exec(html)?.[1];
  assert(token, `${base} serves no lucid-token meta`);
  const headers = { "x-lucid-token": token, "content-type": "application/json" };
  return async (path, body) => {
    const res = await fetch(new URL(path, base), body === undefined ? { headers } : { method: "POST", headers, body: JSON.stringify(body) });
    const parsed = await res.json();
    return parsed?.data ?? parsed;
  };
}

export async function verifySpokeBannerDock(page, base) {
  const api = await engineApi(base);
  const repo = makeRepo();
  const cdp = await page.target().createCDPSession();
  const results = [];
  let laneId = "";
  let cuiWasHidden = null;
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
    const name = b.querySelector(".spoke-name");
    return {
      host: b.parentElement?.matches("main.center") ? "chat" : b.closest("#orbitView") ? "orbit" : b.closest("#kgwView") ? "kgw" : b.closest("#vizView") ? "viz" : String(b.parentElement?.className),
      docked: b.classList.contains("docked"), left: r.left, right: r.right, top: r.top,
      nameCut: !!name && name.scrollWidth > name.clientWidth + 1,
    };
  });
  const colBox = () => page.$eval("main.center", (n) => { const r = n.getBoundingClientRect(); return { left: r.left, right: r.right }; });
  const shot = async (name) => { if (process.env.LUCID_DEMO_SHOTS) await page.screenshot({ path: `${process.env.LUCID_DEMO_SHOTS}/banner-${name}.png` }); };
  const spacing = async (sel, what) => {
    const boxes = await page.evaluate(auditBoxes, sel, MIN_GAP);
    assert(boxes.length === 0, `${what}: auditBoxes on ${sel}:\n${boxes.join("\n")}`);
  };
  const orbitKey = async () => {
    await page.keyboard.down("Control"); await page.keyboard.down("Alt"); await page.keyboard.press("ArrowDown");
    await page.keyboard.up("Alt"); await page.keyboard.up("Control");
  };
  const dismissToasts = () => page.evaluate(() => document.querySelectorAll("#toasts .toast .h button").forEach((b) => b.click()));
  const closeOverlays = async () => {
    for (let i = 0; i < 3 && (await page.$("#kgwView:not([hidden]), #vizView:not([hidden]), #orbitView:not([hidden])")); i++) { await page.keyboard.press("Escape"); await pause(500); }
    if (await page.$("#knowledge:not([hidden])")) await page.evaluate(() => document.querySelector("#kgClose")?.click());
    await pause(300);
  };

  try {
    // Start the long-named agent in the temp repo and attach the composer to it from its grid card.
    const spawned = await api("/api/fleet/spawn", { cwd: repo, name: LONG_NAME });
    laneId = spawned?.lane?.id ?? "";
    assert(laneId, `the agent did not start in the temp repo: ${JSON.stringify(spawned)}`);
    if (!(await page.$("#fleetDock:not([hidden])"))) await clickReal("#ctFleet", "the Fleet button");
    const talk = `#fleetDock .fleet-card[data-lane="${laneId}"] [data-fleet-promote]:not([hidden])`;
    await until(() => page.$(talk), "the new agent's card has no Talk button", 20_000);
    await clickReal(talk, "Talk to this agent from the main chat");
    await until(() => page.evaluate((n) => document.querySelector("#spokeBanner.show .spoke-name")?.textContent === n, LONG_NAME), "attaching the composer to the long-named agent showed no banner naming it");
    // Promote minimizes the Fleet window itself (P-FLEET.PROMOTE1, #866), so the chat column is what the banner
    // floats over; on a build where it stays open, minimize it with its own button.
    await pause(600);
    if (await page.$("#fleetDock:not([hidden])")) await clickReal("#fleetDock [data-dock-min]", "the Fleet window's Minimize button");
    await until(() => page.$("#fleetDock[hidden]"), "the Fleet window did not minimize");
    await until(() => page.$("#spokeBanner .spoke-repo:not([hidden])"), "the banner shows no repo chip for an agent in a GitHub repo", 15_000);

    for (const size of SIZES) {
      const label = size.name;
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 0, mobile: false });
      await pause(600);
      const vw = await page.evaluate(() => innerWidth);
      assert(vw === size.width, `${label}: the window is ${vw}px wide, not ${size.width}px (another client overrides the viewport)`);
      await closeOverlays();
      await dismissToasts();

      // 1. the chat, then Knowledge beside it: the banner never leaves the (narrowed) chat column.
      const chat = await until(async () => { const w = await where(); return w && !w.docked ? w : null; }, `${label}: no banner on the chat (${JSON.stringify(await where())})`);
      const col = await colBox();
      assert(chat.left >= col.left - 1 && chat.right <= col.right + 1, `${label}: the banner leaves the chat column (${JSON.stringify({ chat, col })})`);
      await spacing("#spokeBanner", `${label}: the banner on the chat`);
      await clickReal('.rail-btn[data-rail="knowledge"]', `${label}: the Knowledge rail button`);
      await until(() => page.$("#knowledge:not([hidden]) .kg-tools"), `${label}: Knowledge did not open`);
      await pause(600);
      const kgLeft = await page.$eval("#knowledge", (n) => n.getBoundingClientRect().left);
      const narrowCol = await colBox();
      const beside = await where();
      assert(beside.left >= narrowCol.left - 1, `${label}: the banner runs left of the chat column (${beside.left} < ${narrowCol.left})`);
      assert(beside.right <= kgLeft + 1, `${label}: the banner runs over the Knowledge panel (${beside.right} > ${kgLeft})`);
      if (label === "narrow") assert(beside.nameCut, `${label}: the long agent name is not ellipsized in the narrowed column`);
      const kgHidden = await covered("#knowledge .kg-tools > *, #knowledge [data-kg-engine] button, #knowledge #kgClose, #spokeBanner button");
      assert(kgHidden.length === 0, `${label}: with Knowledge open, controls are covered: ${JSON.stringify(kgHidden)}`);
      await spacing("#spokeBanner", `${label}: the banner beside Knowledge`);
      await shot(`${label}-knowledge`);

      // 2. the CUI notice (fixture, see the header), wrapped at the narrow column: the banner sits below it.
      cuiWasHidden = await page.evaluate(() => { const c = document.querySelector("#cuiBanner"); const was = c.hidden; c.hidden = false; return was; });
      await pause(300);
      const cui = await page.$eval("#cuiBanner", (n) => { const r = n.getBoundingClientRect(); return { top: r.top, bottom: r.bottom, h: r.height, line: parseFloat(getComputedStyle(n.querySelector("span")).lineHeight) || 16 }; });
      if (label === "narrow") assert(cui.h > cui.line * 2, `${label}: the CUI notice did not wrap at the narrowed column (${cui.h}px), so this case proves nothing`);
      const underCui = await until(async () => { const w = await where(); return w && w.top >= cui.bottom + 4 ? w : null; }, `${label}: the banner sits on the CUI notice (${JSON.stringify({ banner: await where(), cui })})`, 3000);
      assert(underCui.right <= kgLeft + 1, `${label}: under the CUI notice the banner runs over Knowledge`);
      const cuiHidden = await covered("#spokeBanner button");
      assert(cuiHidden.length === 0, `${label}: under the CUI notice banner buttons are covered: ${JSON.stringify(cuiHidden)}`);
      await shot(`${label}-cui`);
      await page.evaluate((was) => { document.querySelector("#cuiBanner").hidden = was; }, cuiWasHidden);
      cuiWasHidden = null;

      // 3. the Knowledge World, from the Knowledge panel
      await clickReal("#kgWorld", `${label}: the Knowledge World button`);
      await until(() => page.$("#kgwView:not([hidden]) .kgw-head"), `${label}: the Knowledge World did not open`);
      await until(async () => (await where())?.host === "kgw", `${label}: the banner did not dock into the Knowledge World header (${JSON.stringify(await where())})`, 3000);
      await pause(700);
      const kgwHidden = await covered("#kgwView .kgw-head button, #spokeBanner button");
      assert(kgwHidden.length === 0, `${label}: Knowledge World header buttons are covered: ${JSON.stringify(kgwHidden)}`);
      await spacing("#kgwView .kgw-head", `${label}: the Knowledge World header with the banner docked`);
      await shot(`${label}-kgw`);
      await clickReal("#kgwView [data-kgw-close]", `${label}: close the Knowledge World`);
      await until(() => page.$("#kgwView[hidden]"), `${label}: the Knowledge World did not close`);
      await clickReal("#kgClose", `${label}: close Knowledge`);
      await until(async () => { const w = await where(); return w?.host === "chat"; }, `${label}: the banner did not return to the chat`, 3000);

      // 4. the repo details card closes when the banner moves into the Orbit header
      await clickReal("#spokeBanner .spoke-repo", `${label}: the banner's repo chip`);
      await until(() => page.$(".popover.show .rc-pop"), `${label}: the repo chip opened no details card`);
      await orbitKey();
      await until(() => page.$("#orbitView:not([hidden]) .orbit-head"), `${label}: Ctrl+Alt+Down did not open the Fleet Orbit`);
      await until(async () => (await where())?.host === "orbit", `${label}: the banner did not dock into the Orbit header`, 3000);
      await until(async () => !(await page.$(".popover.show .rc-pop")), `${label}: the repo details card stayed open after the banner moved into the Orbit`, 2000);

      // 5. the Fleet Orbit
      await pause(700);
      const orbHidden = await covered("#orbitView .orbit-head button, #spokeBanner button");
      assert(orbHidden.length === 0, `${label}: Fleet Orbit header buttons are covered: ${JSON.stringify(orbHidden)}`);
      await spacing("#orbitView .orbit-head", `${label}: the Orbit header with the banner docked`);
      await shot(`${label}-orbit`);
      await clickReal("#spokeBanner .spoke-menu-btn", `${label}: the banner's Switch button`);
      await until(() => page.$(".popover.show .spoke-switch"), `${label}: Switch did not open its menu`);
      await page.keyboard.press("Escape");
      if (await page.$("#orbitView:not([hidden])")) await page.keyboard.press("Escape"); // Esc closes the menu first where it is topmost
      await until(() => page.$("#orbitView[hidden]"), `${label}: Esc did not close the Fleet Orbit`);
      // The column is measured again: closing the Orbit can change what sits beside the chat.
      const inCol = (w, c) => !!w && !w.docked && w.left >= c.left - 1 && w.right <= c.right + 1;
      await until(async () => inCol(await where(), await colBox()), `${label}: after the Orbit closed the banner is not back in the chat column (${JSON.stringify({ back: await where(), col: await colBox() })})`, 3000);
      assert(!(await page.$(".popover.show .spoke-switch")), `${label}: the Switch menu stayed open after the banner left the Orbit`);

      // 6. Visualize, from the Orbit header
      await orbitKey();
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
      results.push({ size: label, chat: "in the chat column, beside Knowledge, name ellipsized", cui: `below the CUI notice (${Math.round(cui.h)}px)`, kgw: "docked, header clear", repoCard: "closed when the banner docked", orbit: "docked, header clear, menu closes with it", visualize: "docked, header clear" });
    }
  } finally {
    if (cuiWasHidden !== null) await page.evaluate((was) => { const c = document.querySelector("#cuiBanner"); if (c) c.hidden = was; }, cuiWasHidden).catch(() => {});
    await cdp.send("Emulation.clearDeviceMetricsOverride").catch(() => {});
    await cdp.detach().catch(() => {});
    if (laneId) { await api("/api/fleet/stop", { laneId }).catch(() => {}); await api("/api/fleet/remove", { laneId }).catch(() => {}); }
    // A stopped agent on Windows can hold its folder for a moment; cleanup must never mask the check's own error.
    try { rmSync(repo, { recursive: true, force: true, maxRetries: 10, retryDelay: 300 }); } catch (e) { console.error(`demo cleanup: ${repo} left behind (${e?.code ?? e})`); }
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
    console.log(JSON.stringify(await verifySpokeBannerDock(page, url), null, 2));
    console.log("P-FLEET.BANNER1 passed: the On agent banner stays inside the chat column (long name ellipsized, below a wrapped CUI notice), docks into the Fleet Orbit, Visualize and Knowledge World headers, and its repo card and Switch menu close when it moves, so no header control is ever under it, wide and narrow.");
  } finally { await browser.disconnect(); }
}
