// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_wtsetup_1.mjs
//
// P-WTSETUP.1 (ADR-0787): real-UI proof of worktree setup commands and the Worktrees list (Settings > Workspace card >
// "Agent worktrees" disclosure), on an ISOLATED QA engine (the scripted fake agent over a sample git workspace). With
// real mouse input:
//   1. the workspace gets a `.lucid/worktree-setup.json` whose one command writes a marker file;
//   2. an agent spawned in its own worktree BEFORE approval does not run it: its setup is "blocked", no marker;
//   3. Settings > Workspace & profile > Workspace (header clicked open) holds "Agent worktrees" collapsed; then the
//      blocked agent's Fleet card chip "setup needs approval" > "Open Settings, Agent worktrees" lands on it: Workspace
//      card open, disclosure open, its summary focused, in view and topmost at its center. It shows the repository's
//      list as not approved; Approve is the topmost element at its center (document.elementFromPoint) and a real click
//      approves it;
//   4. Retry on that worktree's row runs the setup: the marker appears in that worktree;
//   5. a second agent spawned AFTER approval runs it by itself: the marker appears in its worktree, and
//      /api/fleet/status reports its setup ok;
//   6. auditBoxes (demo_p_spacing_1.mjs) passes on the Workspace card with the disclosure open, in the Settings window
//      and side panel layouts;
//   7. Remove on the second worktree's row, then Remove in the confirm dialog (both topmost at their centers): the
//      row leaves the list, the folder is gone, and its agent was stopped.
//
// Boot mode (default): builds the renderer bundle if it is stale, starts
// `bun desktop/scripts/fleet_demo/start_qa_fleet.mjs <port>` (temp HOME and data root, wiped at start) and an isolated
// Chrome or Edge profile with remote debugging, runs, then stops both. Ports: LUCID_DEMO_PORT (default 7837) and
// LUCID_DEMO_CDP_PORT (default 9347). LUCID_DEMO_KEEP=1 leaves them running.
// Attach mode: LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> (or LUCID_DEMO_CDP_URL=ws://...) and
// LUCID_DEMO_URL=http://127.0.0.1:<port>/ of an already running isolated QA engine and browser. Never a user's
// working session: this writes a file into the engine's current workspace and removes worktrees.
//
// Run: node desktop/scripts/demo_p_wtsetup_1.mjs

import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO = resolve(HERE, "..", "..");
const DESKTOP = join(REPO, "desktop");
const MARKER = ".wtsetup-marker";
/** One command that means the same in cmd.exe and /bin/sh. */
const MARKER_CMD = `echo wtsetup-ok> ${MARKER}`;

const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (c, m) => { if (!c) throw new Error(m); };
const log = (...a) => console.log("[wtsetup-1]", ...a);
const samePath = (a, b) => resolve(a).toLowerCase() === resolve(b).toLowerCase();

// ------------------------------------------------------------------------------------------ boot (isolated)

function killTree(child) {
  if (!child || child.exitCode !== null) return;
  if (process.platform === "win32") spawnSync("taskkill", ["/pid", String(child.pid), "/T", "/F"], { stdio: "ignore" });
  else { try { process.kill(-child.pid, "SIGTERM"); } catch { child.kill("SIGTERM"); } }
}

function ensureRendererBundle() {
  const bundle = join(DESKTOP, "renderer", "app.bundle.js");
  const newest = readdirSync(join(DESKTOP, "renderer")).filter((f) => (f.endsWith(".ts") && !f.endsWith(".test.ts")) || f.endsWith(".css"))
    .reduce((m, f) => Math.max(m, statSync(join(DESKTOP, "renderer", f)).mtimeMs), 0);
  if (existsSync(bundle) && statSync(bundle).mtimeMs >= newest) return;
  log("renderer bundle missing or stale: bun run build-renderer");
  const r = spawnSync("bun", ["run", "build-renderer"], { cwd: DESKTOP, stdio: "inherit", shell: process.platform === "win32" });
  assert(r.status === 0, "bun run build-renderer failed");
}

