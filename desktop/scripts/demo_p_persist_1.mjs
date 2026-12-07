// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_persist_1.mjs
//
// P-PERSIST.1 (ADR-0796): real-UI proof that unsent review notes and the Needs you inbox survive a restart, against an
// ISOLATED QA engine with the scripted fake agent. It:
//   1. builds the renderer bundle if it is stale, starts start_qa_fleet.mjs on 7853 (fresh), checks the SERVED
//      /app.js and /styles.css carry this increment, and starts a fresh Chrome or Edge profile on CDP 9363;
//   2. spawns "Persist QA" in its own worktree with a real change (a tracked file edited, an untracked file added) and
//      "Bell QA" beside it; both come up waiting, so the bell has an open item for Bell QA;
//   3. opens the Persist QA card's Changes button (topmost at its center) and adds two notes with the gutter "+"
//      (each topmost at its center): one on the tracked file, one on the untracked file; Esc closes the dialog;
//   4. reloads the page (the app restarts): the dialog shows both notes again with their text; auditBoxes is clean
//      and Send and Commit are topmost, in a wide and a narrow window;
//   5. deletes the untracked file and reloads again: the dialog says "1 note no longer matches the changes and was
//      removed." and keeps the other note;
//   6. KILLS the engine (no shutdown path; the lane holders keep the agents) and starts it again with
//      start_qa_fleet.mjs --keep over the same folder, then reloads the page: the bell (topmost) still counts Bell
//      QA's item, a real click opens the dropdown with its row (topmost), auditBoxes is clean on it, and the Changes
//      dialog still has the note;
//   7. stops the lanes, the browser and the engine, and removes the temp folders.
//
// Run with bun (it reads lane_holder.ts): bun desktop/scripts/demo_p_persist_1.mjs
// Needs the lane holder (cd desktop && bun run build-holder): without it no lane outlives its engine, so nothing
// could come back after the restart.
// Env: LUCID_DEMO_PORT (engine, default 7853), LUCID_DEMO_CDP_PORT (browser, default 9363), LUCID_DEMO_CHROME
// (browser executable), LUCID_DEMO_HEADLESS=1, LUCID_DEMO_KEEP=1 (leave engine and browser running).

import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { holderBinary } from "../lane_holder.ts";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO = resolve(HERE, "..", "..");
const DESKTOP = join(REPO, "desktop");
const ENGINE_PORT = Number(process.env.LUCID_DEMO_PORT ?? 7853);
const CDP_PORT = Number(process.env.LUCID_DEMO_CDP_PORT ?? 9363);
const QA_ROOT = join(tmpdir(), `lucid-qa-fleet-${ENGINE_PORT}`);
const WIDE = { width: 1600, height: 1000 };
const NARROW = { width: 900, height: 760 };
const NOTE_A = "Rotate the session id here too.";
const NOTE_B = "Say where the retention window comes from.";
const HOME_KEY = "lucid.fleetHome.v1";

const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (c, m) => { if (!c) throw new Error(m); };
const log = (...a) => console.log("[persist-1]", ...a);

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

