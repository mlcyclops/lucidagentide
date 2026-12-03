// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// desktop/scripts/demo_p_worlds_kg14.mjs - P-WORLDS.KG14 (ADR-0719): the agents' approval asks float in the Knowledge
// World's top-left corner and are answered there, driven like a user in the real UI.
//
// Attach only to an isolated QA engine and a disposable browser.
//   Engine:  bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7881
//   Browser: chrome --remote-debugging-port=9381 --user-data-dir=<temp dir>
//   Run:     LUCID_DEMO_ISOLATED=1 LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9381 LUCID_DEMO_URL=http://127.0.0.1:7881/
//            [LUCID_DEMO_OUTPUT_DIR=out/demo-p-worlds-kg14] node desktop/scripts/demo_p_worlds_kg14.mjs
//
// Proves: the main chat is given a scripted task that asks once (typed into the composer, as a user would), the
// world opens, two lanes are seeded (seed_fleet.mjs --no-main --lanes 2) and each asks once; inside the world the
// three asks arrive as cards in the top-left corner naming their agents (Main agent and the two lanes), each with its
// command; Explain answers inline (or says none is available); wide and narrow the stack is hit-testable and
// auditBoxes clean; one lane is allowed once, the other denied, Main's ask allowed once; each card leaves, the lanes
// leave needs-approval and the main chat's card is answered. No page error.

import { spawn } from "node:child_process";
import { mkdir, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const SIZES = [{ name: "wide", width: 1600, height: 1000 }, { name: "narrow", width: 1100, height: 800 }];
const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], .toast .h button[aria-label^=dismiss i]";
const MARKERS = ["kgw-asks", "needs your approval"];
const MAIN_SCRIPT = "penalty-shootout-game";
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (ok, message) => { if (!ok) throw new Error(message); };

