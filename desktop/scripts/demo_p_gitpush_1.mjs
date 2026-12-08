// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_gitpush_1.mjs
//
// P-GITPUSH.1 (ADR-0794): real-UI proof of Push and Create PR in an agent's commit panel, against an ISOLATED QA engine
// whose PATH starts with a stubbed `gh` (fake_gh_pr_cli.ts: signed in, main is the default branch, no pull request
// until `pr create`, which it records; the real GitHub is never contacted) and whose model is the scripted fake agent
// (fleet_demo/scripts/16_pr_draft.json answers Create PR's Draft with AI). For each window size, wide (1600x1000) and
// narrow (1100x800), in a fresh temp repository with a bare local remote:
//   1. an agent is started on branch feat/greet-<size> with one staged change; the card's Changes button, the dialog's
//      Commit button and every control below are the topmost element at their centers (elementFromPoint) and pressed
//      with real mouse input; auditBoxes passes on the panel at each step;
//   2. the commit message is typed and committed; the Push section says the branch is not on origin yet and shows the
//      push address; 2b. origin's pushurl is set to another bare repository after the panel read it (what an agent can
//      write): Push is refused naming the new address, the section shows it in the error tone, neither remote gets the
//      branch; the key is removed and the panel reopened (ADR-0794 amendment);
//   3. Push: the bare remote has the commit and the branch's upstream is origin/feat/greet-<size>;
//   4. the GitHub section offers Create PR (gh signed in, no PR): the form opens with focus in the title, base main,
//      Draft ticked; Draft with AI fills title and description from the scripted model and sends nothing to gh; the
//      title is edited by keyboard; Create pull request runs `gh pr create` once (draft, base main, the branch as
//      head, the EDITED title, the drafted description through the body file), the link shows, and the GitHub
//      section switches to "Pull request #7" with its send buttons;
//   5. main is made to diverge from origin/main (a second clone pushes, the work repo commits): reopened, the Push
//      section says "Pull first", offers neither Push nor Force push, and says force push is never offered for main;
//      the engine refuses both a push and a force push with the lease it showed, and the remote's main is unchanged;
//   6. Esc closes the panel only (focus back on Commit), a second Esc closes the dialog (focus back on Changes).
// Before this increment step 2 fails: the panel has no Push section. Stills: out/demo-p-gitpush-1/<size>-*.png.
//
// Run with bun (it imports the TypeScript shim builder): bun desktop/scripts/demo_p_gitpush_1.mjs
// Env: LUCID_DEMO_PORT (engine, default 7851), LUCID_DEMO_CDP_PORT (browser, default 9361), LUCID_DEMO_CHROME
// (browser executable), LUCID_DEMO_HEADLESS=1, LUCID_DEMO_KEEP=1 (leave engine and browser running).

import { execFileSync, spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";
import { buildFakeGh } from "./fake_gh.ts";

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO = resolve(HERE, "..", "..");
const DESKTOP = join(REPO, "desktop");
const ENGINE_PORT = Number(process.env.LUCID_DEMO_PORT ?? 7851);
const CDP_PORT = Number(process.env.LUCID_DEMO_CDP_PORT ?? 9361);
const SIZES = [{ name: "wide", width: 1600, height: 1000 }, { name: "narrow", width: 1100, height: 800 }];
const OUT = "out/demo-p-gitpush-1";
const MESSAGE = "Trim the name before greeting";
const PR_TITLE = "Trim the name in the greeting helper"; // 16_pr_draft.json
const PR_URL = "https://github.com/acme/sample-platform/pull/7";
const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], .toast .h button[aria-label^=dismiss i]";

const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (c, m) => { if (!c) throw new Error(m); };
const log = (...a) => console.log("[gitpush-1]", ...a);

function killTree(child) {
  if (!child || child.exitCode !== null) return;
  if (process.platform === "win32") spawnSync("taskkill", ["/pid", String(child.pid), "/T", "/F"], { stdio: "ignore" });
  else { try { process.kill(-child.pid, "SIGTERM"); } catch { child.kill("SIGTERM"); } }
}