/** start_qa_fleet.mjs on the engine port; `keep` restarts over the folder the last run left. */
function startEngine(keep) {
  return new Promise((ok, fail) => {
    const args = [join(DESKTOP, "scripts", "fleet_demo", "start_qa_fleet.mjs"), String(ENGINE_PORT), ...(keep ? ["--keep"] : [])];
    const child = spawn(process.execPath, args, { cwd: REPO, stdio: ["ignore", "pipe", "pipe"], detached: process.platform !== "win32" });
    let out = "";
    let ready = false;
    const timer = setTimeout(() => { killTree(child); fail(new Error(`the QA engine was not ready in 180 s:\n${out}`)); }, 180_000);
    child.stdout.on("data", (b) => { out += b.toString(); if (!ready && out.includes("QA fleet engine ready")) { ready = true; clearTimeout(timer); ok(child); } });
    child.stderr.on("data", (b) => { out += b.toString(); });
    child.on("exit", (code) => { clearTimeout(timer); if (!ready) fail(new Error(`the QA engine exited (${code}):\n${out}`)); });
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
    try { return await puppeteer.connect({ browserURL: `http://127.0.0.1:${CDP_PORT}`, defaultViewport: null, protocolTimeout: 120_000 }); } catch (e) { last = e; await pause(500); }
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
    // A QA engine with no model provider asks for one on every load; that is not what this proof is about.
    const later = await page.$$eval(".modal-ov button", (bs) => { const b = bs.find((x) => /^I.ll do it later/.test((x.textContent || "").trim())); if (b) b.click(); return !!b; }).catch(() => false);
    quiet = hit || later ? 0 : quiet + 1;
    await pause(400);
  }
  for (const b of await page.$$("#toasts .toast .h button")) await b.click().catch(() => {});
}

async function until(read, what, ms = 20_000) {
  for (const end = Date.now() + ms; ; await pause(250)) {
    const v = await read();
    if (v) return v;
    assert(Date.now() < end, `timed out: ${what}`);
  }
}

/** The engine's API from inside the page (its token is the page's). */
function api(page, path, body) {
  return page.evaluate(async (p, b) => {
    const t = document.querySelector('meta[name="lucid-token"]')?.content ?? "";
    const r = await fetch(p, { cache: "no-store", method: b ? "POST" : "GET", headers: { "x-lucid-token": t, "content-type": "application/json" }, ...(b ? { body: JSON.stringify(b) } : {}) });
    const j = await r.json();
    return j?.data ?? j;
  }, path, body ?? null);
}

/** The control at `sel` must be the topmost element at its own center; returns that point. */
async function topmost(page, sel) {
  const r = await page.evaluate((s) => {
    const n = document.querySelector(s);
    if (!n) return null;
    n.scrollIntoView({ block: "nearest" });
    const b = n.getBoundingClientRect();
    const x = b.left + b.width / 2;
    const y = b.top + b.height / 2;
    const hit = document.elementFromPoint(x, y);
    return { x, y, ok: !!hit && (hit === n || n.contains(hit)), hit: hit ? `${hit.tagName.toLowerCase()}${hit.id ? `#${hit.id}` : ""}.${[...hit.classList].join(".")}` : "nothing" };
  }, sel);
  assert(r, `${sel} is not on the page`);
  assert(r.ok, `${sel} is covered at its center by ${r.hit}`);
  return r;
}

async function clickTop(page, sel) {
  const p = await topmost(page, sel);
  await page.mouse.click(p.x, p.y);
}

/** Toasts sit above every popover and scrim (ADR-0693), so one stacked at the top right can cover a control. Do what a
 *  user does: wait for it to expire, and after a few seconds dismiss it with its own button (topmost). The pattern of
 *  demo_p_issue_1.mjs. */
async function clearToastsOver(page, sel) {
  for (let i = 0; i < 60; i++) {
    const under = await page.evaluate((s) => {
      const b = document.querySelector(s)?.getBoundingClientRect();
      const hit = b ? document.elementFromPoint(b.left + b.width / 2, b.top + b.height / 2) : null;
      return !!hit?.closest("#toasts");
    }, sel);
    if (!under) return;
    if (i >= 10) {
      const x = await page.evaluate(() => {
        for (const btn of document.querySelectorAll('#toasts .toast .h button[aria-label="Dismiss notification"]')) {
          const r = btn.getBoundingClientRect();
          const p = { x: r.left + r.width / 2, y: r.top + r.height / 2 };
          const hit = r.width > 0 ? document.elementFromPoint(p.x, p.y) : null;
          if (hit && (hit === btn || btn.contains(hit))) return p;
        }
        return null;
      });
      if (x) await page.mouse.click(x.x, x.y);
    }
    await pause(500);
  }
  throw new Error(`a toast still covers ${sel} after 30 s`);
}

async function audit(page, sel, label) {
  const bad = await page.evaluate(auditBoxes, sel, MIN_GAP);
  assert(bad.length === 0, `auditBoxes (${label}):\n  ${bad.join("\n  ")}`);
  log(`auditBoxes clean: ${label}`);
}

async function setSize(page, size) {
  const cdp = await page.target().createCDPSession();
  await cdp.send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 0, mobile: false });
  await cdp.detach();
  await pause(500);
}

/** A reload is an app restart for the renderer: every module starts again from the stores. */
async function reload(page) {
  await page.reload({ waitUntil: "domcontentloaded" });
  await page.waitForSelector("#ctFleet", { timeout: 60_000 });
  await passGates(page);
}