function startEngine(port) {
  const { promise, resolve: ok, reject: fail } = Promise.withResolvers();
  const child = spawn("bun", [join(DESKTOP, "scripts", "fleet_demo", "start_qa_fleet.mjs"), String(port)], {
    cwd: REPO, stdio: ["ignore", "pipe", "pipe"], detached: process.platform !== "win32",
  });
  let out = "";
  const timer = setTimeout(() => { killTree(child); fail(new Error(`the QA engine was not ready in 180 s:\n${out}`)); }, 180_000);
  child.stdout.on("data", (b) => { out += b.toString(); if (out.includes("QA fleet engine ready")) { clearTimeout(timer); ok(child); } });
  child.stderr.on("data", (b) => { out += b.toString(); });
  child.on("exit", (code) => { clearTimeout(timer); fail(new Error(`the QA engine exited (${code}):\n${out}`)); });
  return promise;
}

function browserPath() {
  if (process.env.LUCID_DEMO_CHROME) return process.env.LUCID_DEMO_CHROME;
  const pf = process.env.ProgramFiles ?? "C:/Program Files";
  const pf86 = process.env["ProgramFiles(x86)"] ?? "C:/Program Files (x86)";
  const local = process.env.LOCALAPPDATA ?? "";
  const hit = [
    join(pf, "Google", "Chrome", "Application", "chrome.exe"), join(pf86, "Google", "Chrome", "Application", "chrome.exe"),
    join(local, "Google", "Chrome", "Application", "chrome.exe"),
    join(pf, "Microsoft", "Edge", "Application", "msedge.exe"), join(pf86, "Microsoft", "Edge", "Application", "msedge.exe"),
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", "/usr/bin/google-chrome", "/usr/bin/chromium", "/usr/bin/chromium-browser",
  ].find((p) => p && existsSync(p));
  assert(hit, "no Chrome or Edge found: set LUCID_DEMO_CHROME");
  return hit;
}

function startBrowser(cdpPort, url) {
  const profile = mkdtempSync(join(tmpdir(), `lucid-qa-wtsetup-browser-${cdpPort}-`));
  return spawn(browserPath(), [
    `--remote-debugging-port=${cdpPort}`, `--user-data-dir=${profile}`, "--no-first-run", "--no-default-browser-check",
    "--disable-background-timer-throttling", "--disable-renderer-backgrounding", "--window-size=1500,980",
    ...(process.env.LUCID_DEMO_HEADLESS === "1" ? ["--headless=new"] : []), url,
  ], { stdio: "ignore", detached: process.platform !== "win32" });
}

async function connectBrowser(puppeteer, opts) {
  let last;
  for (let i = 0; i < 60; i++) {
    try { return await puppeteer.connect({ ...opts, defaultViewport: null }); } catch (e) { last = e; await pause(500); }
  }
  throw new Error(`could not attach over CDP: ${last?.message ?? last}`);
}

// ------------------------------------------------------------------------------------------ engine API

async function engineToken(origin) {
  const html = await (await fetch(`${origin}/`)).text();
  const token = /<meta name="lucid-token" content="([^"]+)"/.exec(html)?.[1];
  assert(token, "the engine page carries no token (is this an isolated QA engine in a browser dev run?)");
  return token;
}

function api(origin, token) {
  return async (path, body) => {
    const res = await fetch(`${origin}${path}`, body === undefined
      ? { headers: { "x-lucid-token": token } }
      : { method: "POST", headers: { "x-lucid-token": token, "content-type": "application/json" }, body: JSON.stringify(body) });
    const j = await res.json();
    assert(j?.ok === true, `${path}: ${j?.error ?? res.status}`);
    return j.data;
  };
}

async function waitFor(what, fn, ms = 60_000) {
  const until = Date.now() + ms;
  let last;
  while (Date.now() < until) {
    last = await fn();
    if (last) return last;
    await pause(400);
  }
  throw new Error(`timed out waiting for ${what}`);
}

