// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// desktop/scripts/demo_p_worlds_kg5.mjs - P-WORLDS.KG5 (ADR-0711): pictures in the Knowledge World's frames, driven
// like a user in the real UI.
//
// Attach only to an isolated QA engine and a browser with a disposable profile (the demo stores pictures in the
// engine's world asset store).
//   Engine:  bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7881
//   Browser: chrome --remote-debugging-port=9381 --user-data-dir=<temp dir>
//   Run:     LUCID_DEMO_ISOLATED=1 LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9381 LUCID_DEMO_URL=http://127.0.0.1:7881/
//            [LUCID_DEMO_OUTPUT_DIR=out/demo-p-worlds-kg5] node desktop/scripts/demo_p_worlds_kg5.mjs
//
// Proves on the sample grove (?kgwDemo=1), in a wide and a narrow window:
//   frame-1: Open image picks a synthetic picture through the real file chooser, the crop is dragged and zoomed,
//   "Hang it" stores it and the frame on the wall shows it (the scene's texture loaded);
//   frame-2: Paint draws strokes and a fill, "Hang it" hangs the painting;
//   the digital frame: the slideshow takes both pictures at 8 seconds each and advances on the wall;
//   a filled frame shows its pencil button when the pointer comes near, and the button opens it;
//   every dialog is hit-testable and auditBoxes clean; after a reload the pictures are still up.
// No page error, no shader error.

import { mkdir, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";
import { reachStation } from "./demo_p_worlds_kg3.mjs";

const SIZES = [{ name: "wide", width: 1600, height: 1000 }, { name: "narrow", width: 1100, height: 800 }];
const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], .toast .h button[aria-label^=dismiss i]";
const MARKERS = ["kgw-frame-tabs", "data-paint-canvas", "data-show-asset", "frameArt", "Add to the slideshow"];
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (ok, message) => { if (!ok) throw new Error(message); };

/** A synthetic picture (no real photo): a dusk sky over hills with a sun, drawn in the page and saved as a PNG. */
async function synthPicture(page, path, w, h, hue) {
  const b64 = await page.evaluate((W, H, HUE) => {
    const c = document.createElement("canvas");
    c.width = W; c.height = H;
    const x = c.getContext("2d");
    const sky = x.createLinearGradient(0, 0, 0, H);
    sky.addColorStop(0, `hsl(${HUE}, 55%, 22%)`); sky.addColorStop(0.6, `hsl(${HUE + 40}, 70%, 55%)`); sky.addColorStop(1, "hsl(30, 85%, 62%)");
    x.fillStyle = sky; x.fillRect(0, 0, W, H);
    x.fillStyle = "hsl(45, 100%, 75%)"; x.beginPath(); x.arc(W * 0.62, H * 0.58, Math.min(W, H) * 0.12, 0, Math.PI * 2); x.fill();
    for (let i = 0; i < 3; i++) {
      x.fillStyle = `hsl(${150 + i * 12}, 30%, ${18 - i * 5}%)`;
      x.beginPath(); x.moveTo(0, H);
      for (let px = 0; px <= W; px += W / 40) x.lineTo(px, H * (0.62 + i * 0.1) + Math.sin(px / W * 6 + i * 2) * H * 0.05);
      x.lineTo(W, H); x.fill();
    }
    return c.toDataURL("image/png").split(",")[1];
  }, w, h, hue);
  await writeFile(path, Buffer.from(b64, "base64"));
  return path;
}

