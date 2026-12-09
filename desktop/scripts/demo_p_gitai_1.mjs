// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_gitai_1.mjs
//
// P-GITAI.1 (ADR-0783): real-UI proof of an agent's commit panel, in a temp git repository whose pre-commit hook
// always fails. Real mouse input against an isolated QA engine (its model is the scripted fake agent, so Draft with AI
// answers with fleet_demo/scripts/15_commit_draft.json: the model stub sits at the engine's model boundary), wide
// (1600x1000) and narrow (1100x800):
//   1. an agent is started in the temp repo; its card's one Changes button is the topmost element at its center
//      (elementFromPoint) and opens Review changes; the dialog's Commit button is topmost too and opens the panel in
//      front of the dialog, which lists the one staged file and says which hooks Commit runs ("Runs this
//      repository's hooks: pre-commit."); auditBoxes passes on the dialog and the panel;
//   2. Draft with AI fills the message box with the scripted draft and commits nothing (HEAD unchanged);
//   3. Commit runs the hook: the panel shows its output and Fix with AI, HEAD is still unchanged; auditBoxes passes;
//   4. Fix with AI stages the repair prompt on that agent: across the whole run the engine holds EXACTLY ONE prompt
//      carrying the constraints (never --no-verify, no commit, no push) and the hook output inside the untrusted
//      fence, whether still queued or already run; the narrow pass's second Fix is reported as already sent;
//   5. the GitHub section states why it offers no sends (no gh, gh signed out, or no pull request for this branch);
//   6. Esc closes the panel only (the dialog stays, focus back on Commit), a second Esc closes the dialog (focus back
//      on the card's Changes button).
// Against a build without the single Changes entry step 1 fails (no Changes button on the card, no Commit in the dialog).
// Stills: out/demo-p-gitai-1/<size>-*.png. The agent is stopped and the temp repo removed at the end.
//
// Setup (never a user's session): bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7833, a disposable Chrome/Edge
// with --remote-debugging-port=9343 --user-data-dir=<fresh temp dir>, the QA page open.
// Run: LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9343 LUCID_DEMO_URL=http://127.0.0.1:7833/ node desktop/scripts/demo_p_gitai_1.mjs

import { execFileSync } from "node:child_process";
import { chmodSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const SIZES = [{ name: "wide", width: 1600, height: 1000 }, { name: "narrow", width: 1100, height: 800 }];
const OUT = "out/demo-p-gitai-1";
const DRAFT_SUBJECT = "Add greeting helper with a trimmed name"; // 15_commit_draft.json
const HOOK_LINE = "lint: src/greet.js:2 trailing whitespace";
const CONSTRAINTS = ["never use --no-verify", "Do not commit, amend, rebase or push", "Fix only the findings in the pre-commit hook output below"];
const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], .toast .h button[aria-label^=dismiss i]";
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (c, m) => { if (!c) throw new Error(m); };

/** A repo with one commit, a staged change, and a pre-commit hook that always rejects. */
function makeRepo() {
  const dir = mkdtempSync(join(tmpdir(), "lucid-gitai-demo-"));
  const git = (...args) => execFileSync("git", args, { cwd: dir, encoding: "utf8" }).trim();
  git("init", "-q", "-b", "main");
  git("config", "user.name", "Lucid QA");
  git("config", "user.email", "qa@example.invalid");
  git("config", "commit.gpgsign", "false");
  // No core.hooksPath here: Commit runs hooks from .git/hooks by name on the command line, and a repository whose
  // config sets a hooksPath is refused (ADR-0783 amendment).
  mkdirSync(join(dir, "src"));
  writeFileSync(join(dir, "src", "greet.js"), "export const greet = (name) => `Hello, ${name}`;\n");
  git("add", "-A");
  git("commit", "-q", "-m", "greet");
  writeFileSync(join(dir, "src", "greet.js"), "export const greet = (name) => `Hello, ${name.trim()}`; \n");
  git("add", "src/greet.js");
  const hook = join(dir, ".git", "hooks", "pre-commit");
  mkdirSync(join(dir, ".git", "hooks"), { recursive: true });
  writeFileSync(hook, `#!/bin/sh\necho '${HOOK_LINE}' >&2\nexit 1\n`);
  chmodSync(hook, 0o755);
  return { dir, head: () => git("rev-parse", "HEAD") };
}

