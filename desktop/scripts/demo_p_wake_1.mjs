// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_wake_1.mjs
//
// P-WAKE.1 (ADR-0483): real-browser check of the Jobs sheet's OS task state. Before the owner review the sheet never
// read `osTask`: a job whose OS task was registered still said "LUCID must stay open", and a job whose task was
// refused gave no reason. For each window size and theme this script opens the sheet by clicking the Jobs rail tile
// with real mouse input and proves, with document.elementFromPoint (what the user can see and click), that:
//   1. the armed job with a registered task shows "OS task registered", and the sheet's header no longer says
//      "LUCID must stay open" for it; the job whose task was refused shows its reason;
//   2. that line and the Disarm button are each the topmost element at their own center;
//   3. auditBoxes (demo_p_spacing_1.mjs) finds no touching boxes, mismatched stacked widths or uneven cards;
// and finally that a real click on Disarm removes the OS task line, and Arm brings back an OS task state.
//
// The caller owns the engine and the browser: an ISOLATED QA engine (start_qa_fleet.mjs, which already sets
// LUCID_JOB_OS_TASKS=0 for its engine, so nothing here can register a real launchd / systemd / Task Scheduler task)
// whose job store holds the two jobs `seedJobs` (below) puts there, never a user's working session.
//
// Run, in order (the seed needs the engine RUNNING: only the engine may sign an armed job, so the seed arms through
// its UI-token route; seed again after every engine start, and after every UI run, whose last step re-arms job_wakes):
//   1. bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811                  (leave it running)
//   2. node desktop/scripts/demo_p_wake_1.mjs --seed 7811
//   3. open http://127.0.0.1:7811/ in a Chrome started with --remote-debugging-port=<cdp>, then
//      LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_wake_1.mjs
//      (or LUCID_DEMO_CDP_URL=ws://... for a browser websocket endpoint)

import { readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

/** P-WAKE.1: put the demo's two jobs on the running QA engine on `port` (start_qa_fleet.mjs's <tmp>/lucid-qa-fleet-<port>).
 *  1. Writes them DISARMED into the engine's job store, <root>/home/.omp/lucid-scheduled-jobs.json (the QA engine's HOME;
 *     start_qa_fleet drops LUCID_SCHEDULED_JOBS_FILE), so their ids are the fixed ones the checks look for. Unsigned
 *     armed jobs would be disarmed by the engine, so they go in disarmed.
 *  2. Turns "Run armed jobs while LUCID is closed" on (POST /api/jobs/external-wake) and arms both through
 *     POST /api/jobs/update, the user's own path: the engine signs them, and plans their OS tasks. job_inapp fires every
 *     minute of the 03:00 hour (60 a day), which the planner refuses with its real "more than 48 times a day" reason.
 *     job_wakes plans fine, then LUCID_JOB_OS_TASKS=0 stops the registration ("OS tasks are off").
 *  3. A QA engine never registers a real task, so job_wakes's `osTask` is then set to registered BY HAND in the store
 *     (osTask is not part of the signed snapshot, and nothing rewrites it until the next engine start or switch flip).
 *     This is the one hand-made state; it is what the row shows for a task the OS accepted.
 *  Throws when the engine refuses the switch (for one, no sealed OS key store on this host): the refused reason would
 *  then be that, not the 48-times one, and the last check would fail. */
export async function seedJobs(port) {
  const n = Number(port);
  if (!Number.isInteger(n) || n < 1024 || n > 65535) throw new Error(`Bad port ${port}: give the QA engine's port, a number from 1024 to 65535.`);
  const root = join(tmpdir(), `lucid-qa-fleet-${n}`);
  const fleet = JSON.parse(readFileSync(join(root, "fleet.json"), "utf8"));
  // The engine URL comes from the port, the way start_qa_fleet.mjs builds it, never from fleet.json: the seed sends the
  // page token only to this loopback engine (CodeQL js/file-access-to-http). fleet.json supplies the workspace only.
  const url = `http://127.0.0.1:${n}/`;
  const html = await (await fetch(url)).text();
  const token = /<meta name="lucid-token" content="([^"]+)"/.exec(html)?.[1];
  if (!token) throw new Error(`No QA engine with a page token at ${url}. Start it first: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs ${n}`);
  const api = async (path, body) => (await fetch(new URL(path, url), { method: "POST", headers: { "content-type": "application/json", "x-lucid-token": token }, body: JSON.stringify(body) })).json();
  const store = join(root, "home", ".omp", "lucid-scheduled-jobs.json");
  const read = () => { try { const raw = JSON.parse(readFileSync(store, "utf8")); return Array.isArray(raw) ? raw : raw.jobs ?? []; } catch { return []; } };
  const write = (jobs) => writeFileSync(store, JSON.stringify({ wakeVersion: 1, jobs }, null, 2), { mode: 0o600 });
  const now = Date.now();
  const target = { name: "sample-platform", cwd: fleet.workspace };
  const job = (id, name, cron) => ({ id, name, prompt: "Summarize the commits since yesterday.", cron, target, armed: false, autoApprove: false, maxMinutes: 30, missed: "skip", once: false, createdAt: now, history: [] });
  const ids = new Set(["job_wakes", "job_inapp"]);
  write([job("job_wakes", "Nightly summary", "0 3 * * *"), job("job_inapp", "Every minute at 03:00", "* 3 * * *"), ...read().filter((j) => !ids.has(j.id))]);
  const wake = await api("/api/jobs/external-wake", { enabled: true });
  if (!wake.ok || !wake.data?.on) throw new Error(`The engine kept "Run armed jobs while LUCID is closed" off: ${wake.error ?? wake.data?.offReason ?? JSON.stringify(wake)}`);
  for (const id of ids) {
    const r = await api("/api/jobs/update", { id, patch: { armed: true } });
    if (!r.ok || !r.data?.armed) throw new Error(`Arming ${id} failed: ${r.error ?? JSON.stringify(r)}`);
  }
  const jobs = read();
  const inapp = jobs.find((j) => j.id === "job_inapp");
  if (!inapp?.osTask?.reason?.includes("more than 48 times a day")) throw new Error(`job_inapp's OS task state is not the 48-times refusal: ${JSON.stringify(inapp?.osTask)}`);
  write(jobs.map((j) => (j.id === "job_wakes" ? { ...j, osTask: { platform: process.platform, registered: true } } : j)));
  return { store, url };
}

