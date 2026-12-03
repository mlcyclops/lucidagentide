// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// desktop/scripts/demo_p_worlds_kg16.mjs - P-WORLDS.KG16 (ADR-0721): camp life in the Knowledge World (a clicked walk
// runs, Show labels, Advanced fishing with Keep for the fire, the spit roast and its finds, bow hunting), driven like
// a user in the real UI.
//
// Attach only to an isolated QA engine and a disposable browser.
//   Engine:  bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7881
//   Browser: chrome --remote-debugging-port=9381 --user-data-dir=<temp dir> --autoplay-policy=no-user-gesture-required
//   Run:     LUCID_DEMO_ISOLATED=1 LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9381 LUCID_DEMO_URL=http://127.0.0.1:7881/
//            [LUCID_DEMO_OUTPUT_DIR=out/demo-p-worlds-kg16] node desktop/scripts/demo_p_worlds_kg16.mjs
//
// Proves on the sample grove (?kgwDemo=1), wide and narrow: Show labels (View menu) names leaves without overlap and a
// click on a name opens its leaf; a click on the fire pit runs the avatar there (run blend near 1 on the way, a walk on
// arrival, no foot slide) and seats it; the fire is lit. A click on the dock fishes; the Advanced switch is used, a fish
// is landed and kept for the fire (it is in the basket). At the fire, Cook roasts a legendary fish (stocked by the
// sample grove's probe, so a find is certain) on the spit until it is perfect, it sizzles (drips), comes off, is eaten
// from the hands and its find lands in the Chest of Wonders. At the hunting stand behind the cabin, Go hunting takes
// the bow; an animal is aimed at with the pointer, the bow drawn with the left button and loosed; it is bagged and kept;
// then it is roasted and eaten too. Esc brings everything home. auditBoxes clean on each panel; no page or shader error.

import { mkdir, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const SIZES = [{ name: "wide", width: 1600, height: 1000 }, { name: "narrow", width: 1100, height: 800 }];
const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], .toast .h button[aria-label^=dismiss i]";
const MARKERS = ["leafLabels", "kgw-cook", "kgw-hunting", "data-fish-keep", "Hunting stand"];
const MAX_SLIP = 0.25;
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (ok, message) => { if (!ok) throw new Error(message); };

