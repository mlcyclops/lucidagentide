// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_regulated_1.mjs
//
// ADR-0804: real-browser proof that a regulated managed policy turns the Orca-parity features off and says why, against
// an isolated QA engine started with a regulated LUCID_MANAGED_CONFIG (exec isolation required, coordinator agents
// switched off, org "Acme Gov"). Engine side: /api/phone-push answers `blocked`, /api/coord/settings answers `off`, and
// the Issues panel's Linear source answers `blocked`, each with a reason naming the org; the GitHub source is not
// refused by the posture; /api/terminal reports the built-in terminal off with a reason naming TerminalAllow and offers
// no shell (ADR-0805). In a wide (1600x1000) and a narrow (1100x800) window:
//   1. Settings -> Appearance -> Notifications: the Phone push switch is off and disabled and its row says why; the
//      switch is the topmost element at its center (elementFromPoint), so the state is what the user sees; auditBoxes
//      passes on the card;
//   2. Settings -> Models & providers -> Subagents: the worker depth card shows the org's note instead of the picker
//      text; auditBoxes passes on the card.
//
// Setup (an isolated QA engine and browser, never a user's session):
//   write {"orgName":"Acme Gov","security":{"exec":{"requireIsolation":true}},"features":{"coordinator":false}} to a file
//   QA_MANAGED_CONFIG=<that file> bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7847
//   chrome --remote-debugging-port=9357 --user-data-dir=<fresh temp dir> http://127.0.0.1:7847/   (past the first-run gates)
// Run: LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9357 LUCID_DEMO_URL=http://127.0.0.1:7847/ node desktop/scripts/demo_p_regulated_1.mjs

import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const SIZES = [{ name: "wide", width: 1600, height: 1000 }, { name: "narrow", width: 1100, height: 800 }];
const ORG = "Acme Gov";
const pause = (ms) => new Promise((r) => setTimeout(r, ms));

