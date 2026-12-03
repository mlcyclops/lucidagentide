// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_reports_fit_1.mjs
//
// P-REPORTS.FIT1 (ADR-0701): real-UI proof of the Engineering Reports panel, against an isolated QA engine, in a
// wide (1600x1000) and a narrow (1100x800) window:
//   1. the panel fills most of the window (at least 90% wide, 85% tall) and its Generate button is topmost;
//   2. a seeded repo (commits backdated 20, 2 and 0 days on main, 1 day on a branch; a PROGRESS.md in the current
//      format with one entry dated today and one 20 days back), added through the panel's own Add field and the
//      only repo ticked, reports for "the last 7 days": 3 commits in the headline counts, an Activity line
//      "3 commits on 2 branches", today's log entry and the period's commits under Recently shipped, never
//      "Nothing recorded", and an annex "from the last 7 days";
//   3. "the last 30 days" reports 4 commits, measured from the same history.
// The old bundle fails at step 1 (the panel was at most 1080 px wide and sized to its content).
//
// Setup (never a user's session): bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811, then the QA page open in a
// browser with remote debugging (on Windows with --disable-features=CalculateNativeWinOcclusion
// --disable-backgrounding-occluded-windows, or a covered window drops synthesized clicks).
// Run: LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_reports_fit_1.mjs

import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { spawnSync } from "node:child_process";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const SIZES = [{ name: "wide", width: 1600, height: 1000 }, { name: "narrow", width: 1100, height: 800 }];
const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip]";
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (c, m) => { if (!c) throw new Error(m); };
const day = (n) => new Date(Date.now() - n * 86_400_000);

/** A git repo whose history the report must measure exactly. Returns its path; the caller removes `root`. */
export function seedRepo(root) {
  const repo = join(root, "fit1-demo");
  mkdirSync(repo, { recursive: true });
  const git = (args, when) => {
    const env = { ...process.env, GIT_CONFIG_NOSYSTEM: "1", ...(when ? { GIT_AUTHOR_DATE: when.toISOString(), GIT_COMMITTER_DATE: when.toISOString() } : {}) };
    const r = spawnSync("git", args, { cwd: repo, env, encoding: "utf8" });
    if (r.status !== 0) throw new Error(`git ${args.join(" ")}: ${r.stderr}`);
  };
  const commit = (daysAgo, file, text, msg) => { writeFileSync(join(repo, file), text); git(["add", "-A"]); git(["commit", "-q", "-m", msg], day(daysAgo)); };
  git(["init", "-q", "-b", "main"]);
  git(["config", "user.email", "qa@lucid.test"]);
  git(["config", "user.name", "QA"]);
  const iso = (n) => day(n).toISOString().slice(0, 10);
  commit(20, "PROGRESS.md", `# PROGRESS.md\n\n## P-OLD.1 (ADR-0001): an old increment\n- **shipped (${iso(20)}):** something from three weeks ago.\n- **stubbed:** none.\n- **next:** nothing.\n`, "old work");
  commit(2, "parser.ts", "export const parse = 1;\n", "parser: read the current log format");
  commit(0, "PROGRESS.md", `# PROGRESS.md\n\n## P-OLD.1 (ADR-0001): an old increment\n- **shipped (${iso(20)}):** something from three weeks ago.\n- **stubbed:** none.\n- **next:** nothing.\n## P-FIT.1 (ADR-0002): the report fills the window\n- **shipped (${iso(0)}):** a report that agrees with git.\n- **stubbed:** none.\n- **next:** ship it.\n`, "log: P-FIT.1 shipped");
  git(["checkout", "-q", "-b", "feature"]);
  commit(1, "feature.ts", "export const f = 1;\n", "feature: a branch of its own");
  git(["checkout", "-q", "main"]);
  return repo;
}

