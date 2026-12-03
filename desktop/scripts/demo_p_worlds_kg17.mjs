// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// desktop/scripts/demo_p_worlds_kg17.mjs - P-WORLDS.KG17 (ADR-0732): the Knowledge World's Day mode, driven like a user
// in the real UI.
//
// Attach only to an isolated QA engine and a disposable browser.
//   Engine:  bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7842
//   Browser: chrome --remote-debugging-port=9342 --user-data-dir=<temp dir> --autoplay-policy=no-user-gesture-required
//   Run:     LUCID_DEMO_ISOLATED=1 LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9342 LUCID_DEMO_URL=http://127.0.0.1:7842/
//            [LUCID_DEMO_OUTPUT_DIR=out/demo-p-worlds-kg17] node desktop/scripts/demo_p_worlds_kg17.mjs
//
// Proves on the sample grove (?kgwDemo=1), wide and narrow: the View menu's Time of day row (each chip hit-tested,
// the menu auditBoxes clean) switches Night -> Day -> Auto live (no remount: the frame count keeps climbing), and Auto
// follows the page's local clock (day from 07:00 to 19:00). Stills of the grove overview, the cabin's front and the
// lake from the dock, by night and by day, then the same for the Island style's house and bay. Each still's canvas is
// decoded here (PNG) and measured: the day's mean luminance is clearly above the night's, the day is not washed out
// (mean under WASHED_OUT), and no large area is clipped to white. No page error, no shader error.

import { mkdir, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { inflateSync } from "node:zlib";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const SIZES = [{ name: "wide", width: 1600, height: 1000 }, { name: "narrow", width: 1100, height: 800 }];
const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], .toast .h button[aria-label^=dismiss i]";
const MARKERS = ["kgwDaySky", "kgw-time", "onTimeOfDay"];
/** The day's mean luminance must beat the night's by this factor and this margin (0..1), stay under WASHED_OUT, and
 *  clip to white (all channels >= 250) on at most CLIP_MAX of the canvas. */
const DAY_FACTOR = 1.6, DAY_MARGIN = 0.1, WASHED_OUT = 0.72, CLIP_MAX = 0.015;
/** Camera stills per style: [name, position, target] (world metres; kgw_scene's layout). */
const GROVE_VIEWS = [
  ["overview", [14, 11, 44], [0, 3.5, 0]],
  ["cabin", [5.5, 3, 12.5], [0, 2.4, 1]],
  ["lake", [0.8, 2.3, 11.5], [-3.5, 3.2, 30]],
];
const ISLAND_VIEWS = [
  ["island-house", [14, 6, 22], [0, 2, 2]],
  ["island-bay", [0, 30, 70], [0, 4, -10]],
];
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (ok, message) => { if (!ok) throw new Error(message); };

/** An 8-bit, non-interlaced RGB or RGBA PNG (what Chrome's screenshots are) to its pixels. */
function decodePng(buf) {
  let p = 8, w = 0, h = 0, ct = 0, depth = 0;
  const idat = [];
  while (p < buf.length) {
    const len = buf.readUInt32BE(p), type = buf.toString("ascii", p + 4, p + 8), data = buf.subarray(p + 8, p + 8 + len);
    if (type === "IHDR") { w = data.readUInt32BE(0); h = data.readUInt32BE(4); depth = data[8]; ct = data[9]; assert(!data[12], "interlaced PNG"); }
    else if (type === "IDAT") idat.push(data);
    else if (type === "IEND") break;
    p += 12 + len;
  }
  assert(depth === 8 && (ct === 2 || ct === 6), `unexpected PNG (bit depth ${depth}, color type ${ct})`);
  const bpp = ct === 6 ? 4 : 3, stride = w * bpp, raw = inflateSync(Buffer.concat(idat)), px = Buffer.alloc(h * stride);
  for (let y = 0; y < h; y++) {
    const f = raw[y * (stride + 1)], src = y * (stride + 1) + 1, row = y * stride, up = row - stride;
    for (let x = 0; x < stride; x++) {
      const a = x >= bpp ? px[row + x - bpp] : 0, b = y ? px[up + x] : 0, c = x >= bpp && y ? px[up + x - bpp] : 0;
      let v = raw[src + x];
      if (f === 1) v += a;
      else if (f === 2) v += b;
      else if (f === 3) v += (a + b) >> 1;
      else if (f === 4) { const pa = Math.abs(b - c), pb = Math.abs(a - c), pc = Math.abs(a + b - 2 * c); v += pa <= pb && pa <= pc ? a : pb <= pc ? b : c; }
      px[row + x] = v & 255;
    }
  }
  return { w, h, bpp, px };
}

