// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_agy_signin_1.mjs
//
// Issue #722: a personal Google AI Pro / Ultra account signs in through Google's official Antigravity CLI. This
// drives the real Provider Hub: the "Google · Antigravity" tile reads "sign in" (no key), its button shows omp's
// account-risk warning with an unticked accept box and a disabled Continue; ticking enables it; Continue starts
// omp's login (the engine answers omp's `Type "yes"` prompt only now), Google's sign-in page opens and the card
// shows the paste box. A made-up code then fails with a readable reason (no error-object dump).
//
// It needs network access (omp fetches Google's agy CLI on a first run) but no Google account.
// Run: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/ node desktop/scripts/demo_p_agy_signin_1.mjs
// against an isolated QA engine and browser, never a user's working session.

const endpoint = process.env.LUCID_DEMO_CDP_URL;
const url = process.env.LUCID_DEMO_URL;
if (!endpoint || !url) throw new Error("Set LUCID_DEMO_CDP_URL and LUCID_DEMO_URL to an already-running isolated QA browser and engine.");

const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const { default: puppeteer } = await import("puppeteer-core");
const browser = await puppeteer.connect({ browserWSEndpoint: endpoint, defaultViewport: null });
const failures = [];
const check = (ok, what) => { console.log(`  ${ok ? "ok" : "x "} ${what}`); if (!ok) failures.push(what); };
/** Google's sign-in page, by parsed origin (a prefix test would also match accounts.google.com.example.net). */
const isGoogleSignIn = (href) => { try { const u = new URL(href); return u.protocol === "https:" && u.hostname === "accounts.google.com"; } catch { return false; } };
const closeGoogleTabs = async () => { for (const p of await browser.pages()) if (isGoogleSignIn(p.url())) await p.close(); };

try {
  const page = (await browser.pages()).find((p) => p.url().startsWith(url));
  if (!page) throw new Error(`No existing QA page at ${url}`);
  await page.keyboard.press("Escape");
  await page.click("button.model-badge");
  await pause(1200);
  await page.evaluate(() => [...document.querySelectorAll(".popover.show button")].find((b) => /Add or manage providers/.test(b.textContent))?.click());
  await page.waitForSelector('[data-hub-tile="antigravity-cli"]', { timeout: 10_000 });
  await pause(2000); // the hub repaints once the live auth status arrives
  const badge = await page.$eval('[data-hub-tile="antigravity-cli"] .provhub-badge', (b) => b.textContent.trim().toLowerCase());
  check(badge === "sign in", `the Antigravity tile reads "sign in" (got "${badge}")`);
  await page.click('[data-hub-tile="antigravity-cli"]');
  await page.waitForSelector('button[data-oauth="antigravity-cli"]', { timeout: 10_000 });
  const label = await page.$eval('button[data-oauth="antigravity-cli"]', (b) => b.textContent.trim());
  check(label === "Sign in with Antigravity CLI", `the card's button reads "Sign in with Antigravity CLI" (got "${label}")`);
  check(!(await page.$('[data-hub-item="antigravity-cli"] input.prov-key:not(.oauth-risk-code)')), "the card has no API key box");
  await page.click('button[data-oauth="antigravity-cli"]');
  await page.waitForSelector(".oauth-risk-accept", { timeout: 15_000 });
  const gate = await page.evaluate(() => {
    const box = document.querySelector(".oauth-risk-box");
    return { text: box.querySelector(".oauth-risk-text")?.textContent ?? "", accepted: box.querySelector(".oauth-risk-accept").checked, goDisabled: box.querySelector(".oauth-risk-go").disabled };
  });
  check(/agy CLI/.test(gate.text), "the card shows omp's account-risk warning");
  check(!gate.accepted && gate.goDisabled, "the accept box starts unticked and Continue is disabled");
  await page.click(".oauth-risk-go"); // a forced click on the disabled button must not start anything
  await pause(800);
  check(!(await page.$(".oauth-risk-code")), "clicking Continue before accepting starts nothing");
  await page.click(".oauth-risk-accept");
  check(await page.$eval(".oauth-risk-go", (b) => !b.disabled), "ticking the box enables Continue");
  await page.click(".oauth-risk-go");
  await page.waitForSelector(".oauth-risk-code", { timeout: 240_000 }); // a first run fetches Google's agy CLI
  check(true, "after acceptance omp's login started and the card shows the paste box");
  await pause(1500);
  const opened = (await browser.pages()).some((p) => isGoogleSignIn(p.url()));
  check(opened, "Google's sign-in page opened");
  await closeGoogleTabs();
  await page.type(".oauth-risk-code", "not-a-real-code");
  await page.click(".oauth-risk-submit");
  let reason = "";
  for (let i = 0; i < 30 && !reason; i++) {
    await pause(1000);
    reason = await page.evaluate(() => [...document.querySelectorAll("#toasts .toast")].map((t) => t.textContent.replace(/\s+/g, " ")).find((s) => /sign-in failed/i.test(s)) ?? "");
  }
  check(/Antigravity CLI sign-in failed/.test(reason), "a made-up code fails with omp's reason");
  check(!/kind: "|provider: "/.test(reason), "the failure text carries no error-object dump");
  await page.keyboard.press("Escape");
} finally {
  await closeGoogleTabs().catch(() => {});
  await browser.disconnect();
}
if (failures.length) { console.error(`P-AGY.SIGNIN1 FAILED: ${failures.length} check(s).`); process.exitCode = 1; }
else console.log("P-AGY.SIGNIN1 passed: the Antigravity card signs in only after the risk is accepted, then takes the pasted code.");
