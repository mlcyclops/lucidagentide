// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_term_2.mjs
//
// P-TERM.2 (ADR-0801): real-UI proof of outside agents in the built-in terminal and the classic hub in a tab, against
// an ISOLATED QA engine, the REAL lucid-pty sidecar and fakes on PATH (desktop/scripts/fixtures/xagent):
//   `claude-agent-acp` the fake ACP agent (session id xagent-session-1), `claude`, `codex` and `lucid` the fake
//   interactive CLI, which prints `fake-<name> ready`, its argv, whether any LUCID secret reached it and whether the
//   data root did. Codex has no adapter on PATH, so its row reads "Adapter missing". With real mouse and keyboard input:
//   1. wide window: Fleet > More > Outside agents, the switch on; Codex's Start in terminal opens a Terminal panel tab
//      whose label "Outside the Lucid gate" is topmost at its center; the xterm DOM shows the fake's banner with
//      `--sandbox workspace-write` and a clean environment, in the agent's own worktree (not the workspace); typed input
//      reaches it; auditBoxes on both panels; Stop ends the terminal and keeps the branch;
//   2. Claude Code over ACP: Start, a message and its reply, then Continue in terminal stops the chat and opens a tab
//      running `claude --resume xagent-session-1` (the fake prints that argv) in the same worktree; Stop;
//   3. Fleet > More > Classic hub in a terminal opens a built-in tab labeled Classic hub running `lucid hub` (the fake
//      prints `argv: hub` and `data-root: set`), not an external window;
//   4. narrow window: Start in terminal again (label topmost, tab name on one line, auditBoxes), then the Allow outside
//      agents switch turned off ends that terminal at once and the card says why; Stop closes the worktree.
// Every control is clicked at its center after elementFromPoint proves it is the topmost thing there.
//
// Run with bun (start_qa_fleet requires bun): bun desktop/scripts/demo_p_term_2.mjs
// Env: LUCID_DEMO_PORT (engine, default 7858), LUCID_DEMO_CDP_PORT (browser, default 9368), LUCID_DEMO_CHROME
// (browser executable), LUCID_DEMO_HEADLESS=1, LUCID_DEMO_KEEP=1 (leave engine and browser running).

import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";
import { writeAgentShim, writeCliShim } from "./fixtures/xagent/shim.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO = resolve(HERE, "..", "..");
const DESKTOP = join(REPO, "desktop");
const ENGINE_PORT = Number(process.env.LUCID_DEMO_PORT ?? 7858);
const CDP_PORT = Number(process.env.LUCID_DEMO_CDP_PORT ?? 9368);
const LABEL = "Outside the Lucid gate";
const WIDE = { width: 1440, height: 900 };
const NARROW = { width: 900, height: 720 };

const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (c, m) => { if (!c) throw new Error(m); };
const log = (...a) => console.log("[term-2]", ...a);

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

/** process.env with `dir` first on PATH, under the key this platform already uses (Windows spells it Path). */
function envWithPath(dir) {
  const env = { ...process.env };
  const key = Object.keys(env).find((k) => k.toLowerCase() === "path") ?? "PATH";
  env[key] = `${dir}${process.platform === "win32" ? ";" : ":"}${env[key] ?? ""}`;
  return env;
}

function startEngine(env) {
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
  await dismissToasts(page);
}

async function dismissToasts(page) {
  for (const b of await page.$$("#toasts .toast .h button")) await b.click().catch(() => {});
  await pause(200);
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
  await page.waitForSelector(sel, { visible: true, timeout: 15000 }).catch(() => { throw new Error(`${sel} is not on screen`); });
  const p = await topmost(page, sel);
  await page.mouse.click(p.x, p.y);
  await page.mouse.move(4, 4); // let a tooltip go before the next control is hit-tested
}

