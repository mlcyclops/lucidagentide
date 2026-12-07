// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_794.mjs
//
// Issue #794: real-browser regression for the Scheduled jobs "New job" form (Palette > Scheduled jobs).
// Before the fix the Options checkbox text wrapped its last word under the box, the "Options" row label sat
// about 8px below its first option row, option rows were 4px apart and the header subtitle was ellipsized.
// For each theme and window size this opens the sheet from the command palette with real keyboard input and asserts:
//   1. wrapped checkbox text starts right of the box on every line (one text element, invariant 11);
//   2. the "Options" label is vertically aligned (within 2px) with the first option row;
//   3. every pair of option rows is at least 6px apart;
//   4. the subtitle .jobs-sub is not ellipsized and the close button stays top right;
//   5. each option control is topmost at its center and auditBoxes passes on .job-form.
// Weekly mode is also checked (day checkboxes must not overlap their neighbours).
//
// Run: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/ node desktop/scripts/demo_p_794.mjs
// against an isolated QA engine (fresh HOME), never a user's working session.

import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const THEMES = ["lucid-dark", "lucid-light", "contrast"];
const SIZES = [[1440, 900], [960, 640], [940, 600]];

export async function openJobs(page) {
  await page.waitForFunction(() => document.querySelector("#railCmd") || document.readyState === "complete", { timeout: 15000 });
  await new Promise((r) => setTimeout(r, 800));
  const mod = process.platform === "darwin" ? "Meta" : "Control";
  await page.keyboard.down(mod); await page.keyboard.press("k"); await page.keyboard.up(mod);
  await new Promise((r) => setTimeout(r, 300));
  await page.keyboard.type("Scheduled jobs");
  await new Promise((r) => setTimeout(r, 300));
  await page.keyboard.press("Enter");
  await page.waitForSelector("#jobsModal .job-form", { visible: true, timeout: 8000 });
  await new Promise((r) => setTimeout(r, 300));
}

/** Runs in the page: geometry facts for criteria 1-5. */
function measure() {
  const out = [];
  const form = document.querySelector("#jobsModal .job-form");
  const optsRow = [...form.querySelectorAll(".job-f")].find((f) => f.querySelector(".job-opts"));
  const optsLabel = optsRow.querySelector(":scope > span");
  const rows = [...optsRow.querySelectorAll(".job-opts > label")];
  // 1. checkbox text hangs right of the box on every line, in ONE element
  for (const row of rows) {
    const box = row.querySelector("input[type=checkbox]");
    if (!box) continue;
    const texts = [...row.childNodes].filter((n) => n.nodeType === 3 && n.textContent.trim());
    if (texts.length) out.push(`1: "${row.textContent.trim().slice(0, 20)}" has raw text beside its checkbox (not one element)`);
    const br = box.getBoundingClientRect();
    const range = document.createRange(); range.selectNodeContents(row);
    for (const r of range.getClientRects()) {
      if (r.width < 1 || (r.left === br.left && r.width === br.width)) continue;
      if (r.right <= br.right + 0.5 && r.left < br.left + 0.5 && r.top >= br.top - 1 && r.bottom <= br.bottom + 1) continue; // the box itself
      if (r.left < br.right - 0.5) out.push(`1: "${row.textContent.trim().slice(0, 20)}" text line at x=${Math.round(r.left)} starts under the box (box right ${Math.round(br.right)})`);
    }
  }
  // 2. Options label aligned with first option row (centers within 2px)
  // first line box of the first non-empty text node under `e` (element rects of a wrapping span would span every line)
  const firstTextLine = (e) => {
    const w = document.createTreeWalker(e, NodeFilter.SHOW_TEXT, { acceptNode: (n) => (n.textContent.trim() ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_SKIP) });
    const n = w.nextNode(); const r = document.createRange(); r.selectNodeContents(n);
    return [...r.getClientRects()].filter((x) => x.width > 1).reduce((a, b) => (b.top < a.top ? b : a));
  };
  const firstLine = firstTextLine(rows[0]);
  const lc = (() => { const x = firstTextLine(optsLabel); return x.top + x.height / 2; })();
  const fc = firstLine.top + firstLine.height / 2;
  if (Math.abs(lc - fc) > 2) out.push(`2: "Options" label center ${lc.toFixed(1)} vs first option line ${fc.toFixed(1)} (${(lc - fc).toFixed(1)}px off)`);
  // 3. gaps between option rows
  for (let i = 1; i < rows.length; i++) {
    const g = rows[i].getBoundingClientRect().top - rows[i - 1].getBoundingClientRect().bottom;
    if (g < 6 - 0.5) out.push(`3: option rows ${i - 1}/${i} are ${g.toFixed(1)}px apart (min 6)`);
  }
  // 4. subtitle readable, close button top right
  const sub = document.querySelector("#jobsModal .jobs-sub");
  if (sub.scrollWidth > sub.clientWidth + 1) out.push(`4: .jobs-sub is clipped (scrollWidth ${sub.scrollWidth} > clientWidth ${sub.clientWidth})`);
  if (getComputedStyle(sub).textOverflow === "ellipsis" && getComputedStyle(sub).whiteSpace === "nowrap") out.push("4: .jobs-sub is nowrap + ellipsis");
  const card = document.querySelector("#jobsModal .jobs-card").getBoundingClientRect();
  const close = document.querySelector("#jobsModal [data-jobs-close]").getBoundingClientRect();
  const title = document.querySelector("#jobsModal .jobs-title").getBoundingClientRect();
  if (card.right - close.right > 40 || close.top - card.top > 40) out.push(`4: close button not top right (${Math.round(card.right - close.right)}px from right, ${Math.round(close.top - card.top)}px from top)`);
  if (close.top > title.bottom) out.push("4: close button dropped below the title");
  // 5. each option control is topmost at its center
  for (const c of optsRow.querySelectorAll("input, select")) {
    c.scrollIntoView({ block: "center" }); // the sheet scrolls at short windows; a user scrolls to the control first
    const b = c.getBoundingClientRect();
    const hit = document.elementFromPoint(b.left + b.width / 2, b.top + b.height / 2);
    if (hit !== c) out.push(`5: ${c.name} covered by ${hit ? `${hit.tagName}.${hit.className}` : "nothing"}`);
  }
  // 5. Cap / If missed controls on the same line as their words
  for (const row of rows.filter((r) => r.querySelector(".prov-key"))) {
    const ctl = row.querySelector(".prov-key").getBoundingClientRect();
    const range = document.createRange(); range.selectNodeContents(row);
    const lines = new Set([...range.getClientRects()].filter((x) => x.width > 1).map((x) => Math.round(x.top + x.height / 2)));
    const cy = ctl.top + ctl.height / 2;
    for (const y of lines) if (Math.abs(y - cy) > 4) out.push(`5: "${row.textContent.trim().slice(0, 12)}" word off the control line (${y} vs ${Math.round(cy)})`);
    // inline means sized to its value, not stretched across the row ("60 ......... min")
    if (ctl.width > 280) out.push(`5: "${row.textContent.trim().slice(0, 12)}" control stretched to ${Math.round(ctl.width)}px`);
  }
  return out;
}

