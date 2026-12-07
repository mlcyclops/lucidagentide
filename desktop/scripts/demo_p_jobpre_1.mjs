// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_jobpre_1.mjs
//
// P-JOBPRE.1 (ADR-0788): real-UI proof of the scheduled job precheck, driven with real mouse and keyboard input
// against an isolated QA engine:
//   1. the Jobs sheet (opened from the command palette: Ctrl+K, "Scheduled jobs") shows the Precheck field, its time limit and the Grace
//      field in the New job form; each is topmost at its center;
//   2. a job saved through that form with the precheck `echo no new commits&& exit 1`, a cron at the next minutes
//      and Arm now is held by the engine with the precheck, its time limit and the grace window;
//   3. its row shows "Precheck: ..." ; when the schedule comes due the engine runs the precheck, it exits 1, and
//      the run is recorded as skipped_precheck without waking the lane (the lane gets no prompt);
//   4. reopening the sheet and clicking History shows the "skipped (precheck)" row, topmost, with the output tail;
//   5. auditBoxes passes on the sheet with the form and the open history.
// Every job and lane it makes is removed at the end.
//
// Setup (never a user's session): bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7838, the QA page open in a
// Chrome or Edge with --remote-debugging-port=9348 and a fresh --user-data-dir, past the first-run gates.
// Run: LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9348 LUCID_DEMO_URL=http://127.0.0.1:7838/ node desktop/scripts/demo_p_jobpre_1.mjs

import { readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (c, m) => { if (!c) throw new Error(m); };
const PRECHECK = "echo no new commits&& exit 1";

export async function verifyJobPrecheck(page) {
  const port = new URL(page.url()).port;
  const fleet = JSON.parse(readFileSync(join(process.env.LUCID_DEMO_QA_ROOT ?? join(tmpdir(), `lucid-qa-fleet-${port}`), "fleet.json"), "utf8"));
  const token = await page.$eval('meta[name="lucid-token"]', (m) => m.content);
  const api = (path, body) => page.evaluate(async (p, b, t) => {
    const r = await fetch(p, { method: b ? "POST" : "GET", headers: { "content-type": "application/json", "x-lucid-token": t }, ...(b ? { body: JSON.stringify(b) } : {}) });
    const j = await r.json();
    return j?.data ?? j;
  }, path, body ?? null, token);
  const until = async (read, what, ms = 20_000, every = 250) => {
    for (const end = Date.now() + ms; ; await pause(every)) {
      const v = await read();
      if (v) return v;
      assert(Date.now() < end, what);
    }
  };
  const center = (sel) => page.evaluate((s) => {
    const n = document.querySelector(s);
    if (!n) return null;
    n.scrollIntoView({ block: "nearest" });
    const r = n.getBoundingClientRect();
    if (r.width === 0) return null;
    const at = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
    return { x: r.left + r.width / 2, y: r.top + r.height / 2, top: !!at && (at === n || n.contains(at)) };
  }, sel);
  const dismissToasts = () => page.evaluate(() => document.querySelectorAll("#toasts .toast .h button").forEach((b) => b.click()));
  const clickReal = async (sel, what) => {
    let c = await until(() => center(sel), `${what}: not on screen (${sel})`, 8000);
    if (!c.top) { await dismissToasts(); await pause(400); c = await center(sel); }
    assert(c?.top, `${what}: covered at its center (${sel})`);
    await page.mouse.click(c.x, c.y);
    await pause(200);
    return c;
  };
  const typeReal = async (sel, text, what) => {
    await clickReal(sel, what);
    await page.keyboard.down("Control"); await page.keyboard.press("KeyA"); await page.keyboard.up("Control");
    await page.keyboard.type(text);
  };
  // The way a default user reaches the sheet: the command palette (Ctrl+K, or the rail's #railCmd glyph), "Scheduled
  // jobs". The rail's jobs tile only exists for a role whose tile set includes it, so it is not relied on.
  const openSheet = async () => {
    await dismissToasts();
    await page.keyboard.down("Control"); await page.keyboard.press("KeyK"); await page.keyboard.up("Control");
    await until(() => page.$(".palette.show input[name=\"command-search\"]"), "Ctrl+K did not open the command palette", 5000);
    await pause(100);
    await page.keyboard.type("Scheduled jobs");
    const item = await until(() => page.evaluate(() => {
      const it = [...document.querySelectorAll(".palette.show .pal-item")].find((n) => n.querySelector(".t")?.textContent?.trim() === "Scheduled jobs");
      if (!it) return null;
      it.setAttribute("data-demo-jobs-item", "");
      return true;
    }), "the palette has no Scheduled jobs command", 5000);
    assert(item, "no Scheduled jobs command");
    await clickReal(".palette.show [data-demo-jobs-item]", "Scheduled jobs command");
    await until(() => page.$("#jobsModal .jobs-card"), "the Jobs sheet did not open", 8000);
  };

  const made = { jobs: [], lanes: [] };
  const results = {};
  try {
    // A lane to target (the precheck fails, so it is never prompted).
    const spawned = await api("/api/fleet/spawn", { cwd: fleet.workspace, name: "jobpre-lane" });
    const lane = spawned?.lane ?? spawned;
    assert(lane?.id, `could not spawn the QA lane: ${JSON.stringify(spawned)}`);
    made.lanes.push(lane.id);
    await until(async () => ((await api("/api/jobs/targets"))?.targets ?? []).some((t) => t.laneId === lane.id), "the new lane is not offered as a job target", 15_000);
    await openSheet();

    // 1-2. The editor's new fields, filled with real input.
    for (const [sel, what] of [['#jobsModal [name="precheck"]', "Precheck field"], ['#jobsModal [name="precheckTimeoutSec"]', "Precheck time limit"], ['#jobsModal [name="graceMinutes"]', "Grace field"]]) {
      const c = await until(() => center(sel), `${what} missing`, 5000);
      assert(c.top, `${what} is covered at its center`);
    }
    const now = new Date();
    const due = new Date(now.getTime() + (now.getSeconds() > 40 ? 3 : 2) * 60_000);
    const cron = `${due.getMinutes()} ${due.getHours()} * * *`;
    await typeReal('#jobsModal [name="name"]', "jobpre nightly", "Name");
    await page.select('#jobsModal [name="target"]', lane.id);
    await typeReal('#jobsModal [name="prompt"]', "Summarize the new commits", "Prompt");
    await page.select('#jobsModal [name="kind"]', "cron");
    await typeReal('#jobsModal [name="cron"]', cron, "Cron");
    await clickReal('#jobsModal [name="autoApprove"]', "Full auto-mode");
    await typeReal('#jobsModal [name="graceMinutes"]', "45", "Grace");
    await typeReal('#jobsModal [name="precheck"]', PRECHECK, "Precheck");
    await typeReal('#jobsModal [name="precheckTimeoutSec"]', "20", "Precheck time limit");
    await clickReal('#jobsModal [name="armed"]', "Arm now");
    const formAudit = await page.evaluate(auditBoxes, "#jobsModal .jobs-card", MIN_GAP);
    assert(formAudit.length === 0, `auditBoxes on the form: ${formAudit.join("; ")}`);
    await clickReal('#jobsModal .job-form [type="submit"]', "Save job");
    const job = await until(async () => ((await api("/api/jobs"))?.jobs ?? []).find((j) => j.name === "jobpre nightly"), "the engine never held the job", 8000);
    made.jobs.push(job.id);
    assert(job.precheck === PRECHECK && job.precheckTimeoutSec === 20 && job.graceMinutes === 45 && job.armed, `job fields wrong: ${JSON.stringify({ p: job.precheck, t: job.precheckTimeoutSec, g: job.graceMinutes, a: job.armed })}`);
    results.saved = { cron, precheck: job.precheck, precheckTimeoutSec: job.precheckTimeoutSec, graceMinutes: job.graceMinutes };

    // 3. The row names the precheck; the scheduled fire is skipped by it.
    const rowPre = `#jobsModal .job-row[data-job="${job.id}"] [data-job-precheck]`;
    const rc = await until(() => center(rowPre), "the row does not show the precheck", 8000);
    assert(rc.top, "the row's precheck line is covered");
    const ran = await until(async () => { const j = ((await api("/api/jobs"))?.jobs ?? []).find((x) => x.id === job.id); return j?.history?.length ? j : null; }, "the job never recorded its scheduled run", 240_000, 2000);
    assert(ran.history[0].outcome === "skipped_precheck", `expected skipped_precheck, got ${ran.history[0].outcome}`);
    assert(/exited 1/.test(ran.history[0].note) && /no new commits/.test(ran.history[0].note), `note lacks the exit and tail: ${ran.history[0].note}`);
    const laneNow = ((await api("/api/fleet/status"))?.lanes ?? []).find((l) => l.id === lane.id);
    assert(!laneNow?.turns, `the lane was prompted despite the failed precheck (${laneNow?.turns} turns)`);
    results.run = ran.history[0];

    // 4. History in the reopened sheet.
    await page.keyboard.press("Escape");
    await until(async () => !(await page.$("#jobsModal")), "the sheet did not close", 5000);
    await openSheet();
    await clickReal(`#jobsModal .job-row[data-job="${job.id}"] [data-job-hist]`, "History");
    const histRow = `#jobsModal .job-row[data-job="${job.id}"] .job-run[data-run-outcome="skipped_precheck"]`;
    const hc = await until(() => center(histRow), "no skipped_precheck row in History", 5000);
    assert(hc.top, "the skipped_precheck history row is covered");
    const shown = await page.$eval(histRow, (n) => ({ line: n.textContent, tail: n.nextElementSibling?.matches("[data-run-tail]") ? n.nextElementSibling.textContent : null }));
    assert(/skipped \(precheck\)/.test(shown.line) && /no new commits/.test(shown.tail ?? ""), `history row reads wrong: ${JSON.stringify(shown)}`);
    results.history = shown;

    // 5. Spacing on the sheet with the open history.
    const histAudit = await page.evaluate(auditBoxes, "#jobsModal .jobs-card", MIN_GAP);
    assert(histAudit.length === 0, `auditBoxes with history open: ${histAudit.join("; ")}`);
    results.audit = "clean";
    await page.keyboard.press("Escape");
  } finally {
    for (const id of made.jobs) await api("/api/jobs/delete", { id }).catch(() => {});
    for (const laneId of made.lanes) {
      await api("/api/fleet/stop", { laneId }).catch(() => {});
      await api("/api/fleet/remove", { laneId }).catch(() => {});
    }
  }
  return results;
}

if (import.meta.main || (typeof process !== "undefined" && process.argv[1]?.endsWith("demo_p_jobpre_1.mjs"))) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const browserURL = process.env.LUCID_DEMO_BROWSER_URL;
  const url = process.env.LUCID_DEMO_URL;
  if ((!endpoint && !browserURL) || !url) throw new Error("Set LUCID_DEMO_CDP_URL (or LUCID_DEMO_BROWSER_URL) and LUCID_DEMO_URL.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ ...(endpoint ? { browserWSEndpoint: endpoint } : { browserURL }), defaultViewport: null, protocolTimeout: 300_000 });
  try {
    const page = (await browser.pages()).find((p) => p.url().startsWith(url));
    if (!page) throw new Error(`No page at ${url}`);
    console.log(JSON.stringify(await verifyJobPrecheck(page), null, 2));
    console.log("P-JOBPRE.1 passed: the job editor sets a precheck, its time limit and the grace window; a scheduled fire whose precheck exits 1 is recorded skipped_precheck with the output tail, the lane is not prompted, and History shows it.");
  } finally { await browser.disconnect(); }
}