function ensureRendererBundle() {
  const bundle = join(DESKTOP, "renderer", "app.bundle.js");
  const newest = readdirSync(join(DESKTOP, "renderer")).filter((f) => (f.endsWith(".ts") || f.endsWith(".css")) && !f.endsWith(".test.ts"))
    .reduce((m, f) => Math.max(m, statSync(join(DESKTOP, "renderer", f)).mtimeMs), 0);
  if (existsSync(bundle) && statSync(bundle).mtimeMs >= newest) return;
  log("renderer bundle missing or stale: bun run build-renderer");
  const r = spawnSync(process.execPath, ["run", "build-renderer"], { cwd: DESKTOP, stdio: "inherit" });
  assert(r.status === 0, "bun run build-renderer failed");
}

/** start_qa_fleet.mjs with the fake gh first on PATH and its state folder (both pass through to the engine). */
function startEngine(ghBin, ghState) {
  const env = { ...process.env, QA_FAKE_GH_STATE: ghState };
  const key = Object.keys(env).find((k) => k.toUpperCase() === "PATH") ?? "PATH";
  env[key] = `${ghBin}${delimiter}${env[key] ?? ""}`;
  return new Promise((ok, fail) => {
    const child = spawn(process.execPath, [join(DESKTOP, "scripts", "fleet_demo", "start_qa_fleet.mjs"), String(ENGINE_PORT)], {
      cwd: REPO, env, stdio: ["ignore", "pipe", "pipe"], detached: process.platform !== "win32",
    });
    let out = "";
    const timer = setTimeout(() => { killTree(child); fail(new Error(`the QA engine was not ready in 180 s:\n${out}`)); }, 180_000);
    child.stdout.on("data", (b) => { out += b.toString(); if (out.includes("QA fleet engine ready")) { clearTimeout(timer); ok(child); } });
    child.stderr.on("data", (b) => { out += b.toString(); });
    child.on("exit", (code) => { clearTimeout(timer); fail(new Error(`the QA engine exited (${code}):\n${out}`)); });
  });
}

function browserPath() {
  if (process.env.LUCID_DEMO_CHROME) return process.env.LUCID_DEMO_CHROME;
  const pf = process.env.ProgramFiles ?? "C:/Program Files";
  const pf86 = process.env["ProgramFiles(x86)"] ?? "C:/Program Files (x86)";
  const local = process.env.LOCALAPPDATA ?? "";
  const list = [
    join(pf, "Google", "Chrome", "Application", "chrome.exe"), join(pf86, "Google", "Chrome", "Application", "chrome.exe"),
    join(local, "Google", "Chrome", "Application", "chrome.exe"),
    join(pf, "Microsoft", "Edge", "Application", "msedge.exe"), join(pf86, "Microsoft", "Edge", "Application", "msedge.exe"),
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", "/usr/bin/google-chrome", "/usr/bin/chromium", "/usr/bin/chromium-browser",
  ];
  const hit = list.find((p) => p && existsSync(p));
  assert(hit, "no Chrome or Edge found: set LUCID_DEMO_CHROME");
  return hit;
}

function startBrowser(url, profile) {
  const args = [
    `--remote-debugging-port=${CDP_PORT}`, `--user-data-dir=${profile}`, "--no-first-run", "--no-default-browser-check",
    "--disable-background-timer-throttling", "--disable-renderer-backgrounding", "--window-size=1640,1160",
    ...(process.env.LUCID_DEMO_HEADLESS === "1" ? ["--headless=new"] : []), url,
  ];
  return spawn(browserPath(), args, { stdio: "ignore", detached: process.platform !== "win32" });
}

async function connectBrowser(puppeteer) {
  let last;
  for (let i = 0; i < 60; i++) {
    try { return await puppeteer.connect({ browserURL: `http://127.0.0.1:${CDP_PORT}`, defaultViewport: null, protocolTimeout: 180_000 }); } catch (e) { last = e; await pause(500); }
  }
  throw new Error(`could not attach over CDP: ${last?.message ?? last}`);
}

