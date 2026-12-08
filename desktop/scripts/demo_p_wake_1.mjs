// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_wake_1.mjs
//
// P-WAKE.1 (ADR-0483): real-browser check of the Jobs sheet's OS task state. Before the owner review the sheet never
// read `osTask`: a job whose OS task was registered still said "LUCID must stay open", and a job whose task was
// refused gave no reason. For each window size and theme this script opens the sheet by clicking the Jobs rail tile
// with real mouse input and proves, with document.elementFromPoint (what the user can see and click), that:
//   1. the armed job with a registered task shows "wakes this machine", and the sheet's header no longer says
//      "LUCID must stay open" for it; the job whose task was refused shows its reason;
//   2. that line and the Disarm button are each the topmost element at their own center;
//   3. auditBoxes (demo_p_spacing_1.mjs) finds no touching boxes, mismatched stacked widths or uneven cards;
// and finally that a real click on Disarm removes the OS task line, and Arm brings back an OS task state.
//
// The caller owns the engine and the browser: an ISOLATED QA engine (start_qa_fleet.mjs, LUCID_JOB_OS_TASKS=0)
// whose job store holds the two seeded jobs (`seedJobs` below), never a user's working session.
//
// Run: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:8531/ node desktop/scripts/demo_p_wake_1.mjs

import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

export const SIZES = [{ width: 940, height: 600 }, { width: 1600, height: 1000 }];
export const THEMES = ["lucid-dark", "lucid-light", "contrast"];

export async function verifyJobsOsTask(page, { toggle = false } = {}) {
  const assert = (condition, message) => { if (!condition) throw new Error(message); };
  const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const topmost = (sel) => page.evaluate((s) => {
    const n = document.querySelector(s);
    if (!n) return `missing ${s}`;
    n.scrollIntoView({ block: "center" });
    const b = n.getBoundingClientRect();
    const hit = document.elementFromPoint(b.left + b.width / 2, b.top + b.height / 2);
    return n.contains(hit) ? null : `${s} is under ${hit ? `${hit.tagName}.${hit.className}` : "nothing"}`;
  }, sel);

  // A fresh QA profile may still show the first-run tour; skip it the way a user does.
  const skip = (await page.$$(".coach-card button")).at(-1);
  if (skip && (await skip.evaluate((b) => b.textContent.trim())) === "Skip tour") { await skip.click(); await pause(400); }
  // A wide window shows the Jobs rail tile; a narrow one hides the metrics rail, and the user opens the sheet from the
  // command palette instead. Both are real input.
  const tile = await page.$('[data-tile="jobs"]');
  const tileShown = tile && await tile.evaluate((t) => getComputedStyle(t).visibility !== "hidden" && t.getBoundingClientRect().width > 0);
  if (tileShown) {
    const box = await tile.boundingBox();
    assert(await page.evaluate((x, y) => !!document.elementFromPoint(x, y)?.closest('[data-tile="jobs"]'), box.x + box.width / 2, box.y + box.height / 2), "the Jobs rail tile is covered");
    await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
  } else {
    const cmd = await (await page.$("#railCmd")).boundingBox();
    assert(await page.evaluate((x, y) => !!document.elementFromPoint(x, y)?.closest("#railCmd"), cmd.x + cmd.width / 2, cmd.y + cmd.height / 2), "the command palette button is covered");
    await page.mouse.click(cmd.x + cmd.width / 2, cmd.y + cmd.height / 2);
    await page.waitForSelector(".palette.show input", { visible: true, timeout: 3000 });
    await page.click(".palette.show input"); // focus lands a frame after the palette shows
    await page.keyboard.type("Scheduled jobs");
    await pause(500);
    await page.keyboard.press("Enter");
  }
  await page.waitForSelector("#jobsModal .job-row", { visible: true, timeout: 5000 }).catch(async (e) => {
    await page.screenshot({ path: "demo_p_wake_1.fail.png" }).catch(() => {});
    throw new Error(`the Jobs sheet did not open (screenshot demo_p_wake_1.fail.png): ${e.message}`);
  });
  await pause(300);

  const facts = await page.evaluate(() => ({
    sub: document.querySelector("#jobsModal .jobs-sub")?.textContent ?? "",
    on: document.querySelector('#jobsModal .job-row[data-job="job_wakes"] [data-job-os="on"]')?.textContent ?? "",
    off: document.querySelector('#jobsModal .job-row[data-job="job_inapp"] [data-job-os="off"]')?.textContent ?? "",
  }));
  assert(facts.on.includes("wakes this machine"), `registered job: no "wakes this machine" line (got ${JSON.stringify(facts.on)})`);
  assert(facts.off.includes("more than 48 times a day"), `refused job: its reason is not shown (got ${JSON.stringify(facts.off)})`);
  assert(!facts.sub.includes("LUCID must stay open;"), `the sheet header still says LUCID must stay open: ${facts.sub}`);
  for (const sel of ['#jobsModal .job-row[data-job="job_wakes"] [data-job-os]', '#jobsModal .job-row[data-job="job_wakes"] [data-job-arm]']) {
    const covered = await topmost(sel);
    assert(!covered, covered ?? "");
  }
  const problems = await page.evaluate(auditBoxes, "#jobsModal .jobs-card", MIN_GAP);
  assert(problems.length === 0, `spacing: ${problems.join("; ")}`);

  if (toggle) {
    // Real clicks: Disarm drops the OS task line; Arm brings back an OS task state (the QA engine never registers a
    // real task, LUCID_JOB_OS_TASKS=0, so it says why).
    const click = async (sel) => { const b = await (await page.$(sel)).boundingBox(); await page.mouse.click(b.x + b.width / 2, b.y + b.height / 2); };
    await click('#jobsModal .job-row[data-job="job_wakes"] [data-job-arm]');
    await page.waitForFunction(() => !document.querySelector('#jobsModal .job-row[data-job="job_wakes"] [data-job-os]'), { timeout: 5000 });
    await click('#jobsModal .job-row[data-job="job_wakes"] [data-job-arm]');
    await page.waitForFunction(() => document.querySelector('#jobsModal .job-row[data-job="job_wakes"] [data-job-os="off"]')?.textContent.includes("OS tasks are off"), { timeout: 5000 });
  }
  await page.keyboard.press("Escape");
  await page.waitForFunction(() => !document.querySelector("#jobsModal"), { timeout: 3000 });
  return facts;
}

if (process.argv[1]?.endsWith("demo_p_wake_1.mjs")) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const url = process.env.LUCID_DEMO_URL;
  if (!endpoint || !url) throw new Error("Set LUCID_DEMO_CDP_URL and LUCID_DEMO_URL to an already-running isolated QA browser and engine.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ browserWSEndpoint: endpoint, defaultViewport: null });
  try {
    const page = (await browser.pages()).find((p) => p.url().startsWith(url));
    if (!page) throw new Error(`No existing QA page at ${url}`);
    const runs = [];
    for (const size of SIZES) for (const theme of THEMES) {
      await page.setViewport(size);
      await page.evaluate((t) => { document.documentElement.dataset.theme = t; }, theme);
      await new Promise((r) => setTimeout(r, 300));
      await verifyJobsOsTask(page);
      runs.push(`${size.width}x${size.height} ${theme}`);
      console.log(`  ok ${size.width}x${size.height} ${theme}`);
    }
    await verifyJobsOsTask(page, { toggle: true });
    console.log(`P-WAKE.1 UI passed: ${runs.length} size and theme combinations, OS task state shown, topmost, spacing clean; Disarm and Arm drive it.`);
  } finally { await browser.disconnect(); }
}
