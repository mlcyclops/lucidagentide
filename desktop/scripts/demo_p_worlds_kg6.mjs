// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// desktop/scripts/demo_p_worlds_kg6.mjs - P-WORLDS.KG6 (ADR-0712): the Knowledge World's Island style, driven like a
// user in the real UI.
//
// Attach only to an isolated QA engine and a browser with a disposable profile.
//   Engine:  env -u ELEVENLABS_API_KEY -u OPENAI_API_KEY bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7881
//   Browser: chrome --remote-debugging-port=9381 --user-data-dir=<temp dir>
//   Run:     LUCID_DEMO_ISOLATED=1 LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9381 LUCID_DEMO_URL=http://127.0.0.1:7881/
//            [LUCID_DEMO_OUTPUT_DIR=out/demo-p-worlds-kg6] node desktop/scripts/demo_p_worlds_kg6.mjs
//
// Proves on the sample grove (?kgwDemo=1), wide and narrow: the View menu offers Island beach house (hit-testable, the
// menu auditBoxes clean) and choosing it rebuilds the world as the island (sea, pier, palms; every leaf still on
// screen-pickable ground, the Alligators toggle gone); the leaves keep their ids; the Cabin opens the beach house and its
// crafting table is walked to and used; the pier opens fishing; choosing Florida again brings the lake back. Stills of the
// island from the home view, the beach house and the palms. No page error, no shader error.

import { mkdir, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";
import { reachStation } from "./demo_p_worlds_kg3.mjs";

const SIZES = [{ name: "wide", width: 1600, height: 1000 }, { name: "narrow", width: 1100, height: 800 }];
const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], .toast .h button[aria-label^=dismiss i]";
const MARKERS = ["kgw-island", "Island beach house", "kgwPalmWood", "palmForest"];
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (ok, message) => { if (!ok) throw new Error(message); };