/** A work repo on feat/greet-<size> with one staged change, over a bare remote that has main; plus a second clone. */
function makeRepo(size) {
  const root = mkdtempSync(join(tmpdir(), `lucid-gitpush-demo-${size}-`));
  const bare = join(root, "remote.git");
  const dir = join(root, "work");
  const other = join(root, "other");
  const git = (cwd, ...args) => execFileSync("git", args, { cwd, encoding: "utf8" }).trim();
  // A config write while the engine's host git reads this repository waits its turn: on Windows host_git holds
  // .git/config against writes for the length of each read (ADR-0783 amendment), as a person's own git would see.
  const gitWrite = (cwd, ...args) => {
    for (let i = 0; ; i++) {
      try { return git(cwd, ...args); } catch (e) {
        if (i >= 40 || !/could not (write|lock) config file|Permission denied/i.test(String(e?.stderr ?? e?.message ?? e))) throw e;
        Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 150);
      }
    }
  };
  const ident = (cwd) => { git(cwd, "config", "user.name", "Lucid QA"); git(cwd, "config", "user.email", "qa@example.invalid"); git(cwd, "config", "commit.gpgsign", "false"); };
  git(root, "init", "-q", "--bare", "-b", "main", bare);
  git(root, "init", "-q", "-b", "main", dir);
  ident(dir);
  mkdirSync(join(dir, "src"));
  writeFileSync(join(dir, "src", "greet.js"), "export const greet = (name) => `Hello, ${name}`;\n");
  git(dir, "add", "-A");
  git(dir, "commit", "-q", "-m", "greet");
  git(dir, "remote", "add", "origin", bare);
  git(dir, "push", "-q", "-u", "origin", "main");
  git(root, "clone", "-q", bare, other);
  ident(other);
  const branch = `feat/greet-${size}`;
  git(dir, "checkout", "-q", "-b", branch);
  writeFileSync(join(dir, "src", "greet.js"), "export const greet = (name) => `Hello, ${name.trim()}`;\n");
  git(dir, "add", "src/greet.js");
  return { root, dir, bare, other, branch, git, gitWrite };
}

/** The engine's UI token (in the served page) and a JSON caller. */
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

/** What the stubbed gh recorded for `pr create` on this head branch, or null. */
function ghCreated(stateDir, head) {
  for (const f of readdirSync(stateDir).filter((n) => n.endsWith(".json"))) {
    const c = JSON.parse(readFileSync(join(stateDir, f), "utf8"))?.created;
    if (c?.head === head) return c;
  }
  return null;
}

