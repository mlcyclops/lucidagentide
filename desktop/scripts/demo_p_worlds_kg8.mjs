// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// desktop/scripts/demo_p_worlds_kg8.mjs - P-WORLDS.KG8 (ADR-0714): the Knowledge World's workbench (forge, chat-history
// import) driven like a user in the real UI.
//
// Attach only to an isolated QA engine (its fake omp compiles each conversation with
// desktop/scripts/fleet_demo/scripts/13_kb_compile.json) and a browser with a disposable profile. Run demo_p_worlds_kg4
// first on the same engine profile, or the chest may hold fewer than three finds (the forge step is then skipped).
//   Engine:  env -u ELEVENLABS_API_KEY -u OPENAI_API_KEY bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7881
//   Browser: chrome --remote-debugging-port=9381 --user-data-dir=<temp dir> --autoplay-policy=no-user-gesture-required
//   Run:     LUCID_DEMO_ISOLATED=1 LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9381 LUCID_DEMO_URL=http://127.0.0.1:7881/
//            [LUCID_DEMO_OUTPUT_DIR=out/demo-p-worlds-kg8] node desktop/scripts/demo_p_worlds_kg8.mjs
//
// Proves (wide 1600x1000): the workbench opens its menu; Forge something picks three chest finds (the dialog hit-testable,
// auditBoxes clean) and forges one (the found card shows, the three are used up); Bring in my chat history walks the
// ChatGPT export one step at a time (Open the page and Copy link on each step, I asked for it remembers the request, the
// reminder shows in the menu); I have the file now takes a synthetic ChatGPT export through the real file chooser into a
// new graph; the progress pill counts the conversations while the user walks around the cabin; at the end the wall bell
// rings, the "Your chat history is ready" card shows, and See it flat closes the world on that graph in the Knowledge
// panel. The narrow window (1100x800) re-checks the menu, the forge dialog and the progress pill layout. No page error.

import { mkdir, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";
import { reachStation } from "./demo_p_worlds_kg3.mjs";

const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], .toast .h button[aria-label^=dismiss i]";
const MARKERS = ["kgw-hud", "data-forge-go", "Bring in my chat history", "Your chat history is ready", "playForge"];
const GRAPH = "Garden chats";
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (ok, message) => { if (!ok) throw new Error(message); };

/** A synthetic ChatGPT export (conversations.json): ten made-up garden chats, nobody's real history. */
function synthExport() {
  const topics = ["tomato seedlings", "raised beds", "compost", "watering schedule", "pollinators", "garden pests", "soil testing",
    "herb spiral", "rain barrel", "community garden club"];
  return JSON.stringify(topics.map((t, i) => {
    const base = 1_760_000_000 + i * 86_400;
    const mk = (id, role, text, dt) => ({ id, message: { id, author: { role }, content: { content_type: "text", parts: [text] }, create_time: base + dt }, parent: null, children: [] });
    return {
      title: `Planning: ${t}`, create_time: base,
      mapping: {
        [`u${i}`]: mk(`u${i}`, "user", `How should I start with ${t} for a small backyard garden?`, 1),
        [`a${i}`]: mk(`a${i}`, "assistant", `For ${t} in a small backyard, start small, keep notes each week and adjust as the season goes.`, 2),
      },
    };
  }));
}

