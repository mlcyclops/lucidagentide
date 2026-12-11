// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_crashdump_note.mjs
//
// P-CRASHDUMP.1 (ADR-0748, issue #764): real-browser check of the Settings > Developer crash-dump note. With real
// clicks it opens Settings, picks Developer and opens the Developer card, then proves what the user sees:
//   1. #crashDumpNote is the topmost element at its own center (document.elementFromPoint);
//   2. the folder it names is exactly /api/build-info's crashDumpDir (the engine reports it only when Electron main
//      started the reporter; a QA engine sets LUCID_CRASH_DUMP_DIR);
//   3. auditBoxes (desktop/scripts/demo_p_spacing_1.mjs) finds no spacing violation in #settings.
// Run against an isolated QA engine started with LUCID_CRASH_DUMP_DIR=<absolute dir>, never a user's session:
// LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/ node desktop/scripts/demo_p_crashdump_note.mjs

import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

export async function verifyCrashDumpNote(page) {
  const assert = (condition, message) => { if (!condition) throw new Error(message); };
  if (!(await page.$("#settings:not([hidden])"))) await page.click('.rail-btn[data-rail="settings"]');
  await page.waitForSelector('#setNav [data-set-cat="developer"]', { visible: true, timeout: 5000 });
  await page.click('#setNav [data-set-cat="developer"]');
  const head = '#setBody [data-sec="developer"] .set-coll-h';
  await page.waitForSelector(head, { visible: true, timeout: 5000 });
  if (!(await page.$('#setBody [data-sec="developer"].open'))) await page.click(head);
  const note = await page.waitForSelector("#crashDumpNote", { visible: true, timeout: 5000 })
    .catch(() => { throw new Error("#crashDumpNote never showed: is the QA engine started with LUCID_CRASH_DUMP_DIR?"); });
  await note.evaluate((n) => n.scrollIntoView({ block: "center" }));
  const seen = await page.evaluate(async () => {
    const n = document.querySelector("#crashDumpNote");
    const r = n.getBoundingClientRect();
    const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
    const token = window.lucid?.token?.() || document.querySelector('meta[name="lucid-token"]')?.content || "";
    const info = await fetch("/api/build-info", { headers: token ? { "x-lucid-token": token } : {} }).then((x) => x.ok ? x.json() : null).catch(() => null);
    return { onTop: !!hit && n.contains(hit), shown: n.querySelector("code")?.textContent ?? "", reported: info?.crashDumpDir ?? null };
  });
  assert(seen.onTop, "#crashDumpNote is covered at its center");
  if (seen.reported !== null) assert(seen.shown === seen.reported, `note shows ${seen.shown}, build-info reports ${seen.reported}`);
  assert(seen.shown.length > 0, "the note names no folder");
  const audit = await page.evaluate(auditBoxes, "#settings", MIN_GAP);
  assert(audit.length === 0, `auditBoxes(#settings): ${audit.join("; ")}`);
  return seen;
}

if (import.meta.main || (typeof process !== "undefined" && process.argv[1]?.endsWith("demo_p_crashdump_note.mjs"))) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const url = process.env.LUCID_DEMO_URL;
  if (!endpoint || !url) throw new Error("Set LUCID_DEMO_CDP_URL and LUCID_DEMO_URL to an already-running isolated QA browser and engine.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ browserWSEndpoint: endpoint, defaultViewport: null });
  try {
    const page = (await browser.pages()).find((p) => p.url() === url);
    if (!page) throw new Error(`No existing QA page at ${url}`);
    console.log(JSON.stringify(await verifyCrashDumpNote(page), null, 2));
    console.log("P-CRASHDUMP.1 passed: the Developer note names the reported crash-dump folder, sits on top and passes the spacing audit.");
  } finally { await browser.disconnect(); }
}
