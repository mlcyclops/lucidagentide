// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_781.mjs
//
// Issue #781: Ask Lucid switched to Float with no saved position must open clear of the right rail (#inspector),
// the title bar and the composer (#send, #ctTimeline, #ctViz), fully inside the window, with its spacing intact
// (auditBoxes). Each size runs in a fresh incognito context so no float position is stored.
//
// Run: node desktop/scripts/demo_781.mjs http://localhost:8016/ [shotDir] [theme]
//   CHROME=/path/to/chrome overrides the browser. Exit 1 on any violation.

import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

export const SIZES = [[1440, 900], [960, 640], [940, 600], [900, 480]]; // 900x480: no room, A9 docks right

export async function verifyFloat781(page) {
  const pause = (ms) => new Promise((r) => setTimeout(r, ms));
  await page.waitForSelector("#tbAskLucid", { visible: true, timeout: 30000 });
  // First run: role picker, work email, CUI question cover the app; answer each with its own skip / standard
  // button like a user would, until no modal shows up for a while.
  for (let i = 0, idle = 0; i < 12 && idle < 3; i++) {
    await pause(700);
    const skip = await page.evaluateHandle(() => [...document.querySelectorAll(".modal button")].find((b) => b.offsetParent && /^(Skip|No - standard|I.ll do it later)/.test(b.textContent.trim())));
    if (!skip.asElement()) { idle++; continue; }
    idle = 0;
    await skip.asElement().click();
  }
  // First-run tips ("New: Ask Lucid", personalization) float over the title bar and the dock's tool row; close
  // each with its own "Got it" / "Later" / "Not now" button.
  const closeTips = async () => {
    for (let i = 0; i < 4; i++) {
      const b = await page.evaluateHandle(() => [...document.querySelectorAll("button")].find((x) => x.getClientRects().length && /^(Got it|Later|Not now)$/.test(x.textContent.trim())));
      if (!b.asElement()) return;
      await b.asElement().click();
      await pause(400);
    }
  };
  const isOpen = () => page.evaluate(() => { const d = document.querySelector(".al-dock"); return !!d && d.getBoundingClientRect().width > 0; });
  await closeTips();
  for (let i = 0; i < 3 && !(await isOpen()); i++) { await page.click("#tbAskLucid"); await pause(1500); }
  await page.waitForFunction(() => { const d = document.querySelector(".al-dock"); return d && d.getBoundingClientRect().width > 0; }, { timeout: 15000 });
  await pause(800);
  await closeTips();
  await page.click('.al-dock .ald-tool[aria-label="Float"]');
  await page.waitForSelector('.al-dock .ald-tool[aria-label="Float"][aria-pressed="true"]', { timeout: 3000 });
  await page.mouse.move(1, 1); // the float may open under the pointer; a hovered tool is not its resting layout
  await pause(600);
  const probe = await page.evaluate(() => {
    const box = (e) => { if (!e || !e.getClientRects().length) return null; const r = e.getBoundingClientRect(); return r.width > 0 && r.height > 0 ? { l: r.left, t: r.top, r: r.right, b: r.bottom } : null; };
    const hit = (a, b) => a && b && a.l < b.r - 0.5 && b.l < a.r - 0.5 && a.t < b.b - 0.5 && b.t < a.b - 0.5;
    const ald = document.querySelector(".al-dock");
    const f = box(ald);
    const out = [];
    for (const [name, sel] of [["rail", "#inspector"], ["titlebar", ".titlebar"]]) if (hit(f, box(document.querySelector(sel)))) out.push(`float overlaps ${name} ${JSON.stringify(box(document.querySelector(sel)))}`);
    // A9: the docked-right fallback is the ordinary right dock (A4 unchanged), so the composer checks bind the float.
    if (ald.dataset.mode === "floating") for (const id of ["send", "ctTimeline", "ctViz"]) {
      const e = document.getElementById(id), b = box(e);
      if (!b) continue; // not rendered at this size
      const top = document.elementFromPoint((b.l + b.r) / 2, (b.t + b.b) / 2);
      if (!e.contains(top)) out.push(`#${id} centre hits ${top ? `${top.tagName}.${[...top.classList].join(".")}` : "nothing"}${ald.contains(top) ? " (Ask Lucid)" : ""}`);
    }
    if (f.l < 0 || f.t < 0 || f.r > innerWidth + 0.5 || f.b > innerHeight + 0.5) out.push(`float off screen ${JSON.stringify(f)}`);
    const h = ald.querySelector(".ald-head, header, h2, .al-title");
    if (!h) out.push("header element not found");
    if (h && h.scrollWidth > h.clientWidth + 1 && getComputedStyle(h).textOverflow !== "ellipsis") out.push(`header clipped: ${h.textContent.trim().slice(0, 30)}`);
    // A7-A9 (rework): floating, the log shows at least one whole suggestion row and the float's body bottom cuts
    // none mid-line (rows below the log's own scroll edge are scrolled content); with no room it shows docked
    // right while the user's Float choice stays pressed.
    const mode = ald.dataset.mode;
    const log = box(ald.querySelector(".al-log"));
    const body = box(ald.querySelector(".ald-body")) ?? f;
    const sugs = [...ald.querySelectorAll(".al-sug")].map(box).filter(Boolean);
    if (!log || !sugs.length) out.push("welcome suggestions not found");
    else {
      const edge = Math.min(log.b, body.b);
      // Floating only: docked right the log spans the window and rows past its edge are ordinary scrolled content.
      const cut = mode === "floating" ? sugs.filter((s) => s.t < edge - 0.5 && s.b > edge + 0.5) : [];
      if (cut.length) out.push(`${cut.length} suggestion row(s) cut by the log's visible bottom ${edge}: first ${JSON.stringify(cut[0])}`);
      if (!sugs.some((s) => s.b <= log.b + 0.5 && s.b <= body.b + 0.5)) out.push(`no whole suggestion row visible (log bottom ${log.b}, first row ${JSON.stringify(sugs[0])})`);
    }
    if (mode !== "floating" && mode !== "right") out.push(`unexpected mode ${mode}`);
    if (!document.querySelector('.al-dock .ald-tool[aria-label="Float"][aria-pressed="true"]')) out.push("Float choice not kept");
    return { rect: f, rail: box(document.querySelector("#inspector")), mode, out };
  });
  const audit = await page.evaluate(auditBoxes, ".al-dock", MIN_GAP);
  return { ...probe, out: [...probe.out, ...audit.map((a) => `auditBoxes: ${a}`)] };
}

