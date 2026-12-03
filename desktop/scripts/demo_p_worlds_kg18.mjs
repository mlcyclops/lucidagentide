// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// desktop/scripts/demo_p_worlds_kg18.mjs - P-WORLDS.KG18 (ADR-0733): roast on the spit, walk away or play the harmonica,
// come back to check on it, driven like a user in the real UI.
//
// Attach only to an isolated QA engine and a disposable browser.
//   Engine:  bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7843
//   Browser: chrome --remote-debugging-port=9343 --user-data-dir=<temp dir> --autoplay-policy=no-user-gesture-required
//   Run:     LUCID_DEMO_ISOLATED=1 LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9343 LUCID_DEMO_URL=http://127.0.0.1:7843/
//            [LUCID_DEMO_OUTPUT_DIR=out/demo-p-worlds-kg18] node desktop/scripts/demo_p_worlds_kg18.mjs
//
// Proves on the sample grove (?kgwDemo=1), wide and narrow: a deer (stocked by the sample grove's probe, about two
// minutes to roast) goes on the spit over the lit fire and "Leave it roasting" closes the cook panel with the roast
// going on. The avatar stands up and walks about 20 m away: the label over the spit is gone, the HUD chip says
// "Roasting: N%" and the spit keeps turning, the sizzle quiet that far off. Back at the fire the label floats over the
// spit (a higher percent, "Press E to check it"); E sits the avatar down and the cook panel opens at the roast as it is.
// Leave it roasting again, Play harmonica: the avatar plays while it roasts, the chip (or the label) keeps the progress
// in the face close-up, and the perfect nudge comes while playing. The harmonica put away, E opens the panel, the roast
// comes off perfect and is eaten. auditBoxes clean on the label, the chip and the panel; no page or shader error.

import { mkdir, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const SIZES = [{ name: "wide", width: 1600, height: 1000 }, { name: "narrow", width: 1100, height: 800 }];
const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], .toast .h button[aria-label^=dismiss i]";
const MARKERS = ["kgw-roast-chip", "kgw-roast-tag", "Leave it roasting", "lucid.kgw.roast.v1"];
const FIRE = { x: -5.6, z: 8.4 }; // the fire pit's middle (kgw_scene FIRE_AT, every style)
/** Open ground about 20 m or more from the fire, tried in order (the first the avatar can walk to). */
const AWAY = [[-25, 4], [14, 9], [-22, -8], [0, -18]];
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (ok, message) => { if (!ok) throw new Error(message); };