// ------------------------------------------------------------------------------------------ page helpers

async function passGates(page) {
  const sels = ["#roleGateSkip", "#emailGateSkip", "#govGate [data-gov='no']", "#provChoice [data-prov='later']", "[data-coach-skip]"];
  let quiet = 0;
  for (let i = 0; i < 80 && quiet < 6; i++) {
    let hit = false;
    for (const s of sels) {
      const h = await page.$(s);
      if (h && (await h.evaluate((n) => n.getClientRects().length > 0).catch(() => false))) { await h.click().catch(() => {}); hit = true; await pause(500); }
    }
    quiet = hit ? 0 : quiet + 1;
    await pause(400);
  }
}

async function dismissToasts(page) {
  for (const b of await page.$$("#toasts .toast [aria-label^=dismiss i]")) await b.click().catch(() => {});
  await pause(250);
}

/** Scroll the control into view, prove it is the topmost element at its center, and click it there with the mouse.
 *  `rowPath` scopes the selector to one worktree row. */
async function clickTopmost(page, sel, label, rowPath = null) {
  const at = await page.evaluate((s, path) => {
    const scope = path ? [...document.querySelectorAll("[data-wts-path]")].find((r) => r.dataset.wtsPath.toLowerCase() === path.toLowerCase()) : document;
    const node = scope?.querySelector(s);
    if (!node) return null;
    node.scrollIntoView({ block: "center" });
    const r = node.getBoundingClientRect();
    const x = r.left + r.width / 2, y = r.top + r.height / 2;
    const top = document.elementFromPoint(x, y);
    const hit = !!top && (top === node || node.contains(top));
    const cover = top ? `${top.tagName.toLowerCase()}${top.id ? `#${top.id}` : ""}.${[...top.classList].join(".")}` : "nothing";
    return { x, y, hit, cover, w: r.width, h: r.height };
  }, sel, rowPath);
  assert(at, `${label}: no element matches ${sel}`);
  assert(at.w > 0 && at.h > 0, `${label}: it is not laid out`);
  assert(at.hit, `${label}: ${at.cover} sits on top of it at its center`);
  await page.mouse.click(at.x, at.y);
  return at;
}

const DISC = "#setBody details[data-wts-disc]";

/** Settings > Workspace & profile with real clicks, the Workspace card opened by its header; the Agent worktrees
 *  disclosure inside it must start collapsed (advanced controls stay behind a disclosure, UX checklist item 9). */
async function checkDisclosureCollapsed(page) {
  const open = await page.evaluate(() => document.body.classList.contains("set-open"));
  if (!open) await clickTopmost(page, '.rail-btn[data-rail="settings"]', "the Settings rail button");
  await page.waitForSelector('#settings .set-nav-it[data-set-cat="workspace"]', { visible: true, timeout: 8000 });
  await clickTopmost(page, '#settings .set-nav-it[data-set-cat="workspace"]', "the Workspace & profile category");
  await page.waitForSelector('#setBody [data-sec="workspace"] > [data-setcard="workspace"]', { visible: true, timeout: 8000 });
  const expanded = await page.$eval('#setBody [data-sec="workspace"]', (c) => c.classList.contains("open"));
  if (!expanded) await clickTopmost(page, '[data-sec="workspace"] > [data-setcard="workspace"]', "the Workspace card header");
  await page.waitForSelector(`${DISC} > summary`, { visible: true, timeout: 10_000 });
  assert(!(await page.$eval(DISC, (d) => d.open)), "Agent worktrees is open on a first visit; it must start collapsed");
  assert(!(await page.$('#setBody [data-sec="repository"]')), "the retired Repository card is still rendered");
  await page.keyboard.press("Escape");
  await waitFor("Settings to close", () => page.evaluate(() => !document.body.classList.contains("set-open")), 5000);
}