/** Click through the first-run gates (role, email, government, provider, tour) and any toast, as a user would. */
async function passGates(page) {
  for (let i = 0; i < 6; i++) {
    const hit = await page.evaluate((sel) => {
      const b = [...document.querySelectorAll(sel)].find((x) => x.getBoundingClientRect().width > 0);
      b?.click();
      return !!b;
    }, "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], #toasts .toast .h button");
    if (!hit) return;
    await new Promise((r) => setTimeout(r, 250));
  }
}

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
  // The wording after "OS task registered:" is per OS (only Windows wakes the machine); jobs_view.test.ts pins it.
  assert(facts.on.includes("OS task registered:"), `registered job: no "OS task registered" line (got ${JSON.stringify(facts.on)})`);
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

const seedAt = process.argv.indexOf("--seed");
if (process.argv[1]?.endsWith("demo_p_wake_1.mjs") && seedAt >= 0) {
  const port = process.argv[seedAt + 1] ?? (process.env.LUCID_DEMO_URL ? new URL(process.env.LUCID_DEMO_URL).port : "7811");
  const { store, url } = await seedJobs(port);
  console.log(`Seeded ${store}: job_wakes armed with its OS task marked registered (by hand: a QA engine registers none), job_inapp armed with the engine's own "more than 48 times a day" refusal; "Run armed jobs while LUCID is closed" is on.\nNow run the UI check against ${url} (see the header). Seed again after any engine restart or UI run.`);
} else if (process.argv[1]?.endsWith("demo_p_wake_1.mjs")) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const browserURL = process.env.LUCID_DEMO_BROWSER_URL;
  const url = process.env.LUCID_DEMO_URL;
  if ((!endpoint && !browserURL) || !url) throw new Error("Set LUCID_DEMO_CDP_URL (or LUCID_DEMO_BROWSER_URL) and LUCID_DEMO_URL to an already-running isolated QA browser and engine.");
  // Lazy: the --seed mode above needs no browser package. puppeteer-core is an optional dev dependency.
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ ...(endpoint ? { browserWSEndpoint: endpoint } : { browserURL }), defaultViewport: null });
  try {
    const page = (await browser.pages()).find((p) => p.url().startsWith(url));
    if (!page) throw new Error(`No existing QA page at ${url}`);
    // Reload so the page reads the seeded store, then pass the first-run gates.
    await page.reload({ waitUntil: "domcontentloaded" });
    await page.waitForSelector("#input", { visible: true, timeout: 20000 });
    await passGates(page);
    const runs = [];
    for (const size of SIZES) for (const theme of THEMES) {
      await page.setViewport(size);
      await page.evaluate((t) => { document.documentElement.dataset.theme = t; }, theme);
      await new Promise((r) => setTimeout(r, 300));
      await passGates(page); // a toast that arrived meanwhile must not cover the tile
      await verifyJobsOsTask(page);
      runs.push(`${size.width}x${size.height} ${theme}`);
      console.log(`  ok ${size.width}x${size.height} ${theme}`);
    }
    await passGates(page);
    await verifyJobsOsTask(page, { toggle: true });
    console.log(`P-WAKE.1 UI passed: ${runs.length} size and theme combinations, OS task state shown, topmost, spacing clean; Disarm and Arm drive it.`);
  } finally { await browser.disconnect(); }
}
