// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_agent_folder_2.mjs
//
// P-AGENT.FOLDER2 (ADR-0852): real-UI proof that a move of a git repository whose worktree records are not all its own
// leaves them as they are and says so. Driven with real mouse and keyboard input against an isolated QA engine, in a
// wide (1600x1000) and a narrow (1100x800) window:
//   1. a repository with one linked worktree, its record pointed at another folder whose .git names another repository;
//   2. the Agent's module: Change folder, Move, the new folder, Move, the confirm;
//   3. the folder is moved, the warning "Git's worktrees were not repaired" is on top at its center, passes
//      auditBoxes, and its dismiss button (named) closes it from the keyboard;
//   4. the other folder's .git is byte for byte as it was.
// Every folder and Agent it makes is removed at the end.
//
// Setup (never a user's session): bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811, the QA page open in a browser
// with remote debugging, past the first-run gates.
// Run: LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_agent_folder_2.mjs

import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const SIZES = [{ name: "wide", width: 1600, height: 1000 }, { name: "narrow", width: 1100, height: 800 }];
const TITLE = "Git's worktrees were not repaired";
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (c, m) => { if (!c) throw new Error(m); };
const norm = (p) => { const s = String(p).trim().replace(/[\\/]+/g, "/"); return (s.length > 1 ? s.replace(/\/$/, "") : s).toLowerCase(); };
const git = (...args) => execFileSync("git", ["-c", "user.name=QA", "-c", "user.email=qa@example.com", "-c", "commit.gpgsign=false", ...args], { stdio: "pipe" });

export async function verifyAgentFolder2(page) {
  const port = new URL(page.url()).port;
  const fleet = JSON.parse(readFileSync(join(process.env.LUCID_DEMO_QA_ROOT ?? join(tmpdir(), `lucid-qa-fleet-${port}`), "fleet.json"), "utf8"));
  const until = async (read, what, ms = 20_000, every = 200) => {
    for (const end = Date.now() + ms; ; await pause(every)) {
      const v = await read();
      if (v) return v;
      assert(Date.now() < end, what);
    }
  };
  const center = (sel) => page.evaluate((s) => {
    const n = document.querySelector(s);
    if (!n) return null;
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
    await pause(250);
  };
  const typeInto = async (sel, text, what) => {
    await clickReal(sel, what);
    await page.$eval(sel, (n) => n.select());
    await page.keyboard.type(text);
  };
  const tileSel = (path) => `.agr-list .agr-tile[data-agent="${norm(path)}"]`;
  const warning = () => page.evaluate((title) => {
    const t = [...document.querySelectorAll("#toasts .toast")].find((n) => n.querySelector(".h")?.textContent?.startsWith(title));
    if (!t) return null;
    t.id = "demo-folder2-toast";
    return true;
  }, TITLE);

  const base = join(fleet.root ?? join(fleet.workspace, "..", ".."), "workspace", "agents2");
  const cdp = await page.target().createCDPSession();
  const results = [];
  try {
    for (const size of SIZES) {
      const label = size.name;
      const repo = join(base, `repo-${label}`), wt = join(base, `repo-${label}-wt`), other = join(base, `other-${label}`), moved = join(base, "moved", `repo-${label}`);
      rmSync(base, { recursive: true, force: true });
      mkdirSync(repo, { recursive: true });
      mkdirSync(other, { recursive: true });
      git("init", "-q", repo);
      writeFileSync(join(repo, "AGENTS.md"), "# demo\n");
      git("-C", repo, "add", "-A");
      git("-C", repo, "commit", "-qm", "init");
      git("-C", repo, "worktree", "add", "-q", wt);
      const otherGit = "gitdir: /srv/elsewhere/.git/worktrees/wt\n";
      writeFileSync(join(other, ".git"), otherGit);
      writeFileSync(join(repo, ".git", "worktrees", `repo-${label}-wt`, "gitdir"), `${join(other, ".git")}\n`);
      await page.evaluate((d) => { localStorage.setItem("lucid.agents.v1", JSON.stringify(d)); localStorage.setItem("lucid.rail.view", "agents"); },
        { v: 1, agents: [{ id: norm(repo), path: repo, name: `Repo ${label}`, theme: "glacier", hue: 200, saved: true }], hidden: [], manual: false, main: null });
      await page.reload({ waitUntil: "domcontentloaded" });
      await page.waitForSelector("#input", { visible: true, timeout: 60_000 });
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 0, mobile: false });
      await pause(700);
      await dismissToasts();
      await clickReal(tileSel(repo), `${label}: the Agent's box`);
      await clickReal('.agr-pop.show [data-act="folder"]', `${label}: Change folder`);
      await clickReal('.agr-pop.show [data-fold-mode="move"]', `${label}: Move`);
      await typeInto(".agr-pop.show [data-fold-to]", moved, `${label}: the folder field`);
      await clickReal('.agr-pop.show [data-act="fold-go"]', `${label}: Move`);
      await clickReal('.agr-pop.show [data-act="fold-yes"]', `${label}: the move's confirm`);
      await until(warning, `${label}: no "${TITLE}" warning`, 20_000);
      assert(existsSync(join(moved, "AGENTS.md")) && !existsSync(repo), `${label}: the folder did not move`);
      assert(readFileSync(join(other, ".git"), "utf8") === otherGit, `${label}: the other folder's .git was changed`);
      const top = await center("#demo-folder2-toast .h");
      assert(top?.top, `${label}: the warning is covered at its center`);
      const boxes = await page.evaluate(auditBoxes, "#demo-folder2-toast", MIN_GAP);
      assert(boxes.length === 0, `${label}: auditBoxes on the warning:\n${boxes.join("\n")}`);
      const name = await page.$eval("#demo-folder2-toast .h button", (b) => b.getAttribute("aria-label"));
      assert(name === "Dismiss notification", `${label}: the dismiss button has no name (${name})`);
      await page.$eval("#demo-folder2-toast .h button", (b) => b.focus());
      await page.keyboard.press("Enter");
      await until(async () => !(await page.$("#demo-folder2-toast")), `${label}: Enter on the dismiss button did not close the warning`, 5000);
      results.push({ size: label, moved: true, otherGitUnchanged: true, warningOnTop: true });
      await page.keyboard.press("Escape");
    }
  } finally {
    rmSync(base, { recursive: true, force: true });
    await page.evaluate(() => localStorage.removeItem("lucid.agents.v1")).catch(() => {});
    await cdp.send("Emulation.clearDeviceMetricsOverride").catch(() => {});
    await cdp.detach().catch(() => {});
  }
  return results;
}

if (import.meta.main || (typeof process !== "undefined" && process.argv[1]?.endsWith("demo_p_agent_folder_2.mjs"))) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const browserURL = process.env.LUCID_DEMO_BROWSER_URL;
  const url = process.env.LUCID_DEMO_URL;
  if ((!endpoint && !browserURL) || !url) throw new Error("Set LUCID_DEMO_CDP_URL (or LUCID_DEMO_BROWSER_URL) and LUCID_DEMO_URL.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ ...(endpoint ? { browserWSEndpoint: endpoint } : { browserURL }), defaultViewport: null, protocolTimeout: 180_000 });
  try {
    const page = (await browser.pages()).find((p) => p.url().startsWith(url));
    if (!page) throw new Error(`No page at ${url}`);
    console.log(JSON.stringify(await verifyAgentFolder2(page), null, 2));
    console.log("P-AGENT.FOLDER2 passed: a move of a repository whose worktree records are not all its own leaves them as they are and says so, wide and narrow.");
  } finally { await browser.disconnect(); }
}
