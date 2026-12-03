// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_relay_host_1.mjs
//
// P-RELAY.HOST1 (ADR-0724): real-UI check of the Settings card "Chrome browser relay" (Connectors). For both
// Settings layouts (window and side panel) and two window widths it opens the card and proves:
//   - the header names the state the engine reports (`/api/browser-relay/status`);
//   - the extension id is a Chrome id (32 letters a to p) and matches the engine's;
//   - Copy and Install/Repair are on top where they are drawn (elementFromPoint), and the Intune help line shows;
//   - the card passes the P-SPACING.1 box audit.
// It never clicks Install or Repair: that writes the user's Chrome registration.
//
// Run: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/ node desktop/scripts/demo_p_relay_host_1.mjs
// against a QA instance (an isolated engine and browser), never a user's working session.

import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const endpoint = process.env.LUCID_DEMO_CDP_URL;
const url = process.env.LUCID_DEMO_URL;
if (!endpoint || !url) throw new Error("Set LUCID_DEMO_CDP_URL and LUCID_DEMO_URL to an already-running isolated QA browser and engine.");

const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const { default: puppeteer } = await import("puppeteer-core");
const browser = await puppeteer.connect({ browserWSEndpoint: endpoint, defaultViewport: null });
const failures = [];
const check = (ok, what) => { console.log(`  ${ok ? "ok" : "x "} ${what}`); if (!ok) failures.push(what); };

try {
  const page = (await browser.pages()).find((p) => p.url() === url);
  if (!page) throw new Error(`No existing QA page at ${url}`);
  const token = await page.$eval('meta[name="lucid-token"]', (m) => m.content);
  const status = await page.evaluate(async (t) => (await (await fetch(`/api/browser-relay/status?t=${encodeURIComponent(t)}`, { headers: { "x-lucid-token": t } })).json()).data, token);
  check(!!status && /^[a-p]{32}$/.test(status.extensionId), `engine status answers with a Chrome extension id (${status?.extensionId})`);

  const startLayout = await page.evaluate(() => {
    if (!document.body.classList.contains("set-open")) document.querySelector('.rail-btn[data-rail="settings"]')?.click();
    return null;
  });
  void startLayout;
  await page.waitForSelector("#settings .set-nav-it", { visible: true, timeout: 5000 });
  for (const width of [1600, 1100]) {
    await page.setViewport({ width, height: 1000 });
    for (const layout of ["window", "panel"]) {
      if (await page.$eval("#settings", (s) => s.dataset.layout) !== layout) { await page.click("#setLayoutBtn"); await pause(450); }
      await page.click('#settings .set-nav-it[data-set-cat="connectors"]');
      await pause(450);
      const where = `${width}px ${layout}`;
      const sel = '#settings .set-body .set-coll[data-sec="browserRelay"]';
      const exists = await page.$(sel);
      check(!!exists, `${where}: the card is in Connectors`);
      if (!exists) continue;
      await page.$eval(`${sel} > .set-coll-h`, (h) => { if (!h.parentElement.classList.contains("open")) h.click(); h.scrollIntoView({ block: "start" }); });
      await pause(900); // the card fetches the status and swaps in
      const view = await page.$eval(sel, (c) => {
        const at = (e) => { if (!e) return false; const r = e.getBoundingClientRect(); const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2); return !!hit && (hit === e || e.contains(hit)); };
        const copy = c.querySelector("[data-brh-copy]");
        const primary = [...c.querySelectorAll(".brh-actions button")][0];
        if (copy) copy.scrollIntoView({ block: "center" });
        return {
          header: c.querySelector(".set-coll-h")?.textContent?.replace(/\s+/g, " ").trim() ?? "",
          id: c.querySelector(".brh-id")?.textContent?.trim() ?? "",
          copyOnTop: at(copy),
          primary: primary?.textContent?.trim() ?? "",
          primaryOnTop: at(primary),
          help: /Intune: allow the extension id/.test(c.textContent ?? ""),
        };
      });
      const want = status.state === "ready" ? "registered" : status.state === "unregistered" ? "not installed" : status.state === "needs-repair" ? "needs repair" : "not available";
      check(view.header.includes(want), `${where}: the header reads "${view.header}"`);
      check(view.id === status.extensionId, `${where}: the card shows the engine's extension id`);
      check(view.copyOnTop, `${where}: Copy is on top where it is drawn`);
      check(view.primaryOnTop && /^(Install|Repair)$/.test(view.primary), `${where}: ${view.primary || "the primary button"} is on top where it is drawn`);
      check(view.help, `${where}: the Intune help line shows`);
      const spacing = await page.evaluate(auditBoxes, sel, MIN_GAP);
      check(spacing.length === 0, `${where}: the card passes the spacing audit${spacing.length ? ` (${spacing.join("; ")})` : ""}`);
    }
  }
  await page.setViewport(null);
} finally {
  await browser.disconnect();
}
if (failures.length) { console.error(`P-RELAY.HOST1 FAILED: ${failures.length} check(s).`); process.exitCode = 1; }
else console.log("P-RELAY.HOST1 passed: the Chrome browser relay card shows the engine's state and id, its buttons are on top, and it passes the spacing audit in both layouts at both widths.");
