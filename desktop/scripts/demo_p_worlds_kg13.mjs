// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// desktop/scripts/demo_p_worlds_kg13.mjs - P-WORLDS.KG13 (ADR-0718): every avatar's hands hold the harmonica, driven
// like a user in the real UI.
//
// Attach only to an isolated QA engine and a disposable browser.
//   Engine:  bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7881
//   Browser: chrome --remote-debugging-port=9381 --user-data-dir=<temp dir> --autoplay-policy=no-user-gesture-required
//   Run:     LUCID_DEMO_ISOLATED=1 LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9381 LUCID_DEMO_URL=http://127.0.0.1:7881/
//            [LUCID_DEMO_WORLDS=<dir with world-*.lplugin.zip>] [LUCID_DEMO_WORLD_KEYS=<key,key>]
//            [LUCID_DEMO_OUTPUT_DIR=out/demo-p-worlds-kg13] node desktop/scripts/demo_p_worlds_kg13.mjs
//
// Imports every signed Agent World package in the folder (the newest version of each key; LUCID_DEMO_WORLD_KEYS
// narrows it), then on the sample grove (?kgwDemo=1) walks as every avatar in the menu: sits it by the fire, takes
// the harmonica out and stills the face close-up. A figure with arms holds it with both hands (probe hands "held",
// each hand within 12 cm of its grip; a short-armed figure stretches to 98% of its reach); a creature whose limbs
// cannot reach plays hands-free. Every figure is judged at the end, so one run reports them all. Wide runs every
// avatar; narrow runs the mini Lucid and one world figure with the look changed. The panel stays auditBoxes clean.
// No page error.

import { mkdir, writeFile } from "node:fs/promises";
import { readdirSync, readFileSync } from "node:fs";
import { basename, join, resolve } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const SIZES = [{ name: "wide", width: 1600, height: 1000 }, { name: "narrow", width: 1100, height: 800 }];
const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], .toast .h button[aria-label^=dismiss i]";
const MARKERS = ["kgw-harp", "Play harmonica", "handGap"];
/** Every world key with a package in `dir` (world-<key>-<semver>.lplugin.zip). */
const allKeys = (dir) => [...new Set(readdirSync(dir).map((f) => /^world-(.+)-\d+\.\d+\.\d+\.lplugin\.zip$/.exec(f)?.[1]).filter(Boolean))].sort();
const MAX_GAP = 0.12;
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (ok, message) => { if (!ok) throw new Error(message); };

/** The newest package of each wanted key in `dir` (world-<key>-<semver>.lplugin.zip). */
function worldFiles(dir, keys) {
  const files = readdirSync(dir).filter((f) => /^world-.+-\d+\.\d+\.\d+\.lplugin\.zip$/.test(f));
  const ver = (f) => /-(\d+)\.(\d+)\.(\d+)\.lplugin\.zip$/.exec(f).slice(1).map(Number);
  const newer = (a, b) => { const x = ver(a), y = ver(b); for (let i = 0; i < 3; i++) if (x[i] !== y[i]) return x[i] > y[i]; return false; };
  const out = [];
  for (const k of keys) {
    const mine = files.filter((f) => f.startsWith(`world-${k}-`) && /^\d/.test(f.slice(`world-${k}-`.length)));
    if (!mine.length) continue;
    out.push(join(dir, mine.reduce((a, b) => (newer(b, a) ? b : a))));
  }
  return out;
}

/** Import the given world packages (signed) into the engine; answer the installed world ids. */
async function importWorlds(base, files) {
  // The world packages are uploaded only to a QA engine on this machine, never to a remote host.
  assert(["127.0.0.1", "localhost", "[::1]"].includes(new URL(base).hostname), `${base} is not a loopback QA engine; refusing to upload world packages`);
  const html = await (await fetch(base)).text();
  const token = /<meta name="lucid-token" content="([^"]+)"/.exec(html)?.[1];
  assert(token, "no lucid-token meta on the engine page");
  for (const file of files) {
    const r = await fetch(new URL("/api/worlds/import", base), {
      method: "POST", headers: { "x-lucid-token": token, "content-type": "application/json", "x-lucid-filename": encodeURIComponent(basename(file)) }, body: readFileSync(file),
    });
    const j = await r.json().catch(() => null);
    assert(j?.ok && j.data?.world, `importing ${basename(file)} failed: HTTP ${r.status} ${JSON.stringify(j).slice(0, 300)}`);
  }
  const list = await (await fetch(new URL("/api/worlds", base), { headers: { "x-lucid-token": token } })).json();
  return (list?.data?.worlds ?? []).map((w) => w.id);
}

