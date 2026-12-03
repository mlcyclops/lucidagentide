// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// desktop/scripts/demo_p_worlds_kg1.mjs - P-WORLDS.KG1 (ADR-0705): the Knowledge World, driven like a user in the real UI.
//
// Attach only to an isolated QA engine and a browser with a disposable profile.
//   Engine:  bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7871
//   Browser: chrome --remote-debugging-port=9371 --user-data-dir=<temp dir>
//   Run:     LUCID_DEMO_ISOLATED=1 LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9371 LUCID_DEMO_URL=http://127.0.0.1:7871/
//            [LUCID_DEMO_WORLDS=<world zip>;<world zip>] [LUCID_DEMO_OUTPUT_DIR=out/demo-p-worlds-kg1]
//            node desktop/scripts/demo_p_worlds_kg1.mjs
//
// Proves, in a wide and a narrow window: the served bundle carries the Knowledge World; the KG header's World button is
// hit at its center and opens the overlay on the sample grove (?kgwDemo=1, the URL-only demo feed); the grove draws
// (frames, leaves on screen, trees and treasures in the census); a click on a treasure leaf opens its card and reveals
// the treasure, a click on the treasure in 3D collects it (the find card with a drawn thumbnail); "Set it in the
// cabin" switches to the Cabin and a click on the floor places it (saved, drawn); the avatar walks on W; the Chest of
// Wonders lists the find with hit-testable buttons; the avatar menu lists every installed world's figures and a pick
// sticks; View switches the cabin style and the leaf color; Esc unwinds. auditBoxes (ADR-0633) passes on the header,
// the leaf card, the find card, the chest and both menus. No page error.

import { mkdir, writeFile } from "node:fs/promises";
import { readFileSync } from "node:fs";
import { basename, join, resolve } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const SIZES = [{ name: "wide", width: 1600, height: 1000 }, { name: "narrow", width: 1100, height: 800 }];
const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip]";
// P-WORLDS.KG1 markers, then P-WORLDS.KG2's (the noise library, the grade pass, the lake, the bark and the cabin kinds)
const MARKERS = ["kgwView", "lucid.kgw.v1", "Chest of Wonders", "kgw-canvas", "kgwSrd", "KgwGrade", "kgw-lake-water", "kgw-bark-", "kgwKindRM"];
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (ok, message) => { if (!ok) throw new Error(message); };

/** Import the given world packages, then answer every world installed on the engine (the avatar menu lists them). */
async function importWorlds(base, files) {
  // The world packages are uploaded only to a QA engine on this machine, never to a remote host.
  assert(["127.0.0.1", "localhost", "[::1]"].includes(new URL(base).hostname), `${base} is not a loopback QA engine; refusing to upload world packages`);
  const html = await (await fetch(base)).text();
  const token = /<meta name="lucid-token" content="([^"]+)"/.exec(html)?.[1];
  assert(token, "no lucid-token meta on the engine page");
  for (const file of files) {
    const r = await fetch(new URL("/api/worlds/import", base), {
      // the engine's POST guard wants the JSON content type on every API call, the package bytes included
      method: "POST", headers: { "x-lucid-token": token, "content-type": "application/json", "x-lucid-filename": encodeURIComponent(basename(file)) }, body: readFileSync(file),
    });
    const j = await r.json().catch(() => null);
    assert(j?.ok && j.data?.world, `importing ${basename(file)} failed: HTTP ${r.status} ${JSON.stringify(j).slice(0, 300)}`);
  }
  const list = await (await fetch(new URL("/api/worlds", base), { headers: { "x-lucid-token": token } })).json();
  return (list?.data?.worlds ?? []).map((w) => w.id);
}

