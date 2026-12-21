// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_ultra_1.mjs
//
// P-ULTRA.1 (ADR-0808): a personal Google AI Ultra plan signs in through omp 19.4.10's own
// "Sign in with Google (AI Ultra)". This drives the real Provider Hub: the "Google · AI Ultra plan (pilot)"
// tile reads "sign in" (no key box), its button is the topmost element at its own center and reads as the
// Ultra plan (not the Antigravity CLI), it shows LUCID's acceptance text with omp's terms line, an unticked
// box and a disabled Continue; a forced click starts nothing; ticking enables it; Continue starts omp's login,
// Google's sign-in page opens and the card shows the paste box in the Ultra card's own words.
//
// The acceptance and paste states are checked in a wide and a narrow window, in the dark and the light theme, with
// `auditBoxes` (demo_p_spacing_1.mjs, ADR-0633) on the card each time.
//
// It needs no Google account and makes no Gemini request (the login is abandoned at Google's page).
// Run: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/ node desktop/scripts/demo_p_ultra_1.mjs
// against an isolated QA engine and browser, never a user's working session.

const endpoint = process.env.LUCID_DEMO_CDP_URL;
const url = process.env.LUCID_DEMO_URL;
if (!endpoint || !url) throw new Error("Set LUCID_DEMO_CDP_URL and LUCID_DEMO_URL to an already-running isolated QA browser and engine.");

const ID = "google-ai-ultra";
const { auditBoxes, MIN_GAP } = await import("./demo_p_spacing_1.mjs");
const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const { default: puppeteer } = await import("puppeteer-core");
const browser = await puppeteer.connect({ browserWSEndpoint: endpoint, defaultViewport: null, protocolTimeout: 120_000 });
const failures = [];
const check = (ok, what) => { console.log(`  ${ok ? "ok" : "x "} ${what}`); if (!ok) failures.push(what); };
/** Google's sign-in page, by parsed origin (a prefix test would also match accounts.google.com.example.net). */
const isGoogleSignIn = (href) => { try { const u = new URL(href); return u.protocol === "https:" && u.hostname === "accounts.google.com"; } catch { return false; } };
const closeGoogleTabs = async () => { for (const p of await browser.pages()) if (isGoogleSignIn(p.url())) await p.close(); };
/** Does a real click at the element's center land on it (not on a panel drawn over it)? */
const topmost = (page, selector) => page.$eval(selector, (b) => {
  b.scrollIntoView({ block: "center" });
  const r = b.getBoundingClientRect();
  const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
  return !!hit && (hit === b || b.contains(hit));
});

/** The card's boxes do not touch, stacked fields share a width (ADR-0633). */
const spacing = async (page, what) => {
  const issues = await page.evaluate(auditBoxes, `[data-hub-item="${ID}"]`, MIN_GAP);
  check(issues.length === 0, `spacing on the card ${what}${issues.length ? `: ${issues.slice(0, 3).join("; ")}` : ""}`);
};