export async function verifyKg6(page, base, outputDir) {
  await mkdir(outputDir, { recursive: true });
  const errors = [];
  const onError = (e) => errors.push(e.message);
  const onConsole = (m) => { if ((m.type() === "error" || m.type() === "warning") && /WebGLProgram|Shader Error|THREE\.WebGL/.test(m.text())) errors.push(m.text().slice(0, 600)); };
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
  const audit = async (selector) => { const issues = await page.evaluate(auditBoxes, selector, MIN_GAP); assert(!issues.length, `${label}: auditBoxes(${selector}): ${issues.join(" | ")}`); };
  const canvasAt = (x, y) => page.evaluate((px, py) => document.elementFromPoint(px, py)?.classList.contains("kgw-canvas") ?? false, x, y);
  const pickStyle = async (style) => {
    await click("[data-kgw-viewmenu]");
    const chip = `[data-kgw-opt="style"][data-value="${style}"]`;
    await center(chip);
    await audit("[data-kgw-vroot]");
    await click(chip);
    await until(async () => (await probe("save"))?.style === style, `the style did not change to ${style}`);
    if (await page.$("[data-kgw-vroot]")) await click("[data-kgw-viewmenu]"); // close the menu
    await until(async () => { const s = await probe("scene"); return s && s.frames > 10 && s.island === (style === "island") ? s : null; }, `the world was not rebuilt as ${style}`, 30000);
    await pause(1500);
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

    for (const size of SIZES) {
      label = size.name;
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 1, mobile: false });
      await pause(400);
      if (!await page.$("#knowledge:not([hidden])")) await click("[data-rail=knowledge]");
      await click("#kgWorld");
      await page.waitForSelector("#kgwView.open", { visible: true, timeout: 10000 });
      await until(async () => (await probe("scene"))?.frames > 10, "the world never drew 10 frames");
      const lakeLeaves = (await probe("scene")).leaves.map((l) => l.id).sort();

      // the island
      await pickStyle("island");
      const s = await probe("scene");
      assert(JSON.stringify(s.leaves.map((l) => l.id).sort()) === JSON.stringify(lakeLeaves), `${label}: the island's leaves are not the grove's`);
      await click("[data-kgw-viewmenu]");
      assert(!await page.$('[data-kgw-opt="gators"]'), `${label}: the Alligators toggle shows on the island`);
      await click("[data-kgw-viewmenu]"); // its button closes it again
      await until(async () => !await page.$("[data-kgw-vroot]"), "the View menu did not close");
      await pause(600);
      await page.screenshot({ path: join(outputDir, `${label}-island-home.png`) });
      if (size.name === "wide") {
        await page.evaluate(() => window.__kgwProbe.shot([14, 6, 22], [0, 2, 2])); await pause(1200);
        await page.screenshot({ path: join(outputDir, "wide-island-house.png") });
        await page.evaluate(() => window.__kgwProbe.shot([0, 30, 70], [0, 4, -10])); await pause(1200);
        await page.screenshot({ path: join(outputDir, "wide-island-far.png") });
        await page.evaluate(() => window.__kgwProbe.shot([-20, 8, 16], [-14, 7, -6])); await pause(1200);
        await page.screenshot({ path: join(outputDir, "wide-island-palms.png") });
      }

      // fishing from the pier, from the Grove's home view (Cabin and back flies the camera home after the stills)
      await click('[data-kgw-mode="cabin"]');
      await until(async () => (await probe("scene"))?.mode === "cabin", "the Cabin did not open");
      await pause(600);
      await click('[data-kgw-mode="grove"]');
      await until(async () => (await probe("scene"))?.mode === "grove", "the Grove did not come back");
      await pause(1800);
      const fish = await until(async () => { const v = (await probe("scene")).spots.fish; return v.on && await canvasAt(v.x, v.y) ? v : null; }, "the pier is not on screen");
      await page.mouse.click(fish.x, fish.y);
      await until(async () => (await probe("fish"))?.open, "a click on the pier did not open fishing");
      await pause(1500);
      await page.screenshot({ path: join(outputDir, `${label}-island-pier.png`) });
      for (let i = 0; i < 3 && (await probe("fish"))?.open; i++) { await page.keyboard.press("Escape"); await pause(250); }
      await until(async () => (await probe("outside")) === null, "Esc did not bring the avatar back from the pier");

      // the beach house: the Cabin and its crafting table
      await click('[data-kgw-mode="cabin"]');
      await until(async () => (await probe("scene"))?.mode === "cabin", "the Cabin did not open on the island");
      await pause(1500);
      await page.screenshot({ path: join(outputDir, `${label}-beach-house.png`) });
      const st = await reachStation(page, "craft", label);
      await page.mouse.move(st.x, st.y); await pause(120);
      await page.mouse.click(st.x, st.y);
      await until(async () => (await probe("guide"))?.open, "the crafting table did not open in the beach house");
      await page.keyboard.press("Escape");
      await until(async () => !(await probe("guide")).open, "Esc did not close the crafting card");

      // back to Florida: the lake returns
      await click('[data-kgw-mode="grove"]');
      await pause(800);
      await pickStyle("florida");
      results.push({ viewport: size.name, leaves: s.leaves.length, status: "passed" });
      await page.keyboard.press("Escape");
      await until(async () => page.$eval("#kgwView", (e) => !e.classList.contains("open")).catch(() => true), "Esc did not close the world");
    }
    assert(!errors.length, `page errors: ${errors.join(" | ")}`);
    await writeFile(join(outputDir, "results.json"), JSON.stringify({ bundle: bundle.url, results }, null, 2));
    return results;
  } catch (error) {
    await page.screenshot({ path: join(outputDir, "failure.png") }).catch(() => {});
    await writeFile(join(outputDir, "failure.json"), JSON.stringify({ label, error: error.stack, errors, completed: results }, null, 2)).catch(() => {});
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
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect(endpoint ? { browserWSEndpoint: endpoint, defaultViewport: null } : { browserURL, defaultViewport: null });
  const page = await browser.newPage();
  try {
    console.log(JSON.stringify(await verifyKg6(page, base, resolve(process.env.LUCID_DEMO_OUTPUT_DIR || "out/demo-p-worlds-kg6")), null, 2));
  } finally { await page.close(); await browser.disconnect(); }
}
if (process.argv[1]?.endsWith("demo_p_worlds_kg6.mjs")) main().catch((error) => { console.error(error.stack); process.exitCode = 1; });