/** The engine's UI token (injected into the page for a browser-run engine) and a JSON caller. */
async function engineApi(base) {
  const html = await (await fetch(base)).text();
  const token = /<meta name="lucid-token" content="([^"]+)"/.exec(html)?.[1];
  assert(token, `${base} serves no lucid-token meta`);
  const headers = { "x-lucid-token": token, "content-type": "application/json" };
  return async (path, body) => {
    const res = await fetch(new URL(path, base), body === undefined ? { headers } : { method: "POST", headers, body: JSON.stringify(body) });
    return res.json();
  };
}

/** Every repair prompt the engine holds for the lane: still queued (read whole) or already run (its user turn). */
async function repairPrompts(api, laneId) {
  const st = await api("/api/fleet/status");
  const lane = st?.data?.lanes?.find((l) => l.id === laneId);
  const texts = [];
  for (let i = 0; i < (lane?.queued?.length ?? 0); i++) {
    const r = await api("/api/fleet/queue/peek", { laneId, index: i });
    if (r?.data?.item?.text) texts.push(r.data.item.text);
  }
  const t = await api(`/api/fleet/transcript?laneId=${encodeURIComponent(laneId)}`);
  for (const turn of t?.data?.turns ?? []) if (turn.role === "user") texts.push(turn.text);
  return [...new Set(texts.filter((x) => x.includes("Fix with AI: the pre-commit hook rejected a commit")))];
}