/** The blocked agent's Fleet card chip > "Open Settings, Agent worktrees", with real clicks, lands on the disclosure:
 *  Settings on Workspace & profile, the Workspace card open, the disclosure open, its summary focused, inside the
 *  Settings body's view and topmost at its center, in front of the Fleet (UX checklist item 2). */
async function openFromSetupChip(page, laneId) {
  const fleetShown = () => page.evaluate(() => { const g = document.querySelector("#fleetGrid"); return !!g && !g.closest("[hidden]") && g.getClientRects().length > 0; });
  const openedFleet = !(await fleetShown());
  if (openedFleet) {
    await page.evaluate(() => localStorage.setItem("lucid.fleetHome.v1", "grid"));
    await clickTopmost(page, "#ctFleet", "the Fleet button");
    await waitFor("the Fleet grid", fleetShown, 8000);
  }
  const chip = `#fleetGrid .fleet-card[data-lane="${laneId}"] [data-fleet-setup]`;
  await waitFor("the blocked agent's setup chip", () => page.evaluate((s) => { const c = document.querySelector(s); return !!c && !c.hidden && c.textContent === "setup needs approval"; }, chip), 15_000);
  await clickTopmost(page, chip, "the setup chip");
  await page.waitForSelector('[data-wts-chip="settings"]', { visible: true, timeout: 5000 });
  await clickTopmost(page, '[data-wts-chip="settings"]', "Open Settings, Agent worktrees");
  await waitFor("the chip's Open Settings to land on Agent worktrees", () => page.evaluate((sel) => {
    const cat = document.querySelector('#setBody .set-cat[data-cat="workspace"]');
    const card = document.querySelector('#setBody [data-sec="workspace"]');
    const d = document.querySelector(sel);
    const sum = d?.querySelector("summary");
    const body = document.querySelector("#settings .set-body");
    if (!document.body.classList.contains("set-open") || !cat || cat.hidden || !card?.classList.contains("open") || !d?.open || !sum || !body) return false;
    const r = sum.getBoundingClientRect(), b = body.getBoundingClientRect();
    if (r.top < b.top - 1 || r.bottom > b.bottom + 1) return false;
    const top = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
    return !!top && (top === sum || sum.contains(top)) && document.activeElement === sum;
  }, DISC), 8000);
  return openedFleet;
}

/** The worktree rows the disclosure shows now. */
const cardRows = (page) => page.$$eval(`${DISC} [data-wts-path]`, (rows) => rows.map((r) => r.dataset.wtsPath));

async function auditCard(page, layout) {
  await page.$eval(DISC, (c) => c.scrollIntoView({ block: "start" }));
  await pause(250);
  const steps = await page.$eval(DISC, (c) => Math.max(1, Math.ceil(c.getBoundingClientRect().height / (document.querySelector("#settings .set-body").clientHeight * 0.8))));
  const problems = [];
  for (let s = 0; s < steps; s++) {
    await page.$eval("#settings .set-body", (b, s) => {
      const c = b.querySelector("details[data-wts-disc]");
      if (c) b.scrollTop += c.getBoundingClientRect().top - b.getBoundingClientRect().top + s * b.clientHeight * 0.8 - 8;
    }, s);
    await pause(150);
    for (const p of await page.evaluate(auditBoxes, "#settings .set-body", MIN_GAP)) problems.push(`${layout} part ${s + 1}: ${p}`);
  }
  return problems;
}

// ------------------------------------------------------------------------------------------ the proof