async function openGrid(page) {
  if (!(await page.$("#fleetGrid"))) await clickTop(page, "#ctFleet");
  await page.waitForSelector("#fleetGrid", { visible: true, timeout: 10_000 });
  await pause(400);
}

const notesList = (page) => page.$$eval(".dnr-note", (ns) => ns.map((n) => n.querySelector(".dnr-note-text")?.textContent ?? ""));

/** The card's Changes button, then the dialog with its diff loaded. */
async function openReview(page, laneId) {
  await openGrid(page);
  const card = `#fleetGrid .fleet-card[data-lane="${laneId}"]`;
  await page.waitForSelector(card, { timeout: 60_000 });
  await page.$eval(card, (c) => c.scrollIntoView({ block: "nearest" }));
  await pause(300);
  await clearToastsOver(page, `${card} [data-fleet-changes]`);
  await clickTop(page, `${card} [data-fleet-changes]`);
  await page.waitForSelector(".dnr-panel .dnr-file", { visible: true, timeout: 20_000 });
  await pause(300);
}

async function closeReview(page, laneId) {
  await page.keyboard.press("Escape");
  await until(async () => !(await page.$(".dnr-panel")), "Esc did not close the review", 3000);
  assert(await page.$eval(`#fleetGrid .fleet-card[data-lane="${laneId}"] [data-fleet-changes]`, (b) => document.activeElement === b), "closing the review did not return focus to the Changes button");
}

/** A one-line note with the gutter "+" on the first added row of the file ending in `suffix`. */
async function addNote(page, suffix, text) {
  const at = await page.$$eval(".dnr-file", (fs, s) => {
    const f = fs.find((x) => (x.querySelector(".dnr-path")?.textContent ?? "").endsWith(s));
    const r = f?.querySelector('.dnr-hunk > .dnr-row[data-kind="add"]');
    return r ? { f: r.parentElement.dataset.f, h: r.parentElement.dataset.h, r: r.dataset.r } : null;
  }, suffix);
  assert(at, `the review shows no added row in ${suffix}`);
  const row = `.dnr-hunk[data-f="${at.f}"][data-h="${at.h}"] > .dnr-row[data-r="${at.r}"]`;
  const code = await page.$eval(`${row} .dnr-code`, (e) => { e.scrollIntoView({ block: "center" }); const r = e.getBoundingClientRect(); return { x: r.left + Math.min(40, r.width / 2), y: r.top + r.height / 2 }; });
  await page.mouse.move(code.x, code.y);
  await pause(350);
  await clickTop(page, `${row} [data-dnr-plus]`);
  await page.waitForSelector("[data-dnr-box] [data-dnr-input]", { visible: true, timeout: 5000 });
  await page.keyboard.type(text);
  await page.keyboard.press("Enter");
  await until(async () => (await notesList(page)).includes(text) && !(await page.$("[data-dnr-box]")), `Enter did not save "${text}"`);
}

