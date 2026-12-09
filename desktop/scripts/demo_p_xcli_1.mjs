// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_xcli_1.mjs
//
// P-XCLI.1 (ADR-0791): real-UI proof for outside-agent lanes. A fake ACP agent (desktop/scripts/fixtures/xagent) is put
// on PATH under Claude Code's adapter name, the way npm installs it, and an ISOLATED QA engine is started with that
// PATH. Then, with real mouse and keyboard input in an isolated Chrome or Edge profile, in a wide and a narrow window:
//   1. Fleet > More > Outside agents opens the panel; Claude Code is Found, but Start is disabled: off by default;
//   2. the "Allow outside agents" switch turns them on and Start becomes enabled;
//   3. Start spawns a lane in its own worktree; its card shows "Outside the Lucid gate", and
//      document.elementFromPoint at the label's center hits the label;
//   4. a typed message flows to the agent and its reply flows back (the fake reports env=clean: no LUCID secrets);
//   5. an approval ask shows Allow once and Deny only (never Allow always); Allow once reaches the agent;
//   6. auditBoxes (demo_p_spacing_1.mjs) passes on the panel with the lane open;
//   7. Stop closes the worktree (its branch is kept) and Dismiss removes the card.
// Every control is clicked at its center after elementFromPoint proves it is the topmost thing there.
//
// Boot mode only: builds the renderer bundle when stale, starts `bun desktop/scripts/fleet_demo/start_qa_fleet.mjs
// <port>` (isolated temp HOME and data, never the user's instance) and a browser profile in a fresh temp dir with
// remote debugging, then stops both (LUCID_DEMO_KEEP=1 leaves them up).
//
// Env: LUCID_DEMO_PORT (default 7841), LUCID_DEMO_CDP_PORT (default 9351), LUCID_DEMO_CHROME (browser path),
//      LUCID_DEMO_HEADLESS=1, LUCID_DEMO_KEEP=1.
// Run: node desktop/scripts/demo_p_xcli_1.mjs

import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readdirSync, rmSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";
import { writeAgentShim } from "./fixtures/xagent/shim.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO = resolve(HERE, "..", "..");
const DESKTOP = join(REPO, "desktop");
const LABEL = "Outside the Lucid gate";
const LAYOUTS = [{ name: "wide", w: 1440, h: 900 }, { name: "narrow", w: 820, h: 680 }];

const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (c, m) => { if (!c) throw new Error(m); };
const log = (...a) => console.log("[xcli-1]", ...a);

function killTree(child) {
  if (!child || child.exitCode !== null) return;
  if (process.platform === "win32") spawnSync("taskkill", ["/pid", String(child.pid), "/T", "/F"], { stdio: "ignore" });
  else { try { process.kill(-child.pid, "SIGTERM"); } catch { child.kill("SIGTERM"); } }
}

function ensureRendererBundle() {
  const bundle = join(DESKTOP, "renderer", "app.bundle.js");
  const newest = readdirSync(join(DESKTOP, "renderer")).filter((f) => f.endsWith(".ts") && !f.endsWith(".test.ts"))
    .reduce((m, f) => Math.max(m, statSync(join(DESKTOP, "renderer", f)).mtimeMs), 0);
  if (existsSync(bundle) && statSync(bundle).mtimeMs >= newest) return;
  log("renderer bundle missing or stale: bun run build-renderer");
  const r = spawnSync("bun", ["run", "build-renderer"], { cwd: DESKTOP, stdio: "inherit", shell: process.platform === "win32" });
  assert(r.status === 0, "bun run build-renderer failed");
}

/** process.env with `dir` first on PATH, under the key this platform already uses (Windows spells it Path). */
function envWithPath(dir) {
  const env = { ...process.env };
  const key = Object.keys(env).find((k) => k.toLowerCase() === "path") ?? "PATH";
  env[key] = `${dir}${process.platform === "win32" ? ";" : ":"}${env[key] ?? ""}`;
  return env;
}