export async function verifyWorktreeSetup(page, origin, token) {
  const call = api(origin, token);
  const results = [];
  const list = await call("/api/worktrees");
  const repo = list.repos[0];
  assert(repo, "the engine lists no repository: its workspace must be a git repository");
  const root = repo.root;
  mkdirSync(join(root, ".lucid"), { recursive: true });
  writeFileSync(join(root, ".lucid", "worktree-setup.json"), `${JSON.stringify({ commands: [MARKER_CMD] }, null, 2)}\n`);
  await call("/api/worktrees/setup/revoke", { root }); // a re-run starts unapproved
  log(`repository ${root}: setup file written`);

  // 2. spawned before approval: blocked, nothing ran
  const a = await call("/api/fleet/spawn", { cwd: root, worktree: true, name: "wtsetup before" });
  assert(a.ok && a.worktree?.path && a.lane?.id, `the first worktree agent did not start: ${a.reason ?? JSON.stringify(a)}`);
  assert(a.worktree.setup?.state === "blocked", `an unapproved list must block the setup, got ${JSON.stringify(a.worktree.setup)}`);
  await pause(800);
  assert(!existsSync(join(a.worktree.path, MARKER)), "the unapproved command ran anyway");
  results.push("unapproved: blocked, no marker");
  // The first prompt waits for the setup: staged, not run, and the lane says why.
  const res = await fetch(`${origin}/api/fleet/prompt`, { method: "POST", headers: { "x-lucid-token": token, "content-type": "application/json" }, body: JSON.stringify({ laneId: a.lane.id, text: "run the tests" }) });
  const events = (await res.text()).split(/\r?\n/).filter(Boolean).map((l) => JSON.parse(l));
  assert(events.some((e) => e.type === "staged"), `the first prompt was not held: ${JSON.stringify(events)}`);
  const heldLane = (await call("/api/fleet/status")).lanes.find((l) => l.id === a.lane.id);
  assert(heldLane?.held && heldLane.queued.length === 1 && heldLane.turns === 0, `the lane does not hold its first prompt: ${JSON.stringify(heldLane)}`);
  results.push("first prompt held (staged) while setup needs approval");

  // 3. collapsed by default; the setup chip's Open Settings lands on it; approve there with a real click
  await passGates(page);
  await dismissToasts(page);
  await checkDisclosureCollapsed(page);
  results.push("Workspace card: Agent worktrees collapsed by default, no Repository card");
  const openedFleet = await openFromSetupChip(page, a.lane.id);
  results.push("setup chip > Open Settings: Workspace open, Agent worktrees open, focused, in view, topmost");
  await page.waitForSelector(`${DISC} [data-wts-approve]`, { visible: true, timeout: 10_000 });
  const listed = await page.$eval(`${DISC} .wts-cmds-list`, (n) => n.textContent ?? "");
  assert(listed.includes(MARKER_CMD), `the disclosure does not show the repository's command (${listed})`);
  await clickTopmost(page, "details[data-wts-disc] [data-wts-approve]", "Approve");
  await page.waitForSelector(`${DISC} [data-wts-revoke]`, { visible: true, timeout: 10_000 });
  const approved = (await call("/api/worktrees")).repos.find((r) => samePath(r.root, root));
  assert(approved?.setup.repo.approval === "approved", `the list is not approved after the click (${approved?.setup.repo.approval})`);
  results.push("Approve: topmost, approved");

  // 4. Retry on the first worktree's row runs it now
  await dismissToasts(page);
  await waitFor("the first worktree's row", async () => (await cardRows(page)).some((p) => samePath(p, a.worktree.path)), 15_000);
  const rowA = (await cardRows(page)).find((p) => samePath(p, a.worktree.path));
  await clickTopmost(page, "[data-wts-retry]", "Retry on the first worktree", rowA);
  await waitFor("the first worktree's setup to finish", async () => {
    const r = (await call("/api/worktrees")).repos.find((x) => samePath(x.root, root));
    const w = r?.worktrees.find((x) => samePath(x.path, a.worktree.path));
    assert(w?.setup?.state !== "failed", `the retried setup failed: ${w?.setup?.failure}`);
    return w?.setup?.state === "ok";
  });
  assert(existsSync(join(a.worktree.path, MARKER)), "Retry reported ok but the marker is missing");
  assert(/wtsetup-ok/.test(readFileSync(join(a.worktree.path, MARKER), "utf8")), "the marker does not hold what the command wrote");
  const releasedLane = (await call("/api/fleet/status")).lanes.find((l) => l.id === a.lane.id);
  assert(releasedLane && !releasedLane.held, "a successful Retry did not release the held prompt");
  results.push("Retry: setup ran, marker written, held prompt released");

  // 5. spawned after approval: runs by itself
  const b = await call("/api/fleet/spawn", { cwd: root, worktree: true, name: "wtsetup after" });
  assert(b.ok && b.worktree?.path && b.lane?.id, `the second worktree agent did not start: ${b.reason ?? JSON.stringify(b)}`);
  await waitFor("the second worktree's setup to finish", async () => {
    const lane = (await call("/api/fleet/status")).lanes.find((l) => l.id === b.lane.id);
    assert(lane?.setup?.state !== "failed" && lane?.setup?.state !== "blocked", `the approved setup did not run: ${JSON.stringify(lane?.setup)}`);
    return lane?.setup?.state === "ok";
  });
  assert(existsSync(join(b.worktree.path, MARKER)), "the approved command did not write its marker in the new worktree");
  results.push("approved spawn: setup ran by itself");

  // 6. spacing, both Settings layouts
  await waitFor("both worktrees in the disclosure (the open disclosure refreshes itself)", async () => (await cardRows(page)).length >= 2, 25_000);
  const problems = [];
  const startLayout = await page.$eval("#settings", (s) => s.dataset.layout);
  for (const want of ["window", "panel"]) {
    if (await page.$eval("#settings", (s) => s.dataset.layout) !== want) { await page.click("#setLayoutBtn"); await pause(500); }
    problems.push(...await auditCard(page, want));
  }
  if (await page.$eval("#settings", (s) => s.dataset.layout) !== startLayout) { await page.click("#setLayoutBtn"); await pause(500); }
  assert(!problems.length, `auditBoxes on the Workspace card with Agent worktrees open:\n  ${problems.join("\n  ")}`);
  results.push("auditBoxes: window and panel clean");

  // 7. Remove the second worktree from the list
  await dismissToasts(page);
  const rowB = (await cardRows(page)).find((p) => samePath(p, b.worktree.path));
  assert(rowB, "the second worktree is not in the disclosure");
  // The setup's marker is an uncommitted file, so git refuses a plain Remove: the refusal must leave the folder and
  // the agent alone and offer Force remove, which then ends both (the stuck-delete recovery).
  await clickTopmost(page, "[data-wts-remove]", "Remove on the second worktree", rowB);
  await page.waitForSelector("#wtsConfirm [data-wts-confirm]", { visible: true, timeout: 5000 });
  const warn = await page.$eval("#wtsConfirm", (n) => n.textContent ?? "");
  assert(/stops that agent/.test(warn), "the confirm dialog does not say the agent in it is stopped");
  assert(/uncommitted change/.test(warn), "the confirm dialog does not warn about the uncommitted file");
  await clickTopmost(page, "#wtsConfirm [data-wts-confirm]", "the confirm dialog's Remove");
  await page.waitForSelector("#wtsConfirm", { hidden: true, timeout: 15_000 });
  assert(existsSync(b.worktree.path), "a plain Remove deleted a worktree with uncommitted changes");
  assert((await call("/api/fleet/status")).lanes.some((l) => l.id === b.lane.id), "a refused Remove stopped the agent anyway");
  await waitFor("Force remove on the second worktree's row", () => page.evaluate((path) => {
    const row = [...document.querySelectorAll("[data-wts-path]")].find((r) => r.dataset.wtsPath.toLowerCase() === path.toLowerCase());
    return !!row?.querySelector("[data-wts-force]");
  }, rowB), 10_000);
  results.push("plain Remove: refused (uncommitted file), folder and agent kept, Force remove offered");
  await dismissToasts(page);
  await clickTopmost(page, "[data-wts-force]", "Force remove on the second worktree", rowB);
  await page.waitForSelector("#wtsConfirm [data-wts-confirm]", { visible: true, timeout: 5000 });
  await clickTopmost(page, "#wtsConfirm [data-wts-confirm]", "the confirm dialog's Force remove");
  await waitFor("the row to leave the list", async () => !(await cardRows(page)).some((p) => samePath(p, b.worktree.path)), 30_000);
  assert(!existsSync(b.worktree.path), "the removed worktree's folder is still there");
  const lanes = (await call("/api/fleet/status")).lanes;
  assert(!lanes.some((l) => l.id === b.lane.id), "the agent in the removed worktree is still listed");
  results.push("Force remove: confirmed, row gone, folder gone, agent stopped");
  if (openedFleet) await page.$eval("#ctFleet", (b) => b.click()).catch(() => {}); // put the Fleet back as found
  return results;
}