async function fleetMore(page, label) {
  // Not open yet, or minimized to its pill by composerOnTop: the Fleet button (re)opens it.
  const shown = await page.$eval("[data-fleet-more]", (n) => n.getClientRects().length > 0).catch(() => false);
  if (!shown) await clickTop(page, "#ctFleet");
  await page.waitForSelector("[data-fleet-more]", { visible: true, timeout: 10000 });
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
  // The picked menu fades out for 160 ms (ui.ts popover) above what it opened; a user's next click comes after that.
  await page.waitForFunction(() => !document.querySelector(".att-menu"), { timeout: 3000 });
}

async function waitText(page, sel, text, label, timeout = 20000) {
  await page.waitForFunction((s, t) => [...document.querySelectorAll(s)].some((n) => n.textContent.includes(t)), { timeout }, sel, text)
    .catch(() => { throw new Error(`${label}: no ${sel} containing "${text}" within ${timeout} ms`); });
}

const rowsText = (page) => page.$$eval(".term-pane:not([hidden]) .xterm-rows > div", (ns) => ns.map((n) => (n.textContent ?? "").replace(/\u00a0/g, " ").trimEnd()));

/** What the engine holds for the active tab's terminal: its status, exit code, error, bytes of output, and the first
 *  of those bytes as the program wrote them (escape sequences visible), read from the stream for a moment. */
function engineSide(page) {
  return page.evaluate(async () => {
    const id = document.querySelector(".term-tab.on")?.getAttribute("data-term-tab") ?? "";
    if (!id) return "no active terminal tab";
    const headers = { "x-lucid-token": document.querySelector('meta[name="lucid-token"]')?.content ?? "" };
    const list = (await (await fetch("/api/terminal", { cache: "no-store", headers })).json())?.data?.terminals ?? [];
    const t = list.find((x) => x.id === id);
    if (!t) return `the engine no longer has terminal ${id}`;
    const ac = new AbortController();
    setTimeout(() => ac.abort(), 1500);
    let text = "";
    try {
      const res = await fetch(`/api/terminal/stream?id=${id}&from=0`, { cache: "no-store", headers, signal: ac.signal });
      const reader = res.body.getReader();
      const dec = new TextDecoder();
      for (;;) { const { value, done } = await reader.read(); if (done) break; text += dec.decode(value, { stream: true }); }
    } catch { /* aborted: what arrived is enough */ }
    const out = text.split("\n").filter(Boolean).map((l) => { try { return JSON.parse(l); } catch { return null; } }).filter((e) => e?.t === "out")
      .map((e) => new TextDecoder().decode(Uint8Array.from(atob(e.d), (c) => c.charCodeAt(0)))).join("");
    return `terminal ${id}: status ${t.status}, code ${t.code}, error ${JSON.stringify(t.error)}, program ${t.program}, ${t.end} bytes; first bytes ${JSON.stringify(out.slice(0, 600))}`;
  });
}

/** Wait until a row of the active terminal reads exactly `line` (the program's own output, not typed text). */
async function waitRow(page, line, label, timeout = 30000) {
  await page.waitForFunction((m) => [...document.querySelectorAll(".term-pane:not([hidden]) .xterm-rows > div")].some((n) => (n.textContent ?? "").replace(/\u00a0/g, " ").trim() === m), { timeout }, line)
    .catch(async () => {
      const rows = (await rowsText(page)).filter((r) => r.trim());
      throw new Error(`${label}: no row reads "${line}"; rows:\n  ${rows.join("\n  ") || "(none)"}\n  engine: ${await engineSide(page).catch((e) => `unreadable (${e.message})`)}`);
    });
}

async function audit(page, root, label) {
  const bad = await page.evaluate(auditBoxes, root, MIN_GAP);
  assert(bad.length === 0, `auditBoxes ${root} (${label}):\n  ${bad.join("\n  ")}`);
}

