// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_report_12.mjs
//
// P-REPORT.12 (ADR-0851): real-UI proof of the Engineering Reports panel over two seeded repositories, wide (1600x1000)
// and narrow (1100x800), with real input:
//   1. the picker shows each origin without user info;
//   2. a report over both names the one whose git settings LUCID does not read, in the brief and in the annex, and
//      still lists the other's commits;
//   3. a branch whose newest commit is missing is named, and that repository's other branch is still listed;
//   4. a commit subject written as a link and an image is plain text in the rendered report;
//   5. the token in the origin's address is nowhere on the page, and the repo picker's boxes keep their spacing.
//
// Setup (never a user's session): bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811, then the QA page open in a
// browser with remote debugging and its own profile folder.
// Run: LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_report_12.mjs
// LUCID_DEMO_SHOTS=<folder> also saves a picture of each report.

import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { spawnSync } from "node:child_process";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const SIZES = [{ name: "wide", width: 1600, height: 1000 }, { name: "narrow", width: 1100, height: 800 }];
const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip]";
const TOKEN = "tok-report-12";
const NOT_READ = "not read: its git settings name core.pager";
const MISSING = "Could not read the branch side: its newest commit is missing";
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (c, m) => { if (!c) throw new Error(m); };

function seed(root, name, subject, config) {
  const dir = join(root, name);
  mkdirSync(dir, { recursive: true });
  const git = (...args) => {
    const r = spawnSync("git", ["-c", "user.name=QA", "-c", "user.email=qa@example.com", "-c", "commit.gpgsign=false", ...args], { cwd: dir, encoding: "utf8" });
    if (r.status !== 0) throw new Error(`git ${args.join(" ")}: ${r.stderr}`);
  };
  git("init", "-q", "-b", "main");
  writeFileSync(join(dir, "a.txt"), "a\n");
  git("add", "-A");
  git("commit", "-q", "-m", subject);
  // Nothing listens on port 1, so the fetch fails at once and the report shows the local history.
  git("remote", "add", "origin", `https://qa:${TOKEN}@127.0.0.1:1/acme/${name}.git`);
  for (const [k, v] of config) git("config", k, v);
  return dir;
}

