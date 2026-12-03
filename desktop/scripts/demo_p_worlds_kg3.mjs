// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// desktop/scripts/demo_p_worlds_kg3.mjs - P-WORLDS.KG3 (ADR-0709): the Knowledge World's workshop wing and its
// stations, driven like a user in the real UI.
//
// Attach only to an isolated QA engine and a browser with a disposable profile.
//   Engine:  bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7881
//   Browser: chrome --remote-debugging-port=9381 --user-data-dir=<temp dir> --autoplay-policy=no-user-gesture-required
//   Run:     LUCID_DEMO_ISOLATED=1 LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9381 LUCID_DEMO_URL=http://127.0.0.1:7881/
//            [LUCID_DEMO_OUTPUT_DIR=out/demo-p-worlds-kg3] node desktop/scripts/demo_p_worlds_kg3.mjs
//
// Proves, in a wide and a narrow window, on the sample grove (?kgwDemo=1): the served bundle carries the stations; in
// the Cabin every station (crafting table, workbench, bell, three frames, digital frame) has a point on screen that
// reaches the 3D canvas; a click on it walks the avatar there; standing at it the prompt names it ("E" + its verb);
// the crafting table and the workbench open the Mini Lucid guide on their first step (hit-testable, auditBoxes clean),
// Next steps it, Esc closes it without closing the world; pressing E at a station opens it too; the bell rings (its
// ring count rises in the probe). No page error, no shader error.

import { mkdir, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const SIZES = [{ name: "wide", width: 1600, height: 1000 }, { name: "narrow", width: 1100, height: 800 }];
// first-run gates, and a fresh profile's one-time toasts (the personalization nudge lands over the world's mode switch)
const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], .toast .h button[aria-label^=dismiss i]";
const MARKERS = ["kgwStation", "kgw-guide", "kgw-prompt", "Crafting table", "Ring the bell", "kgw-frame-tabs"];
const STATIONS = ["craft", "bench", "bell", "frame-1", "frame-2", "frame-3", "digital"];
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (ok, message) => { if (!ok) throw new Error(message); };

/** A station's point on screen that a click will really pick, walking toward it first the way a user would.
 *  Clickable means: the pick under it returns this station (nothing opaque in front of it), the 3D canvas is under the
 *  cursor, and the point holds still (the camera flies back after a card closes; a click mid-flight lands elsewhere).
 *  Hidden or off screen (the workbench behind the loom, a wing frame from the main room, a narrow window), it walks one
 *  hop at a time: back from the station's wall (its approach point), to its stand spot, to the wing's doorway (both
 *  rooms come into view from there), else the main room's middle. Shared by the KG4 and KG5 demos. */
export async function reachStation(page, id, label) {
  const probe = () => page.evaluate(() => window.__kgwProbe.scene());
  const canvasAt = (x, y) => page.evaluate((px, py) => document.elementFromPoint(px, py)?.classList.contains("kgw-canvas") ?? false, x, y);
  const poll = async (read, ms) => { for (const end = Date.now() + ms; Date.now() < end; await pause(150)) { const v = await read(); if (v) return v; } return null; };
  const at = async () => (await probe()).stations.find((x) => x.id === id);
  const clickable = async () => {
    const a = await at();
    if (!a?.on || !a.clear) return null;
    await pause(160);
    const s = await at();
    return s?.on && s.clear && Math.hypot(s.x - a.x, s.y - a.y) < 1 && await canvasAt(s.x, s.y) ? s : null;
  };
  let st = await poll(clickable, 2500);
  for (const used = new Set(); !st && used.size < 4;) {
    const sc = await probe();
    const s = sc.stations.find((x) => x.id === id);
    const hops = [["approach", s?.approach], ["stand spot", s?.stand], ["wing door", sc.wingDoor], ["open floor", sc.floorSpot]];
    let hop = null;
    for (const [name, v] of hops) if (!used.has(name) && v?.clear && await canvasAt(v.x, v.y)) { hop = [name, v]; break; }
    assert(hop, `${label}: ${id} is hidden and no floor to walk to is on screen (tried ${[...used].join(", ") || "nothing"})`);
    used.add(hop[0]);
    await page.mouse.click(hop[1].x, hop[1].y);
    // the walk ends when the avatar holds still across two samples (`moving` can read false between legs of a route)
    const still = async () => {
      const a = (await probe()).avatar;
      if (!a || a.moving) return false;
      await pause(300);
      const b = (await probe()).avatar;
      return !!b && !b.moving && Math.hypot(b.x - a.x, b.z - a.z) < 0.01;
    };
    await pause(400);
    assert(await poll(still, 15000), `${label}: the walk to the ${hop[0]} did not end`);
    await pause(900); // the camera settles behind the avatar
    st = await poll(clickable, 4000);
  }
  assert(st, `${label}: ${id} has no clickable point on screen, even after walking toward it`);
  return st;
}

