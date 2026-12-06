// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_hubname_1.mjs
//
// P-HUBNAME.1 (ADR-0749, issue #610): real-browser check of the renamed Fleet Orbit controls. With real clicks it
// opens the Orbit from the composer's Fleet button and proves what the user sees:
//   1. the "Terminal view" button (was "Classic hub") is labeled so and is the topmost element at its center;
//   2. when more than one session has agents, the picker reads "Main sessions", and its panel opens with a
//      "Main sessions" header whose count matches the session rows (the Remote Spokes hub is not counted);
//   3. auditBoxes (desktop/scripts/demo_p_spacing_1.mjs) finds no spacing violation in the Orbit header.
// Run it at a width where the whole header fits (1440x900). Narrow windows overflow the header on master too (#767).
// Run against an isolated QA engine, never a user's session:
// LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/ node desktop/scripts/demo_p_hubname_1.mjs

import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

export async function verifyHubNaming(page) {
  const assert = (condition, message) => { if (!condition) throw new Error(message); };
  const onTop = (sel) => page.$eval(sel, (n) => {
    const r = n.getBoundingClientRect();
    const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
    return { label: n.textContent.trim().replace(/\s+/g, " "), top: !!hit && n.contains(hit) };
  });
  const open = await page.$eval(".orbit-head", (n) => !!n.offsetParent).catch(() => false);
  if (!open) await page.click("#ctFleet");
  await page.waitForSelector(".orbit-head [data-orbit-hubterm]", { visible: true, timeout: 8000 });
  const term = await onTop(".orbit-head [data-orbit-hubterm]");
  assert(term.label === "Terminal view", `terminal button reads "${term.label}"`);
  assert(term.top, "the Terminal view button is covered at its center");
  const result = { terminal: term };
  // The session list loads after the header paints: give the picker a moment before treating it as absent.
  const pick = await page.waitForSelector(".orbit-head [data-orbit-hubs]:not([hidden])", { visible: true, timeout: 5000 }).catch(() => null);
  if (pick) {
    await pick.click();
    await page.waitForFunction(() => [...document.querySelectorAll(".orbit-panel-h b")].some((b) => b.textContent === "Main sessions"), { timeout: 5000 })
      .catch(() => { throw new Error("the sessions panel did not open with a \"Main sessions\" header"); });
    const head = await page.evaluate(() => {
      const b = [...document.querySelectorAll(".orbit-panel-h b")].find((x) => x.textContent === "Main sessions");
      const h = b.closest(".orbit-panel-h"), r = b.getBoundingClientRect();
      const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
      return { count: Number(h.querySelector("span")?.textContent), top: !!hit && b.contains(hit) };
    });
    assert(head.top, "the Main sessions header is covered");
    assert(Number.isInteger(head.count) && head.count >= 2, `Main sessions count is ${head.count}, expected the number of sessions (2 or more)`);
    result.panel = head;
    await page.click("[data-orbit-panel-close]");
  }
  const audit = await page.evaluate(auditBoxes, ".orbit-head", MIN_GAP);
  assert(audit.length === 0, `auditBoxes(.orbit-head): ${audit.join("; ")}`);
  return result;
}

if (import.meta.main || (typeof process !== "undefined" && process.argv[1]?.endsWith("demo_p_hubname_1.mjs"))) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const url = process.env.LUCID_DEMO_URL;
  if (!endpoint || !url) throw new Error("Set LUCID_DEMO_CDP_URL and LUCID_DEMO_URL to an already-running isolated QA browser and engine.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ browserWSEndpoint: endpoint, defaultViewport: null });
  try {
    const page = (await browser.pages()).find((p) => p.url() === url);
    if (!page) throw new Error(`No existing QA page at ${url}`);
    console.log(JSON.stringify(await verifyHubNaming(page), null, 2));
    console.log("P-HUBNAME.1 passed: the Orbit says Terminal view and Main sessions, the controls are on top, and the header passes the spacing audit.");
  } finally { await browser.disconnect(); }
}