export async function verifyReportsFit1(page, base, repo) {
  const until = async (read, what, ms = 15_000) => {
    for (const end = Date.now() + ms; ; await pause(200)) {
      const v = await read();
      if (v) return v;
      assert(Date.now() < end, what);
    }
  };
  const center = (sel) => page.evaluate((s) => {
    const e = document.querySelector(s);
    if (!e) return null;
    const r = e.getBoundingClientRect();
    if (!(r.width > 0 && r.height > 0)) return null;
    const x = r.left + r.width / 2, y = r.top + r.height / 2;
    return { x, y, top: !!document.elementFromPoint(x, y)?.closest(s) };
  }, sel);
  const click = async (sel, what) => {
    await page.$eval(sel, (e) => e.scrollIntoView({ block: "center" })).catch(() => {});
    await pause(200);
    const c = await until(() => center(sel), `${what} is not on screen`, 5000);
    assert(c.top, `${what} is covered at its center`);
    await page.mouse.click(c.x, c.y);
  };
  const generate = async (days, at) => {
    await page.select("#rpSince", String(days));
    await page.$eval("#rpResult", (e) => { e.hidden = true; e.innerHTML = ""; });
    await click("#rpGenerate", `${at}: Generate report`);
    // textContent, not innerText: the report's headings are uppercased by CSS
    return until(() => page.evaluate(() => {
      const r = document.querySelector("#rpResult");
      const counts = r?.querySelector(".goal-eu-counts")?.textContent?.trim();
      return r && !r.hidden && counts ? { counts, text: r.textContent.replace(/\s+/g, " ") } : null;
    }), `${at}: no report for ${days} days`, 60_000);
  };

  const cdp = await page.target().createCDPSession();
  const results = [];
  try {
    await page.goto(base, { waitUntil: "domcontentloaded" });
    await page.waitForSelector("#railReports", { timeout: 30_000 });
    for (let i = 0, idle = 0; i < 40 && idle < 6; i++) { const s = await page.$(GATES); if (!s) { idle++; await pause(400); continue; } idle = 0; await s.click().catch(() => {}); await pause(400); }
    await pause(1200);
    for (const b of await page.$$("#toasts .toast .h button")) await b.click().catch(() => {});

    for (const size of SIZES) {
      const at = size.name;
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 0, mobile: false });
      await pause(500);
      await click("#railReports", `${at}: the rail's Engineering Reports button`);
      await until(() => center(".reports-modal"), `${at}: the panel did not open`);

      // 1. the panel fills most of the window
      const box = await page.$eval(".reports-modal", (m) => { const r = m.getBoundingClientRect(); return { w: r.width / innerWidth, h: r.height / innerHeight }; });
      assert(box.w >= 0.9 && box.h >= 0.85, `${at}: the panel covers ${Math.round(box.w * 100)}% x ${Math.round(box.h * 100)}% of the window`);

      // 2. only the seeded repo, added through the panel
      await until(() => page.$(".rp-repo, #rpRepoList .goal-opt"), `${at}: the repo list did not load`);
      const hasRow = () => page.evaluate((p) => [...document.querySelectorAll(".rp-repo")].some((r) => r.dataset.path === p), repo);
      if (!(await hasRow())) {
        await click("#rpRepoAdd", `${at}: the Add a repo field`);
        await page.keyboard.type(repo);
        await click("#rpRepoAddBtn", `${at}: Add`);
      }
      await until(async () => (await hasRow()) || null, `${at}: the seeded repo was not added`);
      // the list can re-render, so each checkbox is found by its row's path right before the click
      const ck = (path) => `.rp-repo[data-path="${path.replace(/\\/g, "\\\\").replace(/"/g, '\\"')}"] .rp-repo-ck`;
      for (const p of await page.$$eval(".rp-repo", (rows) => rows.map((r) => ({ path: r.dataset.path, on: r.querySelector(".rp-repo-ck").checked })))) {
        if ((p.path === repo) !== p.on) await click(ck(p.path), `${at}: the checkbox of ${p.path}`);
      }
      const ticked = await page.$$eval(".rp-repo", (rows) => rows.filter((r) => r.querySelector(".rp-repo-ck").checked).map((r) => r.dataset.path));
      assert(ticked.length === 1 && ticked[0] === repo, `${at}: ticked ${JSON.stringify(ticked)}`);
      const bad = await page.evaluate(auditBoxes, ".reports-modal .rp-repos", MIN_GAP);
      assert(bad.length === 0, `${at}: auditBoxes on the repo picker: ${bad.join(" | ")}`);

      const { counts: wk, text: week } = await generate(7, at);
      assert(/^3 commits · 0 PRs merged\b/.test(wk), `${at}: the 7-day counts read ${JSON.stringify(wk)}`);
      assert(week.includes("Activity in the last 7 days"), `${at}: no Activity section`);
      assert(week.includes("fit1-demo: 3 commits on 2 branches, 0 pull requests merged (from merge commits)"), `${at}: the activity line is wrong: ${week.slice(0, 600)}`);
      assert(week.includes("P-FIT.1 (ADR-0002): the report fills the window"), `${at}: today's log entry is not under Recently shipped`);
      assert(!week.includes("P-OLD.1"), `${at}: the log entry from 20 days ago is in a 7-day report`);
      assert(week.includes("parser: read the current log format") && week.includes("feature: a branch of its own"), `${at}: the period's commits are not listed`);
      assert(!/Recently shipped\s*Nothing recorded/i.test(week), `${at}: Recently shipped says nothing was recorded`);
      assert(week.includes("from the last 7 days"), `${at}: the annex does not name the period`);

      // 3. a longer period measures more of the same history
      const { counts: mo, text: month } = await generate(30, at);
      assert(/^4 commits\b/.test(mo), `${at}: the 30-day counts read ${JSON.stringify(mo)}`);
      assert(month.includes("P-OLD.1"), `${at}: the 30-day report misses the log entry from 20 days ago`);

      results.push({ size: at, panel: `${Math.round(box.w * 100)}% x ${Math.round(box.h * 100)}%`, "7 days": wk, "30 days": mo });
      // a toast ("Repo added") may sit over the header's top-right for a moment; Close is topmost once it fades
      await until(async () => (await center("#rpClose"))?.top || null, `${at}: Close stays covered`, 8000);
      await click("#rpClose", `${at}: Close`);
      await until(async () => !(await center(".reports-modal")), `${at}: the panel did not close`, 4000);
    }
  } finally {
    await cdp.send("Emulation.clearDeviceMetricsOverride").catch(() => {});
    await cdp.detach().catch(() => {});
  }
  return results;
}

if (import.meta.main || (typeof process !== "undefined" && process.argv[1]?.endsWith("demo_p_reports_fit_1.mjs"))) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const browserURL = process.env.LUCID_DEMO_BROWSER_URL;
  const url = process.env.LUCID_DEMO_URL;
  if ((!endpoint && !browserURL) || !url) throw new Error("Set LUCID_DEMO_CDP_URL (or LUCID_DEMO_BROWSER_URL) and LUCID_DEMO_URL.");
  const root = mkdtempSync(join(tmpdir(), "lucid-fit1-"));
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ ...(endpoint ? { browserWSEndpoint: endpoint } : { browserURL }), defaultViewport: null, protocolTimeout: 180_000 });
  try {
    const page = (await browser.pages()).find((p) => p.url().startsWith(url));
    if (!page) throw new Error(`No page at ${url}`);
    console.log(JSON.stringify(await verifyReportsFit1(page, url, seedRepo(root)), null, 2));
    console.log("ADR-0701 passed: the Engineering Reports panel fills the window, and its headline counts the selected repo's real commits and dated log entries for 7 and 30 days, wide and narrow.");
  } finally {
    await browser.disconnect();
    rmSync(root, { recursive: true, force: true });
  }
}