async function verify(page, base, root) {
  const repos = [
    seed(root, "report12-plain", "docs: ![pic](https://example.com/p.png) and [site](https://example.com/l)", []),
    seed(root, "report12-other", "second repository", [["core.pager", "cat"]]),
    seed(root, "report12-side", "third repository", []),
  ];
  // Branch "side" names a commit that is not there.
  mkdirSync(join(repos[2], ".git", "refs", "heads"), { recursive: true });
  writeFileSync(join(repos[2], ".git", "refs", "heads", "side"), `${"1".repeat(40)}\n`);
  const until = async (read, what, ms = 15_000) => {
    for (const end = Date.now() + ms; ; await pause(200)) { const v = await read(); if (v) return v; assert(Date.now() < end, what); }
  };
  const center = (sel) => page.evaluate((s) => {
    const r = document.querySelector(s)?.getBoundingClientRect();
    if (!r?.width || !r.height) return null;
    const x = r.left + r.width / 2, y = r.top + r.height / 2;
    return { x, y, top: !!document.elementFromPoint(x, y)?.closest(s) };
  }, sel);
  const click = async (sel, what) => {
    await page.$eval(sel, (e) => e.scrollIntoView({ block: "center" })).catch(() => {});
    const c = await until(async () => { const v = await center(sel); return v?.top ? v : null; }, `${what} is not on screen or is covered at its center`, 25_000);
    await page.mouse.click(c.x, c.y);
  };
  /** A picture of the panel, scrolled to the last text that holds `find`. */
  const shot = async (name, find) => {
    if (!process.env.LUCID_DEMO_SHOTS) return;
    if (find) await page.evaluate((t) => [...document.querySelectorAll("#rpResult *")].findLast((e) => !e.children.length && e.textContent.includes(t))?.scrollIntoView({ block: "center" }), find);
    await pause(300);
    await page.screenshot({ path: join(process.env.LUCID_DEMO_SHOTS, `report-12-${name}.png`) });
  };
  const row = (path) => `.rp-repo[data-path="${path.replace(/\\/g, "\\\\")}"]`;

  await page.goto(base, { waitUntil: "domcontentloaded" });
  await page.waitForSelector("#railReports", { timeout: 30_000 });
  for (let i = 0, idle = 0; i < 40 && idle < 6; i++) { const g = await page.$(GATES); if (!g) { idle++; await pause(400); continue; } idle = 0; await g.click().catch(() => {}); await pause(400); }
  const results = [];
  for (const size of SIZES) {
    const at = size.name;
    await page.setViewport({ width: size.width, height: size.height });
    await pause(500);
    await click("#railReports", `${at}: the rail's Engineering Reports button`);
    await until(() => page.$(".rp-repo"), `${at}: the repo list did not load`);
    for (const repo of repos) {
      if (await page.$(row(repo))) continue;
      await click("#rpRepoAdd", `${at}: the Add a repo field`);
      await page.keyboard.type(repo);
      await click("#rpRepoAddBtn", `${at}: Add`);
      await until(() => page.$(row(repo)), `${at}: ${repo} was not added`);
    }
    for (const p of await page.$$eval(".rp-repo", (rows) => rows.map((r) => ({ path: r.dataset.path, on: r.querySelector(".rp-repo-ck").checked })))) {
      if (repos.includes(p.path) !== p.on) await click(`${row(p.path)} .rp-repo-ck`, `${at}: the checkbox of ${p.path}`);
    }
    // 1. the picker
    const shown = await page.$eval(`${row(repos[0])} .rp-repo-url`, (e) => e.textContent);
    assert(shown === "https://127.0.0.1:1/acme/report12-plain.git", `${at}: the picker shows ${JSON.stringify(shown.replace(TOKEN, "<token>"))}`);
    const bad = await page.evaluate(auditBoxes, ".reports-modal .rp-repos", MIN_GAP);
    assert(bad.length === 0, `${at}: auditBoxes on the repo picker: ${bad.join(" | ")}`);
    await shot(`picker-${at}`, null);
    // 2. the report
    await page.$eval("#rpResult", (e) => { e.hidden = true; e.innerHTML = ""; });
    await click("#rpGenerate", `${at}: Generate report`);
    const text = await until(() => page.$eval("#rpResult", (r) => (!r.hidden && r.querySelector(".goal-eu-counts") ? r.textContent.replace(/\s+/g, " ") : null)), `${at}: no report`, 60_000);
    assert(text.split(NOT_READ).length === 3, `${at}: the unread repository is not named in both the brief and the annex: ${text.slice(0, 500).replaceAll(TOKEN, "<token>")}`);
    assert(text.includes("![pic](https://example.com/p.png)"), `${at}: the commit subject is not shown as it was written`);
    // 3. one branch without its commit
    assert(text.includes(MISSING) && text.includes("third repository"), `${at}: the branch without its commit is not named beside the other one`);
    // 4. no link or image from repository text
    const made = await page.$$eval("#rpResult a[href*='example.com'], #rpResult img", (els) => els.length);
    assert(made === 0, `${at}: ${made} link(s) or image(s) came from a commit subject`);
    // 5. no token
    assert(!(await page.content()).includes(TOKEN), `${at}: the origin's token is on the page`);
    await shot(`report-${at}`, NOT_READ);
    await shot(`branch-${at}`, MISSING);
    results.push({ size: at, picker: shown, report: NOT_READ });
    await click("#rpClose", `${at}: Close`);
    await until(async () => !(await page.$(".reports-modal")), `${at}: the panel did not close`, 4000);
  }
  return results;
}

const endpoint = process.env.LUCID_DEMO_CDP_URL, browserURL = process.env.LUCID_DEMO_BROWSER_URL, url = process.env.LUCID_DEMO_URL;
if ((!endpoint && !browserURL) || !url) throw new Error("Set LUCID_DEMO_CDP_URL (or LUCID_DEMO_BROWSER_URL) and LUCID_DEMO_URL.");
const root = mkdtempSync(join(tmpdir(), "lucid-report12-"));
const { default: puppeteer } = await import("puppeteer-core");
const browser = await puppeteer.connect({ ...(endpoint ? { browserWSEndpoint: endpoint } : { browserURL }), defaultViewport: null, protocolTimeout: 180_000 });
try {
  const page = (await browser.pages()).find((p) => p.url().startsWith(url));
  if (!page) throw new Error(`No page at ${url}`);
  console.log(JSON.stringify(await verify(page, url, root), null, 2));
  console.log("ADR-0851 passed: an unread repository is named, repository text is plain text, and an origin's user info is nowhere on the page, wide and narrow.");
} finally {
  await browser.disconnect();
  rmSync(root, { recursive: true, force: true });
}