/** The newest running outside-agent terminal the engine has under `name`: the one an action just opened. */
async function newestGateTerminal(page, name, label) {
  for (let i = 0; i < 60; i++) {
    const hit = (await engineTerminals(page)).filter((t) => t.outsideGate && t.label === name && t.status === "running").sort((a, b) => b.startedAt - a.startedAt)[0];
    if (hit) return hit;
    await pause(250);
  }
  throw new Error(`${label}: the engine runs no outside-agent terminal named ${name}`);
}

/** The terminal the action just opened is the ACTIVE tab, found by its engine id (never whichever tab happens to be
 *  on): its label reads LABEL and is topmost, and the tab name stays on one line. Returns the engine's terminal. */
async function gateTab(page, name, label) {
  const term = await newestGateTerminal(page, name, label);
  await page.waitForSelector(`#termDock:not([hidden]) .term-tab.on[data-term-tab="${term.id}"] .term-tab-gate`, { visible: true, timeout: 15000 })
    .catch(async () => {
      const on = await page.$eval(".term-tab.on", (n) => n.getAttribute("data-term-tab")).catch(() => "none");
      throw new Error(`${label}: ${name}'s new terminal ${term.id} is not the active tab with the "${LABEL}" label (the active tab is ${on})`);
    });
  const tab = await page.$eval(".term-tab.on", (n) => ({ name: n.querySelector(".term-tab-nm")?.textContent ?? "", gate: n.querySelector(".term-tab-gate")?.textContent?.trim() ?? "" }));
  assert(tab.name === name && tab.gate === LABEL, `${label}: the tab reads "${tab.name}" / "${tab.gate}"`);
  await topmost(page, ".term-tab.on .term-tab-gate");
  const wrapped = await page.$$eval(".term-tab-nm, .term-tab-gate", (ns) => ns.filter((n) => getComputedStyle(n).whiteSpace !== "nowrap" || n.getClientRects().length > 1).length);
  assert(wrapped === 0, `${label}: a tab name or label can wrap`);
  const z = await page.$eval("#termDock", (d) => Number(getComputedStyle(d).zIndex));
  assert(z === 90, `${label}: the Terminal panel is on z ${z}, not the Side panel tier (90)`);
  return term;
}

/** ADR-0801: with the Terminal panel open, the composer stays usable. The Fleet dock (a separate surface the demo
 *  opened) is minimized first; then the panel ends above the composer, inside the center column, and #input and #send
 *  are each the topmost thing at their own centers. */
async function composerOnTop(page, label) {
  const min = await page.$("#fleetDock [data-dock-min]");
  // Setup, not the thing under test, and the terminal may sit over the dock's header: a DOM click.
  if (min && (await min.evaluate((n) => n.getClientRects().length > 0))) await min.evaluate((n) => n.click());
  await pause(300);
  const g = await page.evaluate(() => {
    const d = document.querySelector("#termDock")?.getBoundingClientRect();
    const c = document.querySelector("main.center .composer-wrap")?.getBoundingClientRect();
    const m = document.querySelector("main.center")?.getBoundingClientRect();
    return d && c && m ? { shown: !document.querySelector("#termDock").hidden, above: d.bottom <= c.top + 0.5, inside: d.left >= m.left - 0.5 && d.right <= m.right + 0.5 } : null;
  });
  assert(g?.shown, `${label}: the Terminal panel is not open`);
  assert(g.above, `${label}: the Terminal panel reaches into the composer`);
  assert(g.inside, `${label}: the Terminal panel leaves the center column`);
  await topmost(page, "#input");
  await topmost(page, "#send");
  log(`${label}: the panel sits above the composer in the center column; #input and #send are topmost`);
}

async function hideTerminal(page) {
  await clickTop(page, "[data-term-hide]");
  await page.waitForFunction(() => document.querySelector("#termDock")?.hidden === true, { timeout: 5000 });
}

async function openOutsideAgents(page) {
  if (await page.$("#xagentsDock")) return;
  await fleetMore(page, "Outside agents");
  await page.waitForSelector("#xagentsDock", { visible: true, timeout: 5000 });
}