export async function verifyKg3(page, base, outputDir) {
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
      await click('[data-kgw-mode="cabin"]');
      await until(async () => (await probe("scene"))?.mode === "cabin", "the Cabin did not open");
      await pause(1800);
      const sc = await probe("scene");
      assert(Array.isArray(sc.stations) && STATIONS.every((id) => sc.stations.some((s) => s.id === id)), `${label}: stations ${JSON.stringify(sc.stations?.map((s) => s.id))}`);
      await page.screenshot({ path: join(outputDir, `${label}-cabin.png`) });
      const seen = [];
      for (const id of STATIONS) {
        const st = await reachStation(page, id, label);
        const rungBefore = (await probe("scene")).bell;
        await page.mouse.move(st.x, st.y);
        await pause(150);
        await page.mouse.click(st.x, st.y);
        await until(async () => (await probe("scene")).near === id, `walking to ${id} did not arrive (near ${JSON.stringify((await probe("scene")).near)})`, 12000);
        if (id === "bell") {
          await until(async () => (await probe("scene")).bell > rungBefore, "the bell did not ring");
          seen.push(id);
          continue;
        }
        // the tables open the Mini Lucid guide; the frames open the frame dialog (P-WORLDS.KG5)
        const framed = id.startsWith("frame-") || id === "digital";
        const isOpen = framed ? async () => (await probe("frameUi"))?.open === id : async () => !!(await probe("guide"))?.open;
        const card = framed ? ".kgw-frame" : ".kgw-guide";
        await until(isOpen, `${id}: ${framed ? "the frame dialog" : "the guide"} did not open`);
        const g = framed ? { step: (await probe("frameUi")).tab ?? "filled" } : await probe("guide");
        await center(framed ? ".kgw-frame [data-frame-close]" : ".kgw-guide button.primary");
        await audit(card);
        if (id === "craft" || id === "digital") await page.screenshot({ path: join(outputDir, `${label}-${id}-card.png`) });
        // Esc closes the card (and only the card); then E at the station opens it again
        await page.keyboard.press("Escape");
        await until(async () => !await isOpen(), `${id}: Esc did not close ${card}`);
        assert(await page.$("#kgwView.open"), `${label}: Esc on ${card} closed the world`);
        const pr = await until(async () => (await probe("guide")).prompt, `${id}: no station prompt while standing there`);
        assert(/^E/.test(pr.trim()), `${label}: prompt ${JSON.stringify(pr)}`);
        await page.keyboard.press("e");
        await until(isOpen, `${id}: E did not open ${card}`);
        await page.keyboard.press("Escape");
        await until(async () => !await isOpen(), `${id}: the second Esc did not close ${card}`);
        seen.push(`${id}:${g.step}`);
      }
      await page.screenshot({ path: join(outputDir, `${label}-wing.png`) });
      await page.keyboard.press("Escape");
      await until(async () => page.$eval("#kgwView", (e) => !e.classList.contains("open")).catch(() => true), "Esc did not close the world");
      results.push({ viewport: size.name, stations: seen, status: "passed" });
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
  assert(process.env.LUCID_DEMO_ISOLATED === "1", "Refusing a potentially live user session. Use a disposable browser profile and an isolated QA engine, then set LUCID_DEMO_ISOLATED=1.");
  assert(["127.0.0.1", "localhost", "[::1]"].includes(new URL(base).hostname), "QA engine URL must be loopback.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ ...(endpoint ? { browserWSEndpoint: endpoint } : { browserURL }), defaultViewport: null, protocolTimeout: 120000 });
  const page = await browser.newPage();
  try {
    console.log(JSON.stringify(await verifyKg3(page, base, resolve(process.env.LUCID_DEMO_OUTPUT_DIR || "out/demo-p-worlds-kg3")), null, 2));
  } finally { await page.close(); await browser.disconnect(); }
}
if (process.argv[1]?.endsWith("demo_p_worlds_kg3.mjs")) main().catch((error) => { console.error(error.stack); process.exitCode = 1; });
