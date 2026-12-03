// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// desktop/scripts/demo_p_worlds_talk1.mjs - P-WORLDS.TALK1 (ADR-0708): talk with an Agent World figure about its work.
//
// Attach only to an isolated QA engine (its fake omp answers Talk from fleet_demo/scripts/10_agent_talk.json) and a
// browser with a disposable profile, started with a fake microphone.
//   Engine:  bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7881
//   Browser: chrome --remote-debugging-port=9381 --user-data-dir=<temp dir> --use-fake-ui-for-media-stream
//            --use-fake-device-for-media-stream --autoplay-policy=no-user-gesture-required
//   Run:     LUCID_DEMO_ISOLATED=1 LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9381 LUCID_DEMO_URL=http://127.0.0.1:7881/
//            LUCID_DEMO_WORLDS="<a world zip with a human cast>" [LUCID_DEMO_OUTPUT_DIR=out/demo-p-worlds-talk1]
//            node desktop/scripts/demo_p_worlds_talk1.mjs
//
// Proves on the served bundle, in a world, in a wide and a narrow window:
//   1. Voices off (nothing speaks on this QA machine): the hover card over a figure says it can be talked to and that
//      voices are off; a click on the figure opens its panel on Talk (a world's default); Talk's controls are hit at
//      their centers (elementFromPoint) and auditBoxes passes on the panel; a starter question gets the agent's first-
//      person answer, three follow-up chips and one redirect card; the card's Send answers as a demo figure must; Set
//      up voices opens Settings > Voice above Visualize; the Direct tab brings the prompt box back.
//   2. Voices on (a stub Kokoro on :8880 and a stub whisper.cpp on :9000, started here and stopped after): the hover
//      card names the figure's voice; the auto voice matches the figure's cast presentation; an answer is spoken with
//      that voice; picking another voice in the voice menu pins it (it is heard at once and saved under
//      lucid.viz.voice.v1); the mic records the fake microphone, the stub transcribes it and the transcript is asked.
// No page error. Stills per step go to the output dir.

import { createServer } from "node:http";
import { mkdir, writeFile } from "node:fs/promises";
import { readFileSync } from "node:fs";
import { basename, join, resolve } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip]";
const MARKERS = ["data-viz-panel-tab", "viz-tip-talk", "/api/agent-talk", "data-viz-talk-mic"];
const RETIRED = ["blobToWav16kMono"];
const SIZES = [{ name: "wide", width: 1600, height: 938 }, { name: "narrow", width: 1100, height: 800 }];
const FIGURE = "demo-1"; // the demo figure 10_agent_talk.json answers as (its redirect card names this id)
const SPOKEN_QUESTION = "What is the hardest part?";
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

/** A short 16 kHz mono WAV (a soft tone), what the stub TTS speaks. */
function toneWav(ms = 250) {
  const n = Math.round(16 * ms), data = Buffer.alloc(n * 2);
  for (let i = 0; i < n; i++) data.writeInt16LE(Math.round(Math.sin(i / 16000 * 2 * Math.PI * 440) * 3000), i * 2);
  const h = Buffer.alloc(44);
  h.write("RIFF", 0); h.writeUInt32LE(36 + data.length, 4); h.write("WAVE", 8); h.write("fmt ", 12); h.writeUInt32LE(16, 16);
  h.writeUInt16LE(1, 20); h.writeUInt16LE(1, 22); h.writeUInt32LE(16000, 24); h.writeUInt32LE(32000, 28); h.writeUInt16LE(2, 32); h.writeUInt16LE(16, 34);
  h.write("data", 36); h.writeUInt32LE(data.length, 40);
  return Buffer.concat([h, data]);
}

/** Stub Kokoro (:8880, the engine's default local TTS) and whisper.cpp (:9000, the default STT URL). */
async function startStubs() {
  const speech = [];
  let heard = 0;
  const body = (req) => new Promise((r) => { const c = []; req.on("data", (d) => c.push(d)); req.on("end", () => r(Buffer.concat(c))); });
  const tts = createServer(async (req, res) => {
    if (req.method === "POST" && req.url?.startsWith("/v1/audio/speech")) {
      const j = JSON.parse((await body(req)).toString("utf8") || "{}");
      speech.push({ voice: j.voice, text: String(j.input ?? "").slice(0, 80) });
      res.writeHead(200, { "content-type": "audio/wav" }); res.end(toneWav()); return;
    }
    res.writeHead(200, { "content-type": "text/plain" }); res.end("stub kokoro");
  });
  const stt = createServer(async (req, res) => {
    if (req.method === "POST" && req.url?.startsWith("/inference")) { await body(req); heard++; res.writeHead(200, { "content-type": "application/json" }); res.end(JSON.stringify({ text: SPOKEN_QUESTION })); return; }
    res.writeHead(404); res.end();
  });
  const listen = (s, port) => new Promise((ok, bad) => { s.once("error", bad); s.listen(port, "127.0.0.1", ok); });
  await listen(tts, 8880);
  await listen(stt, 9000).catch((e) => { tts.close(); throw e; });
  return { speech, heard: () => heard, close: () => { tts.close(); stt.close(); } };
}

