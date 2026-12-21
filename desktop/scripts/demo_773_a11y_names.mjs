// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_773_a11y_names.mjs
//
// #773: icon-only controls (title bar, rail, composer) carried only a data-tip, so a screen reader announced
// "button". This real-browser check proves, against a running engine:
//   A1 every listed icon control's aria-label equals the title of its data-tip (the body when there is no title);
//   A2 #send flipping its data-tip to Stop (as app.ts does while a turn runs) renames it to "Stop" and back;
//   A3 controls with visible text, their own aria-label or a title keep the name they had;
//   A4 an icon button inserted after boot gets a name;
//   plus: document.elementFromPoint at each visible control's center hits that control, and `auditBoxes`
//   (demo_p_spacing_1.mjs) finds nothing on the rail, the title bar and the composer.
//
// Run against an isolated QA engine, never a user's working session:
//   LUCID_DEMO_URL=http://127.0.0.1:8000/ node desktop/scripts/demo_773_a11y_names.mjs
// Set LUCID_DEMO_CDP_URL to reuse a running browser; otherwise a headless Chromium is launched
// (LUCID_DEMO_CHROME overrides its path).
import { auditBoxes } from "./demo_p_spacing_1.mjs";

export const CONTROLS = ["#winMin", "#winMax", "#winClose", "#railMarket", "#railReports", "#railShare", "#railAbout",
  "#railCmd", '.rail-btn[data-rail="settings"]', "#newSession", "#sideCollapse", "#send", "#ctMic", "#ctVoice",
  "#ctFleet", "#ctTimeline", "#railExpand"];

// The surfaces audited for spacing; the first matching selector of each list is used.
const SURFACES = { rail: [".rail"], titlebar: [".titlebar", ".tb", "header"], composer: [".composer", ".ct", "#composer"] };