async function run(page, layout) {
  console.log(`-- ${layout.name}`);
  await closeGoogleTabs();
  await page.bringToFront(); // a sign-in tab left in front would leave this page backgrounded and throttled
  const session = await page.createCDPSession();
  const { windowId } = await session.send("Browser.getWindowForTarget");
  await session.send("Browser.setWindowBounds", { windowId, bounds: { width: layout.width, height: 950 } });
  await page.evaluate((t) => { document.documentElement.dataset.theme = t; }, layout.theme);
  await pause(600);
  await page.keyboard.press("Escape");
  await page.keyboard.press("Escape");
  await page.click("button.model-badge");
  await pause(1200);
  await page.evaluate(() => [...document.querySelectorAll(".popover.show button")].find((b) => /Add or manage providers/.test(b.textContent))?.click());
  await page.waitForSelector(`[data-hub-tile="${ID}"]`, { timeout: 10_000 });
  await pause(2000); // the hub repaints once the live auth status arrives
  const badge = await page.$eval(`[data-hub-tile="${ID}"] .provhub-badge`, (b) => b.textContent.trim().toLowerCase());
  check(badge === "sign in", `the AI Ultra tile reads "sign in" (got "${badge}")`);
  await page.click(`[data-hub-tile="${ID}"]`);
  await page.waitForSelector(`button[data-oauth="${ID}"]`, { timeout: 10_000 });
  const label = await page.$eval(`button[data-oauth="${ID}"]`, (b) => b.textContent.trim());
  check(label === "Sign in with Google (AI Ultra)", `the card's button reads "Sign in with Google (AI Ultra)" (got "${label}")`);
  check(await topmost(page, `button[data-oauth="${ID}"]`), "the sign-in button is the topmost element at its center");
  check(!(await page.$(`[data-hub-item="${ID}"] input.prov-key:not(.oauth-risk-code)`)), "the card has no API key box");
  await page.click(`button[data-oauth="${ID}"]`);
  await page.waitForSelector(".oauth-risk-accept", { timeout: 15_000 });
  const gate = await page.evaluate(() => {
    const box = document.querySelector(".oauth-risk-box");
    return {
      all: box.textContent ?? "",
      text: box.querySelector(".oauth-risk-text")?.textContent ?? "",
      accepted: box.querySelector(".oauth-risk-accept").checked,
      goDisabled: box.querySelector(".oauth-risk-go").disabled,
      go: box.querySelector(".oauth-risk-go").textContent.trim(),
    };
  });
  check(/Personal accounts only/.test(gate.text) && /@gmail\.com/.test(gate.text), "the card says the plan is for personal accounts");
  check(/Unpaid Services Terms/.test(gate.text) && /confidential code/.test(gate.text), "the card shows the Unpaid Services Terms and the confidential-code warning");
  check(/Google's terms, as omp states them:/.test(gate.text), "omp's own terms line is shown beside LUCID's text");
  check(/2027-01-09/.test(gate.text), "the card names the pilot's end");
  check(/personal account, not for confidential code/.test(gate.all), "the accept box reads as the Ultra acceptance");
  check(!/Antigravity/.test(gate.all), "nothing in the Ultra card reads as the Antigravity CLI");
  check(!gate.accepted && gate.goDisabled, "the accept box starts unticked and Continue is disabled");
  check(await topmost(page, ".oauth-risk-accept"), "the accept box is the topmost element at its center");
  await spacing(page, "with the acceptance box");
  await page.click(".oauth-risk-go"); // a forced click on the disabled button must not start anything
  await pause(800);
  check(!(await page.$(".oauth-risk-code")), "clicking Continue before accepting starts nothing");
  await page.click(".oauth-risk-accept");
  check(await page.$eval(".oauth-risk-go", (b) => !b.disabled), "ticking the box enables Continue");
  await page.click(".oauth-risk-go");
  await page.waitForSelector(".oauth-risk-code", { timeout: 60_000 });
  check(true, "after acceptance omp's login started and the card shows the paste box");
  const pasteText = await page.$eval(".oauth-risk-box", (b) => b.textContent ?? "");
  check(/personal Google account that has AI Ultra/.test(pasteText) && !/Antigravity/.test(pasteText), "the paste step is in the Ultra card's own words");
  check(await topmost(page, ".oauth-risk-code"), "the paste box is the topmost element at its center");
  await spacing(page, "with the paste box");
  // The tab was opened at Google's page; a sandbox that blocks accounts.google.com shows a network error page
  // there, so the check reads the URL the tab was asked for, not the page that loaded.
  await pause(1500);
  const asked = await Promise.all((await browser.pages()).map(async (p) => {
    if (isGoogleSignIn(p.url())) return true;
    try { return isGoogleSignIn(await p.evaluate(() => (performance.getEntriesByType("navigation")[0]?.name ?? location.href))); } catch { return false; }
  }));
  const redirect = (await browser.targets()).some((t) => isGoogleSignIn(t.url()));
  check(asked.some(Boolean) || redirect, "Google's sign-in page was opened");
  await closeGoogleTabs();
  for (const p of await browser.pages()) if (p !== page && /^chrome-error:/.test(p.url())) await p.close();
  await page.keyboard.press("Escape");
  await session.detach();
}

try {
  const page = (await browser.pages()).find((p) => p.url().startsWith(url));
  if (!page) throw new Error(`No existing QA page at ${url}`);
  for (const layout of [
    { name: "wide window, dark theme", width: 1500, theme: "lucid-dark" },
    { name: "narrow window, light theme", width: 900, theme: "lucid-light" },
  ]) {
    await run(page, layout);
    await page.reload({ waitUntil: "domcontentloaded" }); // a fresh card for the next layout (the broker is replaced on restart)
    await pause(3000);
  }
} finally {
  await closeGoogleTabs().catch(() => {});
  await browser.disconnect();
}
if (failures.length) { console.error(`P-ULTRA.1 FAILED: ${failures.length} check(s).`); process.exitCode = 1; }
else console.log("P-ULTRA.1 passed: the AI Ultra card signs in only after LUCID's acceptance, in its own words, and opens Google's page.");