async function engineTerminals(page) {
  return (await api(page, "/api/terminal"))?.data?.terminals ?? [];
}

const laneSel = (agent) => `[data-xa-lane][data-demo-agent='${agent}']`;

/** Tag the newest card of `agentLabel` so later selectors find it. */
async function tagLane(page, agentLabel, agent) {
  await page.waitForFunction((l) => [...document.querySelectorAll("[data-xa-lane]")].some((c) => c.querySelector(".xa-lane-name")?.textContent === l && !c.hasAttribute("data-demo-agent")), { timeout: 20000 }, agentLabel);
  await page.evaluate((l, a) => {
    for (const old of document.querySelectorAll(`[data-demo-agent='${a}']`)) old.removeAttribute("data-demo-agent");
    const card = [...document.querySelectorAll("[data-xa-lane]")].filter((c) => c.querySelector(".xa-lane-name")?.textContent === l).at(-1);
    card?.setAttribute("data-demo-agent", a);
  }, agentLabel, agent);
}

/** Record where each press, release and click lands from now on (a lost click says which element took it). */
function traceClicks(page) {
  return page.evaluate(() => {
    const w = /** @type {any} */ (window);
    w.__demoTrace = [];
    if (w.__demoTraced) return;
    w.__demoTraced = true;
    const name = (n) => (n instanceof Element ? `${n.tagName.toLowerCase()}${n.id ? `#${n.id}` : ""}${[...n.classList].map((c) => `.${c}`).join("")}${n.hasAttribute("data-xa-stop") ? "[data-xa-stop]" : ""}${n.isConnected ? "" : " (detached)"}` : String(n));
    for (const type of ["pointerdown", "mousedown", "pointerup", "mouseup", "click"]) {
      document.addEventListener(type, (e) => { w.__demoTrace.push(`${type}:${name(e.target)}${e.defaultPrevented ? " (prevented)" : ""}`); }, true);
    }
  });
}

async function stopLane(page, agent, label) {
  await traceClicks(page);
  await clickTop(page, `${laneSel(agent)} [data-xa-stop]`);
  // The kept branch, or the honest error a stop that could not finish leaves on the card (then the engine's view).
  const note = await page.waitForFunction((s) => {
    const t = document.querySelector(`${s} .xa-lane-note`)?.textContent ?? "";
    return /is kept\.|committed on branch|did not end|could not be confirmed|Agent not stopped/.test(t) ? t : false;
  }, { timeout: 70000 }, laneSel(agent)).then((h) => h.jsonValue()).catch(() => "");
  if (!/is kept\.|committed on branch/.test(note)) {
    const terms = await engineTerminals(page);
    const stopBtn = await page.$eval(`${laneSel(agent)} [data-xa-stop]`, (b) => `${b.textContent.trim()}${b.disabled ? " (disabled)" : ""}`).catch(() => "none");
    const trace = await page.evaluate(() => /** @type {any} */ (window).__demoTrace ?? []);
    throw new Error(`${label}: Stop did not keep the branch; the card says ${JSON.stringify(note)}; its Stop button: ${stopBtn}; pointer events: ${trace.join(" > ") || "(none)"}; engine terminals: ${JSON.stringify(terms.map((t) => ({ id: t.id, label: t.label, status: t.status, code: t.code, error: t.error })))}`);
  }
  await clickTop(page, `${laneSel(agent)} [data-xa-remove]`);
  await page.waitForFunction((s) => !document.querySelector(s), { timeout: 8000 }, laneSel(agent));
}

async function run(page, ws) {
  const js = await (await fetch(`http://127.0.0.1:${ENGINE_PORT}/app.js`)).text();
  const css = await (await fetch(`http://127.0.0.1:${ENGINE_PORT}/styles.css`)).text();
  assert(js.includes("data-xa-handoff") && js.includes("data-xa-term") && js.includes("term-tab-gate"), "the served /app.js does not carry P-TERM.2: rebuild the renderer");
  assert(css.includes(".term-tab-gate") && css.includes(".xa-st-terminal"), "the served /styles.css does not carry the P-TERM.2 styles");
  const st = (await api(page, "/api/terminal"))?.data;
  assert(st?.available === true && st.policy?.allowed === true, `the engine does not offer the terminal: ${JSON.stringify(st).slice(0, 300)}`);
  log("served /app.js and /styles.css carry P-TERM.2; the engine offers the terminal");

  // 1. wide: Codex has no adapter; Start in terminal
  await page.setViewport({ ...WIDE, deviceScaleFactor: 1 });
  await openOutsideAgents(page);
  await clickTop(page, "[data-xa-enable]");
  await waitText(page, "[data-xa-agent='codex'] .xa-chip", "Adapter missing", "Codex is found without its adapter");
  await waitText(page, "[data-xa-agent='codex'] .xa-agent-detail", "Start in terminal runs it in the Terminal panel", "the row says what Start in terminal does");
  await page.waitForFunction(() => document.querySelector("[data-xa-term='codex']")?.disabled === false, { timeout: 8000 })
    .catch(() => { throw new Error("Start in terminal did not enable after outside agents were turned on"); });
  await clickTop(page, "[data-xa-term='codex']");
  await gateTab(page, "Codex", "wide, Codex");
  await waitRow(page, "fake-codex ready", "Codex's banner");
  await waitRow(page, "argv: --sandbox workspace-write", "Codex keeps its own workspace-write sandbox");
  await waitRow(page, "env: clean", "no LUCID secret reached Codex");
  let terms = await engineTerminals(page);
  const codexTerm = terms.find((t) => t.outsideGate && t.label === "Codex");
  assert(codexTerm && codexTerm.cwd !== ws && codexTerm.cwd.includes(".lucid-worktrees"), `Codex's terminal is not in its own worktree: ${JSON.stringify(terms)}`);
  await page.waitForFunction(() => !!document.activeElement?.closest("#termDock .xterm"), { timeout: 10000 }).catch(() => { throw new Error("the new tab did not take focus"); });
  await page.keyboard.type("hello cli", { delay: 25 });
  await page.keyboard.press("Enter");
  await waitRow(page, "you typed: hello cli", "typed input reaches the CLI");
  log(`Codex runs in a tab labeled "${LABEL}" in its worktree (${codexTerm.cwd}); banner, argv and clean env read from the xterm DOM; input reaches it`);
  await audit(page, "#termDock", "wide, Codex tab");
  await tagLane(page, "Codex", "codex");
  await waitText(page, `${laneSel("codex")} [data-xa-status]`, "In terminal", "the card says it runs in the terminal");
  await hideTerminal(page);
  await audit(page, "#xagentsDock", "wide, a lane in a terminal");
  await stopLane(page, "codex", "Codex");
  for (let i = 0; i < 20 && (await engineTerminals(page)).some((t) => t.id === codexTerm.id); i++) await pause(150);
  assert(!(await engineTerminals(page)).some((t) => t.id === codexTerm.id), "Stop did not end Codex's terminal");
  log("Stop ended Codex's terminal and kept its branch");

  // 2. Claude Code over ACP, then Continue in terminal
  await clickTop(page, "[data-xa-start='claude']");
  await tagLane(page, "Claude Code", "claude");
  await waitText(page, `${laneSel("claude")} [data-xa-status]`, "Ready", "the ACP handshake", 30000);
  await clickTop(page, `${laneSel("claude")} [data-xa-input]`);
  await page.keyboard.type("hello before the handoff");
  await page.keyboard.press("Enter");
  await waitText(page, `${laneSel("claude")} [data-xa-reply]`, "Echo: hello before the handoff", "the chat's reply");
  await waitText(page, `${laneSel("claude")} [data-xa-handoff]`, "Continue in terminal", "a chat with a conversation offers Continue in terminal");
  await clickTop(page, `${laneSel("claude")} [data-xa-handoff]`);
  await gateTab(page, "Claude Code", "wide, Claude Code");
  await waitRow(page, "fake-claude ready", "Claude Code's CLI banner");
  await waitRow(page, "argv: --resume xagent-session-1", "the CLI resumes the ACP conversation by its id");
  await waitRow(page, "env: clean", "no LUCID secret reached Claude Code's CLI");
  terms = await engineTerminals(page);
  const claudeTerm = terms.find((t) => t.outsideGate && t.label === "Claude Code" && t.status === "running");
  assert(claudeTerm && claudeTerm.cwd.includes(".lucid-worktrees"), `the resumed CLI is not in the agent's worktree: ${JSON.stringify(terms)}`);
  await hideTerminal(page);
  await waitText(page, `${laneSel("claude")} [data-xa-status]`, "In terminal", "the card moved to the terminal");
  await waitText(page, `${laneSel("claude")} .xa-lane-note`, "resumed this conversation", "the card says the conversation was resumed");
  assert(await page.$eval(`${laneSel("claude")} [data-xa-bar]`, (n) => n.hidden), "the card still offers a message box after the handoff");
  await clickTop(page, `${laneSel("claude")} [data-xa-show]`);
  await page.waitForFunction((id) => document.querySelector(".term-tab.on")?.getAttribute("data-term-tab") === id, { timeout: 8000 }, claudeTerm.id);
  await hideTerminal(page);
  await stopLane(page, "claude", "Claude Code");
  log("Continue in terminal stopped the chat and ran `claude --resume xagent-session-1` in the same worktree; Show terminal and Stop work");

  // 3. Classic hub in a built-in tab
  const compiled = existsSync(join(REPO, "bin", process.platform === "win32" ? "lucid.exe" : "lucid"));
  await clickTop(page, "[data-xa-close]");
  await fleetMore(page, "Classic hub in a terminal");
  await page.waitForFunction(() => document.querySelector(".term-tab.on .term-tab-nm")?.textContent === "Classic hub", { timeout: 15000 })
    .catch(() => { throw new Error("Classic hub did not open a built-in terminal tab"); });
  if (compiled) log("a compiled bin/lucid exists, so the real hub runs: banner checks skipped");
  else {
    await waitRow(page, "fake-lucid ready", "the hub's launcher");
    await waitRow(page, "argv: hub", "the launcher runs `hub`");
    await waitRow(page, "data-root: set", "the hub gets this engine's data root, so it attaches here");
    await waitRow(page, "env: clean", "no LUCID token reached the hub's terminal");
  }
  assert(!(await page.$(".term-tab.on .term-tab-gate")), "the classic hub's tab must not say it is outside the gate");
  await audit(page, "#termDock", "wide, the classic hub tab");
  log("Fleet > More > Classic hub in a terminal opened `lucid hub` in a built-in tab");
  await composerOnTop(page, "wide");
  await clickTop(page, ".term-tab.on .term-tab-x");
  await page.waitForFunction(() => document.querySelector("#termDock")?.hidden === true, { timeout: 5000 });

  // 4. narrow: Start in terminal again, then the switch off ends it at once
  await page.setViewport({ ...NARROW, deviceScaleFactor: 1 });
  await pause(300);
  await dismissToasts(page);
  if (await page.$("#termDock:not([hidden])")) await hideTerminal(page);
  await openOutsideAgents(page);
  await clickTop(page, "[data-xa-term='codex']");
  await gateTab(page, "Codex", "narrow, Codex");
  await waitRow(page, "fake-codex ready", "Codex's banner, narrow");
  await audit(page, "#termDock", "narrow, Codex tab");
  const narrowTerm = (await engineTerminals(page)).find((t) => t.outsideGate && t.status === "running");
  assert(narrowTerm, "no running outside-agent terminal in the narrow pass");
  await hideTerminal(page);
  await tagLane(page, "Codex", "codex");
  await audit(page, "#xagentsDock", "narrow, a lane in a terminal");
  await clickTop(page, "[data-xa-enable]");
  await waitText(page, `${laneSel("codex")} [data-xa-status]`, "Ended", "turning outside agents off ends the terminal lane");
  await waitText(page, `${laneSel("codex")} .xa-lane-note`, "Its terminal was ended", "the card says why its terminal ended");
  for (let i = 0; i < 40 && (await engineTerminals(page)).some((t) => t.id === narrowTerm.id && t.status === "running"); i++) await pause(150);
  assert(!(await engineTerminals(page)).some((t) => t.id === narrowTerm.id && t.status === "running"), "the terminal still runs after outside agents were turned off");
  log("turning Allow outside agents off ended the agent's terminal at once, and its card says why");
  await stopLane(page, "codex", "Codex, narrow");

  // ADR-0801: the composer stays usable with a terminal open, narrow too.
  await clickTop(page, "[data-xa-close]");
  if (await page.$("#termDock:not([hidden])")) await hideTerminal(page);
  await fleetMore(page, "Classic hub in a terminal");
  await page.waitForFunction(() => document.querySelector(".term-tab.on .term-tab-nm")?.textContent === "Classic hub" && !document.querySelector("#termDock")?.hidden, { timeout: 15000 });
  await composerOnTop(page, "narrow");
  await audit(page, "#termDock", "narrow, the classic hub tab");
  await clickTop(page, ".term-tab.on .term-tab-x");
}

const profile = mkdtempSync(join(tmpdir(), `lucid-qa-term2-browser-${CDP_PORT}-`));
const bin = mkdtempSync(join(tmpdir(), "lucid-term2-bin-"));
let engine = null;
let chrome = null;
let browser = null;
let failed = false;
try {
  ensureRendererBundle();
  ensurePty();
  writeAgentShim(bin, "claude-agent-acp", process.execPath);
  for (const name of ["claude", "codex", "lucid"]) writeCliShim(bin, name, process.execPath);
  log(`starting the isolated QA engine on ${ENGINE_PORT} with the fakes on PATH (${bin})`);
  engine = await startEngine(envWithPath(bin));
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
  const consoleErrors = [];
  page.on("console", (m) => { if (m.type() === "error") consoleErrors.push(m.text()); });
  await page.waitForSelector("#ctFleet", { timeout: 60000 });
  await passGates(page);
  try {
    await run(page, fleet.workspace);
  } catch (e) {
    // A thrown handler (an unhandled rejection in a click) is a page error: say it, and the console's, with the failure.
    const said = [...errors, ...consoleErrors.slice(-10).map((t) => `console: ${t}`)];
    throw new Error(`${e instanceof Error ? e.message : e}${said.length ? `\n  page errors:\n  ${said.join("\n  ")}` : ""}`);
  }
  assert(errors.length === 0, `page errors:\n  ${errors.join("\n  ")}`);
  log("PASS");
} catch (e) {
  failed = true;
  console.error("[term-2] FAIL:", e instanceof Error ? e.message : e);
} finally {
  if (process.env.LUCID_DEMO_KEEP === "1") {
    log(`kept running: engine http://127.0.0.1:${ENGINE_PORT}/ , browser CDP http://127.0.0.1:${CDP_PORT}`);
    await browser?.disconnect().catch(() => {});
  } else {
    await browser?.close().catch(() => {});
    killTree(chrome);
    killTree(engine);
    await pause(1000);
    for (const d of [profile, bin]) { try { rmSync(d, { recursive: true, force: true, maxRetries: 5, retryDelay: 300 }); } catch { /* a file still held */ } }
  }
}
process.exit(failed ? 1 : 0);