if (import.meta.main || process.argv[1]?.endsWith("demo_p_wtsetup_1.mjs")) {
  const { default: puppeteer } = await import("puppeteer-core");
  const attach = process.env.LUCID_DEMO_CDP_URL || process.env.LUCID_DEMO_BROWSER_URL;
  const keep = process.env.LUCID_DEMO_KEEP === "1";
  const port = Number(process.env.LUCID_DEMO_PORT ?? 7837);
  const cdpPort = Number(process.env.LUCID_DEMO_CDP_PORT ?? 9347);
  let engine = null, chrome = null, browser = null, base = process.env.LUCID_DEMO_URL ?? "";
  try {
    if (attach) {
      assert(base, "attach mode needs LUCID_DEMO_URL (http://127.0.0.1:<port>/ of an isolated QA engine)");
      browser = await connectBrowser(puppeteer, process.env.LUCID_DEMO_CDP_URL ? { browserWSEndpoint: process.env.LUCID_DEMO_CDP_URL } : { browserURL: process.env.LUCID_DEMO_BROWSER_URL });
    } else {
      ensureRendererBundle();
      log(`starting the isolated QA engine on ${port}`);
      engine = await startEngine(port);
      base = `http://127.0.0.1:${port}/`;
      log(`starting an isolated browser profile, CDP on ${cdpPort}`);
      chrome = startBrowser(cdpPort, base);
      browser = await connectBrowser(puppeteer, { browserURL: `http://127.0.0.1:${cdpPort}` });
    }
    const origin = new URL(base).origin;
    let page = null;
    for (let i = 0; i < 40 && !page; i++) {
      page = (await browser.pages()).find((p) => p.url().startsWith(origin)) ?? null;
      if (!page) await pause(500);
    }
    if (!page) { page = await browser.newPage(); await page.goto(base, { waitUntil: "domcontentloaded" }); }
    const errors = [];
    page.on("pageerror", (e) => errors.push(e.message));
    const results = await verifyWorktreeSetup(page, origin, await engineToken(origin));
    assert(!errors.length, `page errors: ${errors.join(" | ")}`);
    for (const r of results) log(`ok  ${r}`);
    console.log("P-WTSETUP.1 passed: an unapproved repository setup is blocked, Agent worktrees starts collapsed in the Workspace card and the setup chip's Open Settings lands on it open, Approve (topmost) unblocks it, Retry and a new worktree agent run it (marker files), the Workspace card passes auditBoxes in both Settings layouts, and Remove (topmost, confirmed) takes a worktree off the list with its folder and agent.");
  } catch (e) {
    console.error(`P-WTSETUP.1 FAILED: ${e?.message ?? e}`);
    process.exitCode = 1;
  } finally {
    await browser?.disconnect().catch(() => {});
    if (keep && engine) log(`left running: ${base} (attach with LUCID_DEMO_BROWSER_URL=http://127.0.0.1:${cdpPort} LUCID_DEMO_URL=${base})`);
    else { killTree(chrome); killTree(engine); }
  }
}
