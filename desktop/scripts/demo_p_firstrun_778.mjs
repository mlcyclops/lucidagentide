// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_firstrun_778.mjs
//
// #778: real-browser regression for the first-run onboarding stack (role, email, CUI, provider, tour). On a CLEAN
// engine HOME it walks every modal with real keyboard input and proves:
//   1. the "Make LucidAgent yours" toast is never visible while a .modal-ov is open, and elementFromPoint at each
//      modal button center hits the modal, not the toast;
//   2. Esc on the role, email and provider modals advances (the "later"/skip choice); Esc on CUI does nothing;
//   3. one Esc that closes the provider modal does not also skip the tour that follows;
//   4. after provider "later" (by Esc), a reload never shows #provChoice again.
// Needs a fresh engine (empty HOME): first-run state is engine-backed.
//
// Run: LUCID_DEMO_URL=http://127.0.0.1:8010/ [LUCID_DEMO_CDP_URL=ws://...] [LUCID_DEMO_SHOTS=/tmp/dir] \
//      node desktop/scripts/demo_p_firstrun_778.mjs

const TOAST_TITLE = "Make LucidAgent yours";

export async function verifyFirstRun(page, shots) {
  const pause = (ms) => new Promise((r) => setTimeout(r, ms));
  const fails = [];
  const log = [];
  const openModal = () => page.evaluate(() => {
    const ov = [...document.querySelectorAll(".modal-ov")].find((n) => !n.hidden && n.getBoundingClientRect().width > 0 && getComputedStyle(n).display !== "none");
    return ov ? ov.id || ov.className : null;
  });
  const toastUp = () => page.evaluate((t) => [...document.querySelectorAll(".toast")].some((n) => n.textContent.includes(t) && n.getBoundingClientRect().width > 0 && getComputedStyle(n).visibility !== "hidden"), TOAST_TITLE);
  const covered = () => page.evaluate(() => {
    const ov = [...document.querySelectorAll(".modal-ov")].find((n) => n.getBoundingClientRect().width > 0);
    return [...ov.querySelectorAll("button")].filter((b) => b.getBoundingClientRect().height > 0).map((b) => {
      const r = b.getBoundingClientRect();
      const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
      return ov.contains(hit) ? null : `${b.textContent.trim().slice(0, 30)} under ${hit ? `${hit.tagName}.${hit.className}` : "nothing"}`;
    }).filter(Boolean);
  });
  const tourUp = () => page.evaluate(() => !!document.querySelector(".coach-card") && document.querySelector(".coach-card").getBoundingClientRect().width > 0);
  const waitFor = async (fn, ms) => { const end = Date.now() + ms; while (Date.now() < end) { const v = await fn(); if (v) return v; await pause(150); } return null; };

  const seen = new Set();
  let provEscOk = false;
  for (let step = 0; step < 8; step++) {
    const id = await waitFor(openModal, step === 0 ? 20000 : 6000);
    if (!id) break;
    if (seen.has(id)) { fails.push(`${id} reappeared after Esc/answer`); break; }
    seen.add(id);
    await pause(2200); // the nudge used to fire 1.5s after boot; give it time to show if it is going to
    const toast = await toastUp();
    const cov = await covered();
    if (toast) fails.push(`${id}: nudge toast visible over the modal`);
    if (cov.length) fails.push(`${id}: modal buttons covered: ${cov.join("; ")}`);
    if (shots) await page.screenshot({ path: `${shots}/${id}.png` });
    await page.keyboard.press("Escape");
    await pause(600);
    const still = (await openModal()) === id;
    log.push({ modal: id, toast, covered: cov.length, closedByEsc: !still });
    if (id === "govGate") {
      if (!still) fails.push("govGate: Esc closed the CUI modal (must do nothing)");
      else { await page.click('#govGate [data-gov="no"]'); await waitFor(async () => (await openModal()) !== id, 4000); }
    } else if (still) {
      fails.push(`${id}: Esc did not advance`);
      const later = { roleGate: "#roleGateSkip", emailGate: "#emailGateSkip", provChoice: '#provChoice [data-prov="later"]' }[id];
      const b = later && await page.$(later);
      if (!b) { fails.push(`${id}: no later/skip control to continue`); break; }
      await b.click();
      await waitFor(async () => (await openModal()) !== id, 4000);
    } else if (id === "provChoice") {
      provEscOk = true;
      const tour = await waitFor(tourUp, 4000);
      log.push({ tourAfterProviderEsc: !!tour });
      if (!tour) fails.push("provider Esc: the tour never showed (one Esc closed the modal AND skipped the tour)");
    }
  }
  if (!seen.has("provChoice")) fails.push("provChoice never appeared");
  // Nudge must appear once onboarding settles and the tour ends.
  for (let i = 0; i < 12 && (await tourUp()); i++) { await page.keyboard.press("Escape"); await pause(400); }
  const nudge = await waitFor(toastUp, 6000);
  log.push({ nudgeAfterOnboarding: !!nudge });
  if (shots) await page.screenshot({ path: `${shots}/nudge.png` });
  if (!nudge) fails.push("nudge toast never appeared after onboarding settled");
  // Reload: provider "later" must be remembered.
  await page.reload({ waitUntil: "domcontentloaded" });
  const back = await waitFor(async () => (await openModal()) === "provChoice", 8000);
  log.push({ provChoiceAfterReload: !!back, provEscOk });
  if (back) fails.push("provChoice shown again after reload (later not remembered)");
  return { log, fails };
}

if (process.argv[1]?.endsWith("demo_p_firstrun_778.mjs")) {
  const url = process.env.LUCID_DEMO_URL;
  if (!url) throw new Error("Set LUCID_DEMO_URL to a FRESH isolated engine (empty HOME).");
  const { default: puppeteer } = await import("puppeteer-core");
  const cdp = process.env.LUCID_DEMO_CDP_URL;
  const browser = cdp
    ? await puppeteer.connect({ browserWSEndpoint: cdp, defaultViewport: null })
    : await puppeteer.launch({ executablePath: process.env.CHROME ?? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", headless: true, args: ["--window-size=1440,900"] });
  try {
    const page = await browser.newPage();
    await page.setViewport({ width: Number(process.env.W ?? 1440), height: Number(process.env.H ?? 900) });
    await page.goto(url, { waitUntil: "domcontentloaded" });
    const { log, fails } = await verifyFirstRun(page, process.env.LUCID_DEMO_SHOTS);
    console.log(JSON.stringify(log, null, 2));
    if (fails.length) { console.error("FAIL #778:\n- " + fails.join("\n- ")); process.exitCode = 1; }
    else console.log("#778 passed: no nudge over onboarding modals, Esc advances role/email/provider, CUI holds, tour survives, provider later remembered.");
  } finally { cdp ? await browser.disconnect() : await browser.close(); }
}
