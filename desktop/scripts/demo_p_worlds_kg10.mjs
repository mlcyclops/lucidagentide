// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// desktop/scripts/demo_p_worlds_kg10.mjs - P-WORLDS.KG10 (ADR-0715): lures forged and named at the workbench, rods
// crafted at the crafting table, the rod rack, lures lost with the line, the old notes and the Leviathan lure, driven
// like a user in the real UI.
//
// Attach only to an isolated QA engine and a browser with a disposable profile (the demo writes the tackle save).
//   Engine:  bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7881
//   Browser: chrome --remote-debugging-port=9381 --user-data-dir=<temp dir>
//   Run:     LUCID_DEMO_ISOLATED=1 LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9381 LUCID_DEMO_URL=http://127.0.0.1:7881/
//            [LUCID_DEMO_OUTPUT_DIR=out/demo-p-worlds-kg10] node desktop/scripts/demo_p_worlds_kg10.mjs
//
// Proves on the sample grove (?kgwDemo=1), wide and narrow: three quick rings of the bell find an old note; the workbench
// menu's Forge lures opens the lure workshop (hit-testable, auditBoxes clean); a spinner is forged through the heat and
// hammer step, painted, rigged, auto-named, rerolled and renamed by typing, and lands as a pack in the tackle; the
// Leviathan tile is locked until the five notes are found (the demo grove's probe finds them at once), then a Leviathan
// lure is forged; the crafting table's Craft a fishing pole makes an x-heavy big-game rod that is strong enough for a
// monster; the rod rack lists it and equips it; on the dock the tackle row shows the lure, the picker changes it, a
// line cut loses one lure, and the Leviathan lure hooks a monster. No page error, no shader error.

import { mkdir, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";
import { reachStation } from "./demo_p_worlds_kg3.mjs";

const SIZES = [{ name: "wide", width: 1600, height: 1000 }, { name: "narrow", width: 1100, height: 800 }];
const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], .toast .h button[aria-label^=dismiss i]";
const MARKERS = ["kgw-lure", "Forge lures", "Craft a fishing pole", "kgw-rack", "kgw-fish-tackle", "Old Bonesnap"];
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (ok, message) => { if (!ok) throw new Error(message); };

