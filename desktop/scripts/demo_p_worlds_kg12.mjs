// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// desktop/scripts/demo_p_worlds_kg12.mjs - P-WORLDS.KG12 (ADR-0717): the harmonica by the campfire, driven like a user in
// the real UI.
//
// Attach only to an isolated QA engine and a disposable browser.
//   Engine:  bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7881
//   Browser: chrome --remote-debugging-port=9381 --user-data-dir=<temp dir> --autoplay-policy=no-user-gesture-required
//   Run:     LUCID_DEMO_ISOLATED=1 LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9381 LUCID_DEMO_URL=http://127.0.0.1:7881/
//            [LUCID_DEMO_OUTPUT_DIR=out/demo-p-worlds-kg12] node desktop/scripts/demo_p_worlds_kg12.mjs
//
// Proves on the sample grove (?kgwDemo=1), wide and narrow: the fire card's Play harmonica takes the harmonica out and
// flies the camera to the avatar's face; Listen plays a public-domain song with the holes lighting and the harmonica
// following; Zoom away orbits the fire while it plays; Play sounds a hole from the number row (blow) and the QWERTY row
// (draw); a lesson played note by note reaches 90% or better, shows Mastered! and earns points; Esc puts the harmonica
// away. The panel is hit-testable and auditBoxes clean. No page error, no shader error.

import { mkdir, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const SIZES = [{ name: "wide", width: 1600, height: 1000 }, { name: "narrow", width: 1100, height: 800 }];
const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], .toast .h button[aria-label^=dismiss i]";
const MARKERS = ["kgw-harp", "Play harmonica", "Oh! Susanna", "Zoom away"];
const BLOW_KEYS = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"];
const DRAW_KEYS = ["q", "w", "e", "r", "t", "y", "u", "i", "o", "p"];
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (ok, message) => { if (!ok) throw new Error(message); };