async function run(page, base, ghState) {
  mkdirSync(OUT, { recursive: true });
  const api = await engineApi(base);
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
  const press = async (label, sel, ms = 20_000) => {
    const at = await until(() => page.evaluate((s) => {
      const el = document.querySelector(s);
      if (!el || el.closest("[hidden]") || el.disabled) return null;
      el.scrollIntoView({ block: "nearest", inline: "nearest" });
      const r = el.getBoundingClientRect();
      if (!r.width || !r.height) return null;
      const x = r.left + r.width / 2, y = r.top + r.height / 2;
      const hit = document.elementFromPoint(x, y);
      return { x, y, top: !!hit && el.contains(hit), under: hit ? `${hit.tagName.toLowerCase()}.${String(hit.className?.baseVal ?? hit.className ?? "").split(" ")[0]}` : "none" };
    }, sel), `${label}: ${sel} never showed`, ms);
    assert(at.top, `${label}: ${sel} is covered by ${at.under}`);
    await page.mouse.click(at.x, at.y);
  };
  const text = (sel) => page.evaluate((s) => { const n = document.querySelector(`.gitai ${s}`); return n && !n.closest("[hidden]") ? (n.textContent || "").trim() : ""; }, sel);
  const shown = (sel) => page.evaluate((s) => { const n = document.querySelector(`.gitai ${s}`); return !!n && !n.closest("[hidden]"); }, sel);
  const focused = (sel) => page.evaluate((s) => { const e = document.querySelector(s); return !!e && document.activeElement === e; }, sel);
  const audit = async (label, stage) => {
    const boxes = await page.evaluate(auditBoxes, ".popover .gitai", MIN_GAP);
    assert(boxes.length === 0, `${label} ${stage}: auditBoxes on the commit panel:\n${boxes.join("\n")}`);
  };

  const cdp = await page.target().createCDPSession();
  const results = [];
  const lanes = [];
  const repos = [];
  try {
    for (const size of SIZES) {
      const label = size.name;
      const repo = makeRepo(label);
      repos.push(repo);
      const spawned = await api("/api/fleet/spawn", { cwd: repo.dir, name: `Push QA ${label}` });
      const laneId = spawned?.data?.lane?.id ?? "";
      assert(laneId, `${label}: the agent did not start in the temp repo: ${JSON.stringify(spawned?.data ?? spawned)}`);
      lanes.push(laneId);
      await page.reload({ waitUntil: "domcontentloaded" });
      await page.waitForSelector("#input", { timeout: 60_000 });
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 0, mobile: false });
      await pause(700);
      await clearGates();
      const card = `.fleet-card[data-lane="${laneId}"]`;
      if (!(await page.evaluate(() => (document.querySelector("#fleetGrid")?.getBoundingClientRect().width ?? 0) > 0))) await press(label, "#ctFleet");
      await until(() => page.$(card), `${label}: the agent's card never showed`);

      // 1. Changes > Commit opens the panel
      const changes = `${card} [data-fleet-changes]`;
      const openPanel = async () => {
        await press(label, changes);
        await until(() => page.$(".dnr-panel"), `${label}: Changes did not open Review changes`, 5000);
        await press(label, ".dnr-panel [data-dnr-commit]");
        await until(() => page.$(`.popover .gitai[data-gitai="${laneId}"]`), `${label}: Commit did not open the commit panel`, 5000);
      };
      await openPanel();
      await until(async () => (await text("[data-gitai-staged]")) === "1 staged file", `${label}: the panel does not list the staged file`);
      await until(async () => !/^Reading/.test(await text("[data-gitpush-state]")), `${label}: the Push section never settled`);
      await audit(label, "open");
      await page.screenshot({ path: `${OUT}/${label}-1-open.png` });

      // 2. type the message and commit
      await press(label, ".gitai [data-gitai-msg]");
      await page.keyboard.type(MESSAGE);
      await press(label, ".gitai [data-gitai-commit]");
      await until(async () => /^Committed /.test(await text("[data-gitai-note]")), `${label}: the commit did not go through`, 60_000);
      const head = repo.git(repo.dir, "rev-parse", "HEAD");
      await until(() => shown("[data-gitpush-push]"), `${label}: Push did not appear after the commit`);
      const before = await text("[data-gitpush-state]");
      assert(before.includes(repo.branch) && /not on origin yet/.test(before), `${label}: the Push section does not say the branch is not on origin: ${before}`);
      assert(!(await shown("[data-gitpush-force]")), `${label}: Force push is offered for a branch with no upstream`);
      const where = await text("[data-gitpush-where]");
      assert(/^Pushes to /.test(where) && where.includes("remote.git"), `${label}: the Push section does not show where the push goes: ${where}`);
      await audit(label, "committed");

      // 2b. an agent repoints origin's push address after the panel read it: Push is refused, nothing goes anywhere
      const elsewhere = join(repo.root, "elsewhere.git");
      repo.git(repo.root, "init", "-q", "--bare", "-b", "main", elsewhere);
      repo.gitWrite(repo.dir, "config", "remote.origin.pushurl", elsewhere);
      await press(label, ".gitai [data-gitpush-push]");
      const moved = await until(async () => { const t = await text("[data-gitpush-note]"); return /address changed/.test(t) ? t : null; }, `${label}: a push to a repointed remote was not refused`, 30_000);
      assert(moved.includes("elsewhere.git"), `${label}: the refusal does not name the new address: ${moved}`);
      await until(async () => (await text("[data-gitpush-where]")).includes("elsewhere.git"), `${label}: the section does not show the new address`);
      const warn = await page.evaluate(() => { const n = document.querySelector(".gitai [data-gitpush-state]"); return { t: (n?.textContent ?? "").trim(), tone: n?.getAttribute("data-tone") ?? "" }; });
      assert(/address changed/.test(warn.t) && warn.tone === "bad", `${label}: the section does not call out the changed address: ${JSON.stringify(warn)}`);
      for (const b of [repo.bare, elsewhere]) assert(spawnSync("git", ["rev-parse", "--verify", "-q", `refs/heads/${repo.branch}`], { cwd: b }).status !== 0, `${label}: the refused push reached ${b}`);
      await audit(label, "address changed");
      await page.screenshot({ path: `${OUT}/${label}-1b-address-changed.png` });
      repo.gitWrite(repo.dir, "config", "--unset", "remote.origin.pushurl");
      await page.$eval(".gitai [data-gitai-msg]", (m) => m.focus());
      await page.keyboard.press("Escape");
      await until(async () => !(await page.$(".popover .gitai")), `${label}: Escape did not close the panel`, 3000);
      await press(label, ".dnr-panel [data-dnr-commit]");
      await until(() => page.$(`.popover .gitai[data-gitai="${laneId}"]`), `${label}: Commit did not reopen the panel`, 5000);
      await until(async () => (await text("[data-gitpush-where]")).includes("remote.git") && (await shown("[data-gitpush-push]")), `${label}: the section did not return to origin's own address`);

      // 3. Push sets the upstream; the remote has the commit
      await press(label, ".gitai [data-gitpush-push]");
      const pushed = await until(async () => { const t = await text("[data-gitpush-note]"); return /^Pushed /.test(t) ? t : null; }, `${label}: Push did not report success`, 60_000);
      assert(repo.git(repo.bare, "rev-parse", `refs/heads/${repo.branch}`) === head, `${label}: the remote does not have the commit`);
      const upstream = repo.git(repo.dir, "rev-parse", "--abbrev-ref", `${repo.branch}@{upstream}`);
      assert(upstream === `origin/${repo.branch}`, `${label}: the upstream is ${upstream}, not origin/${repo.branch}`);
      assert(/Up to date with/.test(await text("[data-gitpush-state]")), `${label}: after the push the section does not say up to date`);
      assert(!(await shown("[data-gitpush-push]")), `${label}: Push is still offered with nothing to push`);
      await audit(label, "pushed");
      await page.screenshot({ path: `${OUT}/${label}-2-pushed.png` });

      // 4. Create PR: form, Draft with AI, edit, create
      await until(async () => /no pull request/i.test(await text("[data-gitai-pr]")), `${label}: the GitHub section does not say there is no pull request`, 40_000);
      await press(label, ".gitai [data-gitpr-open]", 40_000);
      await until(() => shown("[data-gitpr-form]"), `${label}: Create PR did not open the form`, 10_000);
      assert(await focused(".gitai [data-gitpr-title]"), `${label}: focus did not move into the form's title`);
      const form = await page.evaluate(() => ({ base: document.querySelector(".gitai [data-gitpr-base]")?.value, draft: document.querySelector(".gitai [data-gitpr-draft]")?.checked }));
      assert(form.base === "main" && form.draft === true, `${label}: the form did not start on base main with Draft ticked: ${JSON.stringify(form)}`);
      await audit(label, "form");
      await press(label, ".gitai [data-gitpr-ai]");
      const drafted = await until(() => page.evaluate(() => { const v = document.querySelector(".gitai [data-gitpr-title]")?.value ?? ""; return v.trim() ? v : null; }), `${label}: Draft with AI did not fill the title`, 90_000);
      assert(drafted === PR_TITLE, `${label}: the title is not the scripted model reply: ${JSON.stringify(drafted)}`);
      const draftedBody = await page.$eval(".gitai [data-gitpr-body]", (b) => b.value);
      assert(draftedBody.length > 20, `${label}: Draft with AI did not fill the description`);
      assert(ghCreated(ghState, repo.branch) === null, `${label}: Draft with AI sent something to gh`);
      await press(label, ".gitai [data-gitpr-title]");
      await page.keyboard.press("End");
      await page.keyboard.type(" (QA)");
      await audit(label, "drafted");
      await page.screenshot({ path: `${OUT}/${label}-3-pr-form.png` });
      await press(label, ".gitai [data-gitpr-submit]");
      const linkText = await until(async () => { const t = await text("[data-gitpr-note]"); return t.includes(PR_URL) ? t : null; }, `${label}: the pull request link never showed`, 60_000);
      const created = ghCreated(ghState, repo.branch);
      assert(created, `${label}: gh pr create was not run`);
      assert(created.draft === true && created.base === "main" && created.head === repo.branch, `${label}: gh pr create got the wrong arguments: ${JSON.stringify(created.args)}`);
      assert(created.title === `${PR_TITLE} (QA)`, `${label}: the PR title is not the edited one: ${created.title}`);
      assert(created.body === draftedBody, `${label}: the PR body is not the description shown`);
      await until(async () => /^Pull request #7: /.test(await text("[data-gitai-pr]")), `${label}: the GitHub section did not switch to the new pull request`, 40_000);
      assert(await shown("[data-gitai-pr-acts]"), `${label}: the new pull request's send buttons are not shown`);
      assert(!(await shown("[data-gitpr-acts]")), `${label}: Create PR is still offered for a branch that has one`);
      await audit(label, "pr created");
      await page.screenshot({ path: `${OUT}/${label}-4-pr-created.png` });

      // 5. main diverges: Pull first, no force push for the default branch
      writeFileSync(join(repo.other, "NOTES.md"), "theirs\n");
      repo.git(repo.other, "add", "NOTES.md");
      repo.git(repo.other, "commit", "-q", "-m", "Their change");
      repo.git(repo.other, "push", "-q", "origin", "main");
      const theirs = repo.git(repo.bare, "rev-parse", "refs/heads/main");
      repo.git(repo.dir, "checkout", "-q", "main");
      repo.git(repo.dir, "fetch", "-q", "origin");
      writeFileSync(join(repo.dir, "MINE.md"), "mine\n");
      repo.git(repo.dir, "add", "MINE.md");
      repo.git(repo.dir, "commit", "-q", "-m", "My change");
      await page.$eval(".gitai [data-gitai-msg]", (m) => m.focus());
      await page.keyboard.press("Escape");
      await until(async () => !(await page.$(".popover .gitai")), `${label}: Escape did not close the panel`, 3000);
      assert(await page.$(".dnr-panel"), `${label}: the first Escape closed the dialog too`);
      assert(await focused(".dnr-panel [data-dnr-commit]"), `${label}: closing the panel did not return focus to Commit`);
      await press(label, ".dnr-panel [data-dnr-commit]");
      await until(() => page.$(`.popover .gitai[data-gitai="${laneId}"]`), `${label}: Commit did not reopen the panel`, 5000);
      const behind = await until(async () => { const t = await text("[data-gitpush-state]"); return /Pull first/.test(t) ? t : null; }, `${label}: the Push section does not say Pull first for a branch behind origin/main`);
      assert(/never offered for main/.test(behind), `${label}: the section does not say force push is never offered for main: ${behind}`);
      assert(!(await shown("[data-gitpush-push]")) && !(await shown("[data-gitpush-force]")), `${label}: Push or Force push is offered on a diverged main`);
      const st = await api("/api/git-push/state", { laneId });
      const lease = st?.data?.upstream?.sha ?? "";
      assert(lease === theirs, `${label}: the engine does not show origin/main at the remote's commit`);
      const p = await api("/api/git-push/push", { laneId });
      assert(p?.ok === false && /Pull first/.test(p.error), `${label}: a push of a branch behind its upstream was not refused with Pull first: ${JSON.stringify(p)}`);
      const f = await api("/api/git-push/force", { laneId, lease });
      assert(f?.ok === false && /default branch/.test(f.error), `${label}: a force push to main was not refused: ${JSON.stringify(f)}`);
      assert(repo.git(repo.bare, "rev-parse", "refs/heads/main") === theirs, `${label}: the remote's main moved`);
      await audit(label, "behind");
      await page.screenshot({ path: `${OUT}/${label}-5-main-behind.png` });
      results.push({ size: label, pushed, upstream, pr: linkText, title: created.title, draft: created.draft, base: created.base, behind, force: f.error });

      // 6. Esc closes the topmost layer only, and focus goes back to what opened it
      await page.$eval(".gitai [data-gitai-msg]", (m) => m.focus());
      await page.keyboard.press("Escape");
      await until(async () => !(await page.$(".popover .gitai")), `${label}: Escape did not close the panel`, 3000);
      assert(await focused(".dnr-panel [data-dnr-commit]"), `${label}: closing the panel did not return focus to Commit`);
      await page.keyboard.press("Escape");
      await until(async () => !(await page.$(".dnr-panel")), `${label}: the second Escape did not close the dialog`, 3000);
      assert(await focused(changes), `${label}: closing the dialog did not return focus to the Changes button`);
    }
  } finally {
    await cdp.send("Emulation.clearDeviceMetricsOverride").catch(() => {});
    await cdp.detach().catch(() => {});
    for (const laneId of lanes) await api("/api/fleet/stop", { laneId }).catch(() => {});
    for (const r of repos) {
      try { rmSync(r.root, { recursive: true, force: true, maxRetries: 10, retryDelay: 500 }); } catch (e) { console.error(`cleanup: ${r.root} not removed (${e.code ?? e.message})`); }
    }
  }
  return results;
}

