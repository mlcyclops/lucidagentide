// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_jobedit_1.mjs
//
// P-JOBEDIT.1 (ADR-0798): real-UI proof of editing a saved scheduled job, with real mouse and keyboard input against
// an ISOLATED QA engine (start_qa_fleet.mjs; never a user's session). It:
//   1. builds the renderer bundle if stale, starts the QA engine and a fresh Chrome or Edge profile, passes the gates;
//   2. spawns a QA agent and saves an armed job on it through the API (daily 03:00, no precheck);
//   3. opens Scheduled jobs from the command palette (Ctrl+K), clicks Edit on the row (topmost at its center): the
//      shared form turns into Edit job, prefilled with every field, and focus moves into its Name box;
//   4. Cancel: a name typed into the form is dropped, the engine still holds the job unchanged, focus returns to Edit;
//   5. validation: a bad cron expression is refused with the create path's message and nothing is saved;
//   6. edits the schedule (a cron due in two or three minutes) and the precheck (exits 1), audits the form wide and
//      narrow with auditBoxes, saves: the engine holds the new cron and precheck, every other field is unchanged,
//      the row shows the new precheck and schedule, and the form is New job again;
//   7. when the new schedule comes due the engine runs the NEW precheck (skipped_precheck with its output), and
//      History in the reopened sheet shows that run;
//   8. removes the job and the agent, stops the browser and the engine.
//
// Run: bun desktop/scripts/demo_p_jobedit_1.mjs
// Env: LUCID_DEMO_PORT (engine, default 7855), LUCID_DEMO_CDP_PORT (browser, default 9365), LUCID_DEMO_CHROME,
// LUCID_DEMO_HEADLESS=1, LUCID_DEMO_KEEP=1 (leave engine and browser running).

import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO = resolve(HERE, "..", "..");
const DESKTOP = join(REPO, "desktop");
const ENGINE_PORT = Number(process.env.LUCID_DEMO_PORT ?? 7855);
const CDP_PORT = Number(process.env.LUCID_DEMO_CDP_PORT ?? 9365);
const WIDE = { width: 1440, height: 900 };
const NARROW = { width: 900, height: 720 };
const PRECHECK = "echo edited precheck says no&& exit 1";

const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (c, m) => { if (!c) throw new Error(m); };
const log = (...a) => console.log("[jobedit-1]", ...a);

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