function startEngine(port, env) {
  return new Promise((ok, fail) => {
    const child = spawn("bun", [join(DESKTOP, "scripts", "fleet_demo", "start_qa_fleet.mjs"), String(port)], {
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

function startBrowser(cdpPort, url, profile) {
  const args = [
    `--remote-debugging-port=${cdpPort}`, `--user-data-dir=${profile}`, "--no-first-run", "--no-default-browser-check",
    "--disable-background-timer-throttling", "--disable-renderer-backgrounding", "--window-size=1480,1060",
    ...(process.env.LUCID_DEMO_HEADLESS === "1" ? ["--headless=new"] : []), url,
  ];
  return spawn(browserPath(), args, { stdio: "ignore", detached: process.platform !== "win32" });
}

async function connectBrowser(puppeteer, browserURL) {
  let last;
  for (let i = 0; i < 60; i++) {
    try { return await puppeteer.connect({ browserURL, defaultViewport: null }); } catch (e) { last = e; await pause(500); }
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
}

async function dismissToasts(page) {
  for (const b of await page.$$("#toasts .toast .h button")) await b.click().catch(() => {});
  await pause(200);
}

/** Click `sel` at its center with the real mouse, after proving elementFromPoint there hits it (or a child of it). */
async function clickReal(page, sel, label) {
  const h = await page.waitForSelector(sel, { visible: true, timeout: 15000 }).catch(() => null);
  assert(h, `${label}: ${sel} is not on screen`);
  await h.evaluate((n) => n.scrollIntoView({ block: "nearest" }));
  const box = await h.boundingBox();
  assert(box && box.width > 0 && box.height > 0, `${label}: ${sel} has no box`);
  const x = box.x + box.width / 2, y = box.y + box.height / 2;
  const top = await page.evaluate((s, px, py) => {
    const t = document.elementFromPoint(px, py);
    const el = document.querySelector(s);
    return { hit: !!t && !!el && (el === t || el.contains(t)), at: t ? `${t.tagName.toLowerCase()}${t.id ? `#${t.id}` : ""}.${[...t.classList].join(".")}` : "nothing" };
  }, sel, x, y);
  assert(top.hit, `${label}: elementFromPoint at its center is ${top.at}, not ${sel}`);
  await page.mouse.click(x, y);
  return top;
}

async function waitText(page, sel, text, label, timeout = 20000) {
  await page.waitForFunction((s, t) => [...document.querySelectorAll(s)].some((n) => n.textContent.includes(t)), { timeout }, sel, text)
    .catch(() => { throw new Error(`${label}: no ${sel} containing "${text}" within ${timeout} ms`); });
}

async function openPanel(page) {
  if (await page.$("#xagentsDock")) return;
  if (!(await page.$("#fleetGrid"))) await clickReal(page, "#ctFleet", "the Fleet button");
  await page.waitForSelector("#fleetGrid", { visible: true, timeout: 10000 });
  await clickReal(page, "[data-fleet-more]", "Fleet > More");
  const tagged = await page.evaluate(() => {
    const row = [...document.querySelectorAll(".att-menu-opt")].find((r) => r.textContent.includes("Outside agents") && r.getClientRects().length > 0);
    row?.setAttribute("data-demo-xa-row", "1");
    return !!row;
  });
  assert(tagged, "Fleet > More has no Outside agents row");
  await clickReal(page, "[data-demo-xa-row]", "More > Outside agents");
  await page.waitForSelector("#xagentsDock", { visible: true, timeout: 5000 });
}

async function audit(page, label) {
  const problems = await page.evaluate(auditBoxes, "#xagentsDock", MIN_GAP);
  assert(problems.length === 0, `${label}: auditBoxes found ${problems.length} spacing problem(s):\n  ${problems.join("\n  ")}`);
}

export async function verifyOutsideAgents(page) {
  const results = [];
  for (const layout of LAYOUTS) {
    await page.setViewport({ width: layout.w, height: layout.h, deviceScaleFactor: 1 });
    await pause(300);
    await dismissToasts(page);
    await openPanel(page);
    const L = (s) => `${layout.name}: ${s}`;

    // 1. found, but off by default
    await waitText(page, "[data-xa-agent='claude'] .xa-chip", "Found", L("Claude Code detected on PATH"));
    if (layout.name === "wide") {
      assert(await page.$eval("[data-xa-start='claude']", (b) => b.disabled), L("Start must be disabled while outside agents are off (off by default)"));
      assert(!(await page.$eval("[data-xa-enable]", (c) => c.checked)), L("the Allow outside agents switch must start unchecked"));
      // 2. the real switch turns them on
      await clickReal(page, "[data-xa-enable]", L("Allow outside agents"));
      await page.waitForFunction(() => document.querySelector("[data-xa-start='claude']")?.disabled === false, { timeout: 8000 })
        .catch(() => { throw new Error(L("Start did not enable after the switch was turned on")); });
    }

    // 3. Start a lane; the label is on its card and on top
    await clickReal(page, "[data-xa-start='claude']", L("Start Claude Code"));
    await page.waitForSelector("[data-xa-lane] [data-xa-gate]", { visible: true, timeout: 20000 });
    await waitText(page, "[data-xa-lane]:last-child [data-xa-status]", "Ready", L("the lane handshake"), 30000);
    const lane = "[data-xa-lane]:last-child";
    const gateText = await page.$eval(`${lane} [data-xa-gate]`, (n) => n.textContent.trim());
    assert(gateText === LABEL, L(`the lane label reads "${gateText}", not "${LABEL}"`));
    const gateHit = await clickReal(page, `${lane} [data-xa-gate]`, L("the Outside the Lucid gate label"));
    await page.mouse.move(4, 4); // let the label's tooltip go before the next control is hit-tested
    await pause(250);

    // 4. a typed message flows both ways
    await clickReal(page, `${lane} [data-xa-input]`, L("the message box"));
    await page.keyboard.type(`hello from the ${layout.name} demo`);
    await clickReal(page, `${lane} [data-xa-send]`, L("Send"));
    await waitText(page, `${lane} [data-xa-reply]`, `Echo: hello from the ${layout.name} demo`, L("the agent's reply"));
    await waitText(page, `${lane} [data-xa-reply]`, "env=clean", L("no LUCID secret reached the agent"));

    // 5. an approval ask: Allow once and Deny only
    await clickReal(page, `${lane} [data-xa-input]`, L("the message box"));
    await page.keyboard.type("edit notes [ask]");
    await page.keyboard.press("Enter");
    await page.waitForSelector(`${lane} .xa-ask`, { visible: true, timeout: 20000 });
    const opts = await page.$$eval(`${lane} [data-xa-opt]`, (bs) => bs.map((b) => b.textContent.trim()));
    assert(JSON.stringify(opts) === JSON.stringify(["Allow once", "Deny"]), L(`the ask offers ${JSON.stringify(opts)}, not Allow once and Deny`));
    // 6. spacing on the panel with a lane, its transcript and an open ask
    await audit(page, L("panel with an open ask"));
    await clickReal(page, `${lane} [data-xa-opt='allow']`, L("Allow once"));
    await waitText(page, `${lane} [data-xa-reply]`, "permission=selected:allow", L("the allow reached the agent"));
    await audit(page, L("panel after the turn"));

    // 7. Stop keeps the branch; Dismiss removes the card
    await clickReal(page, `${lane} [data-xa-stop]`, L("Stop"));
    await waitText(page, `${lane} .xa-lane-note`, "Branch", L("the stop note names the kept branch"), 30000);
    const before = await page.$$eval("[data-xa-lane]", (n) => n.length);
    await clickReal(page, `${lane} [data-xa-remove]`, L("Dismiss"));
    await page.waitForFunction((n) => document.querySelectorAll("[data-xa-lane]").length === n - 1, { timeout: 8000 }, before);
    results.push({ layout: layout.name, viewport: `${layout.w}x${layout.h}`, gateLabelHit: gateHit.at, options: opts });
  }
  return results;
}

if (process.argv[1]?.endsWith("demo_p_xcli_1.mjs")) {
  const port = Number(process.env.LUCID_DEMO_PORT ?? 7841);
  const cdpPort = Number(process.env.LUCID_DEMO_CDP_PORT ?? 9351);
  const keep = process.env.LUCID_DEMO_KEEP === "1";
  const bin = mkdtempSync(join(tmpdir(), "lucid-xcli-bin-"));
  const profile = mkdtempSync(join(tmpdir(), `lucid-xcli-browser-${cdpPort}-`));
  writeAgentShim(bin, "claude-agent-acp", process.execPath);
  const { default: puppeteer } = await import("puppeteer-core");
  let engine = null, chrome = null, browser = null;
  const base = `http://127.0.0.1:${port}/`;
  const errors = [];
  try {
    ensureRendererBundle();
    log(`starting the isolated QA engine on ${port} with the fake agent on PATH (${bin})`);
    engine = await startEngine(port, envWithPath(bin));
    log(`starting an isolated browser profile, CDP on ${cdpPort}`);
    chrome = startBrowser(cdpPort, base, profile);
    browser = await connectBrowser(puppeteer, `http://127.0.0.1:${cdpPort}`);
    let page = null;
    for (let i = 0; i < 40 && !page; i++) {
      page = (await browser.pages()).find((p) => p.url().startsWith(base)) ?? null;
      if (!page) await pause(500);
    }
    if (!page) { page = await browser.newPage(); await page.goto(base, { waitUntil: "domcontentloaded" }); }
    page.on("pageerror", (e) => errors.push(String(e?.message ?? e)));
    await page.waitForSelector("#ctFleet", { timeout: 60000 });
    const served = await page.evaluate(async () => (await (await fetch("/app.js", { cache: "no-store" })).text()).includes("xagentsDock"));
    assert(served, "the served /app.js has no outside-agents panel: rebuild the renderer (cd desktop && bun run build-renderer)");
    await passGates(page);
    const results = await verifyOutsideAgents(page);
    assert(errors.length === 0, `page errors: ${errors.join(" | ")}`);
    console.log(JSON.stringify(results, null, 2));
    console.log("P-XCLI.1 passed: off by default, the switch turns outside agents on, a lane spawned from PATH shows \"Outside the Lucid gate\" on top, messages and an approval flow both ways with a clean environment, spacing audit clean, Stop and Dismiss work, in a wide and a narrow window.");
  } finally {
    await browser?.disconnect().catch(() => {});
    if (keep) log(`left running: ${base} (CDP http://127.0.0.1:${cdpPort})`);
    else {
      killTree(chrome);
      killTree(engine);
      rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 300 });
      rmSync(bin, { recursive: true, force: true });
    }
  }
}