/** Forget a pinned voice and the panel's tab pick, in the engine (uiPrefs keeps both across launches) and the mirror. */
async function resetTalkPrefs(page) {
  await page.evaluate(async () => {
    const token = document.querySelector('meta[name="lucid-token"]')?.getAttribute("content") ?? "";
    const post = (key, value) => fetch("/api/ui/prefs", { method: "POST", headers: { "x-lucid-token": token, "content-type": "application/json" }, body: JSON.stringify({ key, value }) });
    const cur = await fetch("/api/ui/prefs", { headers: { "x-lucid-token": token } }).then((r) => r.json()).catch(() => null);
    const viz = JSON.parse(cur?.data?.prefs?.["lucid.viz.v1"] ?? "{}");
    delete viz.panelMode;
    await post("lucid.viz.v1", JSON.stringify(viz));
    await post("lucid.viz.voice.v1", null);
    localStorage.removeItem("lucid.viz.voice.v1");
    localStorage.setItem("lucid.viz.v1", JSON.stringify(viz));
  });
}

/** `startVoices` starts the stub engines for phase 2 and returns { speech: {voice,text}[], heard(): number }. */
export async function verifyTalk(page, base, outputDir, worldId, startVoices) {
  let stubs = { speech: [], heard: () => 0 };
  await mkdir(outputDir, { recursive: true });
  const errors = [];
  const onError = (e) => errors.push(e.message);
  page.on("pageerror", onError);
  const key = worldId.replace(/^world-/, "");
  const results = [];
  let label = "start";
  const probe = (k) => page.evaluate((x) => { const p = window.__vizProbe; return p ? p[x]() : null; }, k);
  const until = async (read, message, ms = 20000) => {
    const end = Date.now() + ms;
    for (;;) { const v = await read(); if (v) return v; if (Date.now() > end) throw new Error(`${label}: ${message}`); await pause(200); }
  };
  // A control's center must reach the control (ADR-0632: a menu behind its own panel passes every unit test).
  const center = async (sel) => {
    await page.waitForSelector(sel, { visible: true, timeout: 10000 });
    const hit = await page.$eval(sel, (e) => {
      e.scrollIntoView({ block: "nearest", inline: "nearest" });
      const r = e.getBoundingClientRect(), x = r.left + r.width / 2, y = r.top + r.height / 2, top = document.elementFromPoint(x, y);
      return { x, y, ok: r.width > 0 && r.height > 0 && !!top && e.contains(top), top: top?.outerHTML.slice(0, 160) };
    });
    assert(hit.ok, `${label}: ${sel} center is covered by ${hit.top}`);
    return hit;
  };
  const click = async (sel) => { const p = await center(sel); await page.mouse.click(p.x, p.y); };
  const audit = async (sel) => { const issues = await page.evaluate(auditBoxes, sel, MIN_GAP); assert(!issues.length, `${label}: auditBoxes(${sel}): ${issues.join(" | ")}`); };
  const shot = (name) => page.screenshot({ path: join(outputDir, `${label}-${name}.png`) });

  async function openWorld(size) {
    await page.setViewport({ width: size.width, height: size.height });
    const url = new URL(base); url.searchParams.set("vizDemo", "1");
    await page.goto(url.href, { waitUntil: "domcontentloaded" });
    await page.waitForSelector("#ctViz", { timeout: 60000 });
    for (let n = 0, idle = 0; n < 50 && idle < 6; n++) {
      const t = await page.evaluate((s) => {
        for (const g of document.querySelectorAll(s)) { const r = g.getBoundingClientRect(); if (!r.width || !r.height || g.disabled) continue; const x = r.left + r.width / 2, y = r.top + r.height / 2; if (g.contains(document.elementFromPoint(x, y))) return { x, y }; }
        return null;
      }, GATES);
      if (!t) { idle++; await pause(350); continue; }
      idle = 0; await page.mouse.click(t.x, t.y); await pause(350);
    }
    await page.evaluate(() => { for (const b of document.querySelectorAll('#toasts .toast .h button[aria-label^=dismiss i]')) b.click(); });
    await click("#ctViz");
    await until(() => probe("worlds").then((ws) => ws?.some((w) => w.id === worldId && !w.error)), `${worldId} did not load`, 30000);
    assert(await page.evaluate((k) => window.__vizProbe.style(`world:${k}`), key), `${label}: ${key} could not be drawn`);
    await pause(3500);
    // the auto camera keeps moving; hand it back so a figure stays where it was measured
    if (await page.$eval("[data-viz-auto]", (e) => e.checked).catch(() => false)) await click("[data-viz-auto]");
    await pause(800);
  }

  /** Hover, then click the figure the way a user does; the panel must open on it. */
  async function openFigure() {
    const n = await until(() => probe("nodes").then((ns) => ns?.find((x) => x.id === FIGURE && x.box)), `${FIGURE} has no screen box`);
    for (const dy of [0.5, 0.2, 0.9, 0]) {
      const x = n.box.x, y = n.box.y + n.box.r * dy;
      await page.mouse.move(x, y, { steps: 4 });
      await pause(250);
      const tip = await page.$eval("[data-viz-tip]", (e) => (e.hidden ? "" : e.textContent ?? "")).catch(() => "");
      if (!tip.includes("Click to talk")) continue;
      await page.mouse.click(x, y);
      await until(() => page.$eval("[data-viz-panel]", (e) => !e.hidden).catch(() => false), "the figure's panel did not open", 4000).catch(() => null);
      if (await page.$eval("[data-viz-panel]", (e) => !e.hidden).catch(() => false)) return tip;
    }
    throw new Error(`${label}: hovering ${FIGURE} never showed the talk line, or a click did not open its panel`);
  }

  try {
    // The served renderer, not the source: a stale app.bundle.js fails here (and a retired helper must be gone).
    await page.goto(base, { waitUntil: "domcontentloaded" });
    const bundle = await page.evaluate(async () => {
      const src = [...document.scripts].map((s) => s.src).find((s) => /\/app\.js(?:[?#]|$)/.test(s));
      return src ? { url: src, text: await (await fetch(src, { cache: "no-store" })).text() } : null;
    });
    assert(bundle, "no served app.js");
    for (const m of MARKERS) assert(bundle.text.includes(m), `stale served bundle ${bundle.url}: missing ${m}. Rebuild the renderer (cd desktop && bun run build-renderer).`);
    for (const m of RETIRED) assert(!bundle.text.includes(m), `stale served bundle ${bundle.url}: still has retired ${m}`);
    // Never speak through a billed cloud voice from a check: the engine must have no cloud TTS ready.
    const engines = await page.evaluate(async () => {
      const token = document.querySelector('meta[name="lucid-token"]')?.getAttribute("content") ?? "";
      const r = await fetch("/api/voices", { headers: { "x-lucid-token": token } }).then((x) => x.json()).catch(() => null);
      return (r?.data?.engines ?? []).filter((e) => e.ready).map((e) => e.id);
    });
    assert(!engines.includes("elevenlabs") && !engines.includes("openai-tts"), `a cloud voice engine is ready on this QA engine (${engines.join(", ")}): start it without ELEVENLABS_API_KEY and OPENAI_API_KEY so no check is billed`);
    assert(!engines.length, `a voice engine is already serving (${engines.join(", ")}): stop it so the voices-off phase is real`);

    // ---- 1. voices off, both layouts
    for (const size of SIZES) {
      label = `${size.name}-off`;
      await page.goto(base, { waitUntil: "domcontentloaded" });
      await resetTalkPrefs(page);
      await openWorld(size);
      await until(() => probe("talk").then(() => true), "no talk probe");
      const tip = await openFigure();
      assert(/Voices are off/.test(tip), `${label}: the hover card did not say voices are off: ${tip}`);
      const t0 = await probe("talk");
      assert(t0.mode === "talk", `${label}: a world's panel opened on ${t0.mode}, expected talk`);
      for (const sel of ['[data-viz-panel-tab="talk"]', '[data-viz-panel-tab="direct"]', "[data-viz-talk-input]", "[data-viz-talk-mic]", "[data-viz-talk-send]", "[data-viz-talk-settings]", "[data-viz-talk-ask]"]) await center(sel);
      await audit("[data-viz-panel]");
      await shot("panel");
      await click("[data-viz-talk-ask]");
      const t1 = await until(() => probe("talk").then((t) => (t.turns.length >= 2 && !t.busy ? t : null)), "no answer to the starter question", 30000);
      const ans = t1.turns[1];
      assert(!ans.error, `${label}: the answer is an error: ${ans.text}`);
      assert(/\bI am api-refactor\b/.test(ans.text) && !/lucid-actions|lucid-next/.test(ans.text), `${label}: unexpected answer text: ${ans.text}`);
      assert(ans.actions === 1 && ans.followups === 3, `${label}: expected 1 card and 3 follow-ups, got ${ans.actions} and ${ans.followups}`);
      await center("[data-viz-talk-run]");
      await audit("[data-viz-panel]");
      await shot("answer");
      await click("[data-viz-talk-run]");
      await until(() => page.$eval(".viz-talk-act-done", (e) => e.textContent).catch(() => "").then((s) => s.includes("DEMO: prompts are not sent")), "the card's Send did not answer as a demo figure");
      // Set up voices opens Settings > Voice, above Visualize
      await click("[data-viz-talk-settings]");
      await until(() => page.$eval("#settings", (e) => !e.hidden).catch(() => false), "Set up voices did not open Settings");
      await until(() => page.evaluate(() => { const c = document.querySelector('#setBody [data-sec="voice"]'); if (!c) return false; const r = c.getBoundingClientRect(); const top = document.elementFromPoint(r.left + Math.min(40, r.width / 2), r.top + 12); return !!top && c.contains(top); }), "Settings > Voice is not on top");
      await shot("settings");
      await page.keyboard.press("Escape");
      const closed = await until(() => page.$eval("#settings", (e) => e.hidden).catch(() => true), "", 3000).catch(() => false);
      if (!closed) {
        const why = await page.evaluate(() => ({
          active: document.activeElement?.outerHTML.slice(0, 120),
          overlays: [...document.querySelectorAll(".popover, .modal-ov, .fb, .ctx-menu, .palette.show, .coach-card, .figma-scrim, .mkt-scrim, .goal-scrim")].map((e) => e.outerHTML.slice(0, 160)),
        }));
        throw new Error(`${label}: Esc did not close Settings: ${JSON.stringify(why)}`);
      }
      // Direct brings the prompt box back; Talk again restores the conversation
      await click('[data-viz-panel-tab="direct"]');
      await until(() => page.$eval("[data-viz-panel-input]", (e) => e.offsetParent !== null).catch(() => false), "Direct did not show the prompt box");
      assert(await page.$eval("[data-viz-talk]", (e) => e.offsetParent === null), `${label}: Talk stayed visible on Direct`);
      await click('[data-viz-panel-tab="talk"]');
      assert((await probe("talk")).turns.length === t1.turns.length, `${label}: switching tabs lost the conversation`);
      results.push({ phase: "voices-off", viewport: size.name, answer: ans.text.slice(0, 60), status: "passed" });
    }

    // ---- 2. voices on (stubs), wide
    label = "wide-on";
    stubs = await startVoices();
    const size = SIZES[0];
    await page.goto(base, { waitUntil: "domcontentloaded" });
    await resetTalkPrefs(page);
    // STT goes to the stub: opening Settings > Voice may have installed and started the managed Local Whisper on this
    // isolated engine, which would hear the fake microphone's beep as silence
    await page.evaluate(async () => {
      const token = document.querySelector('meta[name="lucid-token"]')?.getAttribute("content") ?? "";
      await fetch("/api/voice-settings", { method: "POST", headers: { "x-lucid-token": token, "content-type": "application/json" }, body: JSON.stringify({ sttProvider: "whisper", sttUrl: "http://127.0.0.1:9000" }) });
    });
    await pause(5500); // the engine caches the local TTS probe for 5 s
    await openWorld(size);
    const cast = (await probe("nodes")).find((x) => x.id === FIGURE)?.cast ?? null;
    const tip = await openFigure();
    const t2 = await until(() => probe("talk").then((t) => (t.voice ? t : null)), "no voice was picked with Kokoro ready");
    assert(!t2.voicesOff && t2.voice.provider === "local-tts" && t2.voice.auto, `${label}: expected an automatic Kokoro voice, got ${JSON.stringify(t2.voice)}`);
    assert(tip.includes(`Voice: ${t2.voice.name}`), `${label}: the hover card did not name the voice: ${tip}`);
    const want = cast?.presentation === "feminine" ? "female" : cast?.presentation === "masculine" ? "male" : null;
    if (want) assert(t2.voice.gender === want, `${label}: a ${cast.presentation} figure got a ${t2.voice.gender} voice (${t2.voice.voiceId})`);
    await center("[data-viz-talk-voicemenu]");
    await center("[data-viz-talk-speak]");
    await audit("[data-viz-panel]");
    const before = stubs.speech.length;
    await page.type("[data-viz-talk-input]", "What are you working on?");
    await page.keyboard.press("Enter");
    await until(() => stubs.speech.length > before, "the answer was not spoken", 30000);
    assert(stubs.speech.at(-1).voice === t2.voice.voiceId, `${label}: spoke with ${stubs.speech.at(-1).voice}, expected ${t2.voice.voiceId}`);
    await shot("spoken");
    // the voice menu: pick another voice, heard at once and pinned
    await click("[data-viz-talk-voicemenu]");
    await page.waitForSelector(".viz-talk-vmenu", { visible: true });
    await audit(".viz-talk-vmenu");
    const other = await page.$$eval(".viz-talk-vmenu [data-viz-talk-pick]", (bs, cur) => bs.map((b) => b.dataset.vizTalkPick).find((v) => v && v !== cur), t2.voice.voiceId);
    assert(other, `${label}: the voice menu offers no other voice`);
    await shot("menu");
    const heardBefore = stubs.speech.length;
    await click(`.viz-talk-vmenu [data-viz-talk-pick="${other}"]`);
    await until(() => stubs.speech.length > heardBefore && stubs.speech.at(-1).voice === other, "the picked voice was not heard");
    const t3 = await probe("talk");
    assert(t3.voice.voiceId === other && !t3.voice.auto, `${label}: the pick did not stick: ${JSON.stringify(t3.voice)}`);
    assert(await page.evaluate((v) => (localStorage.getItem("lucid.viz.voice.v1") ?? "").includes(v), other), `${label}: the pick was not saved`);
    await page.keyboard.press("Escape");
    await until(() => page.$(".viz-talk-vmenu").then((m) => !m), "Esc did not close the voice menu", 3000);
    assert(await page.$eval("[data-viz-panel]", (e) => !e.hidden), `${label}: Esc on the voice menu closed the panel too`);
    // the mic: the fake microphone is recorded, the stub transcribes it, and the transcript is asked
    const turnsBefore = t3.turns.length;
    await click("[data-viz-talk-mic]");
    await until(() => probe("talk").then((t) => t.listening), "the mic did not start listening");
    await pause(1200);
    await click("[data-viz-talk-mic]");
    const t4 = await until(() => probe("talk").then((t) => (t.turns.length >= turnsBefore + 2 && !t.busy ? t : null)), "the spoken question was not asked", 30000);
    assert(t4.turns[turnsBefore].text === SPOKEN_QUESTION, `${label}: asked ${JSON.stringify(t4.turns[turnsBefore].text)}, expected the transcript`);
    assert(stubs.heard() > 0, `${label}: the stub STT was never called`);
    await shot("mic");
    results.push({ phase: "voices-on", viewport: size.name, voice: t2.voice, picked: other, spoken: stubs.speech.length, status: "passed" });

    assert(!errors.length, `page errors: ${errors.join(" | ")}`);
    await writeFile(join(outputDir, "results.json"), JSON.stringify({ bundle: bundle.url, world: worldId, results }, null, 2));
    return results;
  } catch (error) {
    await page.screenshot({ path: join(outputDir, "failure.png") }).catch(() => {});
    await writeFile(join(outputDir, "failure.json"), JSON.stringify({ label, error: error.stack, errors, completed: results }, null, 2)).catch(() => {});
    throw new Error(`${error.message}. Evidence: ${outputDir}`, { cause: error });
  } finally {
    page.off("pageerror", onError);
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
  assert(files.length === 1, "Set LUCID_DEMO_WORLDS to one world package with a human cast.");
  const [id] = await importWorlds(base, files);
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ ...(endpoint ? { browserWSEndpoint: endpoint } : { browserURL }), defaultViewport: null, protocolTimeout: 120000 });
  const page = await browser.newPage();
  let stubs = null;
  try {
    // phase 1 runs before the stubs exist, so voices really are off; phase 2 starts them through this hook
    const out = resolve(process.env.LUCID_DEMO_OUTPUT_DIR || "out/demo-p-worlds-talk1");
    console.log(JSON.stringify(await verifyTalk(page, base, out, id, async () => (stubs = await startStubs())), null, 2));
  } finally { stubs?.close(); await page.close(); await browser.disconnect(); }
}
if (process.argv[1]?.endsWith("demo_p_worlds_talk1.mjs")) main().catch((error) => { console.error(error.stack); process.exitCode = 1; });