export async function verifyGitAi(page, base) {
  mkdirSync(OUT, { recursive: true });
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e?.message ?? e)));
  const api = await engineApi(base);
  const repo = makeRepo();
  const head0 = repo.head();
  const until = async (read, what, ms = 20_000) => {
    for (const end = Date.now() + ms; ; await pause(150)) {
      const v = await read();
      if (v) return v;
      assert(Date.now() < end, what);
    }
  };
  const clearGates = async () => {
    for (let n = 0, idle = 0; n < 50 && idle < 4; n++) {
      const t = await page.evaluate((s) => {
        for (const g of document.querySelectorAll(s)) { const r = g.getBoundingClientRect(); if (!r.width || !r.height || g.disabled) continue; const x = r.left + r.width / 2, y = r.top + r.height / 2; if (g.contains(document.elementFromPoint(x, y))) return { x, y }; }
        return null;
      }, GATES);
      if (!t) { idle++; await pause(250); continue; }
      idle = 0; await page.mouse.click(t.x, t.y); await pause(350);
    }
  };
  // Click `sel` like a person: it must be the topmost element at its own center first.
  const press = async (label, sel) => {
    const at = await until(() => page.evaluate((s) => {
      const el = document.querySelector(s);
      if (!el || el.closest("[hidden]") || el.disabled) return null;
      el.scrollIntoView({ block: "nearest", inline: "nearest" });
      const r = el.getBoundingClientRect();
      if (!r.width || !r.height) return null;
      const x = r.left + r.width / 2, y = r.top + r.height / 2;
      const hit = document.elementFromPoint(x, y);
      return { x, y, top: !!hit && el.contains(hit), under: hit ? `${hit.tagName.toLowerCase()}.${String(hit.className?.baseVal ?? hit.className ?? "").split(" ")[0]}` : "none" };
    }, sel), `${label}: ${sel} never showed`);
    assert(at.top, `${label}: ${sel} is covered by ${at.under}`);
    await page.mouse.click(at.x, at.y);
  };
  const panelText = (sel) => page.evaluate((s) => { const n = document.querySelector(`.gitai ${s}`); return n && !n.closest("[hidden]") ? (n.textContent || "").trim() : ""; }, sel);
  const audit = async (label, stage) => {
    for (const [root, what] of [[".dnr-panel", "the Review changes dialog"], [".popover .gitai", "the commit panel"]]) {
      const boxes = await page.evaluate(auditBoxes, root, MIN_GAP);
      assert(boxes.length === 0, `${label} ${stage}: auditBoxes on ${what}:\n${boxes.join("\n")}`);
    }
  };
  const focused = (sel) => page.evaluate((s) => { const e = document.querySelector(s); return !!e && document.activeElement === e; }, sel);

  const cdp = await page.target().createCDPSession();
  const results = [];
  let laneId = "";
  try {
    const spawned = await api("/api/fleet/spawn", { cwd: repo.dir, name: "Commit QA" });
    laneId = spawned?.data?.lane?.id ?? "";
    assert(laneId, `the agent did not start in the temp repo: ${JSON.stringify(spawned?.data ?? spawned)}`);
    await page.reload({ waitUntil: "domcontentloaded" });
    await page.waitForSelector("#input", { timeout: 60_000 });
    await clearGates();
    const card = `.fleet-card[data-lane="${laneId}"]`;
    for (const size of SIZES) {
      const label = size.name;
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 0, mobile: false });
      await pause(700);
      await clearGates();
      const gridShown = await page.evaluate(() => (document.querySelector("#fleetGrid")?.getBoundingClientRect().width ?? 0) > 0);
      if (!gridShown) await press(label, "#ctFleet");
      await until(() => page.$(card), `${label}: the agent's card never showed`);
      // 1. the card's one Changes button opens Review changes; its Commit button opens the panel with the staged file
      const changes = `${card} [data-fleet-changes]`;
      await press(label, changes);
      await until(() => page.$(".dnr-panel"), `${label}: the Changes button did not open Review changes`, 5000);
      await press(label, ".dnr-panel [data-dnr-commit]");
      await until(() => page.$(`.popover .gitai[data-gitai="${laneId}"]`), `${label}: Commit in the dialog did not open the commit panel`, 5000);
      const layers = await page.evaluate(() => ({
        panel: Number(getComputedStyle(document.querySelector(".popover .gitai").closest(".popover")).zIndex),
        dialog: Number(getComputedStyle(document.querySelector(".dnr-panel").closest(".modal-ov")).zIndex),
      }));
      assert(layers.panel > layers.dialog, `${label}: the commit panel (z ${layers.panel}) is not in front of the dialog (z ${layers.dialog})`);
      await until(async () => (await panelText("[data-gitai-staged]")) === "1 staged file", `${label}: the panel does not list the staged file`);
      await until(async () => (await panelText("[data-gitai-hooks]")) === "Runs this repository's hooks: pre-commit.", `${label}: the panel does not say which hooks Commit runs`);
      await until(async () => !/^Checking GitHub/.test(await panelText("[data-gitai-pr]")), `${label}: the GitHub section never settled`, 40_000);
      await audit(label, "open");
      await page.screenshot({ path: `${OUT}/${label}-1-open.png` });
      // 2. Draft with AI fills the box, commits nothing
      await press(label, ".gitai [data-gitai-draft]");
      const drafted = await until(() => page.evaluate(() => { const v = document.querySelector(".gitai [data-gitai-msg]")?.value ?? ""; return v.trim() ? v : null; }), `${label}: Draft with AI did not fill the message box`, 90_000);
      assert(drafted.startsWith(DRAFT_SUBJECT), `${label}: the draft is not the scripted model reply: ${JSON.stringify(drafted.slice(0, 80))}`);
      assert(repo.head() === head0, `${label}: Draft with AI committed`);
      await page.screenshot({ path: `${OUT}/${label}-2-drafted.png` });
      // 3. Commit: the hook rejects it
      await press(label, ".gitai [data-gitai-commit]");
      const out = await until(() => panelText("[data-gitai-out]"), `${label}: the hook output never showed`, 60_000);
      assert(out.includes(HOOK_LINE), `${label}: the hook output is not the hook's: ${JSON.stringify(out.slice(0, 120))}`);
      assert(/pre-commit hook output/.test(await panelText("[data-gitai-fail-title]")), `${label}: the failure is not named as the pre-commit hook's`);
      assert(repo.head() === head0, `${label}: a commit got past the failing hook`);
      await audit(label, "hook failed");
      await page.screenshot({ path: `${OUT}/${label}-3-hook-failed.png` });
      // 4. Fix with AI: one constrained prompt on the agent
      await press(label, ".gitai [data-gitai-fix]");
      const note = await until(async () => { const t = await panelText("[data-gitai-note]"); return /^Sent to /.test(t) || /already sent/.test(t) ? t : null; }, `${label}: Fix with AI did not report a send`, 20_000);
      if (label === "narrow") assert(/already sent/.test(note), `${label}: the same repair was staged twice (${note})`);
      await pause(1500);
      const prompts = await repairPrompts(api, laneId);
      assert(prompts.length === 1, `${label}: the engine holds ${prompts.length} repair prompts, not exactly one`);
      for (const c of CONSTRAINTS) assert(prompts[0].includes(c), `${label}: the repair prompt lacks "${c}"`);
      assert(prompts[0].indexOf("Rules for this task") < prompts[0].indexOf("UNTRUSTED_CONTENT_START\n"), `${label}: untrusted text comes before the rules`);
      assert(/UNTRUSTED_CONTENT_START\nlint: src\/greet\.js:2 trailing whitespace\nUNTRUSTED_CONTENT_END/.test(prompts[0]), `${label}: the hook output is not fenced as untrusted`);
      const again = await api("/api/git-ai/fix", { laneId });
      assert(again?.ok === false, `${label}: a second Fix with the failure already sent was accepted`);
      assert((await repairPrompts(api, laneId)).length === 1, `${label}: a second Fix staged another prompt`);
      // 5. the GitHub section says why there are no sends here
      const pr = await panelText("[data-gitai-pr]");
      assert(/not installed|not signed in|no pull request/i.test(pr), `${label}: the GitHub section does not explain itself: ${pr}`);
      assert(await page.evaluate(() => document.querySelector(".gitai [data-gitai-pr-acts]")?.hidden === true), `${label}: sends are offered without a pull request`);
      await audit(label, "sent");
      await page.screenshot({ path: `${OUT}/${label}-4-sent.png` });
      results.push({ size: label, draft: drafted.split("\n")[0], hook: HOOK_LINE, fix: note, prompts: prompts.length, github: pr });
      // 6. Esc closes the topmost layer only, and focus goes back to whatever opened it
      await page.$eval(".gitai [data-gitai-msg]", (m) => m.focus());
      await page.keyboard.press("Escape");
      await until(async () => !(await page.$(".popover .gitai")), `${label}: Escape did not close the panel`, 3000);
      assert(await page.$(".dnr-panel"), `${label}: the first Escape closed the dialog too`);
      assert(await focused(".dnr-panel [data-dnr-commit]"), `${label}: closing the panel did not return focus to Commit`);
      await page.keyboard.press("Escape");
      await until(async () => !(await page.$(".dnr-panel")), `${label}: the second Escape did not close the dialog`, 3000);
      assert(await focused(changes), `${label}: closing the dialog did not return focus to the Changes button`);
    }
    assert(errors.length === 0, `page errors:\n${errors.join("\n")}`);
  } finally {
    await cdp.send("Emulation.clearDeviceMetricsOverride").catch(() => {});
    await cdp.detach().catch(() => {});
    if (laneId) await api("/api/fleet/stop", { laneId }).catch(() => {});
    // The stopped lane can still hold its folder on Windows for a moment; a leftover temp folder must not hide the
    // demo's own result (an exception here would replace it).
    try { rmSync(repo.dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 500 }); } catch (e) { console.error(`cleanup: ${repo.dir} not removed (${e.code ?? e.message})`); }
  }
  return results;
}