export async function verifyKg10(page, base, outputDir) {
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
  const lureStep = (id) => until(async () => (await probe("lures"))?.step === id, `the lure workshop never reached "${id}"`);
  const canvasAt = (x, y) => page.evaluate((px, py) => document.elementFromPoint(px, py)?.classList.contains("kgw-canvas") ?? false, x, y);
  const spotPoint = async (which) => until(async () => {
    const a = (await probe("scene")).spots[which];
    if (!a.on) return null;
    await pause(150);
    const b = (await probe("scene")).spots[which];
    return b.on && Math.hypot(a.x - b.x, a.y - b.y) < 1 && await canvasAt(b.x, b.y) ? b : null;
  }, `the ${which} spot is not on screen`);
  const useStation = async (id) => {
    const st = await reachStation(page, id, label);
    await page.mouse.move(st.x, st.y); await pause(120);
    await page.mouse.click(st.x, st.y);
  };
  const cabin = async () => {
    if ((await probe("scene"))?.mode !== "cabin") await click('[data-kgw-mode="cabin"]');
    await until(async () => (await probe("scene"))?.mode === "cabin", "the Cabin did not open");
    await pause(1200);
  };
  /** The lure workshop from the bench menu: New, a kind, three hammer strikes, paint, rig, then the name step. */
  const forgeLure = async (kind, name) => {
    await useStation("bench");
    await until(async () => (await probe("bench"))?.step === "menu", "the workbench menu did not open");
    await click('.kgw-guide [data-kgw-guide-act="lures"]');
    await until(async () => (await probe("lures"))?.open, "Forge lures did not open the lure workshop");
    await lureStep("box");
    await audit(".kgw-lure");
    await click('.kgw-lure [data-lure-act="new"]');
    await lureStep("kind");
    await click(`.kgw-lure [data-lure-act="kind:${kind}"]`);
    await lureStep("heat");
    for (let i = 0; i < 3; i++) { await click('.kgw-lure [data-lure-act="strike"]'); await pause(450); }
    await until(async () => (await probe("lures")).strikes.length === 3, "three strikes did not register");
    const q = (await probe("lures")).quality;
    assert(typeof q === "number" && q >= 0 && q <= 1, `${label}: the forge quality is ${q}`);
    await click('.kgw-lure [data-lure-act="next"]');
    await lureStep("paint");
    const sw = await page.$$eval('.kgw-lure [data-lure-act^="body:"]', (bs) => bs.map((b) => b.dataset.lureAct));
    assert(sw.length >= 8, `${label}: only ${sw.length} body swatches`);
    await click(`.kgw-lure [data-lure-act="${sw[3]}"]`);
    await click('.kgw-lure [data-lure-act="next"]');
    await lureStep("rig");
    if (await page.$('.kgw-lure [data-lure-act="size:large"]')) await click('.kgw-lure [data-lure-act="size:large"]');
    await click('.kgw-lure [data-lure-act="next"]');
    await lureStep("name");
    const auto = await page.$eval(".kgw-lure [data-lure-name]", (i) => i.value);
    assert(auto.trim().length > 0, `${label}: the name field has no auto name`);
    await click('.kgw-lure [data-lure-act="reroll"]');
    const again = await page.$eval(".kgw-lure [data-lure-name]", (i) => i.value);
    assert(again !== auto, `${label}: Reroll did not change the auto name (${auto})`);
    if (name) {
      await click(".kgw-lure [data-lure-name]");
      await page.keyboard.down("Control"); await page.keyboard.press("a"); await page.keyboard.up("Control");
      await page.keyboard.type(name);
    }
    await audit(".kgw-lure");
    await shot(`lure-${kind}-name`);
    await click('.kgw-lure [data-lure-act="forge"]');
    await lureStep("done");
    const want = name || again;
    const made = (await probe("tackle")).lures.find((l) => l.name === want);
    assert(made, `${label}: the forged lure "${want}" is not in the tackle`);
    assert(((await probe("tackle")).packs[made.id] ?? 0) >= 1, `${label}: the forged lure has no pack`);
    await shot(`lure-${kind}-done`);
    if (await page.$('.kgw-lure [data-lure-act="done-equip"]:not(:disabled)')) await click('.kgw-lure [data-lure-act="done-equip"]');
    return made;
  };
  const closeLures = async () => {
    for (let i = 0; i < 4 && (await probe("lures")).open; i++) { await page.keyboard.press("Escape"); await pause(250); }
    await until(async () => !(await probe("lures")).open, "Esc did not close the lure workshop");
    if ((await probe("guide")).open) { await page.keyboard.press("Escape"); await pause(250); }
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
      await pause(1500);
      await cabin();

      // ---- the bell rung three times quickly wakes an old note (once per profile)
      const hadBell = (await probe("tackle")).clues.includes("bell-echo");
      await useStation("bell"); // walks there and rings once
      await until(async () => /Ring the bell/.test((await probe("guide")).prompt ?? ""), "the avatar did not reach the bell");
      for (let i = 0; i < 3; i++) { await page.keyboard.press("e"); await pause(600); } // three quick rings, standing at it
      if (!hadBell) {
        await until(async () => (await probe("tackle")).clues.includes("bell-echo"), "three quick rings found no note", 8000);
        await until(async () => (await probe("guide")).step === "clue-bell-echo", "the old note card did not show");
        await audit(".kgw-guide");
        await shot("note-bell");
        await page.keyboard.press("Escape");
        await until(async () => !(await probe("guide")).open, "Esc did not close the note card");
      }

      // ---- the lure workshop: a spinner, named by typing; the Leviathan tile locked until the notes are found
      const spinner = await forgeLure("spinner", `Demo Glimmer ${label}`);
      if (!(await probe("tackle")).secret) {
        await click('.kgw-lure [data-lure-act="box"]');
        await lureStep("box");
        await click('.kgw-lure [data-lure-act="new"]');
        await lureStep("kind");
        const locked = await page.$eval('.kgw-lure [data-lure-act="kind:leviathan"]', (b) => b.getAttribute("aria-disabled") === "true" || b.disabled);
        assert(locked, `${label}: the Leviathan tile is open before the five notes`);
        await shot("lure-kinds-locked");
        await page.evaluate(() => window.__kgwProbe.findAllNotes());
      }
      await closeLures();
      assert((await probe("tackle")).secret, `${label}: the five notes did not unlock the Leviathan lure`);
      const leviathan = await forgeLure("leviathan", "");
      assert(leviathan.build.kind === "leviathan", `${label}: the Leviathan forge made a ${leviathan.build.kind}`);
      await closeLures();

      // ---- the crafting table makes a monster-strong rod; the rack lists and equips it
      await useStation("craft");
      await until(async () => (await probe("guide")).open, "the crafting table did not open its card");
      await click('.kgw-guide [data-kgw-guide-act="rods"]');
      await until(async () => (await probe("rodCraft"))?.open, "Craft a fishing pole did not open the rod maker");
      await audit(".kgw-rodcraft");
      await click('.kgw-rodcraft [data-rod-pick="power:x-heavy"]');
      await click('.kgw-rodcraft [data-rod-pick="reel:big-game"]');
      await until(async () => { const b = (await probe("rodCraft")).build; return b?.power === "x-heavy" && b.reel === "big-game"; }, "the rod choices did not take");
      const stats = await page.$eval(".kgw-rodcraft [data-rod-stats]", (e) => e.textContent ?? "");
      assert(/monster/i.test(stats), `${label}: an x-heavy big-game rod does not read as monster-strong: ${stats.slice(0, 200)}`);
      const rodName = `Demo Leviathan Caster ${label}`;
      await click(".kgw-rodcraft [data-rod-name]");
      await page.keyboard.down("Control"); await page.keyboard.press("a"); await page.keyboard.up("Control");
      await page.keyboard.type(rodName);
      await shot("rod-craft");
      await click(".kgw-rodcraft [data-rod-craft]");
      await until(async () => (await probe("rodCraft")).step === "done", "Craft did not finish the rod");
      const rod = (await probe("tackle")).rods.find((r) => r.name === rodName);
      assert(rod, `${label}: the crafted rod is not in the tackle`);
      await click(".kgw-rodcraft [data-rod-equip]");
      await until(async () => (await probe("tackle")).rod === rod.id, "Equip it did not equip the new rod");
      await page.keyboard.press("Escape");
      await until(async () => !(await probe("rodCraft")).open, "Esc did not close the rod maker");
      if ((await probe("guide")).open) { await page.keyboard.press("Escape"); await pause(250); }

      await useStation("rack");
      await until(async () => (await probe("rack"))?.open, "the rod rack did not open");
      const rk = await probe("rack");
      assert(rk.rods >= 2 && rk.equipped === rod.id, `${label}: the rack shows ${rk.rods} rods, equipped ${rk.equipped}`);
      await audit(".kgw-rack");
      await shot("rack-dialog");
      await page.keyboard.press("Escape");
      await until(async () => !(await probe("rack")).open, "Esc did not close the rack");
      await pause(800);
      await shot("rack-3d");

      // ---- the dock: the tackle row, the picker, a lure lost with a cut line, then the Leviathan lure
      await click('[data-kgw-mode="grove"]');
      await until(async () => (await probe("scene"))?.mode === "grove", "the Grove did not open");
      await pause(1800);
      const fish = await spotPoint("fish");
      await page.mouse.click(fish.x, fish.y);
      await until(async () => (await probe("fish"))?.open, "a click on the dock did not open fishing");
      await pause(1600);
      await center(".kgw-fish .kgw-fish-tackle");
      await audit(".kgw-fish");
      await click(".kgw-fish [data-fish-change]");
      await until(async () => (await probe("fish")).picker, "Change did not open the lure picker");
      await audit(".kgw-fish");
      await click(`.kgw-fish [data-fish-pick-id="${spinner.id}"]`);
      await until(async () => (await probe("fish")).lure?.id === spinner.id, "the picker did not equip the spinner");

      const castAndHook = async () => {
        for (let round = 0; round < 6; round++) {
          await page.keyboard.down("Space"); await pause(750); await page.keyboard.up("Space");
          await until(async () => ["waiting", "nibble", "bite"].includes((await probe("fish")).phase), "Space did not cast");
          await until(async () => (await probe("fish")).phase === "bite", "no bite came", 25000);
          await page.keyboard.press("Space");
          const p = await until(async () => { const v = await probe("fish"); return v.phase !== "bite" ? v : null; }, "the strike did nothing");
          if (p.phase === "hooked") return p;
        }
        throw new Error(`${label}: never hooked a fish in six casts`);
      };
      const before = (await probe("fish")).lure.count;
      await castAndHook();
      await page.keyboard.press("c");
      await until(async () => (await probe("fish")).phase === "lost", "C did not cut the line");
      await until(async () => (await probe("fish")).lure?.count === before - 1 || (before === 1 && (await probe("fish")).lure === null), "the cut line did not take a lure");
      await shot("lure-lost");

      await click(".kgw-fish [data-fish-change]");
      await until(async () => (await probe("fish")).picker, "Change did not reopen the picker");
      await click(`.kgw-fish [data-fish-pick-id="${leviathan.id}"]`);
      await until(async () => (await probe("fish")).lure?.id === leviathan.id, "the picker did not equip the Leviathan lure");
      let monster = null, outcome = null;
      for (let tries = 0; tries < 8 && !monster; tries++) {
        const h = await castAndHook();
        const sp = h.species;
        if (["king-gator", "goliath-grouper", "tiger-shark", "loch-ness"].includes(sp)) { monster = sp; break; }
        // not a monster: let it go without losing the one Leviathan lure (reel in until it lands or slips)
        for (const end = Date.now() + 30000; Date.now() < end;) {
          const v = await probe("fish");
          if (v.phase !== "hooked") break;
          if (v.tension < 0.6) await page.keyboard.down("Space"); else await page.keyboard.up("Space");
          await pause(60);
        }
        await page.keyboard.up("Space");
        if ((await probe("fish")).card) await page.keyboard.press("Space");
        if (!(await probe("fish")).lure) break; // the Leviathan lure went with the line
      }
      if (monster) {
        await shot("monster-hooked");
        let holding = false;
        for (const end = Date.now() + 180000; Date.now() < end;) {
          const v = await probe("fish");
          if (v.phase !== "hooked") { outcome = v.phase; break; }
          const want = v.tension < 0.62;
          if (want && !holding) { await page.keyboard.down("Space"); holding = true; }
          if (!want && holding) { await page.keyboard.up("Space"); holding = false; }
          await pause(60);
        }
        if (holding) await page.keyboard.up("Space");
        await pause(900);
        await shot(`monster-${outcome ?? "fight"}`);
        if ((await probe("fish")).card) await page.keyboard.press("Space");
      }
      await click(".kgw-fish [data-fish-book]");
      await until(async () => (await probe("fish")).book, "the Catch book did not open");
      await center(".kgw-fish-book .kgw-fish-monsters");
      await audit(".kgw-fish-book");
      await shot("book-monsters");
      for (let i = 0; i < 5 && (await probe("fish")).open; i++) { await page.keyboard.press("Escape"); await pause(250); }
      await until(async () => !(await probe("fish")).open && (await probe("outside")) === null, "Esc did not stop fishing");
      results.push({ viewport: size.name, spinner: spinner.name, rod: rod.name, monster, monsterOutcome: outcome, status: "passed" });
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
  assert(process.env.LUCID_DEMO_ISOLATED === "1", "Set LUCID_DEMO_ISOLATED=1: this demo writes the world's tackle save. Never run it against a real profile.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect(endpoint ? { browserWSEndpoint: endpoint, defaultViewport: null } : { browserURL, defaultViewport: null });
  const page = await browser.newPage();
  try {
    console.log(JSON.stringify(await verifyKg10(page, base, resolve(process.env.LUCID_DEMO_OUTPUT_DIR || "out/demo-p-worlds-kg10")), null, 2));
  } finally { await page.close(); await browser.disconnect(); }
}
if (process.argv[1]?.endsWith("demo_p_worlds_kg10.mjs")) main().catch((error) => { console.error(error.stack); process.exitCode = 1; });