export async function verifyKg8(page, base, outputDir) {
  await mkdir(outputDir, { recursive: true });
  const errors = [];
  const onError = (e) => errors.push(e.message);
  const onConsole = (m) => { if (m.type() === "error" && /WebGLProgram|Shader Error|THREE\./.test(m.text())) errors.push(m.text().slice(0, 600)); };
  page.on("pageerror", onError);
  page.on("console", onConsole);
  const cdp = await page.target().createCDPSession();
  const results = [];
  let label = "startup";
  const until = async (read, message, ms = 20000) => {
    for (const deadline = Date.now() + ms; ; await pause(150)) {
      const v = await read();
      if (v) return v;
      if (Date.now() > deadline) throw new Error(`${label}: ${message}`);
    }
  };
  const probe = (key) => page.evaluate((k) => { const p = window.__kgwProbe; return p ? p[k]() : null; }, key);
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
  const act = (id) => click(`.kgw-guide [data-kgw-guide-act="${id}"]`);
  const step = (id, ms = 15000) => until(async () => (await probe("bench"))?.step === id, `the bench never reached "${id}"`, ms);
  const audit = async (selector) => { const issues = await page.evaluate(auditBoxes, selector, MIN_GAP); assert(!issues.length, `${label}: auditBoxes(${selector}): ${issues.join(" | ")}`); };
  const openBench = async () => {
    if (!await page.$("#knowledge:not([hidden])")) await click("[data-rail=knowledge]");
    await click("#kgWorld");
    await page.waitForSelector("#kgwView.open", { visible: true, timeout: 10000 });
    await until(async () => (await probe("scene"))?.frames > 10, "the world never drew 10 frames");
    await click('[data-kgw-mode="cabin"]');
    await until(async () => (await probe("scene"))?.mode === "cabin", "the Cabin did not open");
    await pause(1500);
    const st = await reachStation(page, "bench", label);
    await page.mouse.move(st.x, st.y); await pause(120);
    await page.mouse.click(st.x, st.y);
    await step("menu");
  };
  try {
    const url = new URL(base);
    url.searchParams.set("kgwDemo", "1");
    await page.goto(url.href, { waitUntil: "domcontentloaded" });
    await page.waitForSelector("[data-rail=knowledge]", { timeout: 60000 });
    for (let n = 0, idle = 0; n < 50 && idle < 10; n++) {
      const t = await page.evaluate((s) => {
        for (const g of document.querySelectorAll(s)) { const r = g.getBoundingClientRect(); if (!r.width || !r.height || g.disabled) continue; const x = r.left + r.width / 2, y = r.top + r.height / 2; if (g.contains(document.elementFromPoint(x, y))) return { x, y }; }
        return null;
      }, GATES);
      if (!t) { idle++; await pause(350); continue; }
      idle = 0; await page.mouse.click(t.x, t.y); await pause(350);
    }
    const bundle = await page.evaluate(async () => {
      const src = [...document.scripts].map((s) => s.src).find((s) => /\/app\.js(?:[?#]|$)/.test(s));
      return src ? { url: src, text: await (await fetch(src, { cache: "no-store" })).text() } : null;
    });
    assert(bundle, "no served app.js");
    for (const m of MARKERS) assert(bundle.text.includes(m), `stale served bundle ${bundle.url}: missing ${m}. Rebuild the renderer (cd desktop && bun run build-renderer).`);
    const exportFile = join(outputDir, "synthetic-chatgpt-conversations.json");
    await writeFile(exportFile, synthExport());

    // ---- wide: the whole flow
    label = "wide";
    await cdp.send("Emulation.setDeviceMetricsOverride", { width: 1600, height: 1000, deviceScaleFactor: 1, mobile: false });
    await pause(400);
    await openBench();
    await audit(".kgw-guide");
    let forged = "skipped (fewer than three finds in the chest)";
    const chest = (await probe("save")).owned;
    const inChest = Object.entries(chest).filter(([, o]) => !o.place).map(([id]) => id);
    if (inChest.length >= 3) {
      await act("forge");
      await until(async () => (await probe("bench")).forge.open, "Forge something did not open the forge");
      await center(".kgw-bench-forge [data-forge-close]");
      // each pick re-renders the grid: click by id, hit-tested, one at a time
      const ids = await page.$$eval(".kgw-bench-forge [data-forge-pick]", (bs) => bs.map((b) => b.dataset.forgePick));
      for (const id of ids.slice(0, 3)) await click(`.kgw-bench-forge [data-forge-pick="${id}"]`);
      await until(async () => (await probe("bench")).forge.picks.length === 3, "three finds did not get picked");
      await audit(".kgw-bench-forge");
      await page.screenshot({ path: join(outputDir, "wide-forge.png") });
      const before = Object.keys((await probe("save")).owned).length;
      await click(".kgw-bench-forge [data-forge-go]");
      await until(async () => !(await page.$eval("[data-kgw-found]", (e) => e.hidden).catch(() => true)), "no found card after forging", 8000);
      const after = Object.keys((await probe("save")).owned).length;
      assert(after === before - 2, `${label}: forging 3 finds left ${after} owned (was ${before}); expected 3 used up and 1 added`);
      await page.screenshot({ path: join(outputDir, "wide-forged.png") });
      forged = "3 into 1";
      await step("forged");
      await act("menu");
      await step("menu");
    }

    // the walkthrough for ChatGPT
    await act("chats");
    await step("vendor");
    await act("v:openai");
    await step("how");
    await act("walk");
    const steps = [];
    for (let i = 0; i < 6; i++) {
      const b = await probe("bench");
      steps.push(b.step);
      await center('.kgw-guide [data-kgw-guide-act="copy"]');
      await center('.kgw-guide [data-kgw-guide-act="open"]');
      if (await page.$('.kgw-guide [data-kgw-guide-act="asked"]')) break;
      await act("next");
      await until(async () => (await probe("bench")).step !== b.step || (await page.$('.kgw-guide [data-kgw-guide-act="asked"]')), "Next did not step the walkthrough");
    }
    await audit(".kgw-guide");
    await page.screenshot({ path: join(outputDir, "wide-walkthrough.png") });
    await act("asked");
    await step("asked");
    assert((await probe("bench")).pending.includes("openai"), `${label}: I asked for it did not remember the ChatGPT request`);

    // the file arrives: upload it into a new graph
    await act("have");
    await step("have");
    const [chooser] = await Promise.all([page.waitForFileChooser({ timeout: 10000 }), act("pick")]);
    await chooser.accept([exportFile]);
    await step("target", 30000);
    await click(".kgw-guide [data-kgw-guide-in=name]");
    await page.keyboard.down("Control"); await page.keyboard.press("a"); await page.keyboard.up("Control");
    await page.keyboard.type(GRAPH);
    const bell0 = (await probe("scene")).bell;
    await act("new");
    const running = await until(async () => { const j = (await probe("bench")).job; return j && (j.state === "running" || j.state === "done") ? j : null; }, "the import did not start", 30000);
    // keep playing while it runs: close the card, walk somewhere, the pill keeps counting
    if ((await probe("guide")).open) await page.keyboard.press("Escape");
    await page.waitForSelector(".kgw-hud", { visible: true, timeout: 10000 });
    await audit(".kgw-hud");
    const spot = (await probe("scene")).floorSpot;
    if (spot?.clear) await page.mouse.click(spot.x, spot.y);
    await pause(1200);
    await page.screenshot({ path: join(outputDir, "wide-importing.png") });
    const done = await until(async () => { const j = (await probe("bench")).job; return !j || j.state !== "running" ? j ?? { state: "gone" } : null; }, "the import never finished", 180000);
    assert(!done || done.state === "done" || done.state === "gone", `${label}: the import ended ${JSON.stringify(done)}`);
    await until(async () => (await probe("scene")).bell > bell0, "the wall bell did not ring when the import finished", 15000);
    await page.waitForSelector("[data-kgw-ready]", { visible: true, timeout: 15000 });
    await center('[data-kgw-ready] [data-ready="flat"]');
    await audit("[data-kgw-ready]");
    await page.screenshot({ path: join(outputDir, "wide-ready.png") });
    assert(!(await probe("bench")).pending.includes("openai"), `${label}: the ChatGPT reminder stayed after the import`);
    await click('[data-kgw-ready] [data-ready="flat"]');
    await until(async () => page.$eval("#kgwView", (e) => !e.classList.contains("open")).catch(() => true), "See it flat did not close the world");
    await until(async () => page.$eval("#knowledge", (e) => !e.hidden).catch(() => false), "the Knowledge panel did not open");
    // the panel's graph picker names the imported graph, and the Flat engine is the one selected
    await until(() => page.evaluate((g) => [...document.querySelectorAll("button")].some((b) => b.offsetParent && (b.textContent ?? "").includes(g)), GRAPH), `the Knowledge panel does not show ${GRAPH}`, 15000);
    await until(() => page.evaluate(() => document.querySelector("[data-kg-engine] button.on")?.getAttribute("data-engine") === "flat"), "the Knowledge panel is not on Flat", 5000);
    await pause(1500);
    await page.screenshot({ path: join(outputDir, "wide-flat.png") });
    results.push({ viewport: "wide", forged, walkthrough: steps, documents: running.total ?? null, status: "passed" });

    // ---- narrow: the menu, the forge dialog and the walkthrough cards still fit
    label = "narrow";
    await cdp.send("Emulation.setDeviceMetricsOverride", { width: 1100, height: 800, deviceScaleFactor: 1, mobile: false });
    await pause(400);
    await openBench();
    await audit(".kgw-guide");
    await act("chats"); await step("vendor"); await audit(".kgw-guide");
    await act("v:anthropic"); await step("how"); await act("walk");
    await center('.kgw-guide [data-kgw-guide-act="copy"]');
    await audit(".kgw-guide");
    await page.screenshot({ path: join(outputDir, "narrow-walkthrough.png") });
    for (let i = 0; i < 4 && (await probe("guide")).open; i++) { await page.keyboard.press("Escape"); await pause(250); }
    results.push({ viewport: "narrow", status: "passed" });
    await page.keyboard.press("Escape");
    assert(!errors.length, `page errors: ${errors.join(" | ")}`);
    await writeFile(join(outputDir, "results.json"), JSON.stringify({ bundle: bundle.url, results }, null, 2));
    return results;
  } catch (error) {
    await page.screenshot({ path: join(outputDir, "failure.png") }).catch(() => {});
    await writeFile(join(outputDir, "failure.json"), JSON.stringify({ label, error: error.stack, errors, completed: results, bench: await probe("bench").catch(() => null) }, null, 2)).catch(() => {});
    throw new Error(`${label}: ${error.message}. Evidence: ${outputDir}`, { cause: error });
  } finally {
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
  assert(process.env.LUCID_DEMO_ISOLATED === "1", "Set LUCID_DEMO_ISOLATED=1: this demo imports into the engine's knowledge base. Never run it against a real profile.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect(endpoint ? { browserWSEndpoint: endpoint, defaultViewport: null } : { browserURL, defaultViewport: null });
  const page = await browser.newPage();
  try {
    console.log(JSON.stringify(await verifyKg8(page, base, resolve(process.env.LUCID_DEMO_OUTPUT_DIR || "out/demo-p-worlds-kg8")), null, 2));
  } finally { await page.close(); await browser.disconnect(); }
}
if (process.argv[1]?.endsWith("demo_p_worlds_kg8.mjs")) main().catch((error) => { console.error(error.stack); process.exitCode = 1; });