export async function verifyKg12(page, base, outputDir) {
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
    for (const deadline = Date.now() + ms; ; await pause(120)) {
      const v = await read();
      if (v) return v;
      if (Date.now() > deadline) throw new Error(`${label}: ${message}`);
    }
  };
  const probe = (key) => page.evaluate((k) => { const p = window.__kgwProbe; return p ? p[k]() : null; }, key);
  const harp = async () => (await probe("harp")) ?? {};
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
  /** A still, once any harmonica camera flight has landed (stills mid-flight show the wrong framing). */
  const shot = async (name) => {
    await until(async () => !((await probe("harp"))?.scene?.flying), "the harmonica camera never landed", 8000).catch(() => {});
    await pause(250);
    await page.screenshot({ path: join(outputDir, `${label}-${name}.png`) });
  };
  /** The sheet music under the harmonica: the glowing note's center across the strip (0..1), its glow and color, and
   *  the strip's fading ends. */
  const staffLook = () => page.evaluate(() => {
    const strip = document.querySelector(".kgw-harp-staff");
    const now = strip?.querySelector(".kgw-harp-sn.now ellipse");
    if (!strip) return null;
    const cs = getComputedStyle(strip), s = strip.getBoundingClientRect();
    const r = now?.getBoundingClientRect();
    const g = now ? getComputedStyle(now.parentElement) : null;
    return { mask: cs.maskImage || cs.webkitMaskImage || "", across: r ? (r.x + r.width / 2 - s.x) / s.width : null, filter: g?.filter ?? "", fill: now ? getComputedStyle(now).fill : "", height: s.height };
  });
  const staffShot = async (name) => {
    const box = await page.evaluate(() => { const r = document.querySelector(".kgw-harp-stage")?.getBoundingClientRect(); return r ? { x: r.x, y: r.y, width: r.width, height: r.height } : null; });
    if (box) await page.screenshot({ path: join(outputDir, `${label}-${name}.png`), clip: box });
  };
  const canvasAt = (x, y) => page.evaluate((px, py) => document.elementFromPoint(px, py)?.classList.contains("kgw-canvas") ?? false, x, y);
  const spotPoint = async (which) => until(async () => {
    const a = (await probe("scene")).spots[which];
    if (!a.on) return null;
    await pause(150);
    const b = (await probe("scene")).spots[which];
    return b.on && Math.hypot(a.x - b.x, a.y - b.y) < 1 && await canvasAt(b.x, b.y) ? b : null;
  }, `the ${which} spot is not on screen`);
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
  const press = async (key, ms = 140) => { await page.keyboard.down(key); await pause(ms); await page.keyboard.up(key); await pause(60); };

  try {
    const url = new URL(base);
    url.searchParams.set("kgwDemo", "1");
    await page.goto(url.href, { waitUntil: "domcontentloaded" });
    await page.waitForSelector("[data-rail=knowledge]", { timeout: 60000 });
    await clearGates();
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
      await clearGates();
      if (!await page.$("#knowledge:not([hidden])")) await click("[data-rail=knowledge]");
      await click("#kgWorld");
      await page.waitForSelector("#kgwView.open", { visible: true, timeout: 40000 });
      await until(async () => (await probe("scene"))?.frames > 10, "the world never drew 10 frames");
      await pause(1500);
      for (let i = 0; i < 4; i++) { const g = await probe("groom"); const t = await probe("tiers"); if (!g?.reveal && !g?.review?.open && !t?.open) break; await page.keyboard.press("Escape"); await pause(400); }
      const p0 = (await probe("points")).points;

      // ---- the fire: Play harmonica, the face close-up
      const fire = await spotPoint("fire");
      await page.mouse.click(fire.x, fire.y);
      await until(async () => (await probe("outside")) === "fire", "the avatar did not sit by the fire");
      await pause(1600);
      if (!(await probe("scene")).fire.lit) { await click('.kgw-guide [data-kgw-guide-act="light"]'); await pause(600); }
      await click('.kgw-guide [data-kgw-guide-act="harp"]');
      await until(async () => (await harp()).ui?.open, "Play harmonica did not open the harmonica");
      await until(async () => { const s = (await harp()).scene; return s?.on && s.cam === "face"; }, "the harmonica is not out or the camera is not on the face");
      await pause(2200); // the camera flies in
      await audit(".kgw-harp");
      await shot("face");

      // ---- Listen: a song, the holes and the harmonica follow; Zoom away while it plays
      await click('[data-harp-act="tab:listen"]');
      await click('[data-harp-song="country:oh-susanna"]');
      await click('[data-harp-act="play"]');
      await until(async () => (await harp()).ui?.playing, "Play did not start the song");
      await until(async () => (await harp()).scene?.hole !== null, "the harmonica never moved to a hole while playing");
      // the sheet music: the song's notes on one staff, the one playing glowing near the middle, moving on with the song
      const seen = new Set();
      let look = null;
      for (let i = 0; i < 14; i++) {
        const st = (await harp()).ui.staff;
        if (st.glow !== null) { seen.add(st.glow); look = await staffLook(); }
        await pause(220);
      }
      const staff0 = (await harp()).ui.staff;
      assert(staff0.notes > 10, `${label}: the sheet music shows ${staff0.notes} notes`);
      assert(seen.size >= 3, `${label}: the glowing note did not follow the song (${[...seen].join(",")})`);
      assert(look && look.across > 0.12 && look.across < 0.88, `${label}: the glowing note is not in view on the staff (${look?.across})`);
      assert(/drop-shadow/.test(look.filter), `${label}: the playing note does not glow (${look.filter})`);
      assert(/linear-gradient/.test(look.mask), `${label}: the staff's ends do not fade (${look.mask})`);
      await staffShot("staff-listen");
      await shot("listen");
      await click('[data-harp-act="zoom-away"]');
      await until(async () => { const h = await harp(); return h.ui?.zoomedAway && h.scene?.cam === "orbit"; }, "Zoom away did not orbit the fire");
      await pause(3000);
      await shot("zoom-away");
      assert((await harp()).ui.playing, `${label}: the song stopped when the camera zoomed away`);
      await click('[data-harp-act="zoom-in"]');
      await until(async () => (await harp()).scene?.cam === "face", "Zoom in did not come back to the face");
      await click('[data-harp-act="stop"]');
      await until(async () => !(await harp()).ui?.playing, "Stop did not stop the song");

      // ---- Play: the number row blows, the QWERTY row draws
      await click('[data-harp-act="tab:play"]');
      await page.keyboard.down("4"); await until(async () => (await harp()).ui?.hole === 4, "key 4 did not sound hole 4"); await pause(250); await page.keyboard.up("4");
      await page.keyboard.down("r"); await until(async () => (await harp()).ui?.hole === 4, "key R did not sound hole 4 draw"); await page.keyboard.up("r");
      await page.keyboard.down("5"); await until(async () => (await harp()).ui?.hole === 5, "key 5 did not sound hole 5");
      const free = (await harp()).ui.staff;
      assert(free.notes === 3 && free.glow === 2, `${label}: free play's notes are not on the staff, the held one glowing (${JSON.stringify(free)})`);
      await staffShot("staff-free"); await shot("free-play"); await page.keyboard.up("5");

      // ---- a lesson: every note in order, 90% or better
      await click('[data-harp-act="tab:lesson"]');
      const songId = await page.$eval("[data-harp-lesson-song]", (s) => { const o = [...s.options].find((x) => /twinkle/i.test(x.value)) ?? s.options[0]; return o.value; });
      await page.select("[data-harp-lesson-song]", songId);
      await pause(300);
      if (await page.$('[data-harp-act="start"]')) await click('[data-harp-act="start"]'); // wait mode starts as soon as a song is picked
      await until(async () => (await harp()).ui?.mode === "lesson" && (await harp()).ui.next, "the lesson did not start");
      await pause(500);
      const ls = (await harp()).ui.staff;
      assert(ls.glow !== null && ls.glow === ls.at, `${label}: the lesson's next note does not glow on the staff (${JSON.stringify(ls)})`);
      await staffShot("staff-lesson");
      await shot("lesson");
      for (let guard = 0; guard < 200; guard++) {
        const u = (await harp()).ui;
        if (u.result !== null || !u.next) break;
        const key = (u.next.breath === "blow" ? BLOW_KEYS : DRAW_KEYS)[u.next.hole - 1];
        await press(key);
      }
      const done = await until(async () => { const u = (await harp()).ui; return u.result !== null ? u : null; }, "the lesson never showed a result", 20000);
      assert(done.result >= 0.9, `${label}: the lesson scored ${done.result}`);
      await pause(600);
      await audit(".kgw-harp");
      await shot("mastered");
      await until(async () => (await harp()).save.mastered.includes(songId), "the mastered song is not in the save");
      await until(async () => (await probe("points")).points > p0 || results.length > 0, "mastering a song earned no points", 8000);

      // ---- Esc puts the harmonica away
      for (let i = 0; i < 4 && (await harp()).ui?.open; i++) { await page.keyboard.press("Escape"); await pause(300); }
      await until(async () => { const h = await harp(); return !h.ui?.open && !h.scene?.on; }, "Esc did not put the harmonica away");
      results.push({ viewport: size.name, lesson: songId, accuracy: done.result, points: (await probe("points")).points, status: "passed" });
      for (let i = 0; i < 4 && (await probe("outside")); i++) { await page.keyboard.press("Escape"); await pause(400); }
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
  assert(process.env.LUCID_DEMO_ISOLATED === "1", "Set LUCID_DEMO_ISOLATED=1: this demo writes the world's saves. Never run it against a real profile.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect(endpoint ? { browserWSEndpoint: endpoint, defaultViewport: null } : { browserURL, defaultViewport: null });
  const page = await browser.newPage();
  try {
    console.log(JSON.stringify(await verifyKg12(page, base, resolve(process.env.LUCID_DEMO_OUTPUT_DIR || "out/demo-p-worlds-kg12")), null, 2));
  } finally { await page.close(); await browser.disconnect(); }
}
if (process.argv[1]?.endsWith("demo_p_worlds_kg12.mjs")) main().catch((error) => { console.error(error.stack); process.exitCode = 1; });