if (process.argv[1]?.endsWith("demo_781.mjs")) {
  const [url, shotDir, theme] = process.argv.slice(2);
  if (!url) throw new Error("usage: node demo_781.mjs <baseUrl> [shotDir] [theme]");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.launch({ executablePath: process.env.CHROME ?? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", headless: true, args: ["--no-first-run"] });
  let failed = 0;
  try {
    for (const [w, h] of SIZES) {
      const ctx = await browser.createBrowserContext();
      const page = await ctx.newPage();
      await page.setViewport({ width: w, height: h });
      await page.goto(url, { waitUntil: "load" });
      const res = await verifyFloat781(page).catch(async (e) => { await page.screenshot({ path: `${shotDir ?? "/tmp"}/error-${w}x${h}.png` }); throw e; });
      // The engine re-stamps its saved theme on boot, so the requested palette goes on after it; themes are colour only.
      if (theme) { await page.evaluate((t) => { document.documentElement.dataset.theme = t; }, theme); await new Promise((r) => setTimeout(r, 400)); }
      if (shotDir) await page.screenshot({ path: `${shotDir}/${theme ?? "default"}-${w}x${h}.png` });
      console.log(`${w}x${h} mode=${res.mode} float=${JSON.stringify(res.rect)} rail=${JSON.stringify(res.rail)} ${res.out.length ? "FAIL" : "ok"}`);
      for (const o of res.out) console.log(`  - ${o}`);
      failed += res.out.length;
      await ctx.close();
    }
  } finally { await browser.close(); }
  if (failed) { console.log(`#781 FAILED: ${failed} violation(s)`); process.exit(1); }
  console.log("#781 passed: a fresh Float Ask Lucid opens clear of the rail, title bar and composer at every size.");
}