async function run(page, restart) {
  // 1. the served bytes carry this increment
  const js = await (await fetch(`http://127.0.0.1:${ENGINE_PORT}/app.js`)).text();
  assert(js.includes("lucid.reviewNotes.v1") && js.includes("no longer match the changes and were removed"), "the served /app.js does not carry the saved review notes: rebuild the renderer");
  const css = await (await fetch(`http://127.0.0.1:${ENGINE_PORT}/styles.css`)).text();
  assert(css.includes('data-setup-state="interrupted"'), "the served /styles.css has no interrupted setup chip: rebuild the renderer");
  log("served /app.js and /styles.css carry P-PERSIST.1");
  await page.evaluate((k) => localStorage.setItem(k, "grid"), HOME_KEY);
  await setSize(page, WIDE);

  // 2. two lanes; Persist QA in its own worktree with a real change
  const ws = (await api(page, "/api/workspace"))?.current;
  assert(ws, "the QA engine reports no workspace");
  let sp = null;
  for (const end = Date.now() + 180_000; ;) {
    sp = await api(page, "/api/fleet/spawn", { cwd: ws, name: "Persist QA", worktree: true });
    if (sp?.ok !== false || !/has been at \d+%/.test(sp?.reason ?? "") || Date.now() > end) break;
    await pause(5000);
  }
  const laneId = sp?.lane?.id;
  const wt = sp?.worktree?.path;
  assert(laneId && wt, `Persist QA did not spawn in a worktree (${JSON.stringify(sp).slice(0, 240)})`);
  const bell = await api(page, "/api/fleet/spawn", { cwd: ws, name: "Bell QA" });
  const bellId = bell?.lane?.id;
  assert(bellId, `Bell QA did not spawn (${JSON.stringify(bell).slice(0, 240)})`);
  const session = join(wt, "src", "auth", "session.ts");
  writeFileSync(session, readFileSync(session, "utf8").replace("const id = randomUUID();", "const id = randomUUID();\n  rotateIfStale(userId);"));
  const retention = join(wt, "src", "audit", "retention.ts");
  mkdirSync(dirname(retention), { recursive: true });
  writeFileSync(retention, "export const RETENTION_DAYS = 90;\n");
  await until(async () => {
    const lanes = (await api(page, "/api/fleet/status"))?.lanes ?? [];
    return [laneId, bellId].every((id) => { const l = lanes.find((x) => x.id === id); return !!l && !["working", "needs-approval", "starting"].includes(l.status); });
  }, "both lanes come up idle", 120_000);
  await until(async () => (await api(page, "/api/attention"))?.items?.some((i) => i.lane_id === bellId), "the inbox has an item for Bell QA");
  const held = join(QA_ROOT, "data", "lane-holders");
  await until(() => [laneId, bellId].every((id) => existsSync(join(held, `${id}.lane.json`))), "both lanes run under a lane holder (cd desktop && bun run build-holder)", 30_000);
  log(`lanes ${laneId} (worktree ${wt}) and ${bellId} are up, held, and Bell QA is in the inbox`);

  // 3. two notes by the gutter "+"
  await openReview(page, laneId);
  await addNote(page, "src/auth/session.ts", NOTE_A);
  await addNote(page, "src/audit/retention.ts", NOTE_B);
  assert((await notesList(page)).length === 2, "the dialog does not list two notes");
  await closeReview(page, laneId);
  log("two notes added with the gutter +; Esc closed the dialog and focus went back to Changes");

  // 4. an app restart (reload): both notes are back, wide and narrow
  await reload(page);
  for (const size of [WIDE, NARROW]) {
    await setSize(page, size);
    await openReview(page, laneId);
    const notes = await notesList(page);
    assert(notes.length === 2 && notes.includes(NOTE_A) && notes.includes(NOTE_B), `after the reload the dialog lists ${JSON.stringify(notes)}`);
    await topmost(page, "[data-dnr-send]");
    await topmost(page, "[data-dnr-commit]");
    assert((await page.$eval("[data-dnr-send]", (b) => b.textContent.trim())) === "Send 2 notes to agent", "Send does not count the two notes");
    await audit(page, ".dnr-panel", `${size.width}x${size.height}, notes back after a reload`);
    await closeReview(page, laneId);
  }
  log("after a reload both notes are back (wide and narrow)");

  // 5. the untracked file goes: its note no longer matches and is removed, and the dialog says so
  rmSync(retention, { force: true });
  await reload(page);
  await setSize(page, WIDE);
  await openReview(page, laneId);
  const msg = await until(async () => (await page.$eval("[data-dnr-msg]", (m) => m.textContent.trim())) || null, "the dialog says nothing about the removed note", 5000);
  assert(msg === "1 note no longer matches the changes and was removed.", `the dialog says "${msg}"`);
  assert(JSON.stringify(await notesList(page)) === JSON.stringify([NOTE_A]), `after the drop the dialog lists ${JSON.stringify(await notesList(page))}`);
  await audit(page, ".dnr-panel", "wide, one note removed");
  await closeReview(page, laneId);
  log(`"${msg}" and the other note stays`);

  // 6. the engine is killed and started again over the same folder
  const page2 = await restart(page);
  await setSize(page2, WIDE);
  await until(async () => {
    const st = await api(page2, "/api/fleet/status");
    return !st?.restoring && [laneId, bellId].every((id) => st?.lanes?.some((l) => l.id === id));
  }, "both lanes came back after the restart", 60_000);
  const inbox = await api(page2, "/api/attention");
  assert(inbox?.items?.some((i) => i.lane_id === bellId), `after the restart the inbox lost Bell QA: ${JSON.stringify(inbox).slice(0, 300)}`);
  await page2.evaluate(() => window.dispatchEvent(new Event("focus")));
  await until(() => page2.$eval("#tbAttn", (b) => !b.hidden && b.getBoundingClientRect().width > 0).catch(() => false), "the bell shows after the restart");
  const count = await page2.$eval("#tbAttn .attn-count", (c) => (c.hidden ? 0 : Number(c.textContent)));
  assert(count >= 1, `the bell counts ${count} after the restart`);
  const toasts = await page2.$$eval("#toasts .toast", (t) => t.length);
  log(`${toasts} toast${toasts === 1 ? "" : "s"} up after the restart`);
  const bellRow = `.attn-pop [data-attn-lane="${bellId}"]`;
  const popOpen = () => page2.evaluate(() => !!document.querySelector(".popover.attn-pop.show"));
  for (let attempt = 0; ; attempt++) {
    await clearToastsOver(page2, "#tbAttn");
    if (!(await popOpen())) {
      await clickTop(page2, "#tbAttn");
      await until(popOpen, "the bell's dropdown opens", 3000);
      await pause(250);
    }
    // A toast over the row expires or is dismissed with its own button; a dismiss click outside the dropdown may
    // close it, so it is opened again with the bell.
    await clearToastsOver(page2, bellRow);
    if (await popOpen()) break;
    assert(attempt < 3, "the bell's dropdown kept closing while toasts were cleared");
  }
  await topmost(page2, bellRow);
  await audit(page2, ".popover.attn-pop", "the bell's dropdown after the restart");
  await page2.keyboard.press("Escape");
  log(`after the engine restart the bell counts ${count} and lists Bell QA`);
  await openReview(page2, laneId);
  assert(JSON.stringify(await notesList(page2)) === JSON.stringify([NOTE_A]), `after the engine restart the dialog lists ${JSON.stringify(await notesList(page2))}`);
  await closeReview(page2, laneId);
  log("after the engine restart the note is still there");

  for (const id of [laneId, bellId]) { await api(page2, "/api/fleet/stop", { laneId: id }).catch(() => {}); await api(page2, "/api/fleet/remove", { laneId: id }).catch(() => {}); }
}