export async function verifyKg16(page, base, outputDir) {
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
  const shot = (name) => page.screenshot({ path: join(outputDir, `${label}-${name}.png`) });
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
  /** Walk (the probe's roamTo, the same route a click takes) to (x, z), then turn the view to (lx, lz) and wait for the
   *  spot to be on screen. */
  const nearSpot = async (which, x, z, lx, lz) => {
    await pause(1200); // the camera settles after standing up
    await probe("walkTo", x, z);
    await until(async () => { const a = await av(); return a && !a.moving; }, `the avatar did not walk toward the ${which}`, 40000);
    await lookToward(lx, lz);
    return spotPoint(which);
  };
  const FIRE = { x: -5.6, z: 8.4 }; // the fire pit's middle (kgw_scene FIRE_AT, every style)
  /** Go to the fire like a user: near it, look at it, click it, until the avatar sits there (a second try when a card
   *  or a turn of the camera took the first click). */
  const toFire = async () => {
    for (let attempt = 0; attempt < 3; attempt++) {
      const at = (await probe("scene")).roam.fire;
      const p = await nearSpot("fire", at.x + 2, at.z - 1.5, FIRE.x, FIRE.z);
      await page.mouse.click(p.x, p.y);
      const ok = await until(async () => (await probe("outside")) === "fire", "", 30000).then(() => true, () => false);
      if (ok) return;
      results.push({ viewport: label, retry: "fire", outside: await probe("outside"), avatar: await av(), guide: await probe("guide") });
      await escUntil(async () => (await probe("outside")) === null && !(await probe("guide")).open, "Esc did not clear the way to the fire");
    }
    throw new Error(`${label}: the avatar did not go back to the fire`);
  };
  /** Watch a clicked walk until it ends: the most run blend and speed on the way, the slip, the run on arrival. */
  const watchWalk = async (ms) => {
    let run = 0, speed = 0, slip = 0, started = false, endRun = 1;
    for (const end = Date.now() + ms; Date.now() < end; await pause(60)) {
      const a = await av();
      if (!a) continue;
      if (a.moving) {
        started = true;
        run = Math.max(run, a.run); speed = Math.max(speed, a.speed); endRun = a.run;
        if (a.gait?.weight > 0.9 && a.run > 0.9 && typeof a.gait.slip === "number") slip = Math.max(slip, a.gait.slip);
      } else if (started) break;
    }
    return { run, speed, slip, endRun, started };
  };
  const owned = async () => Object.keys((await probe("save")).owned).length;
  const escUntil = async (done, message) => {
    for (let i = 0; i < 8 && !(await done()); i++) { await page.keyboard.press("Escape"); await pause(350); }
    await until(done, message);
  };
  /** Roast `foodId` at the lit fire (the avatar seated there), take it off perfect, eat it; returns the result. */
  const roast = async (foodId, name) => {
    await click(".kgw-guide [data-kgw-guide-act=cook]");
    await until(async () => (await probe("camp")).cook?.open, "Cook did not open the cook panel");
    await pause(1200); // the camera frames the spit
    await click(`.kgw-cook [data-cook-id="${foodId}"]`);
    await click(".kgw-cook [data-cook-act=put]");
    await until(async () => (await probe("camp")).cook?.phase === "cooking", "Put it on the spit did not start the roast");
    await until(async () => (await probe("camp")).scene?.spit?.food, "the spit shows no food");
    await until(async () => (await probe("camp")).scene?.spit?.drips > 0, "the roast does not sizzle (no drips)", 15000);
    await shot(`${name}-sizzle`);
    await audit(".kgw-cook");
    await until(async () => (await probe("camp")).cook?.grade === "perfect", "the roast never reached perfect", 90000);
    await click(".kgw-cook [data-cook-act=off]");
    await until(async () => (await probe("camp")).cook?.phase === "ready", "Take it off did not end the roast");
    const before = await owned();
    await click(".kgw-cook [data-cook-act=eat]");
    await until(async () => (await probe("camp")).scene?.eating !== null, "the avatar does not eat");
    await pause(1500);
    await shot(`${name}-eating`);
    const held = (await probe("harp"))?.scene;
    await until(async () => (await probe("camp")).cook?.phase === "result", "the meal never ended", 15000);
    await pause(400);
    await shot(`${name}-result`);
    await audit(".kgw-cook");
    const after = await owned();
    await click(".kgw-cook [data-cook-act=done]");
    await until(async () => !(await probe("camp")).cook?.open, "Done did not close the cook panel");
    return { found: after - before, hands: held?.hands ?? null };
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
      if ((await probe("save")).avatar !== "lucid") {
        await page.evaluate(() => document.querySelector("[data-kgw-avatar]")?.click()); await pause(300);
        await page.evaluate(() => document.querySelector('[data-kgw-av="lucid"]')?.click()); await pause(300);
        await page.evaluate(() => { if (document.querySelector("[data-kgw-avroot]")) document.querySelector("[data-kgw-avatar]")?.click(); }); await pause(900);
      }

      await probe("emptyBasket"); // a profile used by earlier runs may have a full basket

      // ---- Show labels: on from the View menu, names without overlap, a click on one opens its leaf, then off
      const setLabels = async (on) => {
        await click("[data-kgw-viewmenu]");
        if ((await probe("save")).labels !== on) await click("[data-kgw-vroot] input[data-kgw-opt=labels]");
        await until(async () => (await probe("save")).labels === on, `Show labels did not turn ${on ? "on" : "off"}`);
        await page.keyboard.press("Escape"); await pause(400);
        if (await page.$("[data-kgw-vroot]")) { await click("[data-kgw-viewmenu]"); await pause(300); }
      };
      await setLabels(false);
      assert((await probe("camp")).labels.length === 0, `${label}: names show with Show labels off`);
      await setLabels(true);
      const labels = await until(async () => { const l = (await probe("camp")).labels; return l.length >= 4 ? l : null; }, "Show labels named fewer than 4 leaves");
      const overlap = await page.evaluate(() => {
        const rs = [...document.querySelectorAll(".kgw-labels .kgw-label:not([hidden])")].map((b) => b.getBoundingClientRect());
        for (let i = 0; i < rs.length; i++) for (let j = i + 1; j < rs.length; j++) { const a = rs[i], b = rs[j]; if (a.left < b.right - 1 && a.right > b.left + 1 && a.top < b.bottom - 1 && a.bottom > b.top + 1) return [i, j]; }
        return null;
      });
      assert(!overlap, `${label}: two leaf labels overlap ${JSON.stringify(overlap)}`);
      await shot("labels");
      const firstLabel = labels[0];
      await click(`.kgw-labels [data-kgw-label="${firstLabel.id}"]`);
      await until(async () => page.$eval("[data-kgw-leaf]", (e) => !e.hidden).catch(() => false), "a click on a label did not open its leaf");
      await pause(900);
      await shot("label-leaf");
      await escUntil(async () => page.$eval("[data-kgw-leaf]", (e) => e.hidden).catch(() => true), "Esc did not close the leaf");
      await pause(1500); // the camera flies back
      await setLabels(false);
      await until(async () => (await probe("camp")).labels.length === 0, "Show labels off left names on screen");
      r.labels = labels.length;

      // ---- a clicked walk runs: the fire pit
      const fire = await spotPoint("fire");
      await page.mouse.click(fire.x, fire.y);
      const walk = await watchWalk(25000);
      assert(walk.started, `${label}: a click on the fire pit did not walk the avatar`);
      assert(walk.run > 0.9, `${label}: the clicked walk did not run (run blend ${walk.run.toFixed(2)})`);
      assert(walk.endRun < 0.5, `${label}: the avatar arrived running (run ${walk.endRun.toFixed(2)})`);
      assert(walk.slip < MAX_SLIP, `${label}: the feet slide at a run (slip ${walk.slip.toFixed(2)})`);
      await until(async () => (await probe("outside")) === "fire" && (await probe("scene")).outdoor?.act === "meditate", "the avatar did not sit by the fire");
      r.walk = walk;
      await pause(1600);
      if (!(await probe("scene")).fire.lit) await click(".kgw-guide [data-kgw-guide-act=light]");
      await until(async () => (await probe("scene")).fire.lit, "the fire did not light");
      await escUntil(async () => (await probe("outside")) === null && (await probe("scene")).outdoor === null, "Esc did not stand the avatar up from the fire");
      await pause(1500);

      // ---- Advanced fishing: land a fish and keep it for the fire
      const dock = (await probe("scene")).roam.dockEnd;
      const fish = await nearSpot("fish", dock.x + 2.5, dock.z - 8, dock.x, dock.z);
      await page.mouse.click(fish.x, fish.y);
      await until(async () => (await probe("fish"))?.open, "a click on the dock did not open fishing", 30000);
      await pause(1600);
      await click(".kgw-fish [data-fish-mode=advanced]");
      await until(async () => (await probe("fish")).mode === "advanced", "the Advanced switch did not switch");
      await audit(".kgw-fish");
      await shot("fish-advanced");
      const basket0 = (await probe("camp")).larder.length;
      let landed = false;
      for (let round = 0; round < 8 && !landed; round++) {
        await page.keyboard.down("Space"); await pause(650); await page.keyboard.up("Space"); // cast (the bar sweeps)
        await until(async () => ["waiting", "nibble", "bite"].includes((await probe("fish")).phase), "Space did not cast");
        await until(async () => (await probe("fish")).phase === "bite", "no bite came", 30000);
        await click(".kgw-fish [data-fish-strike]");
        const p = await until(async () => { const v = await probe("fish"); return v.phase !== "bite" ? v : null; }, "the strike did nothing");
        if (p.phase !== "hooked") continue;
        let holding = false, outcome = null;
        for (const end = Date.now() + 60000; Date.now() < end;) {
          const v = await probe("fish");
          if (v.phase !== "hooked") { outcome = v.phase; break; }
          if (v.predator && (v.predator.phase === "near" || v.predator.phase === "warn")) { if (holding) { await page.keyboard.up("Space"); holding = false; } await page.keyboard.press("c"); continue; }
          const want = v.tension < 0.6;
          if (want && !holding) { await page.keyboard.down("Space"); holding = true; }
          if (!want && holding) { await page.keyboard.up("Space"); holding = false; }
          await pause(50);
        }
        if (holding) await page.keyboard.up("Space");
        landed = outcome === "landed";
      }
      assert(landed, `${label}: no fish landed in Advanced mode in eight casts`);
      await until(async () => (await probe("fish")).card, "no catch card after landing");
      await shot("fish-catch");
      await audit(".kgw-fish-card");
      await click(".kgw-fish-card [data-fish-keep]");
      await until(async () => (await probe("fish")).kept === true, "Keep for the fire did not keep the fish");
      assert((await probe("camp")).larder.length === basket0 + 1, `${label}: the kept fish is not in the basket`);
      await escUntil(async () => !(await probe("fish")).open && (await probe("outside")) === null, "Esc did not stop fishing and bring the avatar home");
      await pause(1500);

      // ---- the spit roast: a legendary fish (the sample grove's stock) roasted perfect, eaten, its find in the chest
      const legend = await probe("stock", "fish", "old-moss", 14.2); // a legendary bass always holds a find
      assert(legend, `${label}: could not stock a fish for the spit`);
      await toFire();
      await pause(1600);
      await shot("fire-card");
      const meal = await roast(legend, "fish");
      r.fishMeal = meal;

      // ---- the hunt: the stand behind the cabin, Go hunting, an animal bagged with the bow
      await escUntil(async () => (await probe("outside")) === null && (await probe("scene")).outdoor === null, "Esc did not stand the avatar up");
      const stand = await nearSpot("hunt", 2.5, -3.4, 2.2, -6.2);
      await page.mouse.click(stand.x, stand.y);
      await until(async () => (await probe("guide")).open, "a click on the hunting stand showed no card", 20000);
      await audit(".kgw-guide");
      await shot("hunt-card");
      await click(".kgw-guide [data-kgw-guide-act=go]");
      await until(async () => (await probe("camp")).hunt?.open && (await probe("camp")).scene?.hunt.bow, "Go hunting did not take the bow");
      await pause(800);
      let bagged = false;
      for (let tries = 0; tries < 14 && !bagged; tries++) {
        const h = (await probe("camp")).hunt;
        const me = await av();
        const live = h.animals.filter((a) => a.state !== "down" && a.state !== "gone").sort((a, b) => Math.hypot(a.x - me.x, a.z - me.z) - Math.hypot(b.x - me.x, b.z - me.z));
        const target = live[0];
        if (!target) { await pause(1500); continue; }
        const dist = Math.hypot(target.x - me.x, target.z - me.z);
        if (dist > 16) { // walk closer with the keys toward it, then look at it
          await lookToward(target.x, target.z);
          await page.keyboard.down("w"); await pause(Math.min(2500, (dist - 12) * 400)); await page.keyboard.up("w");
          await pause(500);
        }
        await lookToward(target.x, target.z);
        const at = await probe("animalAt", target.id);
        if (!at?.on) continue;
        await page.mouse.move(at.x, at.y - 10);
        await pause(200);
        await page.mouse.down({ button: "left" });
        for (let k = 0; k < 10; k++) { const p2 = await probe("animalAt", target.id); if (p2?.on) await page.mouse.move(p2.x, p2.y - 10); await pause(100); }
        if (tries === 0) await shot("hunt-draw");
        await page.mouse.up({ button: "left" });
        bagged = await until(async () => (await probe("camp")).hunt.bagged > 0, "", 3500).then(() => true, () => false);
      }
      assert(bagged, `${label}: no animal bagged in fourteen shots`);
      await pause(600);
      await shot("hunt-bagged");
      const game = (await probe("camp")).larder.find((i) => i.kind === "game");
      assert(game, `${label}: the bagged animal is not in the basket`);
      await audit(".kgw-hunt");
      await escUntil(async () => !(await probe("camp")).hunt?.open, "Esc did not end the hunt");
      assert(!(await probe("camp")).scene.hunt.bow, `${label}: the bow stayed out after the hunt`);

      // ---- the game roasted and eaten
      await toFire();
      await pause(1600);
      r.gameMeal = await roast(game.id, "game");
      assert(r.fishMeal.found >= 1, `${label}: the legendary fish held no find in the chest`);
      assert(r.fishMeal.hands === "held" && r.gameMeal.hands === "held", `${label}: the hands did not hold the food (${r.fishMeal.hands}, ${r.gameMeal.hands})`);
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
  assert(process.env.LUCID_DEMO_ISOLATED === "1", "Set LUCID_DEMO_ISOLATED=1: this demo saves catches, meals and finds. Never run it against a real profile.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect(endpoint ? { browserWSEndpoint: endpoint, defaultViewport: null } : { browserURL, defaultViewport: null });
  const page = await browser.newPage();
  try {
    console.log(JSON.stringify(await verifyKg16(page, base, resolve(process.env.LUCID_DEMO_OUTPUT_DIR || "out/demo-p-worlds-kg16")), null, 2));
  } finally { await page.close(); await browser.disconnect(); }
}
if (process.argv[1]?.endsWith("demo_p_worlds_kg16.mjs")) main().catch((error) => { console.error(error.stack); process.exitCode = 1; });
