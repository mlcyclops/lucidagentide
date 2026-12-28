// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_asklucid_edge_2.mjs
//
// P-ASKLUCID.EDGE2 (#891): real-UI proof that a docked Ask Lucid leaves a dialog its buttons. In a wide (1440x900) and a
// narrow (940x600) window, Ask Lucid docked right and docked at the bottom, it opens a dialog of each family (Scheduled
// jobs, Engineering Reports, the Provider Hub) and checks that
//   1. every button in the dialog that is in view is topmost at its center, and the dialog ends at Ask Lucid's edge;
//   2. the dialog's own close button closes it with a real click, and Ask Lucid goes back to where he was.
// LUCID_DEMO_SHOTS=<folder> keeps a picture of each. Before this change step 1 fails docked right in both windows.
//
// Run (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7845, and Edge or Chrome with a CDP port):
//   LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7845/ node desktop/scripts/demo_p_asklucid_edge_2.mjs

import { readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (c, m) => { if (!c) throw new Error(m); };
const SCRIMS = ".modal-ov, .mkt-scrim, .goal-scrim, .figma-scrim";

export async function verifyDialogs(page, base, shots) {
  await page.setViewport({ width: 1440, height: 900 });
  await page.goto(base, { waitUntil: "domcontentloaded" });
  await page.waitForSelector("#input", { timeout: 30_000 });
  const until = async (read, what, ms = 15_000) => {
    for (const end = Date.now() + ms; ; await pause(150)) {
      const v = await read();
      if (v) return v;
      assert(Date.now() < end, `not reached: ${what}`);
    }
  };
  const click = async (sel) => {
    const at = await page.evaluate((q) => {
      const r = [...document.querySelectorAll(q)].map((n) => n.getBoundingClientRect()).find((b) => b.width > 0);
      return r && { x: r.left + r.width / 2, y: r.top + r.height / 2 };
    }, sel);
    if (at) await page.mouse.click(at.x, at.y);
    return !!at;
  };
  await pause(1500);
  for (let quiet = 0, tries = 0; quiet < 12; await pause(350)) {
    assert(++tries < 80, "a first-run question does not close");
    quiet = await click("#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], #toasts .toast .h button") ? 0 : quiet + 1;
  }
  /** The open dialog: buttons in view that something else covers, and whether it lies beside Ask Lucid. */
  const look = () => page.evaluate((scrims) => {
    const ov = [...document.querySelectorAll(scrims)].at(-1), ask = document.querySelector(".ald.al-dock").getBoundingClientRect();
    const box = ov.getBoundingClientRect(), card = ov.firstElementChild.getBoundingClientRect();
    const covered = [...ov.querySelectorAll("button")].filter((n) => {
      const r = n.getBoundingClientRect(), x = r.left + r.width / 2, y = r.top + r.height / 2;
      if (r.width === 0 || n.disabled) return false;
      // Scrolled out of the card's own scroll box: not covered.
      for (let p = n.parentElement; p && p !== ov; p = p.parentElement) {
        const c = p.getBoundingClientRect();
        if (getComputedStyle(p).overflowY !== "visible" && (y < c.top || y > c.bottom || x < c.left || x > c.right)) return false;
      }
      const hit = document.elementFromPoint(x, y);
      return !hit || !(hit === n || n.contains(hit));
    }).map((n) => n.id || n.textContent.trim().slice(0, 24) || n.className);
    return { covered, box: [box.right, box.bottom], card: [card.left, card.top, card.right, card.bottom].map(Math.round), ask: [ask.left, ask.top, ask.right, ask.bottom].map(Math.round), room: [innerWidth, innerHeight] };
  }, SCRIMS);
  /** Opens one from the search box, as a person would. */
  const search = async (words) => {
    assert(await click("#tbSearch, .tb-search"), "no search box in the title bar");
    await page.waitForSelector(".palette.show input", { visible: true, timeout: 5000 });
    await page.keyboard.type(words);
    await pause(600);
    await page.keyboard.press("Enter");
  };
  // An agent with a change to review, in its own worktree.
  const token = /<meta name="lucid-token" content="([^"]+)"/.exec(await (await fetch(base)).text())[1];
  const api = async (path, body) => (await (await fetch(new URL(path, base), { method: "POST", headers: { "x-lucid-token": token, "content-type": "application/json" }, body: JSON.stringify(body) })).json()).data;
  const { workspace } = JSON.parse(readFileSync(join(tmpdir(), `lucid-qa-fleet-${new URL(base).port}`, "fleet.json"), "utf8"));
  const { lane, worktree } = await api("/api/fleet/spawn", { cwd: workspace, name: "Review QA", worktree: true });
  writeFileSync(join(worktree.path, "README.md"), "# changed\n");
  const changes = `#fleetGrid .fleet-card[data-lane="${lane.id}"] [data-fleet-changes]`;
  await page.evaluate(() => { localStorage.setItem("lucid.fleetHome.v1", "grid"); document.querySelector("#ctFleet").click(); });
  await until(() => page.$(changes), "the agent and its Changes button", 60_000);
  const dialogs = [
    ["review", () => page.$eval(changes, (b) => b.click())], // the way there is not what is looked at
    ["jobs", () => search("Scheduled jobs")],
    ["reports", () => search("Engineering Reports")],
    ["providers", () => search("Connect a provider")],
  ];
  const results = [];
  for (const [size, viewport] of [["wide", { width: 1440, height: 900 }], ["narrow", { width: 940, height: 600 }]]) {
    await page.setViewport(viewport);
    await pause(500);
    for (const side of ["right", "bottom"]) {
      if (!(await page.$(".ald.al-dock:not([hidden])"))) await click("#tbAskLucid");
      await page.waitForSelector(".ald.al-dock textarea", { visible: true, timeout: 8000 });
      await page.evaluate((m) => document.querySelector(`.ald.al-dock [data-mode="${m}"]`)?.click(), side);
      await pause(500);
      const before = await page.evaluate(() => { const r = document.querySelector(".ald.al-dock").getBoundingClientRect(); return [r.left, r.top, r.right, r.bottom].map(Math.round); });
      for (const [name, open] of dialogs) {
        const label = `${size}, docked ${side}, ${name}`;
        await open();
        await until(() => page.$(SCRIMS), `${label} opens`);
        await pause(900);
        const v = await look();
        if (shots) await page.screenshot({ path: join(shots, `${size}-${side}-${name}.png`) });
        assert(v.covered.length === 0, `${label}: covered: ${JSON.stringify(v)}`);
        assert(side === "right" ? v.card[2] <= v.ask[0] : v.card[3] <= v.ask[1], `${label}: the dialog runs under Ask Lucid: ${JSON.stringify(v)}`);
        assert(v.card[0] >= 0 && v.card[1] >= 0, `${label}: the dialog leaves the window: ${JSON.stringify(v)}`);
        assert(await click(`:is(${SCRIMS}) :is(.set-close, [aria-label^="Close"], [data-close], [id$="Close"], [data-dnr-close])`), `${label}: no close button`);
        await until(async () => !(await page.$(SCRIMS)), `${label} closes`);
        await pause(500);
        const after = await page.evaluate(() => { const r = document.querySelector(".ald.al-dock").getBoundingClientRect(); return [r.left, r.top, r.right, r.bottom].map(Math.round); });
        assert(JSON.stringify(after) === JSON.stringify(before), `${label}: Ask Lucid is not back: ${before} then ${after}`);
        results.push(label);
      }
    }
  }
  return results;
}

if (process.argv[1]?.endsWith("demo_p_asklucid_edge_2.mjs")) {
  const { default: puppeteer } = await import("puppeteer-core");
  const ws = process.env.LUCID_DEMO_CDP_URL, base = process.env.LUCID_DEMO_URL;
  const browser = await puppeteer.connect({ ...(ws ? { browserWSEndpoint: ws } : { browserURL: process.env.LUCID_DEMO_BROWSER_URL }), defaultViewport: null });
  const page = await browser.newPage();
  try { console.log((await verifyDialogs(page, base, process.env.LUCID_DEMO_SHOTS)).join("\n")); console.log("P-ASKLUCID.EDGE2 passed"); }
  catch (e) { if (process.env.LUCID_DEMO_SHOTS) await page.screenshot({ path: join(process.env.LUCID_DEMO_SHOTS, "failed.png") }).catch(() => {}); throw e; }
  finally { await page.close(); browser.disconnect(); }
}