export async function verifyKg13(page, base, outputDir, worldIds) {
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
  const safeName = (id) => id.replace(/[^a-z0-9]+/gi, "-");

  /** Sit by the fire (if not already), take the harmonica out, measure the hold, take a still, put it away. */
  const playAs = async (id, tag = "") => {
    if ((await probe("outside")) !== "fire") {
      const fire = await spotPoint("fire");
      await page.mouse.click(fire.x, fire.y);
      await until(async () => (await probe("outside")) === "fire", `${id}: the avatar did not sit by the fire`);
      await pause(1600);
    }
    if (!(await probe("scene")).fire.lit) { await click('.kgw-guide [data-kgw-guide-act="light"]'); await pause(600); }
    await click('.kgw-guide [data-kgw-guide-act="harp"]');
    await until(async () => (await harp()).ui?.open, `${id}: Play harmonica did not open the harmonica`);
    await until(async () => { const s = (await harp()).scene; return s?.on && s.cam === "face" && !s.flying; }, `${id}: the face close-up never landed`);
    await pause(900); // the hands blend in over 0.35 s; the camera settles
    await page.keyboard.down("4"); await pause(350);
    const s = (await harp()).scene;
    await page.screenshot({ path: join(outputDir, `${label}-${safeName(id)}${tag}.png`) });
    await page.keyboard.up("4");
    await audit(".kgw-harp");
    for (let i = 0; i < 4 && (await harp()).ui?.open; i++) { await page.keyboard.press("Escape"); await pause(300); }
    await until(async () => { const h = await harp(); return !h.ui?.open && !h.scene?.on; }, `${id}: Esc did not put the harmonica away`);
    const r = { viewport: label, avatar: id + tag, hands: s.hands, handGap: s.handGap === null || s.handGap === undefined ? null : Math.round(s.handGap * 1000) / 1000 };
    results.push(r); // judged together at the end, so one run reports every figure
    return r;
  };
  const pickAvatar = async (id) => {
    await click("[data-kgw-avatar]");
    await click(`[data-kgw-av="${id}"]`);
    await until(async () => (await probe("save"))?.avatar === id, `${id}: the avatar menu did not switch`);
    await click("[data-kgw-avatar]"); // toggles the menu shut
    await pause(900);
  };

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
      await until(async () => (await probe("avatars"))?.length > 1 || !worldIds.length, "the installed worlds never reached the avatar menu", 30000);
      await pause(1500);
      for (let i = 0; i < 4; i++) { const g = await probe("groom"); const t = await probe("tiers"); if (!g?.reveal && !g?.review?.open && !t?.open) break; await page.keyboard.press("Escape"); await pause(400); }

      const all = await probe("avatars");
      const ids = size.name === "wide" ? all : [all[0], all.find((a) => a.startsWith("w:")) ?? all[0]].filter((a, i, xs) => xs.indexOf(a) === i);
      for (const id of ids) {
        if ((await probe("save")).avatar !== id) await pickAvatar(id);
        await playAs(id);
      }
      // a world figure's look changed (presentation), where the menu offers it
      const human = ids.find((a) => a.startsWith("w:"));
      if (human) {
        if ((await probe("save")).avatar !== human) await pickAvatar(human);
        await click("[data-kgw-avatar]");
        const pres = await page.$$eval('[data-kgw-look="presentation"]', (bs) => bs.map((b) => b.dataset.value));
        if (pres.length > 1) {
          await click(`[data-kgw-look="presentation"][data-value="${pres[pres.length - 1]}"]`);
          await pause(600);
          await click("[data-kgw-avatar]");
          await pause(900);
          await playAs(human, `-${pres[pres.length - 1]}`);
        } else await click("[data-kgw-avatar]");
      }
      await pickAvatar(all[0]);
      for (let i = 0; i < 4 && (await probe("outside")); i++) { await page.keyboard.press("Escape"); await pause(400); }
      await page.keyboard.press("Escape");
      await until(async () => page.$eval("#kgwView", (e) => !e.classList.contains("open")).catch(() => true), "Esc did not close the world");
    }
    await writeFile(join(outputDir, "results.json"), JSON.stringify({ bundle: bundle.url, worlds: worldIds, results }, null, 2));
    const far = results.filter((r) => r.hands === "held" && !(r.handGap !== null && r.handGap < MAX_GAP));
    assert(!far.length, `hands short of their grip (over ${MAX_GAP} m): ${JSON.stringify(far)}`);
    const lucid = results.filter((r) => r.avatar === "lucid");
    assert(lucid.length && lucid.every((r) => r.hands === "held"), `the mini Lucid does not hold the harmonica: ${JSON.stringify(lucid)}`);
    const worldRuns = results.filter((r) => r.avatar.startsWith("w:"));
    const held = worldRuns.filter((r) => r.hands === "held").length;
    assert(!worldIds.length || held >= Math.ceil(worldRuns.length * 0.75), `only ${held} of ${worldRuns.length} world figures hold the harmonica: ${JSON.stringify(worldRuns.filter((r) => r.hands !== "held"))}`);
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
  assert(process.env.LUCID_DEMO_ISOLATED === "1", "Set LUCID_DEMO_ISOLATED=1: this demo installs worlds and writes the world's saves. Never run it against a real profile.");
  const dir = resolve(process.env.LUCID_DEMO_WORLDS || "../lucidagentIDEaddon/worlds/dist");
  const keys = process.env.LUCID_DEMO_WORLD_KEYS ? process.env.LUCID_DEMO_WORLD_KEYS.split(",") : allKeys(dir);
  const files = worldFiles(dir, keys);
  assert(files.length, `no world packages found in ${dir}`);
  const worldIds = await importWorlds(base, files);
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect(endpoint ? { browserWSEndpoint: endpoint, defaultViewport: null } : { browserURL, defaultViewport: null });
  const page = await browser.newPage();
  try {
    console.log(JSON.stringify(await verifyKg13(page, base, resolve(process.env.LUCID_DEMO_OUTPUT_DIR || "out/demo-p-worlds-kg13"), worldIds), null, 2));
  } finally { await page.close(); await browser.disconnect(); }
}
if (process.argv[1]?.endsWith("demo_p_worlds_kg13.mjs")) main().catch((error) => { console.error(error.stack); process.exitCode = 1; });