const profile = mkdtempSync(join(tmpdir(), `lucid-qa-persist-browser-${CDP_PORT}-`));
let engine = null;
let chrome = null;
let browser = null;
let failed = false;
try {
  assert(holderBinary(), "lucid-holder is not built: run `cd desktop && bun run build-holder` first");
  ensureRendererBundle();
  engine = await startEngine(false);
  const fleet = JSON.parse(readFileSync(join(QA_ROOT, "fleet.json"), "utf8"));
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
  let restarting = false; // a page whose engine is gone may throw on its polls; that is the restart, not a defect
  page.on("pageerror", (err) => { if (!restarting) errors.push(String(err?.message ?? err)); });
  await page.waitForSelector("#ctFleet", { timeout: 60_000 });
  await passGates(page);
  await run(page, async (p) => {
    // No shutdown path: the engine alone is killed, as a crash or an update would; its lane holders live on.
    const { enginePid } = JSON.parse(readFileSync(join(QA_ROOT, "fleet.json"), "utf8"));
    const first = engine;
    const gone = new Promise((r) => (first.exitCode !== null ? r() : first.once("exit", () => r())));
    restarting = true;
    try { process.kill(enginePid, "SIGKILL"); } catch (e) { throw new Error(`could not kill the engine ${enginePid}: ${e.message}`); }
    await gone; // start_qa_fleet.mjs exits once its engine is gone
    engine = await startEngine(true);
    await reload(p);
    restarting = false;
    return p;
  });
  assert(errors.length === 0, `page errors:\n  ${errors.join("\n  ")}`);
  log("PASS");
} catch (e) {
  failed = true;
  console.error("[persist-1] FAIL:", e instanceof Error ? e.message : e);
} finally {
  if (process.env.LUCID_DEMO_KEEP === "1") {
    log(`kept running: engine http://127.0.0.1:${ENGINE_PORT}/ , browser CDP http://127.0.0.1:${CDP_PORT}`);
    await browser?.disconnect().catch(() => {});
  } else {
    await browser?.close().catch(() => {});
    killTree(chrome);
    killTree(engine);
    await pause(1000);
    for (const dir of [profile, QA_ROOT]) { try { rmSync(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 300 }); } catch { /* a file still held */ } }
  }
}
process.exit(failed ? 1 : 0);