export async function verifyKg14(page, base, outputDir) {
  await mkdir(outputDir, { recursive: true });
  const errors = [];
  const onError = (e) => errors.push(e.message);
  const onConsole = (m) => { if (m.type() === "error" && /WebGLProgram|Shader Error|THREE\./.test(m.text())) errors.push(m.text().slice(0, 600)); };
  page.on("pageerror", onError);
  page.on("console", onConsole);
  const cdp = await page.target().createCDPSession();
  let label = "startup";
  let seeder = null;
  const until = async (read, message, ms = 20000) => {
    for (const deadline = Date.now() + ms; ; await pause(200)) {
      const v = await read();
      if (v) return v;
      if (Date.now() > deadline) throw new Error(`${label}: ${message}`);
    }
  };
  const probe = (key) => page.evaluate((k) => { const p = window.__kgwProbe; return p ? p[k]() : null; }, key);
  const asks = async () => (await probe("asks")) ?? { asks: [], shown: [], count: 0 };
  const center = async (selector) => {
    await page.waitForSelector(selector, { visible: true, timeout: 10000 });
    const hit = await page.$eval(selector, (e) => {
      e.scrollIntoView({ block: "nearest", inline: "nearest" });
      const r = e.getBoundingClientRect(), x = r.left + r.width / 2, y = r.top + r.height / 2, top = document.elementFromPoint(x, y);
      return { x, y, ok: r.width > 0 && r.height > 0 && !!top && e.contains(top), top: top?.outerHTML.slice(0, 160) };
    });
    assert(hit.ok, `${label}: ${selector} center is covered by ${hit.top}`);
    return hit;
  };
  const click = async (selector) => { const p = await center(selector); await page.mouse.click(p.x, p.y); };
  const audit = async (selector) => { const issues = await page.evaluate(auditBoxes, selector, MIN_GAP); assert(!issues.length, `${label}: auditBoxes(${selector}): ${issues.join(" | ")}`); };
  const shot = (name) => page.screenshot({ path: join(outputDir, `${label}-${name}.png`) });
  const clearGates = async () => {
    for (let n = 0, idle = 0; n < 50 && idle < 10; n++) {
      const t = await page.evaluate((s) => {
        for (const g of document.querySelectorAll(s)) { const r = g.getBoundingClientRect(); if (!r.width || !r.height || g.disabled) continue; const x = r.left + r.width / 2, y = r.top + r.height / 2; if (g.contains(document.elementFromPoint(x, y))) return { x, y }; }
        return null;
      }, GATES);
      if (!t) { idle++; await pause(350); continue; }
      idle = 0; await page.mouse.click(t.x, t.y); await pause(350);
    }
  };
  const fleet = async () => {
    const r = await page.evaluate(async () => {
      const token = document.querySelector('meta[name="lucid-token"]')?.getAttribute("content");
      const res = await fetch("/api/fleet/status", { headers: { "x-lucid-token": token ?? "" } });
      return res.ok ? res.json() : null;
    });
    return r?.data ?? r;
  };

  try {
    const url = new URL(base);
    url.searchParams.set("kgwDemo", "1");
    await cdp.send("Emulation.setDeviceMetricsOverride", { width: SIZES[0].width, height: SIZES[0].height, deviceScaleFactor: 1, mobile: false });
    await page.goto(url.href, { waitUntil: "domcontentloaded" });
    await page.waitForSelector("[data-rail=knowledge]", { timeout: 60000 });
    await clearGates();
    const bundle = await page.evaluate(async () => {
      const src = [...document.scripts].map((s) => s.src).find((s) => /\/app\.js(?:[?#]|$)/.test(s));
      return src ? { url: src, text: await (await fetch(src, { cache: "no-store" })).text() } : null;
    });
    assert(bundle, "no served app.js");
    for (const m of MARKERS) assert(bundle.text.includes(m), `stale served bundle ${bundle.url}: missing ${m}. Rebuild the renderer (cd desktop && bun run build-renderer).`);

    // ---- the main chat gets a scripted task that asks once, typed into the composer like a user
    label = "main";
    await page.waitForSelector("#input", { visible: true, timeout: 20000 });
    await page.click("#input");
    await page.keyboard.type(`[script ${MAIN_SCRIPT}] Build the penalty shootout mini game`);
    await page.keyboard.press("Enter");
    await pause(1500);

    // ---- into the world; two lanes are seeded while the user is in it
    label = "wide";
    await clearGates();
    if (!await page.$("#knowledge:not([hidden])")) await click("[data-rail=knowledge]");
    await click("#kgWorld");
    await page.waitForSelector("#kgwView.open", { visible: true, timeout: 40000 });
    await until(async () => (await probe("scene"))?.frames > 10, "the world never drew 10 frames", 40000);
    await until(async () => (await probe("asks")) !== null, "the world has no asks stack (KgwDeps.asks not wired)");
    seeder = spawn("bun", ["desktop/scripts/fleet_demo/seed_fleet.mjs", base, "--no-main", "--lanes", "2"], { stdio: "ignore", shell: process.platform === "win32" });

    const three = await until(async () => { const a = await asks(); return a.count >= 3 ? a : null; }, "three asks (Main and two lanes) never reached the world", 150000);
    const main = three.asks.find((a) => !a.lane);
    const lanes = three.asks.filter((a) => a.lane);
    assert(main && main.agent === "Main agent", `no Main agent ask: ${JSON.stringify(three.asks)}`);
    assert(lanes.length >= 2 && lanes.every((a) => a.agent && a.agent !== "Main agent"), `lane asks do not name their lanes: ${JSON.stringify(lanes)}`);
    for (const a of three.asks) assert(a.summary && a.expiresIn > 0, `an ask without a preview or countdown: ${JSON.stringify(a)}`);
    await pause(600);
    await audit(".kgw-asks");
    for (const id of three.shown) await center(`[data-kgw-ask="${id}"] [data-kgw-ask-act="once"]`); // every shown card's Allow is clickable
    await shot("asks");

    // Explain on a command ask answers inline (QA has no model: "No explanation available" is the honest answer)
    const exec = three.asks.find((a) => a.type === "exec");
    if (exec) {
      await click(`[data-kgw-ask="${exec.id}"] [data-kgw-ask-act="explain"]`);
      await until(async () => (await asks()).asks.find((a) => a.id === exec.id)?.explained, "Explain never answered", 30000);
    }

    // ---- narrow: the same stack fits
    label = "narrow";
    await cdp.send("Emulation.setDeviceMetricsOverride", { width: SIZES[1].width, height: SIZES[1].height, deviceScaleFactor: 1, mobile: false });
    await pause(900);
    await audit(".kgw-asks");
    await shot("asks");

    // ---- answer: lane A allowed once, lane B denied, Main allowed once
    const [laneA, laneB] = lanes;
    await click(`[data-kgw-ask="${laneA.id}"] [data-kgw-ask-act="once"]`);
    await until(async () => !(await asks()).asks.some((a) => a.id === laneA.id), "the allowed lane's card stayed");
    await click(`[data-kgw-ask="${laneB.id}"] [data-kgw-ask-act="deny"]`);
    await until(async () => !(await asks()).asks.some((a) => a.id === laneB.id), "the denied lane's card stayed");
    await click(`[data-kgw-ask="${main.id}"] [data-kgw-ask-act="once"]`);
    await until(async () => !(await asks()).asks.some((a) => a.id === main.id), "Main's card stayed");
    await shot("answered");
    // the engine took the answers: the lanes left needs-approval
    await until(async () => {
      const f = await fleet();
      const ls = (f?.lanes ?? []).filter((l) => l.status === "needs-approval");
      return ls.length === 0 ? f : null;
    }, "a lane is still waiting on approval after the answers", 30000);
    assert(!errors.length, `page errors: ${errors.join(" | ")}`);
    const results = { asks: three.asks.map((a) => ({ id: a.id, agent: a.agent, type: a.type, tool: a.tool, danger: a.danger })), answered: { allow: [laneA.agent, "Main agent"], deny: [laneB.agent] } };
    await writeFile(join(outputDir, "results.json"), JSON.stringify(results, null, 2));
    return results;
  } catch (error) {
    await page.screenshot({ path: join(outputDir, "failure.png") }).catch(() => {});
    await writeFile(join(outputDir, "failure.json"), JSON.stringify({ label, error: error.stack, errors, asks: await asks().catch(() => null) }, null, 2)).catch(() => {});
    throw new Error(`${label}: ${error.message}. Evidence: ${outputDir}`, { cause: error });
  } finally {
    seeder?.kill();
    page.off("pageerror", onError);
    page.off("console", onConsole);
    await cdp.send("Emulation.clearDeviceMetricsOverride").catch(() => {});
    await cdp.detach().catch(() => {});
  }
}

async function main() {
  const base = process.env.LUCID_DEMO_URL;
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const browserURL = process.env.LUCID_DEMO_BROWSER_URL;
  assert(base && (endpoint || browserURL), "Set LUCID_DEMO_URL and LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL). Start the isolated start_qa_fleet.mjs engine first.");
  assert(process.env.LUCID_DEMO_ISOLATED === "1", "Set LUCID_DEMO_ISOLATED=1: this demo spawns lanes and answers approvals. Never run it against a real profile.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect(endpoint ? { browserWSEndpoint: endpoint, defaultViewport: null } : { browserURL, defaultViewport: null });
  const page = await browser.newPage();
  try {
    console.log(JSON.stringify(await verifyKg14(page, base, resolve(process.env.LUCID_DEMO_OUTPUT_DIR || "out/demo-p-worlds-kg14")), null, 2));
  } finally { await page.close(); await browser.disconnect(); }
}
if (process.argv[1]?.endsWith("demo_p_worlds_kg14.mjs")) main().catch((error) => { console.error(error.stack); process.exitCode = 1; });