export async function verifyRegulated(page) {
  const assert = (c, m) => { if (!c) throw new Error(m); };
  const base = new URL(page.url()).origin + "/";
  const token = await page.$eval('meta[name="lucid-token"]', (m) => m.content);
  const headers = { "x-lucid-token": token, "content-type": "application/json" };
  const api = async (path) => { const j = await (await fetch(new URL(path, base), { headers })).json(); return j?.data ?? j; };
  const results = [];
  const cdp = await page.target().createCDPSession();
  const covered = (sel) => page.$eval(sel, (n) => {
    const b = n.getBoundingClientRect();
    if (b.width <= 0) return "not visible";
    const hit = document.elementFromPoint(b.left + b.width / 2, b.top + b.height / 2);
    return hit && (n === hit || n.contains(hit) || hit.closest("label")?.contains(n)) ? "" : `${hit?.tagName ?? "nothing"}.${hit?.className ?? ""}`;
  });
  const openCard = async (cat, card) => {
    if (!(await page.evaluate(() => document.body.classList.contains("set-open")))) await page.click('.rail-btn[data-rail="settings"]');
    await page.waitForSelector(`#settings .set-nav-it[data-set-cat="${cat}"]`, { visible: true, timeout: 5000 });
    await page.click(`#settings .set-nav-it[data-set-cat="${cat}"]`);
    await pause(450);
    await page.waitForSelector(card, { timeout: 5000 });
    if (!(await page.$eval(card, (c) => c.classList.contains("open")))) {
      await page.$eval(`${card} > .set-coll-h`, (h) => h.scrollIntoView({ block: "start" }));
      await page.click(`${card} > .set-coll-h`);
      await pause(450);
    }
  };
  const wasOpen = await page.evaluate(() => document.body.classList.contains("set-open"));

  try {
    const phone = await api("/api/phone-push");
    assert(typeof phone?.blocked === "string" && phone.blocked.includes(ORG), `/api/phone-push does not say phone push is off by ${ORG}: ${JSON.stringify(phone)}`);
    const coord = await api("/api/coord/settings");
    assert(typeof coord?.off === "string" && coord.off.includes(ORG), `/api/coord/settings does not say coordinator agents are off: ${JSON.stringify(coord)}`);
    const linear = await api("/api/issues?source=linear");
    const linearText = JSON.stringify(linear);
    assert(linearText.includes("blocked") && linearText.includes(ORG), `the Linear source is not refused by the regulated policy: ${linearText.slice(0, 300)}`);
    const github = JSON.stringify(await api("/api/issues"));
    assert(!github.includes("regulated policy"), "the GitHub source is refused by the posture, but only Linear is off by default");
    // ADR-0805: the built-in terminal is off under the posture until TerminalAllow=1, and offers no shell.
    const term = await api("/api/terminal");
    assert(term?.policy?.allowed === false && String(term.policy.reason ?? "").includes("TerminalAllow") && !term.shell, `the terminal is not off under the regulated policy: ${JSON.stringify(term?.policy)}`);
    results.push({ phonePush: phone.blocked, coordinator: coord.off, linear: "blocked", terminal: term.policy.reason });

    for (const size of SIZES) {
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 0, mobile: false });
      await pause(500);

      const notif = '#settings .set-coll[data-sec="notifications"]';
      await openCard("appearance", notif);
      const box = `${notif} input#attnPhone`;
      await page.$eval(box, (b) => b.scrollIntoView({ block: "center" }));
      await pause(200);
      const state = await page.$eval(box, (b) => ({ checked: b.checked, disabled: b.disabled, row: b.closest("label")?.textContent ?? "" }));
      assert(!state.checked && state.disabled, `${size.name}: the Phone push switch is not off and disabled: ${JSON.stringify(state)}`);
      assert(state.row.includes(ORG), `${size.name}: the Phone push row does not say why it is off: ${state.row}`);
      const hit = await covered(box);
      assert(!hit, `${size.name}: the Phone push switch is covered by ${hit}`);
      const notifBoxes = await page.evaluate(auditBoxes, notif, MIN_GAP);
      assert(notifBoxes.length === 0, `${size.name} Notifications card spacing: ${notifBoxes.join("; ")}`);
      await page.screenshot({ path: `out/demo-p-regulated-1/${size.name}-notifications.png` }).catch(() => {});

      const sub = '#settings .set-body .set-coll[data-sec="subagents"]';
      await openCard("models", sub);
      const note = `${sub} [data-coord-off]`;
      await page.waitForSelector(note, { visible: true, timeout: 5000 });
      await page.$eval(note, (n) => n.scrollIntoView({ block: "center" }));
      await pause(200);
      const noteText = await page.$eval(note, (n) => n.textContent ?? "");
      assert(noteText.includes(ORG), `${size.name}: the Subagents card does not say the org turned coordinator agents off: ${noteText}`);
      const noteHit = await covered(note);
      assert(!noteHit, `${size.name}: the coordinator note is covered by ${noteHit}`);
      const subBoxes = await page.evaluate(auditBoxes, sub, MIN_GAP);
      assert(subBoxes.length === 0, `${size.name} Subagents card spacing: ${subBoxes.join("; ")}`);
      await page.screenshot({ path: `out/demo-p-regulated-1/${size.name}-subagents.png` }).catch(() => {});
      results.push({ layout: size.name, phonePush: "off, disabled, reason shown", coordinator: "org note shown", spacing: "ok" });
    }
  } finally {
    if (!wasOpen) await page.keyboard.press("Escape").catch(() => {});
    await cdp.send("Emulation.clearDeviceMetricsOverride").catch(() => {});
    await cdp.detach().catch(() => {});
  }
  return results;
}

if (process.argv[1]?.endsWith("demo_p_regulated_1.mjs")) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const browserURL = process.env.LUCID_DEMO_BROWSER_URL;
  const url = process.env.LUCID_DEMO_URL;
  if ((!endpoint && !browserURL) || !url) throw new Error("Set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to an already-running isolated QA browser and engine started with a regulated LUCID_MANAGED_CONFIG.");
  const { mkdirSync } = await import("node:fs");
  mkdirSync("out/demo-p-regulated-1", { recursive: true });
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ ...(endpoint ? { browserWSEndpoint: endpoint } : { browserURL }), defaultViewport: null });
  try {
    const page = (await browser.pages()).find((p) => p.url().startsWith(url));
    if (!page) throw new Error(`No existing QA page at ${url}`);
    console.log(JSON.stringify(await verifyRegulated(page), null, 2));
    console.log("ADR-0804 real-UI passed: under a regulated policy phone push, coordinator agents and Linear are off with the org's reason, shown in Settings wide and narrow, evenly spaced.");
  } finally { await browser.disconnect(); }
}
