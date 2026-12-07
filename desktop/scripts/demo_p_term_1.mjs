// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_term_1.mjs
//
// P-TERM.1 (ADR-0800): real-UI proof of the built-in Terminal panel against an ISOLATED QA engine and the REAL
// lucid-pty sidecar. It:
//   1. builds the renderer bundle if it is stale and lucid-pty if it is missing (`bun run build-pty`, needs Rust),
//      starts start_qa_fleet.mjs on the engine port and a fresh Chrome or Edge profile with remote debugging;
//   2. checks the SERVED /app.js and /styles.css carry the panel, and the engine reports the terminal available;
//   3. wide window: opens the Fleet and clicks More > New terminal (elementFromPoint at each center must hit it); the
//      panel is on the Side panel tier (90) and focus moved into the terminal; waits for the shell, types
//      `echo lucid-term-ok` with real key presses and Enter, and finds a row of the xterm DOM that reads exactly
//      lucid-term-ok (the command's output, not the typed line); Esc goes to the program (the panel stays);
//   4. resizes: drags the panel's top edge up with the mouse (the engine's terminal gains rows), then a narrow
//      window (it loses columns); auditBoxes and topmost checks on the panel's controls, wide and narrow;
//   5. Ctrl+` hides the panel (focus back to More) and shows it again; the palette's New terminal adds a second tab;
//      each tab's x ends its terminal; the last one hides the panel and the engine lists no terminal;
//   6. stops the browser and the engine and removes their temp folders.
//
// Run with bun: bun desktop/scripts/demo_p_term_1.mjs
// Env: LUCID_DEMO_PORT (engine, default 7857), LUCID_DEMO_CDP_PORT (browser, default 9367), LUCID_DEMO_CHROME
// (browser executable), LUCID_DEMO_HEADLESS=1, LUCID_DEMO_KEEP=1 (leave engine and browser running).

import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO = resolve(HERE, "..", "..");
const DESKTOP = join(REPO, "desktop");
const ENGINE_PORT = Number(process.env.LUCID_DEMO_PORT ?? 7857);
const CDP_PORT = Number(process.env.LUCID_DEMO_CDP_PORT ?? 9367);
const MARK = "lucid-term-ok";
const WIDE = { width: 1440, height: 900 };
const NARROW = { width: 900, height: 720 };

const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (c, m) => { if (!c) throw new Error(m); };
const log = (...a) => console.log("[term-1]", ...a);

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