export async function verifyKnowledgeWorld(page, base, outputDir, worldIds) {
  await mkdir(outputDir, { recursive: true });
  const errors = [];
  const onError = (e) => errors.push(e.message);
  page.on("pageerror", onError);
  // a procedural material that fails to compile only logs (three draws nothing for it): that is a failure too
  const onConsole = (m) => { if (m.type() === "error" && /WebGLProgram|Shader Error|THREE\./.test(m.text())) errors.push(m.text().slice(0, 600)); };
  page.on("console", onConsole);
  const cdp = await page.target().createCDPSession();
  const results = [];
  let label = "startup";
  const until = async (read, message, ms = 20000) => {
    for (const deadline = Date.now() + ms; ; await pause(150)) {
      const v = await read();
      if (v) return v;
      assert(Date.now() < deadline, `${label}: ${message}`);
    }
  };
  const probe = (key) => page.evaluate((k) => { const p = window.__kgwProbe; return p ? p[k]() : null; }, key);
  // A control's center must reach the control. A control in a scrolling list is first scrolled to, as a user would
  // (the avatar menu lists four rows per installed world, so with many worlds its last rows start below the fold).
  // An app notification (a toast) over it is dismissed the way a user would, through its own close button, which
  // must itself be reachable; anything else covering it fails.
  const center = async (selector) => {
    await page.waitForSelector(selector, { visible: true, timeout: 10000 });
    for (let attempt = 0; ; attempt++) {
      const hit = await page.$eval(selector, (e) => {
        e.scrollIntoView({ block: "nearest", inline: "nearest" });
        const r = e.getBoundingClientRect(), x = r.left + r.width / 2, y = r.top + r.height / 2;
        const top = document.elementFromPoint(x, y);
        const close = top?.closest("#toasts .toast")?.querySelector('.h button[aria-label^=dismiss i]');
        let dismiss = null;
        if (close) {
          const b = close.getBoundingClientRect(), dx = b.left + b.width / 2, dy = b.top + b.height / 2;
          dismiss = { x: dx, y: dy, ok: close.contains(document.elementFromPoint(dx, dy)) };
        }
        return { x, y, ok: r.width > 0 && r.height > 0 && !!top && e.contains(top), top: top?.outerHTML.slice(0, 200), dismiss };
      });
      if (hit.ok) return hit;
      assert(hit.dismiss?.ok && attempt < 3, `${label}: ${selector} center is covered by ${hit.top}`);
      await page.mouse.click(hit.dismiss.x, hit.dismiss.y);
      await pause(400);
    }
  };
  const click = async (selector) => { const p = await center(selector); await page.mouse.click(p.x, p.y); };
  const audit = async (selector) => {
    const issues = await page.evaluate(auditBoxes, selector, MIN_GAP);
    assert(!issues.length, `${label}: auditBoxes(${selector}): ${issues.join(" | ")}`);
  };
  /** A point on the 3D canvas must reach the canvas itself, not a card over it. */
  const canvasAt = async (x, y) => page.evaluate((px, py) => document.elementFromPoint(px, py)?.classList.contains("kgw-canvas") ?? false, x, y);
  try {
    const url = new URL(base);
    url.searchParams.set("kgwDemo", "1");
    await page.goto(url.href, { waitUntil: "domcontentloaded" });
    await page.waitForSelector("[data-rail=knowledge]", { timeout: 60000 });
    for (let n = 0, idle = 0; n < 50 && idle < 6; n++) {
      const target = await page.evaluate((selectors) => {
        for (const gate of document.querySelectorAll(selectors)) {
          const r = gate.getBoundingClientRect();
          if (!r.width || !r.height || gate.disabled) continue;
          const x = r.left + r.width / 2, y = r.top + r.height / 2;
          if (gate.contains(document.elementFromPoint(x, y))) return { x, y };
        }
        return null;
      }, GATES);
      if (!target) { idle++; await pause(350); continue; }
      idle = 0; await page.mouse.click(target.x, target.y); await pause(350);
    }
    // The served renderer, not the source: a stale app.bundle.js fails here.
    const bundle = await page.evaluate(async () => {
      const src = [...document.scripts].map((s) => s.src).find((s) => /\/app\.js(?:[?#]|$)/.test(s));
      if (!src) throw new Error("no served app.js");
      return { url: src, text: await (await fetch(src, { cache: "no-store" })).text() };
    });
    for (const m of MARKERS) assert(bundle.text.includes(m), `stale served bundle ${bundle.url}: missing ${m}. Rebuild the renderer (cd desktop && bun run build-renderer).`);

    for (const size of SIZES) {
      label = size.name;
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 1, mobile: false });
      await pause(400);
      if (!await page.$("#knowledge:not([hidden])")) await click("[data-rail=knowledge]");
      await click("#kgWorld");
      await page.waitForSelector("#kgwView.open", { visible: true, timeout: 10000 });
      await until(async () => (await probe("scene"))?.frames > 10, "the grove never drew 10 frames");
      await until(async () => (await probe("avatars"))?.length === 1 + 4 * worldIds.length, `expected ${1 + 4 * worldIds.length} avatars (mini Lucid + 4 per world)`);
      const census = await page.$eval("[data-kgw-census]", (e) => e.textContent);
      assert(/140 leaves/.test(census) && /\d+ trees/.test(census) && /\d+ of \d+ treasures/.test(census), `${label}: census ${census}`);
      await audit(".kgw-head");
      await page.screenshot({ path: join(outputDir, `${label}-grove.png`) });

      // Review a treasure leaf: pick one whose leaf is on screen and reachable on the canvas.
      const owned = (await probe("save")).owned;
      const all = await probe("eggs");
      assert(all.length > 10, `${label}: only ${all.length} treasures in the sample grove`);
      const eggs = all.filter((e) => !Object.prototype.hasOwnProperty.call(owned, e.id));
      const sc = await probe("scene");
      const onScreen = new Map(sc.leaves.filter((l) => l.on).map((l) => [l.id, l]));
      assert(onScreen.size > 30, `${label}: only ${onScreen.size} leaves on screen`);
      // A leaf in front of another takes the click, so take a treasure leaf the cursor really lands on.
      let picked = null;
      for (const e of eggs) {
        const l = onScreen.get(e.leaf);
        if (!l || !await canvasAt(l.x, l.y)) continue;
        await page.mouse.move(l.x, l.y);
        await pause(120);
        if ((await probe("scene")).hovered === e.leaf) { picked = { egg: e, leaf: l }; break; }
      }
      assert(picked, `${label}: no treasure leaf is clickable on screen`);
      await page.mouse.click(picked.leaf.x, picked.leaf.y);
      await page.waitForSelector("[data-kgw-leaf]:not([hidden]) [data-kgw-collect]", { visible: true, timeout: 5000 });
      assert((await probe("scene")).selected === picked.egg.leaf, `${label}: the click reviewed another leaf`);
      await audit(".kgw-leaf");
      await until(async () => {
        const s = await probe("scene");
        const e = s.eggs.find((x) => x.id === picked.egg.id);
        return e?.revealed && e.on ? e : null;
      }, "the treasure did not appear between the limbs");
      await pause(1600); // the camera flight settles
      const egg = (await probe("scene")).eggs.find((x) => x.id === picked.egg.id);
      await page.screenshot({ path: join(outputDir, `${label}-leaf.png`) });
      if (await canvasAt(egg.x, egg.y)) await page.mouse.click(egg.x, egg.y); // the treasure itself, in 3D
      else await click("[data-kgw-collect]");
      await page.waitForSelector("[data-kgw-found]:not([hidden])", { visible: true, timeout: 8000 });
      const found = await page.$eval("[data-kgw-found]", (e) => ({ text: e.textContent, img: e.querySelector("img")?.src ?? "" }));
      assert(/You found/.test(found.text) && found.img.startsWith("data:image/png"), `${label}: find card ${JSON.stringify(found).slice(0, 200)}`);
      assert(Object.prototype.hasOwnProperty.call((await probe("save")).owned, picked.egg.id), `${label}: the find was not saved`);
      await audit(".kgw-found");
      await page.screenshot({ path: join(outputDir, `${label}-found.png`) });

      // Set it in the cabin: the Cabin mode, then a click on a clear floor spot.
      await click("[data-kgw-place]");
      await until(async () => (await probe("scene"))?.mode === "cabin", "Set it in the cabin did not enter the cabin");
      await pause(1700);
      const spot = await until(async () => { const s = await probe("scene"); return s.floorSpot?.on ? s.floorSpot : null; }, "no clear floor spot on screen");
      assert(await canvasAt(spot.x, spot.y), `${label}: the floor spot is covered`);
      await page.mouse.move(spot.x, spot.y);
      await pause(200);
      await page.mouse.click(spot.x, spot.y);
      await until(async () => (await probe("save")).owned[picked.egg.id]?.place, "the click on the floor did not place the find");
      await until(async () => (await probe("scene")).placed.some((p) => p.uid === picked.egg.id), "the placed find is not drawn");

      // Walk: hold W.
      const before = (await probe("scene")).avatar;
      assert(before, `${label}: no avatar in the cabin`);
      await page.keyboard.down("w"); await pause(700); await page.keyboard.up("w");
      const after = (await probe("scene")).avatar;
      assert(Math.hypot(after.x - before.x, after.z - before.z) > 0.2, `${label}: W did not walk the avatar (${JSON.stringify(before)} -> ${JSON.stringify(after)})`);
      await page.screenshot({ path: join(outputDir, `${label}-cabin.png`) });

      // The Chest of Wonders.
      await click("[data-kgw-chest]");
      await page.waitForSelector("[data-kgw-chestpanel]:not([hidden]) .kgw-card", { visible: true, timeout: 5000 });
      await center(".kgw-card [data-kgw-place]");
      await until(() => page.$eval(".kgw-card .kgw-thumb", (e) => !!e.querySelector("img")), "the chest card thumbnail did not draw");
      await audit(".kgw-chest");
      await page.screenshot({ path: join(outputDir, `${label}-chest.png`) });
      await page.keyboard.press("Escape");
      await until(() => page.$eval("[data-kgw-chestpanel]", (e) => e.hidden), "Esc did not close the chest");

      // The avatar menu: every world's lead, crew, sidekick and helper; a pick sticks.
      await click("[data-kgw-avatar]");
      await page.waitForSelector(".kgw-avmenu", { visible: true });
      const rows = await page.$$eval(".kgw-av-row", (r) => r.map((b) => b.dataset.kgwAv));
      assert(rows.length === 1 + 4 * worldIds.length, `${label}: avatar menu lists ${rows.length}`);
      await audit(".kgw-avmenu");
      const want = rows[rows.length - 1];
      await click(`.kgw-av-row[data-kgw-av="${want}"]`);
      await until(async () => (await probe("save")).avatar === want, "the avatar pick did not stick");
      await page.keyboard.press("Escape");
      await pause(300);

      // View: the Ozarks cabin and a violet glow.
      await click("[data-kgw-viewmenu]");
      await page.waitForSelector(".kgw-vmenu", { visible: true });
      await audit(".kgw-vmenu");
      await click('.kgw-vmenu [data-kgw-opt="style"][data-value="ozarks"]');
      await click('.kgw-vmenu [data-kgw-opt="hue"][data-value="#b27bff"]');
      await until(async () => { const s = await probe("save"); return s.style === "ozarks" && s.hue === "#b27bff"; }, "View options did not apply");
      await page.keyboard.press("Escape");
      await pause(800);
      await page.screenshot({ path: join(outputDir, `${label}-ozarks.png`) });
      // reset for the next layout: back to Florida and the neon blue, the find back into the chest
      await click("[data-kgw-viewmenu]");
      await click('.kgw-vmenu [data-kgw-opt="style"][data-value="florida"]');
      await click('.kgw-vmenu [data-kgw-opt="hue"][data-value="#29d8ff"]');
      await page.keyboard.press("Escape");
      await pause(300);

      // Esc unwinds to the Knowledge graph.
      await page.keyboard.press("Escape");
      await until(() => page.$eval("#kgwView", (e) => e.hidden), "Esc did not close the Knowledge World", 5000);
      results.push({ viewport: size, egg: picked.egg.item, avatar: want, status: "passed" });
    }
    assert(!errors.length, `page errors: ${errors.join(" | ")}`);
    await writeFile(join(outputDir, "results.json"), JSON.stringify({ bundle: bundle.url, worlds: worldIds, results }, null, 2));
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
  const files = (process.env.LUCID_DEMO_WORLDS ?? "").split(";").map((s) => s.trim()).filter(Boolean);
  const worldIds = await importWorlds(base, files);
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ ...(endpoint ? { browserWSEndpoint: endpoint } : { browserURL }), defaultViewport: null, protocolTimeout: 120000 });
  const page = await browser.newPage();
  try {
    console.log(JSON.stringify(await verifyKnowledgeWorld(page, base, resolve(process.env.LUCID_DEMO_OUTPUT_DIR || "out/demo-p-worlds-kg1"), worldIds), null, 2));
  } finally { await page.close(); await browser.disconnect(); }
}
if (process.argv[1]?.endsWith("demo_p_worlds_kg1.mjs")) main().catch((error) => { console.error(error.stack); process.exitCode = 1; });