if (import.meta.main || (typeof process !== "undefined" && process.argv[1]?.endsWith("demo_p_gitai_1.mjs"))) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const browserURL = process.env.LUCID_DEMO_BROWSER_URL;
  const url = process.env.LUCID_DEMO_URL;
  if ((!endpoint && !browserURL) || !url) throw new Error("Set LUCID_DEMO_CDP_URL (or LUCID_DEMO_BROWSER_URL) and LUCID_DEMO_URL.");
  assert(new URL(url).hostname === "127.0.0.1", "LUCID_DEMO_URL must be an isolated QA engine on 127.0.0.1");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ ...(endpoint ? { browserWSEndpoint: endpoint } : { browserURL }), defaultViewport: null, protocolTimeout: 180_000 });
  try {
    let page = (await browser.pages()).find((p) => p.url().startsWith(url));
    if (!page) {
      page = await browser.newPage();
      await page.goto(url, { waitUntil: "domcontentloaded" });
    }
    console.log(JSON.stringify(await verifyGitAi(page, url), null, 2));
    console.log("P-GITAI.1 passed: Draft with AI fills the message box and commits nothing; a failing pre-commit hook blocks the commit and Fix with AI stages exactly one constrained, fenced repair prompt on the agent; the GitHub section explains its state, wide and narrow.");
  } finally { await browser.disconnect(); }
}
