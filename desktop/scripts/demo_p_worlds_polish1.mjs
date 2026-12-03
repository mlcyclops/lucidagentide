// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// desktop/scripts/demo_p_worlds_polish1.mjs - P-WORLDS.POLISH1 (ADR-0707): the host finish every Lucid Agent World gets.
//
// Attach only to an isolated QA engine and a browser with a disposable profile.
//   Engine:  bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7881
//   Browser: chrome --remote-debugging-port=9381 --user-data-dir=<temp dir>
//   Run:     LUCID_DEMO_ISOLATED=1 LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9381 LUCID_DEMO_URL=http://127.0.0.1:7881/
//            LUCID_DEMO_WORLDS="<light-sky world zip>;<dark-sky world zip>" [LUCID_DEMO_OUTPUT_DIR=out/demo-p-worlds-polish1]
//            node desktop/scripts/demo_p_worlds_polish1.mjs
//
// Proves on the served bundle, in Visualize on the Full tier, for every imported world: with bloom the post target is
// multisampled (without it the frame goes to the antialiased canvas) and every figure stands on a contact shadow; the world's sky canvas is 1536x960; exposure and the key
// light follow the world's sky (a light sky: exposure 0.9 and the key at 84%, a dark sky: 1.1 and full); the stage
// draws (not blank); no WebGL shader error and no page error. Stills per world go to the output dir.

import { mkdir, writeFile } from "node:fs/promises";
import { readFileSync } from "node:fs";
import { basename, join, resolve } from "node:path";

const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip]";
const MARKERS = ["world-toon-rim", "WORLD_LIGHT_SKY_K", "SKY_W = 1536", "smoothstep(${NEAR_FADE[0]"];
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (ok, message) => { if (!ok) throw new Error(message); };

async function importWorlds(base, files) {
  // The world packages are uploaded only to a QA engine on this machine, never to a remote host.
  assert(["127.0.0.1", "localhost", "[::1]"].includes(new URL(base).hostname), `${base} is not a loopback QA engine; refusing to upload world packages`);
  const html = await (await fetch(base)).text();
  const token = /<meta name="lucid-token" content="([^"]+)"/.exec(html)?.[1];
  assert(token, "no lucid-token meta on the engine page");
  const ids = [];
  for (const file of files) {
    const r = await fetch(new URL("/api/worlds/import", base), {
      method: "POST", headers: { "x-lucid-token": token, "content-type": "application/json", "x-lucid-filename": encodeURIComponent(basename(file)) }, body: readFileSync(file),
    });
    const j = await r.json().catch(() => null);
    assert(j?.ok && j.data?.world, `importing ${basename(file)} failed: HTTP ${r.status} ${JSON.stringify(j).slice(0, 300)}`);
    ids.push(j.data.world.id);
  }
  return ids;
}