export async function verifyKg18(page, base, outputDir) {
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
    for (const deadline = Date.now() + ms; ; await pause(100)) {
      const v = await read();
      if (v) return v;
      if (Date.now() > deadline) throw new Error(`${label}: ${message}`);
    }
  };
  const probe = (key, ...a) => page.evaluate((k, args) => { const p = window.__kgwProbe; return p ? p[k](...args) : null; }, key, a);
  const av = async () => (await probe("scene"))?.avatar ?? null;
  const roast = () => probe("roast");
  const camp = () => probe("camp");
  const shot = (name) => page.screenshot({ path: join(outputDir, `${label}-${name}.png`) });
  const center = async (selector) => {
    await page.waitForSelector(selector, { visible: true, timeout: 10000 });
    const hit = await page.$eval(selector, (e) => {
      const r = e.getBoundingClientRect(), x = r.left + r.width / 2, y = r.top + r.height / 2, top = document.elementFromPoint(x, y);
      return { x, y, ok: r.width > 0 && r.height > 0 && !!top && e.contains(top), top: top?.outerHTML.slice(0, 160) };
    });
    assert(hit.ok, `${label}: ${selector} center is covered by ${hit.top}`);
    return hit;
  };
  const click = async (selector) => { const p = await center(selector); await page.mouse.click(p.x, p.y); };
  const audit = async (selector) => { const issues = await page.evaluate(auditBoxes, selector, MIN_GAP); assert(!issues.length, `${label}: auditBoxes(${selector}): ${issues.join(" | ")}`); };
  /** One line of text in each of the label's and the chip's rows (no wrap, no overflow past the box). */
  const oneLine = async (selector) => {
    const bad = await page.$eval(selector, (e) => [...e.querySelectorAll("span")].filter((s) => !s.hidden && s.textContent && (s.getClientRects().length > 1 || s.scrollHeight > s.clientHeight + 2 || s.getBoundingClientRect().right > e.getBoundingClientRect().right + 1)).map((s) => s.textContent));
    assert(!bad.length, `${label}: ${selector} text wraps or overflows: ${bad.join(" | ")}`);
  };
  const canvasAt = (x, y) => page.evaluate((px, py) => document.elementFromPoint(px, py)?.classList.contains("kgw-canvas") ?? false, x, y);
  const spotPoint = async (which, ms = 20000) => until(async () => {
    const a = (await probe("scene")).spots[which];
    if (!a?.on) return null;
    await pause(150);
    const b = (await probe("scene")).spots[which];
    return b.on && Math.hypot(a.x - b.x, a.y - b.y) < 2 && await canvasAt(b.x, b.y) ? b : null;
  }, `the ${which} spot is not on screen`, ms);
  const box = async () => page.evaluate(() => { const r = document.querySelector(".kgw-canvas").getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2, h: r.height }; });
  /** A right drag (the follow camera's turn) so the view looks past the avatar toward (x, z). */
  const lookToward = async (x, z) => {
    const b = await box(), c = (await probe("scene")).cam, a = await av();
    const bearing = Math.atan2(c.pos[0] - c.target[0], c.pos[2] - c.target[2]), want = Math.atan2(a.x - x, a.z - z);
    const d = ((want - bearing + Math.PI) % (2 * Math.PI) + 2 * Math.PI) % (2 * Math.PI) - Math.PI, dx = (-d * b.h) / (2 * Math.PI);
    await page.mouse.move(b.x, b.y);
    await page.mouse.down({ button: "right" });
    for (let i = 1; i <= 12; i++) { await page.mouse.move(b.x + (dx * i) / 12, b.y); await pause(25); }
    await page.mouse.up({ button: "right" });
    await pause(700);
  };
  /** Walk (the probe's roamTo, the route a click takes) to (x, z); false when there is no way there. */
  const walk = async (x, z) => {
    if (!await probe("walkTo", x, z)) return false;
    await pause(300);
    await until(async () => { const a = await av(); return a && !a.moving; }, `the avatar did not walk to (${x}, ${z})`, 40000);
    return true;
  };
  const fireDist = async () => { const a = await av(); return Math.hypot(a.x - FIRE.x, a.z - FIRE.z); };
  const escUntil = async (done, message) => {
    for (let i = 0; i < 8 && !(await done()); i++) { await page.keyboard.press("Escape"); await pause(350); }
    await until(done, message);
  };
  /** Go to the fire like a user: near it, look at it, click it, until the avatar sits there. */
  const toFire = async () => {
    for (let attempt = 0; attempt < 3; attempt++) {
      const at = (await probe("scene")).roam.fire;
      await pause(1200);
      await walk(at.x + 2, at.z - 1.5);
      await lookToward(FIRE.x, FIRE.z);
      const p = await spotPoint("fire");
      await page.mouse.click(p.x, p.y);
      const ok = await until(async () => (await probe("outside")) === "fire", "", 30000).then(() => true, () => false);
      if (ok) return;
      await escUntil(async () => (await probe("outside")) === null && !(await probe("guide")).open, "Esc did not clear the way to the fire");
    }
    throw new Error(`${label}: the avatar did not go to the fire`);
  };
  const spitAngle = async () => (await camp())?.scene?.spit?.angle ?? null;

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
    const css = await page.evaluate(async () => {
      const href = [...document.querySelectorAll("link[rel=stylesheet]")].map((l) => l.href).find((h) => /styles\.css/.test(h));
      return href ? (await (await fetch(href, { cache: "no-store" })).text()).includes(".kgw-roast-chip") : null;
    });
    assert(css !== false, "stale served styles.css: missing .kgw-roast-chip. Rebuild the renderer.");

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
      if ((await probe("save")).avatar !== "lucid") {
        await page.evaluate(() => document.querySelector("[data-kgw-avatar]")?.click()); await pause(300);
        await page.evaluate(() => document.querySelector('[data-kgw-av="lucid"]')?.click()); await pause(300);
        await page.evaluate(() => { if (document.querySelector("[data-kgw-avroot]")) document.querySelector("[data-kgw-avatar]")?.click(); }); await pause(900);
      }
      await probe("emptyBasket"); // also takes a roast left by an earlier run off the spit
      assert(!(await roast()).on, `${label}: a roast is still on the spit after emptying the basket`);
      const deer = await probe("stock", "game", "deer", 100);
      assert(deer, `${label}: could not stock a deer for the spit`);

      // ---- 1. on the spit over the lit fire, then Leave it roasting
      await toFire();
      await pause(1600);
      if (!(await probe("scene")).fire.lit) await click(".kgw-guide [data-kgw-guide-act=light]");
      await until(async () => (await probe("scene")).fire.lit, "the fire did not light");
      await click(".kgw-guide [data-kgw-guide-act=cook]");
      await until(async () => (await camp()).cook?.open, "Cook did not open the cook panel");
      await pause(1200);
      await click(`.kgw-cook [data-cook-id="${deer}"]`);
      await click(".kgw-cook [data-cook-act=put]");
      await until(async () => (await camp()).cook?.phase === "cooking", "Put it on the spit did not start the roast");
      await until(async () => (await camp()).scene?.spit?.food === deer, "the spit shows no deer");
      await pause(2500);
      await shot("1-on-spit");
      await audit(".kgw-cook");
      await click(".kgw-cook [data-cook-act=leave]");
      await until(async () => !(await camp()).cook?.open, "Leave it roasting did not close the cook panel");
      await until(async () => (await roast()).on && (await probe("guide")).open, "the roast is not left roasting with the fire card back");
      await pause(1600); // the camera back to the fire seat
      const left = await until(async () => { const v = await roast(); return v.label.shown || v.chip.shown ? v : null; }, "neither the label nor the chip shows the roast left on the spit");
      await shot("2-left-roasting");
      if (left.label.shown) { await audit(".kgw-roast-tag"); await oneLine(".kgw-roast-tag"); }
      else { await audit(".kgw-roast-chip"); await oneLine(".kgw-roast-chip"); }
      assert((await probe("guide")).step !== null && await page.$('.kgw-guide [data-kgw-guide-act=cook]'), `${label}: the fire card has no Check the roast`);
      r.left = { pct: left.pct, label: left.label.shown, chip: left.chip.shown };

      // ---- 2. up and about 20 m away: no label, the chip, the spit still turning, the sizzle quiet
      await escUntil(async () => (await probe("outside")) === null && (await probe("scene")).outdoor === null, "Esc did not stand the avatar up from the fire");
      await pause(1200);
      let gone = false;
      for (const [x, z] of AWAY) { if (await walk(x, z) && await fireDist() >= 15) { gone = true; break; } }
      assert(gone, `${label}: the avatar could not walk 15 m or more from the fire`);
      const angle0 = await spitAngle();
      await pause(1500);
      const away = await until(async () => { const v = await roast(); return v.chip.shown && !v.label.shown ? v : null; }, "away from the fire the chip is not shown (or the label still is)");
      assert(/^Roasting: \d+%$/.test(away.chip.text), `${label}: the chip says "${away.chip.text}"`);
      assert(away.ear < 0.35, `${label}: the sizzle is still loud ${away.dist.toFixed(1)} m away (${away.ear.toFixed(2)})`);
      const angle1 = await spitAngle();
      assert(angle0 !== null && angle1 > angle0, `${label}: the spit stopped turning while the avatar was away (${angle0} -> ${angle1})`);
      await shot("3-away-chip");
      await center(".kgw-roast-chip");
      await audit(".kgw-roast-chip");
      await oneLine(".kgw-roast-chip");
      r.away = { dist: +(await fireDist()).toFixed(1), pct: away.pct, chip: away.chip.text, ear: +away.ear.toFixed(3) };

      // ---- 3. back at the fire: the label over the spit, a higher percent, Press E
      const stand = (await probe("scene")).roam.fire;
      assert(await walk(stand.x, stand.z), `${label}: the avatar could not walk back to the fire`);
      await lookToward(FIRE.x, FIRE.z);
      const back = await until(async () => { const v = await roast(); return v.label.shown && v.label.check ? v : null; }, "back at the fire the label (with Press E) does not show over the spit");
      assert(back.pct > away.pct, `${label}: the percent did not grow (${away.pct} -> ${back.pct})`);
      assert(!back.chip.shown, `${label}: the chip shows next to the label`);
      assert(back.ear > 0.5 && back.ear > away.ear + 0.3, `${label}: the sizzle is not louder by the fire (${away.ear.toFixed(2)} -> ${back.ear.toFixed(2)})`);
      await shot("4-back-label");
      await center(".kgw-roast-tag");
      await audit(".kgw-roast-tag");
      await oneLine(".kgw-roast-tag");
      r.back = { pct: back.pct, text: back.label.text, alpha: back.label.alpha };

      // ---- 4. E: seated, the cook panel opens at the roast as it is
      await page.keyboard.press("e");
      await until(async () => (await camp()).cook?.phase === "cooking" && (await probe("outside")) === "fire", "E by the fire did not open the cook panel at the roast");
      const resumed = await camp();
      assert(resumed.cook.food === deer && resumed.cook.mean > 0.2, `${label}: the panel did not open at the roast (${resumed.cook.food}, mean ${resumed.cook.mean})`);
      await pause(1400);
      await shot("5-resumed-panel");
      await audit(".kgw-cook");
      r.resumed = { grade: resumed.cook.grade, mean: +resumed.cook.mean.toFixed(3) };

      // ---- 5. leave it again and play the harmonica while it roasts; the perfect nudge comes while playing
      await click(".kgw-cook [data-cook-act=leave]");
      await until(async () => !(await camp()).cook?.open && (await probe("guide")).open, "Leave it roasting did not bring the fire card back");
      await click('.kgw-guide [data-kgw-guide-act="harp"]');
      await until(async () => (await probe("harp"))?.ui?.open, "Play harmonica did not open the harmonica");
      await pause(1800); // the face close-up
      if (await page.$('[data-harp-act="tab:play"]')) await click('[data-harp-act="tab:play"]');
      const tune = ["4", "5", "6", "5", "4", "r", "4"];
      let shotPlaying = false, perfect = null;
      for (let i = 0, end = Date.now() + 170000; Date.now() < end; i++) {
        const k = tune[i % tune.length];
        await page.keyboard.down(k); await pause(260); await page.keyboard.up(k); await pause(140);
        const v = await roast();
        assert(v.on && (v.chip.shown || v.label.shown), `${label}: while playing the harmonica neither the chip nor the label shows the roast`);
        if (!shotPlaying && i > 8) {
          shotPlaying = true;
          await shot("6-harmonica-roasting");
          if (v.chip.shown) { await center(".kgw-roast-chip"); await audit(".kgw-roast-chip"); }
          r.playing = { pct: v.pct, chip: v.chip.shown, label: v.label.shown };
        }
        if (v.cues.includes("perfect")) { perfect = v; break; }
      }
      assert(perfect, `${label}: the perfect nudge never came while playing`);
      assert((await probe("harp")).ui.open, `${label}: the nudge closed or took over the harmonica`);
      await pause(400);
      await shot("7-harmonica-perfect-nudge");
      if (perfect.chip.shown) { assert(perfect.chip.text === "Roast is perfect!", `${label}: the chip says "${perfect.chip.text}" at perfect`); await audit(".kgw-roast-chip"); }
      r.nudge = { pct: perfect.pct, stage: perfect.stage, chip: perfect.chip.text, cues: perfect.cues };

      // ---- 6. the harmonica put away, E: take it off perfect and eat it
      await escUntil(async () => !(await probe("harp"))?.ui?.open, "Esc did not put the harmonica away");
      await until(async () => (await probe("guide")).open, "the fire card did not come back after the harmonica");
      await pause(800);
      await page.keyboard.press("e");
      await until(async () => (await camp()).cook?.phase === "cooking", "E did not open the cook panel at the roast");
      await until(async () => (await camp()).cook?.grade === "perfect", "the roast is not perfect in the panel");
      await pause(1000);
      await shot("8-perfect-panel");
      await click(".kgw-cook [data-cook-act=off]");
      await until(async () => (await camp()).cook?.phase === "ready", "Take it off did not end the roast");
      assert((await camp()).cook.grade === "perfect", `${label}: it came off ${(await camp()).cook.grade}`);
      assert(!(await roast()).on, `${label}: the roast stayed on the spit after Take it off`);
      await click(".kgw-cook [data-cook-act=eat]");
      await until(async () => (await camp()).scene?.eating !== null, "the avatar does not eat");
      await pause(1500);
      await shot("9-eating");
      await until(async () => (await camp()).cook?.phase === "result", "the meal never ended", 15000);
      await pause(400);
      await shot("10-result");
      await audit(".kgw-cook");
      await click(".kgw-cook [data-cook-act=done]");
      await until(async () => !(await camp()).cook?.open, "Done did not close the cook panel");
      const after = await roast();
      assert(!after.on && !after.chip.shown && !after.label.shown, `${label}: the label or chip stayed after the meal`);
      assert(!(await camp()).larder.some((i) => i.id === deer), `${label}: the eaten deer is still in the basket`);
      results.push(r);

      await escUntil(async () => (await probe("outside")) === null, "Esc did not stand the avatar up");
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
  assert(process.env.LUCID_DEMO_ISOLATED === "1", "Set LUCID_DEMO_ISOLATED=1: this demo saves meals and roasts. Never run it against a real profile.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect(endpoint ? { browserWSEndpoint: endpoint, defaultViewport: null } : { browserURL, defaultViewport: null });
  const page = await browser.newPage();
  try {
    console.log(JSON.stringify(await verifyKg18(page, base, resolve(process.env.LUCID_DEMO_OUTPUT_DIR || "out/demo-p-worlds-kg18")), null, 2));
  } finally { await page.close(); await browser.disconnect(); }
}
if (process.argv[1]?.endsWith("demo_p_worlds_kg18.mjs")) main().catch((error) => { console.error(error.stack); process.exitCode = 1; });