/** Mean Rec. 709 luminance of the display values (0..1) and the share of pixels clipped to white. */
function measure(png) {
  const { w, h, bpp, px } = decodePng(png);
  let sum = 0, clip = 0, n = 0;
  for (let i = 0; i < w * h; i += 2) {
    const o = i * bpp, r = px[o], g = px[o + 1], b = px[o + 2];
    sum += (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255;
    if (r >= 250 && g >= 250 && b >= 250) clip++;
    n++;
  }
  return { mean: +(sum / n).toFixed(4), clipped: +(clip / n).toFixed(5) };
}

export async function verifyKg17(page, base, outputDir) {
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
    for (const deadline = Date.now() + ms; ; await pause(120)) {
      const v = await read();
      if (v) return v;
      if (Date.now() > deadline) throw new Error(`${label}: ${message}`);
    }
  };
  const probe = (key, ...a) => page.evaluate((k, args) => { const p = window.__kgwProbe; return p ? p[k](...args) : null; }, key, a);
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
  const closeMenu = async () => {
    if (await page.$("[data-kgw-vroot]")) await click("[data-kgw-viewmenu]");
    await until(async () => !await page.$("[data-kgw-vroot]"), "the View menu did not close");
  };
  /** Time of day from the View menu, like a user: the chip hit-tested, the menu audited, the change live. */
  const setTime = async (mode) => {
    const before = (await probe("scene")).frames;
    await click("[data-kgw-viewmenu]");
    const chip = `[data-kgw-opt="time"][data-value="${mode}"]`;
    await center(chip);
    await audit("[data-kgw-vroot]");
    await page.screenshot({ path: join(outputDir, `${label}-menu-before-${mode}.png`) });
    await click(chip);
    await until(async () => (await probe("time"))?.mode === mode, `the time of day did not change to ${mode}`);
    await until(async () => page.$eval(chip, (e) => e.getAttribute("aria-pressed") === "true").catch(() => false), `the ${mode} chip is not shown pressed`);
    await audit("[data-kgw-vroot]");
    await closeMenu();
    // live: the same scene keeps drawing (a remount would restart the frame count)
    await until(async () => (await probe("scene"))?.frames > before + 20, `the world stopped drawing after choosing ${mode}`);
    await pause(500);
  };
  const pickStyle = async (style) => {
    if ((await probe("save"))?.style === style) return;
    await click("[data-kgw-viewmenu]");
    await click(`[data-kgw-opt="style"][data-value="${style}"]`);
    await until(async () => (await probe("save"))?.style === style, `the style did not change to ${style}`);
    await closeMenu();
    await until(async () => { const s = await probe("scene"); return s && s.frames > 10 && s.island === (style === "island") ? s : null; }, `the world was not rebuilt as ${style}`, 30000);
    await pause(1500);
  };
  /** Stills (the whole window, for looking at) and the canvas measured, for each view. */
  const stills = async (time, views) => {
    const out = {};
    for (const [name, pos, target] of views) {
      await probe("shot", pos, target);
      await page.mouse.move(2, 2); // no leaf tip under the pointer
      await pause(1400);
      await page.screenshot({ path: join(outputDir, `${label}-${time}-${name}.png`) });
      const clip = await page.$eval(".kgw-canvas", (e) => { const r = e.getBoundingClientRect(); return { x: r.x, y: r.y, width: r.width, height: r.height }; });
      out[name] = measure(Buffer.from(await page.screenshot({ clip, type: "png" })));
    }
    return out;
  };
  const compare = (night, day) => {
    for (const name of Object.keys(night)) {
      const n = night[name], d = day[name];
      assert(d.mean > n.mean * DAY_FACTOR && d.mean > n.mean + DAY_MARGIN, `${label}: the day (${d.mean}) is not clearly lighter than the night (${n.mean}) in the ${name} still`);
      assert(d.mean < WASHED_OUT, `${label}: the day ${name} still is washed out (mean luminance ${d.mean})`);
      assert(d.clipped <= CLIP_MAX, `${label}: ${(d.clipped * 100).toFixed(2)}% of the day ${name} still is clipped white`);
      assert(n.clipped <= CLIP_MAX, `${label}: ${(n.clipped * 100).toFixed(2)}% of the night ${name} still is clipped white`);
    }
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
      const r = { viewport: label };
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 1, mobile: false });
      await pause(400);
      if (!await page.$("#knowledge:not([hidden])")) await click("[data-rail=knowledge]");
      await click("#kgWorld");
      await page.waitForSelector("#kgwView.open", { visible: true, timeout: 40000 });
      await until(async () => (await probe("scene"))?.frames > 10, "the world never drew 10 frames", 40000);
      await pause(1500);
      for (let i = 0; i < 4; i++) { const g = await probe("groom"); const t = await probe("tiers"); if (!g?.reveal && !g?.review?.open && !t?.open) break; await page.keyboard.press("Escape"); await pause(400); }
      r.quality = (await probe("scene")).quality;
      await pickStyle("florida");

      // ---- Night -> Day -> Auto from the View menu, the grove's stills in each
      await setTime("night");
      assert((await probe("time")).day === false, `${label}: Night shows the day`);
      const night = await stills("night", GROVE_VIEWS);
      await setTime("day");
      assert((await probe("time")).day === true, `${label}: Day does not show the day`);
      const day = await stills("day", GROVE_VIEWS);
      compare(night, day);
      await setTime("auto");
      const clockDay = await page.evaluate(() => { const h = new Date().getHours(); return h >= 7 && h < 19; });
      await until(async () => (await probe("time")).day === clockDay, `Auto shows the ${clockDay ? "night" : "day"} at the page's local hour`);
      r.auto = { clockDay, day: (await probe("time")).day };
      r.grove = { night, day };

      // ---- the Island style, by night and by day (the choice survives its rebuild)
      await setTime("night");
      await pickStyle("island");
      assert((await probe("time")).mode === "night" && (await probe("time")).day === false, `${label}: the island lost the time of day`);
      const islandNight = await stills("night", ISLAND_VIEWS);
      await setTime("day");
      const islandDay = await stills("day", ISLAND_VIEWS);
      compare(islandNight, islandDay);
      r.island = { night: islandNight, day: islandDay };

      // back as found: Florida, by night
      await pickStyle("florida");
      await setTime("night");
      results.push(r);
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
  assert(process.env.LUCID_DEMO_ISOLATED === "1", "Set LUCID_DEMO_ISOLATED=1: this demo changes the world's saved view options. Never run it against a real profile.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect(endpoint ? { browserWSEndpoint: endpoint, defaultViewport: null } : { browserURL, defaultViewport: null });
  const page = await browser.newPage();
  try {
    console.log(JSON.stringify(await verifyKg17(page, base, resolve(process.env.LUCID_DEMO_OUTPUT_DIR || "out/demo-p-worlds-kg17")), null, 2));
  } finally { await page.close(); await browser.disconnect(); }
}
if (process.argv[1]?.endsWith("demo_p_worlds_kg17.mjs")) main().catch((error) => { console.error(error.stack); process.exitCode = 1; });