function measureDays() {
  const out = [];
  const labels = [...document.querySelectorAll("#jobsModal .job-days label")];
  if (!labels.length) return ["weekly: no day checkboxes visible"];
  for (let i = 1; i < labels.length; i++) {
    const a = labels[i - 1].getBoundingClientRect(), b = labels[i].getBoundingClientRect();
    if (Math.abs(a.top - b.top) < 2 && b.left < a.right) out.push(`weekly: day ${i - 1} overlaps day ${i}`);
  }
  for (const box of document.querySelectorAll("#jobsModal .job-days input")) {
    const b = box.getBoundingClientRect();
    if (document.elementFromPoint(b.left + b.width / 2, b.top + b.height / 2) !== box) out.push(`weekly: day ${box.value} covered`);
  }
  return out;
}

export async function verify794(page, url) {
  const failures = [];
  for (const theme of THEMES) {
    for (const [w, h] of SIZES) {
      await page.setViewport({ width: w, height: h });
      await page.goto(url, { waitUntil: "domcontentloaded" });
      await page.evaluate((t) => fetch("/api/settings", { method: "POST", headers: { "content-type": "application/json", "x-lucid-token": document.querySelector("meta[name=lucid-token]")?.content ?? "" }, body: JSON.stringify({ theme: t }) }), theme);
      await page.reload({ waitUntil: "domcontentloaded" });
      await openJobs(page);
      const tag = `${theme} ${w}x${h}`;
      const facts = await page.evaluate(measure);
      const audit = await page.evaluate(auditBoxes, "#jobsModal .job-form", MIN_GAP);
      for (const f of [...facts, ...audit.map((a) => `5 audit: ${a}`)]) failures.push(`${tag}: ${f}`);
      await page.select("#jobsModal select[name=kind]", "weekly");
      await new Promise((r) => setTimeout(r, 200));
      const weekly = [...(await page.evaluate(measureDays)), ...(await page.evaluate(measure))];
      for (const f of weekly) failures.push(`${tag} weekly: ${f}`);
      console.log(`${tag}: ${facts.length + audit.length + weekly.length ? "FAIL" : "ok"}`);
    }
  }
  return failures;
}

if (import.meta.main || (typeof process !== "undefined" && process.argv[1]?.endsWith("demo_p_794.mjs"))) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const url = process.env.LUCID_DEMO_URL;
  if (!endpoint || !url) throw new Error("Set LUCID_DEMO_CDP_URL and LUCID_DEMO_URL to an already-running isolated QA browser and engine.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ browserWSEndpoint: endpoint, defaultViewport: null });
  const page = await browser.newPage();
  try {
    const failures = await verify794(page, url);
    if (failures.length) { console.error(`FAIL #794 (${failures.length}):\n  ${failures.join("\n  ")}`); process.exitCode = 1; }
    else console.log("PASS #794: options hang, align and breathe; subtitle readable; controls reachable; auditBoxes clean.");
  } finally { await page.close(); await browser.disconnect(); }
}