export async function verifyPolish(page, base, outputDir, worldIds) {
  await mkdir(outputDir, { recursive: true });
  const errors = [];
  const onError = (e) => errors.push(e.message);
  const onConsole = (m) => { if (m.type() === "error" && /WebGLProgram|Shader Error|THREE\./.test(m.text())) errors.push(m.text().slice(0, 600)); };
  page.on("pageerror", onError);
  page.on("console", onConsole);
  const results = [];
  try {
    // Full is the tier most machines run: pin it before the app reads it.
    await page.goto(base, { waitUntil: "domcontentloaded" });
    await page.evaluate(() => localStorage.setItem("lucid.perfMode", "full"));
    const url = new URL(base);
    url.searchParams.set("vizDemo", "1");
    await page.goto(url.href, { waitUntil: "domcontentloaded" });
    await page.waitForSelector("#ctViz", { timeout: 60000 });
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
      return src ? { url: src, text: await (await fetch(src, { cache: "no-store" })).text() } : null;
    });
    assert(bundle, "no served app.js");
    for (const m of MARKERS) assert(bundle.text.includes(m), `stale served bundle ${bundle.url}: missing ${m}. Rebuild the renderer (cd desktop && bun run build-renderer).`);

    // Open Visualize with its own button, hit at its center.
    await page.evaluate(() => { for (const b of document.querySelectorAll('#toasts .toast .h button[aria-label^=dismiss i]')) b.click(); });
    const hit = await page.$eval("#ctViz", (e) => { const r = e.getBoundingClientRect(), x = r.left + r.width / 2, y = r.top + r.height / 2; return { x, y, ok: e.contains(document.elementFromPoint(x, y)) }; });
    assert(hit.ok, "the Visualize button is covered at its center");
    await page.mouse.click(hit.x, hit.y);
    await page.waitForFunction(() => !!window.__vizProbe?.quality()?.scene, { timeout: 30000 });
    for (let i = 0; i < 30; i++) {
      const ws = await page.evaluate(() => window.__vizProbe.worlds());
      if (worldIds.every((id) => ws.some((w) => w.id === id && !w.error))) break;
      await pause(1000);
    }

    for (const id of worldIds) {
      const key = id.replace(/^world-/, "");
      assert(await page.evaluate((k) => window.__vizProbe.style(`world:${k}`), key), `${key}: the world could not be drawn`);
      await pause(4500);
      const q = await page.evaluate(() => window.__vizProbe.quality().scene);
      assert(q.tier === "full", `${key}: tier ${q.tier}, expected full`);
      // with post (bloom) the composer target must be multisampled; without it the frame goes straight to the
      // antialiased canvas (a light sky on Full has no bloom)
      if (q.post) assert(q.msaa === 4, `${key}: the bloom target is not multisampled (msaa ${q.msaa})`);
      else assert(q.antialias, `${key}: no post and the canvas is not antialiased`);
      assert(q.contactShadows > 0, `${key}: no figure stands on a contact shadow`);
      assert(q.sky.width === 1536 && q.sky.height === 960, `${key}: sky canvas ${q.sky.width}x${q.sky.height}`);
      assert(typeof q.lightSky === "boolean", `${key}: the probe reports no world sky`);
      const wantExposure = q.lightSky ? 0.9 : 1.1, wantKey = q.lightSky ? 2.2 * 0.84 : 2.2;
      assert(Math.abs(q.exposure - wantExposure) < 1e-6, `${key}: exposure ${q.exposure}, expected ${wantExposure} under a ${q.lightSky ? "light" : "dark"} sky`);
      assert(Math.abs(q.keyLight - wantKey) < 1e-3, `${key}: key light ${q.keyLight}, expected ${wantKey}`);
      // the stage draws: the canvas center band is not one flat color
      // the composited page, as the user sees it (a WebGL canvas reads back blank without preserveDrawingBuffer)
      await page.screenshot({ path: join(outputDir, `${key}.png`) });
      const box = await page.$eval("[data-viz-stage]", (e) => { const r = e.getBoundingClientRect(); return { x: r.left, y: r.top, width: r.width, height: r.height }; });
      const png = await page.screenshot({ clip: box, encoding: "base64" });
      const spread = await page.evaluate(async (b64) => {
        const img = new Image(); img.src = `data:image/png;base64,${b64}`; await img.decode();
        const t = document.createElement("canvas"); t.width = 64; t.height = 36;
        const x = t.getContext("2d"); x.drawImage(img, 0, 0, 64, 36);
        const d = x.getImageData(0, 0, 64, 36).data; let lo = 255, hi = 0;
        for (let i = 0; i < d.length; i += 4) { const l = (d[i] + d[i + 1] + d[i + 2]) / 3; lo = Math.min(lo, l); hi = Math.max(hi, l); }
        return hi - lo;
      }, png);
      assert(spread > 30, `${key}: the stage looks blank (luminance spread ${spread})`);
      results.push({ key, lightSky: q.lightSky, exposure: q.exposure, keyLight: q.keyLight, post: q.post, msaa: q.msaa, contactShadows: q.contactShadows, sky: q.sky, status: "passed" });
    }
    assert(!errors.length, `page errors: ${errors.join(" | ")}`);
    await writeFile(join(outputDir, "results.json"), JSON.stringify({ bundle: bundle.url, results }, null, 2));
    return results;
  } catch (error) {
    await page.screenshot({ path: join(outputDir, "failure.png") }).catch(() => {});
    await writeFile(join(outputDir, "failure.json"), JSON.stringify({ error: error.stack, errors, completed: results }, null, 2)).catch(() => {});
    throw new Error(`${error.message}. Evidence: ${outputDir}`, { cause: error });
  } finally {
    page.off("pageerror", onError);
    page.off("console", onConsole);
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
  assert(files.length, "Set LUCID_DEMO_WORLDS to at least one world package (a light-sky and a dark-sky world prove both branches).");
  const ids = await importWorlds(base, files);
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ ...(endpoint ? { browserWSEndpoint: endpoint } : { browserURL }), defaultViewport: null, protocolTimeout: 120000 });
  const page = await browser.newPage();
  await page.setViewport({ width: 1600, height: 938 });
  try {
    console.log(JSON.stringify(await verifyPolish(page, base, resolve(process.env.LUCID_DEMO_OUTPUT_DIR || "out/demo-p-worlds-polish1"), ids), null, 2));
  } finally { await page.close(); await browser.disconnect(); }
}
if (process.argv[1]?.endsWith("demo_p_worlds_polish1.mjs")) main().catch((error) => { console.error(error.stack); process.exitCode = 1; });