/** The engine finds lucid-pty in bin/ or the crate's target/ (start_qa_fleet drops LUCID_* from the caller). */
function ensurePty() {
  const exe = process.platform === "win32" ? "lucid-pty.exe" : "lucid-pty";
  if ([join(REPO, "bin", exe), join(REPO, "native", "lucid-pty", "target", "release", exe)].some((p) => existsSync(p))) return;
  log("lucid-pty missing: bun run build-pty");
  const r = spawnSync(process.execPath, ["run", "build-pty"], { cwd: DESKTOP, stdio: "inherit" });
  assert(r.status === 0, "bun run build-pty failed (it needs Rust: https://rustup.rs)");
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
    try { return await puppeteer.connect({ browserURL: `http://127.0.0.1:${CDP_PORT}`, defaultViewport: null }); } catch (e) { last = e; await pause(500); }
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

/** The engine's API from inside the page (its token is the page's). */
function api(page, path) {
  return page.evaluate(async (p) => {
    const t = document.querySelector('meta[name="lucid-token"]')?.content ?? "";
    return (await fetch(p, { cache: "no-store", headers: { "x-lucid-token": t } })).json();
  }, path);
}

/** The control at `sel` must be the topmost element at its own center; returns that point. */
async function topmost(page, sel) {
  const r = await page.evaluate((s) => {
    const n = document.querySelector(s);
    if (!n) return null;
    n.scrollIntoView({ block: "nearest", inline: "nearest" });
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

async function audit(page, label) {
  const bad = await page.evaluate(auditBoxes, "#termDock", MIN_GAP);
  assert(bad.length === 0, `auditBoxes (${label}):\n  ${bad.join("\n  ")}`);
  log(`auditBoxes clean: ${label}`);
}

/** Every control on the panel is the topmost thing at its own center, and the tab names stay on one line. */
async function controlsOnTop(page, label) {
  for (const sel of ["[data-term-new]", "[data-term-hide]", ".term-tab.on .term-tab-btn", ".term-tab.on .term-tab-x", ".term-pane:not([hidden]) .xterm-screen"]) await topmost(page, sel);
  const wrapped = await page.evaluate(() => [...document.querySelectorAll(".term-tab-nm")].filter((n) => {
    const s = getComputedStyle(n);
    return s.whiteSpace !== "nowrap" || s.textOverflow !== "ellipsis" || n.getClientRects().length > 1;
  }).length);
  assert(wrapped === 0, "a tab name can wrap");
  log(`controls topmost at their centers: ${label}`);
}

async function fleetMore(page, label) {
  if (!(await page.$("#fleetGrid"))) await clickTop(page, "#ctFleet");
  await page.waitForSelector("[data-fleet-more]", { visible: true, timeout: 10000 });
  await page.waitForFunction(() => {
    const r = document.querySelector("[data-fleet-more]")?.getBoundingClientRect();
    return !!r && r.left >= 0 && r.top >= 0 && r.right <= innerWidth && r.bottom <= innerHeight;
  }, { timeout: 5000 });
  await clickTop(page, "[data-fleet-more]");
  await page.waitForSelector(".att-menu-opt", { visible: true, timeout: 5000 });
  const tagged = await page.evaluate((want) => {
    for (const old of document.querySelectorAll("[data-demo-row]")) old.removeAttribute("data-demo-row");
    const row = [...document.querySelectorAll(".att-menu-opt")].reverse().find((r) => r.querySelector(".nm")?.textContent === want && r.getClientRects().length > 0);
    row?.setAttribute("data-demo-row", "1");
    return !!row;
  }, label);
  assert(tagged, `Fleet > More has no "${label}" row`);
  await clickTop(page, "[data-demo-row]");
}

const rowsText = (page) => page.$$eval(".term-pane:not([hidden]) .xterm-rows > div", (ns) => ns.map((n) => (n.textContent ?? "").replace(/\u00a0/g, " ")));

async function engineTerminals(page) {
  return (await api(page, "/api/terminal"))?.data?.terminals ?? [];
}

async function run(page) {
  const js = await (await fetch(`http://127.0.0.1:${ENGINE_PORT}/app.js`)).text();
  const css = await (await fetch(`http://127.0.0.1:${ENGINE_PORT}/styles.css`)).text();
  assert(js.includes("termDock") && js.includes("/api/terminal/stream"), "the served /app.js does not carry the Terminal panel: rebuild the renderer");
  assert(css.includes(".term-dock") && css.includes(".xterm-helper-textarea"), "the served /styles.css does not carry the Terminal panel styles");
  log("served /app.js and /styles.css carry the Terminal panel");
  const st = (await api(page, "/api/terminal"))?.data;
  assert(st?.available === true && st.policy?.allowed === true, `the engine does not offer the terminal: ${JSON.stringify(st).slice(0, 300)}`);
  log(`engine: terminal available, shell ${st.shell}, folders ${st.folders.map((f) => f.label).join(", ")}`);

  // 3. wide: Fleet > More > New terminal
  await page.setViewport({ ...WIDE, deviceScaleFactor: 1 });
  await fleetMore(page, "New terminal");
  await page.waitForSelector("#termDock:not([hidden]) .term-pane:not([hidden]) .xterm-rows", { timeout: 15000 });
  const z = await page.$eval("#termDock", (d) => Number(getComputedStyle(d).zIndex));
  assert(z === 90, `the Terminal panel is on z ${z}, not the Side panel tier (90)`);
  await page.waitForFunction(() => !!document.activeElement?.closest("#termDock .xterm"), { timeout: 10000 }).catch(() => { throw new Error("opening the terminal did not move focus into it"); });
  const ws = JSON.parse(readFileSync(join(tmpdir(), `lucid-qa-fleet-${ENGINE_PORT}`, "fleet.json"), "utf8")).workspace;
  let terms = await engineTerminals(page);
  assert(terms.length === 1 && terms[0].cwd === ws, `the engine's terminal is not in the QA workspace: ${JSON.stringify(terms)}`);
  // The shell has drawn its prompt once some row has text.
  await page.waitForFunction(() => [...document.querySelectorAll(".term-pane:not([hidden]) .xterm-rows > div")].some((n) => (n.textContent ?? "").trim()), { timeout: 30000 });
  await page.keyboard.type(`echo ${MARK}`, { delay: 25 });
  await page.keyboard.press("Enter");
  await page.waitForFunction((m) => [...document.querySelectorAll(".term-pane:not([hidden]) .xterm-rows > div")].some((n) => (n.textContent ?? "").replace(/\u00a0/g, " ").trim() === m), { timeout: 20000 }, MARK)
    .catch(async () => { throw new Error(`no row reads ${MARK}; rows:\n  ${(await rowsText(page)).filter((r) => r.trim()).join("\n  ")}`); });
  log(`typed "echo ${MARK}" and the xterm DOM shows its output`);
  await page.keyboard.press("Escape");
  await pause(300);
  const afterEsc = await page.evaluate(() => {
    const a = document.activeElement;
    return {
      shown: !document.querySelector("#termDock")?.hidden,
      inTerm: !!a?.closest("#termDock .xterm"),
      active: a ? `${a.tagName.toLowerCase()}${a.id ? `#${a.id}` : ""}.${[...a.classList].join(".")}` : "none",
    };
  });
  assert(afterEsc.shown, "Esc in the terminal hid the panel");
  assert(afterEsc.inTerm, `Esc in the terminal moved focus to ${afterEsc.active}`);
  log("Esc went to the program: the panel stayed and kept focus");
  await controlsOnTop(page, "wide");
  await audit(page, "wide");

  // 4. resize: the top edge with the mouse, then a narrow window
  const before = (await engineTerminals(page))[0];
  const edge = await page.evaluate(() => {
    const d = document.querySelector("#termDock").getBoundingClientRect();
    const x = d.left + d.width / 2;
    const y = d.top + 1;
    const hit = document.elementFromPoint(x, y);
    return { x, y, ok: !!hit?.matches("[data-term-rz]") };
  });
  assert(edge.ok, "the panel's top edge is not the resize handle at its center");
  await page.mouse.move(edge.x, edge.y);
  await page.mouse.down();
  await page.mouse.move(edge.x, edge.y - 60, { steps: 6 });
  await page.mouse.move(edge.x, edge.y - 120, { steps: 6 });
  await page.mouse.up();
  for (let i = 0; i < 40 && (await engineTerminals(page))[0].rows <= before.rows; i++) await pause(150);
  const taller = (await engineTerminals(page))[0];
  assert(taller.rows > before.rows, `dragging the top edge up did not give the terminal more rows (${before.rows} -> ${taller.rows})`);
  log(`top edge dragged: ${before.cols}x${before.rows} -> ${taller.cols}x${taller.rows}`);
  await page.setViewport({ ...NARROW, deviceScaleFactor: 1 });
  for (let i = 0; i < 40 && (await engineTerminals(page))[0].cols >= taller.cols; i++) await pause(150);
  const narrow = (await engineTerminals(page))[0];
  assert(narrow.cols < taller.cols, `a narrow window did not give the terminal fewer columns (${taller.cols} -> ${narrow.cols})`);
  log(`narrow window: ${narrow.cols}x${narrow.rows}`);
  await controlsOnTop(page, "narrow");
  await audit(page, "narrow");

  // 5. Ctrl+` hides and shows; the palette adds a tab; each x ends its terminal
  await page.keyboard.down("Control");
  await page.keyboard.press("Backquote");
  await page.keyboard.up("Control");
  await page.waitForFunction(() => document.querySelector("#termDock")?.hidden === true, { timeout: 5000 });
  assert(await page.evaluate(() => !!document.activeElement?.matches("[data-fleet-more]")), "hiding the panel did not hand focus back to Fleet > More");
  assert((await engineTerminals(page)).length === 1, "hiding the panel ended its terminal");
  await page.keyboard.down("Control");
  await page.keyboard.press("Backquote");
  await page.keyboard.up("Control");
  await page.waitForFunction(() => !document.querySelector("#termDock")?.hidden && !!document.activeElement?.closest("#termDock .xterm"), { timeout: 5000 });
  log("Ctrl+` hid the panel (terminal kept, focus back to More) and showed it again (focus in the terminal)");
  // Ctrl+K typed in a terminal belongs to its program (kill to end of line): the palette stays shut, focus stays.
  await page.keyboard.down("Control");
  await page.keyboard.press("k");
  await page.keyboard.up("Control");
  await pause(300);
  const ctrlK = await page.evaluate(() => ({ palette: !!document.querySelector(".palette.show"), inTerm: !!document.activeElement?.closest("#termDock .xterm") }));
  assert(!ctrlK.palette && ctrlK.inTerm, `Ctrl+K in the terminal ${ctrlK.palette ? "opened the palette" : "moved focus out of the terminal"}`);
  log("Ctrl+K in the terminal went to the program: no palette, focus kept");
  await page.setViewport({ ...WIDE, deviceScaleFactor: 1 });
  // The terminal never takes focus back from where the user put it (a resize, a fit or output must not refocus it).
  await page.focus("#input");
  await pause(500);
  assert(await page.evaluate(() => document.activeElement?.id === "input"), "the terminal took focus back from the composer");
  await page.keyboard.down("Control");
  await page.keyboard.press("k");
  await page.keyboard.up("Control");
  const step = (label) => (e) => { throw new Error(`${label}: ${e.message}`); };
  await page.waitForSelector(".palette.show input", { visible: true, timeout: 5000 }).catch(step("Ctrl+K did not open the palette"));
  // The palette focuses its search field a moment after it shows (ui.ts show); type only once it has.
  await page.waitForFunction(() => document.activeElement?.matches(".palette input"), { timeout: 5000 }).catch(async (e) => {
    const at = await page.evaluate(() => { const a = document.activeElement; return a ? `${a.tagName.toLowerCase()}${a.id ? `#${a.id}` : ""}.${[...a.classList].join(".")}` : "none"; });
    step(`the palette's search field did not take focus (focus is on ${at})`)(e);
  });
  await page.keyboard.type("New terminal");
  await page.waitForFunction(() => document.querySelector(".palette .pal-item.sel .t")?.textContent === "New terminal", { timeout: 5000 }).catch(async (e) => {
    const rows = await page.$$eval(".palette .pal-item", (ns) => ns.slice(0, 6).map((n) => `${n.classList.contains("sel") ? "*" : " "}${n.textContent?.trim().slice(0, 60)}`)).catch(() => []);
    step(`the palette did not select New terminal (rows: ${JSON.stringify(rows)})`)(e);
  });
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => document.querySelectorAll(".term-tab").length === 2, { timeout: 15000 }).catch(step("New terminal did not add a second tab"));
  terms = await engineTerminals(page);
  assert(terms.length === 2, `the palette's New terminal did not open a second terminal (${terms.length})`);
  await audit(page, "wide, two tabs");
  await clickTop(page, ".term-tab.on .term-tab-x");
  await page.waitForFunction(() => document.querySelectorAll(".term-tab").length === 1, { timeout: 5000 });
  for (let i = 0; i < 20 && (await engineTerminals(page)).length !== 1; i++) await pause(150);
  assert((await engineTerminals(page)).length === 1, "closing a tab did not end its terminal");
  await clickTop(page, ".term-tab.on .term-tab-x");
  await page.waitForFunction(() => document.querySelector("#termDock")?.hidden === true, { timeout: 5000 });
  for (let i = 0; i < 20 && (await engineTerminals(page)).length !== 0; i++) await pause(150);
  assert((await engineTerminals(page)).length === 0, "the engine still runs a terminal after every tab was closed");
  log("palette > New terminal added a tab; each tab's x ended its terminal; the last one hid the panel");
}

const profile = mkdtempSync(join(tmpdir(), `lucid-qa-term-browser-${CDP_PORT}-`));
let engine = null;
let chrome = null;
let browser = null;
let failed = false;
try {
  ensureRendererBundle();
  ensurePty();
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
  await run(page);
  assert(errors.length === 0, `page errors:\n  ${errors.join("\n  ")}`);
  log("PASS");
} catch (e) {
  failed = true;
  console.error("[term-1] FAIL:", e instanceof Error ? e.message : e);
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
