// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// desktop/scripts/demo_p_worlds_kg7.mjs - P-WORLDS.KG7 (ADR-0713): the fire pit, music and fishing in the Knowledge
// World, driven like a user in the real UI.
//
// Attach only to an isolated QA engine started WITHOUT cloud voice keys (Compose must refuse, nothing is billed) and a
// browser with a disposable profile.
//   Engine:  env -u ELEVENLABS_API_KEY -u OPENAI_API_KEY bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7881
//   Browser: chrome --remote-debugging-port=9381 --user-data-dir=<temp dir> --autoplay-policy=no-user-gesture-required
//   Run:     LUCID_DEMO_ISOLATED=1 LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9381 LUCID_DEMO_URL=http://127.0.0.1:7881/
//            [LUCID_DEMO_OUTPUT_DIR=out/demo-p-worlds-kg7] node desktop/scripts/demo_p_worlds_kg7.mjs
//
// Proves on the sample grove (?kgwDemo=1), wide and narrow: a click on the fire pit seats the avatar by it and shows the
// Fire pit card (hit-testable, auditBoxes clean); Light the fire lights it (the crackle runs); Music opens the music
// dialog; Compose without a key refuses with a one-line note (no cloud call); a synthetic WAV added through the real file
// chooser plays; Esc closes the dialog (the music keeps playing), the card, then stands the avatar up. A click on the dock
// opens fishing: Space casts, a bite is struck, the fish is reeled by watching the line meter (cutting the line if a
// predator comes), and the round ends landed or cut; the catch book opens. No page error, no shader error.

import { mkdir, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const SIZES = [{ name: "wide", width: 1600, height: 1000 }, { name: "narrow", width: 1100, height: 800 }];
const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], .toast .h button[aria-label^=dismiss i]";
const MARKERS = ["kgw-fish", "data-music-compose", "kgw-firepit", "Fire pit", "Cut the line"];
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (ok, message) => { if (!ok) throw new Error(message); };

/** A synthetic tune (no recording): three seconds of a soft A major arpeggio as 16-bit mono WAV. */
function synthWav() {
  const rate = 22050, n = rate * 3, data = Buffer.alloc(n * 2);
  const notes = [440, 554.37, 659.25, 880];
  for (let i = 0; i < n; i++) {
    const t = i / rate, f = notes[Math.floor(t * 4) % notes.length], env = Math.exp(-((t * 4) % 1) * 3);
    data.writeInt16LE(Math.round(Math.sin(2 * Math.PI * f * t) * env * 9000), i * 2);
  }
  const h = Buffer.alloc(44);
  h.write("RIFF", 0); h.writeUInt32LE(36 + data.length, 4); h.write("WAVE", 8); h.write("fmt ", 12); h.writeUInt32LE(16, 16);
  h.writeUInt16LE(1, 20); h.writeUInt16LE(1, 22); h.writeUInt32LE(rate, 24); h.writeUInt32LE(rate * 2, 28); h.writeUInt16LE(2, 32);
  h.writeUInt16LE(16, 34); h.write("data", 36); h.writeUInt32LE(data.length, 40);
  return Buffer.concat([h, data]);
}