const ghRoot = mkdtempSync(join(tmpdir(), `lucid-qa-gitpush-gh-${ENGINE_PORT}-`));
const ghState = join(ghRoot, "state");
mkdirSync(ghState, { recursive: true });
const profile = mkdtempSync(join(tmpdir(), `lucid-qa-gitpush-browser-${CDP_PORT}-`));
let engine = null;
let chrome = null;
let browser = null;
let failed = false;
try {
  ensureRendererBundle();
  engine = await startEngine(buildFakeGh(join(ghRoot, "shim"), REPO, "fake_gh_pr_cli.ts"), ghState);
  const fleet = JSON.parse(readFileSync(join(tmpdir(), `lucid-qa-fleet-${ENGINE_PORT}`, "fleet.json"), "utf8"));
  const js = await (await fetch(`${fleet.url}app.js`)).text();
  assert(js.includes("data-gitpush-push") && js.includes("/api/git-push/"), "the served /app.js does not carry Push and Create PR: rebuild the renderer");
  log("served /app.js carries Push and Create PR");
  chrome = startBrowser(fleet.url, profile);
  const { default: puppeteer } = await import("puppeteer-core");
  browser = await connectBrowser(puppeteer);
  let page = null;
  for (let i = 0; i < 40 && !page; i++) {
    page = (await browser.pages()).find((p) => p.url().startsWith(fleet.url)) ?? null;
    if (!page) await pause(500);
  }
  assert(page, "the QA page did not open");
  const errors = [];
  page.on("pageerror", (err) => errors.push(String(err?.message ?? err)));
  await page.waitForSelector("#ctFleet", { timeout: 60000 });
  console.log(JSON.stringify(await run(page, fleet.url, ghState), null, 2));
  assert(errors.length === 0, `page errors:\n  ${errors.join("\n  ")}`);
  log("PASS: commit, Push (upstream set, the remote has the commit), Create PR with Draft with AI and an edited title (one gh pr create, draft, base main, link shown, the GitHub section switched to the PR), and a diverged main refused with Pull first and no force push, wide and narrow.");
} catch (e) {
  failed = true;
  console.error("[gitpush-1] FAIL:", e instanceof Error ? e.message : e);
} finally {
  if (process.env.LUCID_DEMO_KEEP === "1") {
    log(`kept running: engine http://127.0.0.1:${ENGINE_PORT}/ , browser CDP http://127.0.0.1:${CDP_PORT}`);
    await browser?.disconnect().catch(() => {});
  } else {
    await browser?.close().catch(() => {});
    killTree(chrome);
    killTree(engine);
    await pause(1000);
    for (const dir of [ghRoot, profile]) { try { rmSync(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 300 }); } catch { /* a browser file still held */ } }
  }
}
process.exit(failed ? 1 : 0);