export async function verifyA11yNames(page) {
  const fails = [];
  const pause = (ms) => new Promise((r) => setTimeout(r, ms));

  // A1 + hit test. The expected name is computed from data-tip exactly as the tooltip renders its title.
  const a1 = await page.evaluate((sels) => sels.map((sel) => {
    const n = document.querySelector(sel);
    if (!n) return { sel, missing: true };
    const raw = n.getAttribute("data-tip") ?? "";
    let cut = -1;
    for (let i = 0; i < raw.length; i++) if (raw[i] === "|" && (i === 0 || raw[i - 1] !== "\\")) { cut = i; break; }
    const un = (s) => s.replaceAll("\\|", "|").trim();
    const want = cut < 0 ? un(raw) : (un(raw.slice(0, cut)) || un(raw.slice(cut + 1)));
    const r = n.getBoundingClientRect();
    const shown = r.width > 0 && r.height > 0 && getComputedStyle(n).visibility !== "hidden";
    const hit = shown ? document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2) : null;
    return { sel, want, got: n.getAttribute("aria-label"), shown, hits: shown ? !!hit && (hit === n || n.contains(hit)) : null,
      under: hit && !(hit === n || n.contains(hit)) ? `${hit.tagName}.${hit.className}` : "" };
  }), CONTROLS);
  for (const c of a1) {
    if (c.missing) { fails.push(`A1 ${c.sel}: not in the DOM`); continue; }
    if (c.got !== c.want) fails.push(`A1 ${c.sel}: aria-label ${JSON.stringify(c.got)}, want ${JSON.stringify(c.want)}`);
    if (c.shown && !c.hits) fails.push(`HIT ${c.sel}: center covered by ${c.under}`);
  }

  // A2: the same attribute write app.ts makes when a turn starts and ends.
  const a2 = [];
  const prev = await page.$eval("#send", (b) => b.getAttribute("data-tip"));
  await page.$eval("#send", (b) => b.setAttribute("data-tip", "Stop|Interrupt the reply + tool calls"));
  await pause(100);
  a2.push(await page.$eval("#send", (b) => b.getAttribute("aria-label")));
  await page.$eval("#send", (b, v) => b.setAttribute("data-tip", v), prev);
  await pause(100);
  a2.push(await page.$eval("#send", (b) => b.getAttribute("aria-label")));
  if (a2[0] !== "Stop") fails.push(`A2 #send busy: aria-label ${JSON.stringify(a2[0])}, want "Stop"`);
  if (a2[1] !== "Send") fails.push(`A2 #send idle again: aria-label ${JSON.stringify(a2[1])}, want "Send"`);

  // A1b: rail buttons holding a count badge (Security, Remote) are named by their tip with the badge hidden and
  // shown. The badge is flipped the way app.ts does it (hidden + count text); the button keeps no visible label.
  for (const sel of ['.rail-btn[data-rail="security"]', '.rail-btn[data-rail="remote"]']) {
    for (const shown of [false, true]) {
      await page.$eval(sel, (b, s) => { const bd = b.querySelector(".badge"); bd.hidden = !s; bd.textContent = s ? "3" : "0"; }, shown);
      await pause(100);
      const got = await page.$eval(sel, (b) => [b.getAttribute("aria-label"), b.getAttribute("data-tip").split("|")[0]]);
      if (got[0] !== got[1]) fails.push(`A1 ${sel} badge ${shown ? "shown" : "hidden"}: aria-label ${JSON.stringify(got[0])}, want ${JSON.stringify(got[1])}`);
    }
    await page.$eval(sel, (b) => { const bd = b.querySelector(".badge"); bd.hidden = true; bd.textContent = "0"; });
  }

  // A3 + A4: buttons inserted after boot into a scratch host, removed afterwards.
  await page.evaluate(() => {
    const host = document.createElement("div");
    host.id = "demo773";
    host.innerHTML = `<button id="d773text" data-tip="Tip text|x">Go</button>`
      + `<button id="d773aria" aria-label="Mine" data-tip="Other|x"><svg width="8" height="8"></svg></button>`
      + `<button id="d773title" title="Titled" data-tip="Other|x"><svg width="8" height="8"></svg></button>`
      + `<span id="d773lbl">Labelled</span><button id="d773by" aria-labelledby="d773lbl" data-tip="Other|x"><svg width="8" height="8"></svg></button>`
      + `<span id="d773span" data-tip="Decor|x"><svg width="8" height="8"></svg></span>`
      + `<button id="d773icon" data-tip="Inserted \\| piped|Body"><svg width="8" height="8"></svg></button>`;
    document.body.appendChild(host);
  });
  await pause(150);
  const probe = await page.evaluate(() => {
    const a = (id) => document.getElementById(id)?.getAttribute("aria-label");
    const textNamed = [...document.querySelectorAll("[data-tip][aria-label]")]
      .filter((n) => n.hasAttribute("data-tip-named") && [...n.querySelectorAll("*"), n].some((e) => [...e.childNodes].some((t) => t.nodeType === 3 && t.textContent.trim() !== "" && !t.parentElement.closest('[hidden], [aria-hidden="true"], .badge'))))
      .map((n) => n.id || n.className);
    return { text: a("d773text"), aria: a("d773aria"), title: a("d773title"), by: a("d773by"), icon: a("d773icon"), span: a("d773span"), textNamed };
  });
  await page.evaluate(() => document.getElementById("demo773")?.remove());
  if (probe.text !== null) fails.push(`A3 visible-text button got aria-label ${JSON.stringify(probe.text)}`);
  if (probe.span !== null) fails.push(`A3 non-interactive span[data-tip] got aria-label ${JSON.stringify(probe.span)}`);
  if (probe.aria !== "Mine") fails.push(`A3 own aria-label overwritten: ${JSON.stringify(probe.aria)}`);
  if (probe.title !== null) fails.push(`A3 titled button got aria-label ${JSON.stringify(probe.title)}`);
  if (probe.by !== null) fails.push(`A3 aria-labelledby button got aria-label ${JSON.stringify(probe.by)}`);
  if (probe.textNamed.length) fails.push(`A3 visible-text controls labelled by us: ${probe.textNamed.slice(0, 5).join(", ")}`);
  if (probe.icon !== "Inserted | piped") fails.push(`A4 inserted icon button aria-label ${JSON.stringify(probe.icon)}, want "Inserted | piped"`);

  // Spacing on the three surfaces.
  const audit = {};
  for (const [name, sels] of Object.entries(SURFACES)) {
    const sel = await page.evaluate((ss) => ss.find((s) => document.querySelector(s)) ?? null, sels);
    if (!sel) { fails.push(`AUDIT ${name}: no element for ${sels.join(", ")}`); continue; }
    const found = await page.evaluate(auditBoxes, sel, 4);
    audit[name] = { sel, problems: found.length };
    for (const f of found) fails.push(`AUDIT ${name} (${sel}): ${f}`);
  }
  return { controls: a1.length, a2, probe, audit, fails };
}