function startEngine() {
  return new Promise((ok, fail) => {
    const child = spawn(process.execPath, [join(DESKTOP, "scripts", "fleet_demo", "start_qa_fleet.mjs"), String(ENGINE_PORT)], {
      cwd: REPO, env: process.env, stdio: ["ignore", "pipe", "pipe"], detached: process.platform !== "win32",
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
    "--disable-background-timer-throttling", "--disable-renderer-backgrounding", `--window-size=${WIDE.width + 40},${WIDE.height + 160}`,
    ...(process.env.LUCID_DEMO_HEADLESS === "1" ? ["--headless=new"] : []), url,
  ];
  return spawn(browserPath(), args, { stdio: "ignore", detached: process.platform !== "win32" });
}

async function connectBrowser(puppeteer) {
  let last;
  for (let i = 0; i < 60; i++) {
    try { return await puppeteer.connect({ browserURL: `http://127.0.0.1:${CDP_PORT}`, defaultViewport: null, protocolTimeout: 300_000 }); } catch (e) { last = e; await pause(500); }
  }
  throw new Error(`could not attach over CDP: ${last?.message ?? last}`);
}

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
  for (const b of await page.$$("#toasts .toast .h button")) await b.click().catch(() => {});
}

async function run(page, fleet) {
  const token = await page.$eval('meta[name="lucid-token"]', (m) => m.content);
  const api = (path, body) => page.evaluate(async (p, b, t) => {
    const r = await fetch(p, { method: b ? "POST" : "GET", cache: "no-store", headers: { "content-type": "application/json", "x-lucid-token": t }, ...(b ? { body: JSON.stringify(b) } : {}) });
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
  };
  const typeReal = async (sel, text, what) => {
    await clickReal(sel, what);
    await page.keyboard.down("Control"); await page.keyboard.press("KeyA"); await page.keyboard.up("Control");
    await page.keyboard.type(text);
  };
  const audit = async (label) => {
    const bad = await page.evaluate(auditBoxes, "#jobsModal .jobs-card", MIN_GAP);
    assert(bad.length === 0, `auditBoxes (${label}):\n  ${bad.join("\n  ")}`);
    log(`auditBoxes clean: ${label}`);
  };
  const openSheet = async () => {
    await dismissToasts();
    await page.keyboard.down("Control"); await page.keyboard.press("KeyK"); await page.keyboard.up("Control");
    await until(() => page.$(".palette.show input[name=\"command-search\"]"), "Ctrl+K did not open the command palette", 5000);
    await pause(100);
    await page.keyboard.type("Scheduled jobs");
    await until(() => page.evaluate(() => {
      const it = [...document.querySelectorAll(".palette.show .pal-item")].find((n) => n.querySelector(".t")?.textContent?.trim() === "Scheduled jobs");
      it?.setAttribute("data-demo-jobs-item", "");
      return !!it;
    }), "the palette has no Scheduled jobs command", 5000);
    await clickReal(".palette.show [data-demo-jobs-item]", "Scheduled jobs command");
    await until(() => page.$("#jobsModal .jobs-card"), "the Jobs sheet did not open", 8000);
  };
  const getJob = async (id) => ((await api("/api/jobs"))?.jobs ?? []).find((j) => j.id === id);
  const editing = () => page.$eval("#jobsModal [data-job-form]", (f) => f.dataset.jobEditing ?? null);

  const made = { jobs: [], lanes: [] };
  try {
    // 2. An agent to target and a saved job on it.
    const spawned = await api("/api/fleet/spawn", { cwd: fleet.workspace, name: "jobedit-agent" });
    const lane = spawned?.lane ?? spawned;
    assert(lane?.id, `could not spawn the QA agent: ${JSON.stringify(spawned)}`);
    made.lanes.push(lane.id);
    const target = await until(async () => ((await api("/api/jobs/targets"))?.targets ?? []).find((t) => t.laneId === lane.id), "the new agent is not offered as a job target", 15_000);
    const created = await api("/api/jobs", { name: "jobedit nightly", prompt: "Summarize the new commits", cron: "0 3 * * *", armed: true, autoApprove: true, maxMinutes: 30, missed: "skip", graceMinutes: 40, precheck: "", precheckTimeoutSec: 25, target: { laneId: target.laneId, name: target.name, cwd: target.cwd, model: target.model, repo: target.repo } });
    assert(created?.id, `could not save the QA job: ${JSON.stringify(created)}`);
    made.jobs.push(created.id);
    const original = await getJob(created.id);
    const row = `#jobsModal .job-row[data-job="${created.id}"]`;

    // 3. Palette > Scheduled jobs > Edit.
    await page.setViewport(WIDE);
    await openSheet();
    const metaBefore = await page.$eval(`${row} .job-meta`, (n) => n.textContent);
    await clickReal(`${row} [data-job-edit]`, "Edit");
    await until(async () => (await editing()) === created.id, "Edit did not turn the form into the edit form", 5000);
    const pre = await page.$eval("#jobsModal [data-job-form]", (f) => {
      const v = (n) => f.querySelector(`[name="${n}"]`);
      return { name: v("name").value, target: v("target").value, prompt: v("prompt").value, kind: v("kind").value, hhmm: v("hhmm").value, auto: v("autoApprove").checked, armed: v("armed").checked, cap: v("maxMinutes").value, missed: v("missed").value, grace: v("graceMinutes").value, precheck: v("precheck").value, limit: v("precheckTimeoutSec").value, focusInName: document.activeElement === v("name") };
    });
    assert(pre.name === "jobedit nightly" && pre.target === lane.id && pre.prompt === "Summarize the new commits" && pre.kind === "daily" && pre.hhmm === "03:00" && pre.auto && pre.armed && pre.cap === "30" && pre.missed === "skip" && pre.grace === "40" && pre.precheck === "" && pre.limit === "25", `prefill wrong: ${JSON.stringify(pre)}`);
    assert(pre.focusInName, "focus did not move into the edit form");
    log("Edit: the form is prefilled with every field and holds focus");

    // 4. Cancel drops the typed change.
    await typeReal('#jobsModal [name="name"]', "should not stick", "Name");
    await clickReal("#jobsModal [data-job-edit-cancel]", "Cancel");
    assert((await editing()) === null, "Cancel did not return the form to New job");
    assert(JSON.stringify(await getJob(created.id)) === JSON.stringify(original), "Cancel changed the saved job");
    assert(await page.evaluate((s) => document.activeElement === document.querySelector(s), `${row} [data-job-edit]`), "Cancel did not hand focus back to Edit");
    log("Cancel: job unchanged, focus back on Edit");

    // 5. Validation identical to create.
    await clickReal(`${row} [data-job-edit]`, "Edit");
    await page.select('#jobsModal [name="kind"]', "cron");
    await typeReal('#jobsModal [name="cron"]', "not a cron", "Cron");
    await clickReal('#jobsModal .job-form [type="submit"]', "Save changes");
    await until(() => page.$eval("#jobsModal [data-job-err]", (n) => n.textContent.trim().length > 0), "a bad cron was not refused", 3000);
    assert((await editing()) === created.id, "a refused save left the edit form");
    assert(JSON.stringify(await getJob(created.id)) === JSON.stringify(original), "a refused save changed the job");
    log("validation: a bad cron is refused, nothing saved");

    // 6. Edit the schedule and the precheck; audit wide and narrow; save.
    const now = new Date();
    const due = new Date(now.getTime() + (now.getSeconds() > 40 ? 3 : 2) * 60_000);
    const cron = `${due.getMinutes()} ${due.getHours()} * * *`;
    await typeReal('#jobsModal [name="cron"]', cron, "Cron");
    await typeReal('#jobsModal [name="precheck"]', PRECHECK, "Precheck");
    await audit("edit form, wide");
    await page.setViewport(NARROW);
    await pause(300);
    await audit("edit form, narrow");
    await page.setViewport(WIDE);
    await pause(300);
    await clickReal('#jobsModal .job-form [type="submit"]', "Save changes");
    const saved = await until(async () => { const j = await getJob(created.id); return j?.cron === cron ? j : null; }, "the engine never held the new schedule", 8000);
    assert(saved.precheck === PRECHECK, `precheck not saved: ${saved.precheck}`);
    for (const k of ["name", "prompt", "armed", "autoApprove", "maxMinutes", "missed", "graceMinutes", "precheckTimeoutSec"]) assert(JSON.stringify(saved[k]) === JSON.stringify(original[k]), `${k} changed without an edit`);
    assert(saved.target.laneId === lane.id, "the target changed without an edit");
    await until(async () => (await editing()) === null, "saving did not return the form to New job", 5000);
    const rowNow = await until(() => page.evaluate((s) => {
      const p = document.querySelector(`${s} [data-job-precheck]`);
      return p ? { precheck: p.textContent, meta: document.querySelector(`${s} .job-meta`)?.textContent } : null;
    }, row), "the row does not show the new precheck", 5000);
    assert(rowNow.precheck.includes("edited precheck") && rowNow.meta !== metaBefore, `row did not reflect the edit: ${JSON.stringify({ metaBefore, rowNow })}`);
    log(`saved: cron ${cron}, row now reads "${rowNow.meta}"`);

    // 7. The new schedule fires and runs the new precheck; History shows it.
    const ran = await until(async () => { const j = await getJob(created.id); return j?.history?.length ? j : null; }, "the edited job never recorded its scheduled run", 240_000, 2000);
    assert(ran.history[0].outcome === "skipped_precheck" && /edited precheck says no/.test(ran.history[0].note ?? ""), `the run did not use the new precheck: ${JSON.stringify(ran.history[0])}`);
    await page.keyboard.press("Escape");
    await until(async () => !(await page.$("#jobsModal")), "the sheet did not close", 5000);
    await openSheet();
    await clickReal(`${row} [data-job-hist]`, "History");
    const histRow = `${row} .job-run[data-run-outcome="skipped_precheck"]`;
    const hc = await until(() => center(histRow), "no skipped_precheck row in History", 5000);
    assert(hc.top, "the history row is covered");
    await audit("sheet with history, wide");
    log("History shows the run the edited schedule fired, skipped by the edited precheck");
    await page.keyboard.press("Escape");
  } finally {
    for (const id of made.jobs) await api("/api/jobs/delete", { id }).catch(() => {});
    for (const laneId of made.lanes) {
      await api("/api/fleet/stop", { laneId }).catch(() => {});
      await api("/api/fleet/remove", { laneId }).catch(() => {});
    }
  }
}

const profile = mkdtempSync(join(tmpdir(), `lucid-qa-jobedit-browser-${CDP_PORT}-`));
let engine = null;
let chrome = null;
let browser = null;
let failed = false;
try {
  ensureRendererBundle();
  engine = await startEngine();
  const fleet = JSON.parse(readFileSync(join(tmpdir(), `lucid-qa-fleet-${ENGINE_PORT}`, "fleet.json"), "utf8"));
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
  await passGates(page);
  await run(page, fleet);
  assert(errors.length === 0, `page errors:\n  ${errors.join("\n  ")}`);
  log("PASS");
} catch (e) {
  failed = true;
  console.error("[jobedit-1] FAIL:", e instanceof Error ? e.message : e);
} finally {
  if (process.env.LUCID_DEMO_KEEP === "1") {
    log(`kept running: engine http://127.0.0.1:${ENGINE_PORT}/ , browser CDP http://127.0.0.1:${CDP_PORT}`);
    await browser?.disconnect().catch(() => {});
  } else {
    await browser?.close().catch(() => {});
    killTree(chrome);
    killTree(engine);
    await pause(1000);
    try { rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 300 }); } catch { /* a browser file still held */ }
  }
}
process.exit(failed ? 1 : 0);