export async function verifyKg5(page, base, outputDir) {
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
  const audit = async (selector) => { const issues = await page.evaluate(auditBoxes, selector, MIN_GAP); assert(!issues.length, `${label}: auditBoxes(${selector}): ${issues.join(" | ")}`); };
  const art = async (id) => (await probe("scene")).frameArt.find((f) => f.id === id);
  const openWorld = async () => {
    if (!await page.$("#knowledge:not([hidden])")) await click("[data-rail=knowledge]");
    await click("#kgWorld");
    await page.waitForSelector("#kgwView.open", { visible: true, timeout: 10000 });
    await until(async () => (await probe("scene"))?.frames > 10, "the world never drew 10 frames");
    await click('[data-kgw-mode="cabin"]');
    await until(async () => (await probe("scene"))?.mode === "cabin", "the Cabin did not open");
    await pause(1500);
  };
  const openFrame = async (id) => {
    const st = await reachStation(page, id, label);
    await page.mouse.move(st.x, st.y);
    await pause(150);
    await page.mouse.click(st.x, st.y);
    await until(async () => (await probe("frameUi"))?.open === id, `${id}: the frame dialog did not open`);
    await pause(300);
  };
  const dismissGates = async () => {
    for (let n = 0, idle = 0; n < 50 && idle < 10; n++) {
      const t = await page.evaluate((s) => {
        for (const g of document.querySelectorAll(s)) { const r = g.getBoundingClientRect(); if (!r.width || !r.height || g.disabled) continue; const x = r.left + r.width / 2, y = r.top + r.height / 2; if (g.contains(document.elementFromPoint(x, y))) return { x, y }; }
        return null;
      }, GATES);
      if (!t) { idle++; await pause(350); continue; }
      idle = 0; await page.mouse.click(t.x, t.y); await pause(350);
    }
  };
  try {
    const url = new URL(base);
    url.searchParams.set("kgwDemo", "1");
    await page.goto(url.href, { waitUntil: "domcontentloaded" });
    await page.waitForSelector("[data-rail=knowledge]", { timeout: 60000 });
    await dismissGates();
    const bundle = await page.evaluate(async () => {
      const src = [...document.scripts].map((s) => s.src).find((s) => /\/app\.js(?:[?#]|$)/.test(s));
      return src ? { url: src, text: await (await fetch(src, { cache: "no-store" })).text() } : null;
    });
    assert(bundle, "no served app.js");
    for (const m of MARKERS) assert(bundle.text.includes(m), `stale served bundle ${bundle.url}: missing ${m}. Rebuild the renderer (cd desktop && bun run build-renderer).`);
    const dusk = await synthPicture(page, join(outputDir, "synthetic-dusk.png"), 1600, 900, 250);

    for (const size of SIZES) {
      label = size.name;
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 1, mobile: false });
      await pause(400);
      await openWorld();

      // frame-1: open an image, crop it, hang it
      await openFrame("frame-1");
      let f = await probe("frameUi");
      if (f.tab !== "open") {
        // filled from the first run: Replace
        await click(".kgw-frame [data-frame-replace]");
        await until(async () => (await probe("frameUi")).tab === "open", "Replace did not show Open image");
      }
      await center(".kgw-frame [data-frame-close]");
      const [chooser] = await Promise.all([page.waitForFileChooser({ timeout: 10000 }), click(".kgw-frame [data-frame-pick]")]);
      await chooser.accept([dusk]);
      await page.waitForSelector(".kgw-frame [data-crop-canvas]:not([hidden])", { visible: true, timeout: 15000 });
      const crop = await center(".kgw-frame [data-crop-canvas]");
      await page.mouse.move(crop.x, crop.y);
      await page.mouse.wheel({ deltaY: -240 });
      await pause(150);
      await page.mouse.down(); await page.mouse.move(crop.x - 60, crop.y + 20, { steps: 8 }); await page.mouse.up();
      await center(".kgw-frame [data-frame-hang]");
      await audit(".kgw-frame");
      await page.screenshot({ path: join(outputDir, `${label}-crop.png`) });
      await click(".kgw-frame [data-frame-hang]");
      await until(async () => (await probe("frameUi")).open === null, "Hang it did not close the dialog", 20000);
      f = await probe("frameUi");
      assert(f.saved["frame-1"]?.length === 1, `${label}: frame-1 saved ${JSON.stringify(f.saved)}`);
      await until(async () => (await art("frame-1"))?.loaded, "frame-1 never showed its picture on the wall", 10000);

      // frame-2: paint, hang
      await openFrame("frame-2");
      f = await probe("frameUi");
      if (f.tab === null) { await click(".kgw-frame [data-frame-replace]"); await until(async () => (await probe("frameUi")).tab === "open", "Replace did not show the tabs"); }
      await click('.kgw-frame [data-frame-tab="paint"]');
      await page.waitForSelector(".kgw-frame [data-paint-canvas]", { visible: true, timeout: 10000 });
      await pause(300);
      const pad = await center(".kgw-frame [data-paint-canvas]");
      const box = await page.$eval(".kgw-frame [data-paint-canvas]", (e) => { const r = e.getBoundingClientRect(); return { l: r.left, t: r.top, w: r.width, h: r.height }; });
      await click('.kgw-frame [data-paint-tool="fill"]');
      await click('.kgw-frame [data-paint-color="#8fbfd9"]');
      await page.mouse.click(pad.x, box.t + box.h * 0.2);
      await click('.kgw-frame [data-paint-tool="brush"]');
      for (const [hex, y] of [["#3f7d4e", 0.75], ["#f0c93c", 0.3], ["#b4532a", 0.55]]) {
        await click(`.kgw-frame [data-paint-color="${hex}"]`);
        await page.mouse.move(box.l + box.w * 0.15, box.t + box.h * y);
        await page.mouse.down();
        for (let i = 1; i <= 14; i++) await page.mouse.move(box.l + box.w * (0.15 + i * 0.05), box.t + box.h * (y + Math.sin(i / 2) * 0.05));
        await page.mouse.up();
      }
      await audit(".kgw-frame");
      await page.screenshot({ path: join(outputDir, `${label}-paint.png`) });
      await click(".kgw-frame [data-frame-hang]");
      await until(async () => (await probe("frameUi")).open === null, "Hang it (painting) did not close the dialog", 20000);
      await until(async () => (await art("frame-2"))?.loaded, "frame-2 never showed the painting", 10000);

      // the digital frame: both pictures, 8 seconds each
      await openFrame("digital");
      await until(async () => (await probe("frameUi")).tab === "slideshow", "the digital frame did not open on its slideshow");
      await page.waitForSelector(".kgw-frame [data-show-asset]", { visible: true, timeout: 10000 });
      const saved = (await probe("frameUi")).saved;
      for (const id of [saved["frame-1"][0], saved["frame-2"][0]]) {
        const inList = async () => ((await probe("frameUi")).saved.digital ?? []).includes(id);
        if (!await inList()) { await click(`.kgw-frame [data-show-asset="${id}"]`); await until(inList, `${id} did not join the slideshow`); }
      }
      await page.select(".kgw-frame [data-show-interval]", "8");
      await until(async () => (await probe("frameUi")).digitalSec === 8, "the slideshow pace did not change to 8 seconds");
      await audit(".kgw-frame");
      await page.screenshot({ path: join(outputDir, `${label}-slideshow.png`) });
      await click(".kgw-frame [data-frame-done]");
      await until(async () => (await probe("frameUi")).open === null, "Done did not close the slideshow");
      const d0 = await until(async () => { const a = await art("digital"); return a?.pictures >= 2 && a.loaded ? a : null; }, "the digital frame did not load its playlist", 10000);
      await until(async () => (await art("digital")).showing !== d0.showing, "the digital frame did not advance in 8 seconds", 14000);

      // a filled frame's pencil button shows near the pointer and opens it
      const st = await reachStation(page, "frame-2", label);
      await page.mouse.move(st.x + 8, st.y + 8);
      await until(async () => (await probe("frameUi")).buttons.some((b) => b.id === "frame-2"), "no pencil button over the filled frame", 6000);
      await click('.kgw-frame-btn[data-frame-btn="frame-2"]'); // hit-tested: the button is on top where it shows
      await until(async () => (await probe("frameUi")).open === "frame-2", "the pencil button did not open the frame");
      await page.keyboard.press("Escape");
      await until(async () => (await probe("frameUi")).open === null, "Esc did not close the frame dialog");
      await page.screenshot({ path: join(outputDir, `${label}-wing-pictures.png`) });
      results.push({ viewport: size.name, saved: (await probe("frameUi")).saved, status: "passed" });
      await page.keyboard.press("Escape");
      await until(async () => page.$eval("#kgwView", (e) => !e.classList.contains("open")).catch(() => true), "Esc did not close the world");
    }

    // the pictures survive a reload
    label = "reload";
    await page.goto(url.href, { waitUntil: "domcontentloaded" });
    await page.waitForSelector("[data-rail=knowledge]", { timeout: 60000 });
    await dismissGates();
    await openWorld();
    for (const id of ["frame-1", "frame-2", "digital"]) await until(async () => (await art(id))?.loaded, `${id} lost its picture after a reload`, 10000);
    await page.keyboard.press("Escape");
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
  assert(process.env.LUCID_DEMO_ISOLATED === "1", "Set LUCID_DEMO_ISOLATED=1: this demo stores pictures in the engine's asset store. Never run it against a real profile.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect(endpoint ? { browserWSEndpoint: endpoint, defaultViewport: null } : { browserURL, defaultViewport: null });
  const page = await browser.newPage();
  try {
    console.log(JSON.stringify(await verifyKg5(page, base, resolve(process.env.LUCID_DEMO_OUTPUT_DIR || "out/demo-p-worlds-kg5")), null, 2));
  } finally { await page.close(); await browser.disconnect(); }
}
if (process.argv[1]?.endsWith("demo_p_worlds_kg5.mjs")) main().catch((error) => { console.error(error.stack); process.exitCode = 1; });