if (process.argv[1]?.endsWith("demo_773_a11y_names.mjs")) {
  const url = process.env.LUCID_DEMO_URL;
  if (!url) throw new Error("Set LUCID_DEMO_URL to an isolated QA engine.");
  const { default: puppeteer } = await import("puppeteer-core");
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const browser = endpoint
    ? await puppeteer.connect({ browserWSEndpoint: endpoint, defaultViewport: null })
    : await puppeteer.launch({ headless: true, executablePath: process.env.LUCID_DEMO_CHROME ?? "/Applications/Chromium.app/Contents/MacOS/Chromium" });
  let code = 0;
  try {
    const page = endpoint ? (await browser.pages()).find((p) => p.url() === url) : await browser.newPage();
    if (!page) throw new Error(`No existing QA page at ${url}`);
    if (!endpoint) {
      await page.setViewport({ width: Number(process.env.W ?? 1440), height: Number(process.env.H ?? 900) });
      await page.goto(url, { waitUntil: "networkidle2" });
      await page.waitForSelector("#send", { timeout: 15000 });
      // A fresh HOME shows first-run gates (role, work email); skip each with a real click so the chrome is reachable.
      for (let i = 0; i < 30; i++) {
        const at = await page.evaluate(() => {
          const n = [...document.querySelectorAll('#roleGateSkip, #emailGateSkip, .gov-choice[data-prov="later"], .gov-choice[data-gov="no"], [data-coach-skip]'), ...[...document.querySelectorAll("button")].filter((b) => b.textContent.trim() === "Got it")].find((x) => x.getBoundingClientRect().width > 0);
          if (!n) return null;
          const r = n.getBoundingClientRect();
          return [r.left + r.width / 2, r.top + r.height / 2];
        });
        if (at) { await page.mouse.click(at[0], at[1]); await new Promise((r) => setTimeout(r, 600)); continue; }
        if (i > 6 && !(await page.$(".modal-ov, .coach-catch"))) break;
        await new Promise((r) => setTimeout(r, 500));
      }
      // Transient toasts (What's new, Ask Lucid intro) sit over the inspector rail for up to ~10 s; let them leave.
      await page.waitForFunction(() => ![...document.querySelectorAll(".toast")].some((t) => t.getBoundingClientRect().width > 0), { timeout: 15000 }).catch(() => {});
      if (process.env.THEME) await page.evaluate((t) => { document.documentElement.dataset.theme = t; }, process.env.THEME);
      if (process.env.SHOT) {
        await new Promise((r) => setTimeout(r, 500));
        await page.screenshot({ path: `${process.env.SHOT}-full.png` });
        for (const s of ["rail", "titlebar", "composer"]) await (await page.$(`.${s}`))?.screenshot({ path: `${process.env.SHOT}-${s}.png` });
      }
    }
    const res = await verifyA11yNames(page);
    console.log(JSON.stringify(res, null, 2));
    if (res.fails.length) { code = 1; console.log(`#773 FAILED: ${res.fails.length} problem(s)`); }
    else console.log(`#773 passed: ${res.controls} icon controls named from their tooltips, Send/Stop follows, own names kept, late buttons named, no covered controls, spacing clean.`);
  } finally { endpoint ? await browser.disconnect() : await browser.close(); }
  process.exit(code);
}