export async function verifyKg7(page, base, outputDir) {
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
  const canvasAt = (x, y) => page.evaluate((px, py) => document.elementFromPoint(px, py)?.classList.contains("kgw-canvas") ?? false, x, y);
  const spotPoint = async (which) => until(async () => {
    const a = (await probe("scene")).spots[which];
    if (!a.on) return null;
    await pause(150);
    const b = (await probe("scene")).spots[which];
    return b.on && Math.hypot(a.x - b.x, a.y - b.y) < 1 && await canvasAt(b.x, b.y) ? b : null;
  }, `the ${which} spot is not on screen`);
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
    const wav = join(outputDir, "synthetic-tune.wav");
    await writeFile(wav, synthWav());

    for (const size of SIZES) {
      label = size.name;
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 1, mobile: false });
      await pause(400);
      if (!await page.$("#knowledge:not([hidden])")) await click("[data-rail=knowledge]");
      await click("#kgWorld");
      await page.waitForSelector("#kgwView.open", { visible: true, timeout: 10000 });
      await until(async () => (await probe("scene"))?.frames > 10, "the world never drew 10 frames");
      await pause(1500);

      // ---- the fire pit
      const fire = await spotPoint("fire");
      await page.mouse.move(fire.x, fire.y); await pause(120);
      await page.mouse.click(fire.x, fire.y);
      await until(async () => (await probe("outside")) === "fire" && (await probe("scene")).outdoor?.act === "meditate", "the avatar did not sit by the fire");
      await pause(1600); // the camera flies to the seat
      const lit0 = (await probe("scene")).fire.lit;
      await center(`.kgw-guide [data-kgw-guide-act=${lit0 ? "out" : "light"}]`);
      await audit(".kgw-guide");
      if (!lit0) await click(".kgw-guide [data-kgw-guide-act=light]");
      await until(async () => { const f = (await probe("scene")).fire; return f.lit && f.crackle; }, "Light the fire did not light it (or no crackle)");
      await pause(1200);
      await page.screenshot({ path: join(outputDir, `${label}-fire.png`) });

      // ---- music: Compose refuses without a key (no cloud call), a synthetic file plays
      await click(".kgw-guide [data-kgw-guide-act=music]");
      await until(async () => (await probe("music"))?.open, "Music did not open the music dialog");
      await center(".kgw-music [data-music-close]");
      await click('.kgw-music [data-music-tab="compose"]');
      await click(".kgw-music [data-music-prompt]");
      await page.keyboard.type("campfire guitar under the stars");
      await click(".kgw-music [data-music-compose]");
      const refusal = await until(async () => (await probe("music"))?.error, "Compose without a key showed no refusal", 15000);
      assert(/Settings/.test(refusal), `${label}: Compose refusal does not point to Settings: ${JSON.stringify(refusal)}`);
      await audit(".kgw-music");
      await click('.kgw-music [data-music-tab="playlist"]');
      const [chooser] = await Promise.all([page.waitForFileChooser({ timeout: 10000 }), click(".kgw-music [data-music-files]")]);
      await chooser.accept([wav]);
      // the store keeps one copy of the same bytes, so in the second window the tune is already on the playlist
      const m = await until(async () => { const v = await probe("music"); return v?.queue >= 1 && !v.busy ? v : null; }, "the synthetic tune did not join the playlist", 20000);
      if (!m.playing) await click(".kgw-music [data-music-pp]");
      await until(async () => (await probe("music"))?.track, "the player names no track");
      await until(async () => (await probe("music"))?.playing, "the tune did not play");
      await audit(".kgw-music");
      await page.screenshot({ path: join(outputDir, `${label}-music.png`) });
      await page.keyboard.press("Escape");
      await until(async () => !(await probe("music")).open, "Esc did not close the music dialog");
      assert((await probe("music")).playing, `${label}: the music stopped when its dialog closed`);
      await page.keyboard.press("Escape"); // the Fire pit card
      await until(async () => !(await probe("guide")).open, "Esc did not close the Fire pit card");
      await page.keyboard.press("Escape"); // stand up
      await until(async () => (await probe("outside")) === null && (await probe("scene")).outdoor === null, "Esc did not stand the avatar up");
      assert(await page.$("#kgwView.open"), `${label}: standing up closed the world`);
      await pause(1800); // the camera flies home

      // ---- fishing off the dock
      const fish = await spotPoint("fish");
      await page.mouse.click(fish.x, fish.y);
      await until(async () => (await probe("fish"))?.open, "a click on the dock did not open fishing");
      await pause(1600);
      await center(".kgw-fish [data-fish-cast]");
      await audit(".kgw-fish");
      let outcome = null, hooked = false, cut = false;
      for (let round = 0; round < 4 && !outcome; round++) {
        await page.keyboard.down("Space"); await pause(750); await page.keyboard.up("Space"); // cast
        await until(async () => ["waiting", "nibble", "bite"].includes((await probe("fish")).phase), "Space did not cast");
        await until(async () => (await probe("fish")).phase === "bite", "no bite came", 20000);
        await page.keyboard.press("Space"); // strike
        const p = await until(async () => { const v = await probe("fish"); return v.phase !== "bite" ? v : null; }, "the strike did nothing");
        if (p.phase !== "hooked") continue; // struck too late: cast again
        hooked = true;
        if (round === 0) await page.screenshot({ path: join(outputDir, `${label}-hooked.png`) });
        // reel by watching the line: hold while there is slack, let go when it runs hot; cut if a predator comes
        let holding = false;
        for (const end = Date.now() + 45000; Date.now() < end;) {
          const v = await probe("fish");
          if (v.phase !== "hooked") { outcome = v.phase; break; }
          if (v.predator && (v.predator.phase === "near" || v.predator.phase === "warn")) {
            if (holding) { await page.keyboard.up("Space"); holding = false; }
            await page.screenshot({ path: join(outputDir, `${label}-predator.png`) });
            await page.keyboard.press("c"); cut = true;
            continue;
          }
          const want = v.tension < 0.62;
          if (want && !holding) { await page.keyboard.down("Space"); holding = true; }
          if (!want && holding) { await page.keyboard.up("Space"); holding = false; }
          await pause(60);
        }
        if (holding) await page.keyboard.up("Space");
        if (outcome === "lost" && !cut) { outcome = null; continue; } // it got away: try again
      }
      assert(hooked, `${label}: never hooked a fish in four casts`);
      assert(outcome === "landed" || cut, `${label}: the fight ended ${JSON.stringify(outcome)} without a landing or a cut line`);
      if (outcome === "landed") {
        await until(async () => (await probe("fish")).card, "no catch card after landing");
        await page.screenshot({ path: join(outputDir, `${label}-catch.png`) });
        await page.keyboard.press("Space"); // keep fishing
      }
      await click(".kgw-fish [data-fish-book]");
      await until(async () => (await probe("fish")).book, "the Catch book did not open");
      await audit(".kgw-fish-book");
      await page.screenshot({ path: join(outputDir, `${label}-book.png`) });
      await page.keyboard.press("Escape"); // the book
      await until(async () => !(await probe("fish")).book, "Esc did not close the catch book");
      for (let i = 0; i < 3 && (await probe("fish")).open; i++) { await page.keyboard.press("Escape"); await pause(250); }
      await until(async () => !(await probe("fish")).open && (await probe("outside")) === null, "Esc did not stop fishing and bring the avatar home");
      results.push({ viewport: size.name, music: (await probe("music")).track, fishing: outcome ?? "cut", predatorCut: cut, status: "passed" });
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
  assert(process.env.LUCID_DEMO_ISOLATED === "1", "Set LUCID_DEMO_ISOLATED=1: this demo uploads a tune to the engine's asset store. Never run it against a real profile.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect(endpoint ? { browserWSEndpoint: endpoint, defaultViewport: null } : { browserURL, defaultViewport: null });
  const page = await browser.newPage();
  try {
    console.log(JSON.stringify(await verifyKg7(page, base, resolve(process.env.LUCID_DEMO_OUTPUT_DIR || "out/demo-p-worlds-kg7")), null, 2));
  } finally { await page.close(); await browser.disconnect(); }
}
if (process.argv[1]?.endsWith("demo_p_worlds_kg7.mjs")) main().catch((error) => { console.error(error.stack); process.exitCode = 1; });
