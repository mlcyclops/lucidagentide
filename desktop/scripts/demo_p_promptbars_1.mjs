// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_promptbars_1.mjs
//
// P-PROMPTBARS.1 (ADR-0753, AGENTS.md invariant #13): every prompt bar that carries files takes a PDF and an image
// through its own "+" with real input. The bars come from tools/prompt_bars.json, so a bar added there is driven here
// (a bar with no driver below fails the run instead of being skipped). For each bar it:
//   1. brings the bar on screen with its real control (a Fleet lane is spawned for the lane card and the Agent Worlds
//      panel; Ask Lucid opens from the title bar);
//   2. proves the "+" and its "Add files or photos" row are topmost at their centers (document.elementFromPoint), then
//      clicks them and gives the browser's file chooser a 2-page PDF and a PNG;
//   3. waits for the PDF's chip to settle and asserts it is ready (copied, read and scanned: its tooltip says 2 pages),
//      not Blocked; before ADR-0753's engine fix every PDF came back Blocked ("Please provide binary data as
//      Uint8Array, rather than Buffer"), and the Agent Worlds panel took images only;
//   4. asserts the PNG went to the bar's own image strip;
//   5. runs auditBoxes on the bar's panel (the lane card, the Worlds panel, Ask Lucid);
//   6. on a lane's bars (the card and the Worlds panel, each with its own fresh lane) sends a prompt: the user turn
//      carries the PDF's chip and the bar's tray empties.
// P-STT.LANE1 (ADR-0754): every bar that carries dictation is dictated into, before the files step: a stub
// whisper.cpp started here is the speech-to-text engine (Settings > Voice is pointed at it and restored after) and the
// browser's fake microphone is the voice. The Dictate button is topmost; Ctrl+D in the bar's own box starts THAT bar's
// session (the main composer's mic stays off; on the main composer the button is clicked); the button wears
// .recording and the waveform chip shows; a click on the button stops it; the stub's words land in the bar's box and
// the button and chip go back to rest. Before ADR-0754 only the main composer had a Dictate button.
// The caller owns the engine and browser; run it against an isolated QA engine, never a user's working session.
//
// Run (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7831, and a Chrome with a CDP port and a fake
// microphone: --remote-debugging-port=<cdp> --user-data-dir=<temp> --use-fake-ui-for-media-stream
// --use-fake-device-for-media-stream):
//   LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7831/ node desktop/scripts/demo_p_promptbars_1.mjs

import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (c, m) => { if (!c) throw new Error(m); };
const REGISTRY = JSON.parse(readFileSync(new URL("../../tools/prompt_bars.json", import.meta.url), "utf8"));
const PNG_B64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";
const PDF_NAME = "prompt-bars-check.pdf";
const SPOKEN = "dictated into this bar";

/** A stub whisper.cpp (POST /inference answers SPOKEN) on a free port; `heard()` counts the clips it was sent. */
async function startSttStub() {
  let heard = 0;
  const server = createServer((req, res) => {
    req.resume();
    req.on("end", () => {
      if (req.method === "POST" && req.url?.startsWith("/inference")) { heard++; res.writeHead(200, { "content-type": "application/json" }); res.end(JSON.stringify({ text: SPOKEN })); return; }
      res.writeHead(404); res.end();
    });
  });
  await new Promise((ok, bad) => { server.once("error", bad); server.listen(0, "127.0.0.1", ok); });
  return { url: `http://127.0.0.1:${server.address().port}`, heard: () => heard, close: () => server.close() };
}

/** A minimal valid PDF, one Helvetica line per page (the harness/knowledge/pdf_fixture.ts writer, in plain JS). */
function textPdf(pages) {
  const esc = (s) => s.replace(/\\/g, "\\\\").replace(/\(/g, "\\(").replace(/\)/g, "\\)");
  const objs = [];
  objs[1] = "<< /Type /Catalog /Pages 2 0 R >>";
  objs[2] = `<< /Type /Pages /Kids [${pages.map((_, i) => `${4 + i * 2} 0 R`).join(" ")}] /Count ${pages.length} >>`;
  objs[3] = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>";
  pages.forEach((text, i) => {
    const stream = `BT /F1 14 Tf 72 720 Td (${esc(text)}) Tj ET`;
    objs[4 + i * 2] = `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents ${5 + i * 2} 0 R >>`;
    objs[5 + i * 2] = `<< /Length ${stream.length} >>\nstream\n${stream}\nendstream`;
  });
  let body = "%PDF-1.4\n";
  const offsets = [];
  for (let i = 1; i < objs.length; i++) { offsets[i] = body.length; body += `${i} 0 obj\n${objs[i]}\nendobj\n`; }
  const xref = body.length;
  body += `xref\n0 ${objs.length}\n0000000000 65535 f \n${offsets.slice(1).map((o) => `${String(o).padStart(10, "0")} 00000 n \n`).join("")}`;
  return `${body}trailer\n<< /Size ${objs.length} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF`;
}

async function engineApi(base) {
  const html = await (await fetch(base)).text();
  const token = /<meta name="lucid-token" content="([^"]+)"/.exec(html)?.[1];
  assert(token, "no lucid-token meta on the engine page");
  const headers = { "x-lucid-token": token, "content-type": "application/json" };
  return async (path, body) => {
    const r = await fetch(new URL(path, base), body === undefined ? { headers } : { method: "POST", headers, body: JSON.stringify(body) });
    const j = await r.json().catch(() => null);
    return { status: r.status, data: j?.data ?? j };
  };
}

export async function verifyPromptBars(page, base) {
  const api = await engineApi(base);
  const errors = [];
  const onError = (e) => errors.push(String(e?.message ?? e));
  page.on("pageerror", onError);
  const dir = mkdtempSync(join(tmpdir(), "lucid-promptbars-"));
  const pdfPath = join(dir, PDF_NAME);
  const pngPath = join(dir, "prompt-bars-shot.png");
  writeFileSync(pdfPath, textPdf(["Prompt bars check, page one.", "Page two of the check."]));
  writeFileSync(pngPath, Buffer.from(PNG_B64, "base64"));

  const until = async (fn, ok, ms, msg) => {
    const end = Date.now() + ms;
    for (;;) {
      const v = await fn();
      if (ok(v)) return v;
      if (Date.now() > end) throw new Error(`${msg} (last: ${JSON.stringify(v)?.slice(0, 300)})`);
      await pause(200);
    }
  };
  const box = (sel) => page.$eval(sel, (e) => { e.scrollIntoView({ block: "nearest" }); const r = e.getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2, w: r.width }; });
  const topmost = async (sel, what) => {
    const hit = await page.$eval(sel, (e) => {
      const r = e.getBoundingClientRect();
      const at = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
      return { ok: !!at && (at === e || e.contains(at)), at: at ? `${at.tagName.toLowerCase()}.${String(at.className).split(" ")[0]}` : "nothing", w: r.width };
    });
    assert(hit.w > 0, `${what} is not laid out`);
    assert(hit.ok, `${what} is covered at its center by ${hit.at}`);
  };
  const clearGates = async () => {
    for (let i = 0, idle = 0; i < 40 && idle < 6; i++) { // gates can appear late on a cold engine
      const skip = await page.$("#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip]");
      if (!skip) { idle++; await pause(400); continue; }
      idle = 0;
      await skip.click().catch(() => {});
      await pause(400);
    }
    for (const t of await page.$$("#toasts .toast .h button")) await t.click().catch(() => {});
  };
  const load = async () => {
    await page.goto(new URL("?vizScript=1", base).href, { waitUntil: "domcontentloaded" });
    await page.waitForSelector("#input", { timeout: 30_000 });
    await clearGates();
  };
  const laneView = async (id) => ((await api("/api/fleet/status")).data?.lanes ?? []).find((l) => l.id === id);
  // One fresh lane per lane bar: a turn sent from one bar may still be running while the next bar is checked.
  const lanes = [];
  let laneId = null;
  let laneName = "";
  const needLane = async (bar) => {
    laneName = `prompt-bars-${bar}`;
    const ws = (await api("/api/workspace")).data?.current;
    const sp = await api("/api/fleet/spawn", { name: laneName, ...(ws ? { cwd: ws } : {}) });
    laneId = sp.data?.lane?.id ?? sp.data?.id;
    assert(laneId, `spawn failed: HTTP ${sp.status} ${JSON.stringify(sp.data).slice(0, 200)}`);
    lanes.push(laneId);
    await until(() => laneView(laneId), (l) => l?.status === "awaiting-input" || l?.status === "done", 60_000, "the lane did not become idle");
    return laneId;
  };

  // How each bar comes on screen with its real control. Resolves with the selector its controls are scoped to.
  const OPEN = {
    composer: async () => ".composer-wrap",
    "ask-lucid": async () => {
      const b = await box("#tbAskLucid");
      await page.mouse.click(b.x, b.y);
      await page.waitForFunction(() => { const d = document.querySelector(".ald"); return !!d && d.getBoundingClientRect().width > 0; }, { timeout: 8000 });
      return ".ald";
    },
    "fleet-lane": async () => {
      const id = await needLane("fleet-lane");
      await page.evaluate(() => localStorage.setItem("lucid.fleetHome.v1", "grid"));
      const b = await box("#ctFleet");
      await page.mouse.click(b.x, b.y);
      const card = `#fleetDock .fleet-card[data-lane="${id}"]`;
      await page.waitForFunction((s) => { const p = document.querySelector(`${s} [data-fleet-plus]`); return !!p && !p.hidden && p.getBoundingClientRect().width > 0; }, { timeout: 30_000 }, card);
      return card;
    },
    "worlds-panel": async () => {
      const id = await needLane("worlds-panel");
      const b = await box("#ctViz");
      await page.mouse.click(b.x, b.y);
      await page.waitForSelector("#vizView [data-viz-ledger]", { visible: true, timeout: 15_000 });
      await page.evaluate(() => { const c = document.querySelector("#vizView [data-viz-auto]"); if (c?.checked) c.click(); });
      const panel = "#vizView [data-viz-panel]";
      let opened = false;
      for (let i = 0; i < 20 && !opened; i++) {
        await clearGates();
        const n = await page.evaluate((lane) => window.__vizProbe?.nodes?.().find((x) => x.id === lane)?.box ?? null, id);
        if (n) {
          await page.mouse.click(n.x, n.y);
          opened = !!(await page.waitForFunction((sel, name) => { const p = document.querySelector(sel); return !!p && !p.hidden && p.querySelector("[data-viz-panel-name]")?.textContent === name; }, { timeout: 1500 }, panel, laneName).catch(() => null));
        }
        if (!opened) await pause(500);
      }
      assert(opened, `the panel of ${laneName} did not open from a click on its node`);
      // Direct mode: the prompt box (Talk is the other tab, and takes text only)
      const direct = await page.$(`${panel} [data-viz-panel-tab="direct"]`);
      if (direct && (await direct.evaluate((t) => t.getAttribute("aria-selected") !== "true"))) await direct.click();
      const plus = await page.waitForFunction((sel, s) => { const p = document.querySelector(`${sel} ${s}`); return !!p && !p.hidden && p.getBoundingClientRect().width > 0; }, { timeout: 8000 }, panel, REGISTRY.bars.find((b) => b.id === "worlds-panel").ui.plus).catch(() => null);
      assert(plus, "the Agent Worlds panel shows no \"+\" for files on an agent (before ADR-0753 it had an images-only button)");
      return panel;
    },
  };

  // P-STT.LANE1: the bar's Dictate button, driven with real input against the stub engine and the fake microphone.
  const dictate = async (bar, root) => {
    const mic = `${root} ${bar.ui.mic}`;
    const wave = `${root} ${bar.ui.wave}`;
    const input = `${root} ${bar.ui.input}`;
    assert(await page.$(mic), `${bar.name} has no Dictate button (${bar.ui.mic}); before ADR-0754 only the main composer had one`);
    await topmost(mic, `${bar.name}'s Dictate button`);
    const name = await page.$eval(mic, (b) => b.getAttribute("aria-label") ?? "");
    assert(name.startsWith("Dictate"), `${bar.name}'s Dictate button has no accessible name from its tooltip (#773): "${name}"`);
    const heardBefore = stt.heard();
    await page.$eval(input, (t) => { t.value = ""; });
    if (bar.id === "composer") {
      const m = await box(mic);
      await page.mouse.click(m.x, m.y);
    } else {
      await page.click(input);
      await page.keyboard.down("Control"); await page.keyboard.press("d"); await page.keyboard.up("Control");
    }
    await until(() => page.evaluate((m, w) => ({ rec: !!document.querySelector(m)?.classList.contains("recording"), wave: !!document.querySelector(w) && !document.querySelector(w).hidden, main: !!document.querySelector("#ctMic")?.classList.contains("recording") }), mic, wave),
      (v) => v.rec && v.wave, 8000, `${bar.name}: dictation did not start (the button is not recording or the waveform is hidden)`);
    if (bar.id !== "composer") assert(!(await page.$eval("#ctMic", (b) => b.classList.contains("recording"))), `${bar.name}: Ctrl+D in its box started the main composer's mic`);
    await pause(2600); // the fake microphone speaks
    await page.mouse.move(2, 2); // the toast and tooltips settle away from the button
    await topmost(mic, `${bar.name}'s Dictate button while listening`);
    if (process.env.LUCID_DEMO_SHOTS) await (await page.$(root))?.screenshot({ path: join(process.env.LUCID_DEMO_SHOTS, `promptbars-${bar.id}-dictating.png`) });
    const m = await box(mic);
    await page.mouse.click(m.x, m.y);
    const after = await until(() => page.evaluate((i, m, w) => ({ text: document.querySelector(i)?.value ?? "", rec: !!document.querySelector(m)?.classList.contains("recording"), wave: !!document.querySelector(w) && !document.querySelector(w).hidden }), input, mic, wave),
      (v) => v.text.includes(SPOKEN) && !v.rec && !v.wave, 15_000, `${bar.name}: the dictated words did not land in its box, or the mic did not come to rest`);
    assert(stt.heard() > heardBefore, `${bar.name}: the speech-to-text engine was never called`);
    await page.$eval(input, (t) => { t.value = ""; t.dispatchEvent(new Event("input", { bubbles: true })); });
    for (const t of await page.$$("#toasts .toast .h button")) await t.click().catch(() => {}); // the Listening toast
    await pause(400);
    return after.text.trim();
  };

  const results = {};
  const voice = (await api("/api/voice-settings")).data;
  const stt = await startSttStub();
  try {
    await api("/api/voice-settings", { sttProvider: "whisper", sttUrl: stt.url });
    const bars = REGISTRY.bars.filter((b) => b.carries.includes("files") || b.carries.includes("dictation"));
    assert(bars.length > 0, "tools/prompt_bars.json lists no bar that carries files or dictation");
    for (const bar of bars) {
      const open = OPEN[bar.id];
      assert(open, `no driver for prompt bar "${bar.id}" (${bar.name}): add one to OPEN in demo_p_promptbars_1.mjs`);
      await load();
      const root = await open();
      results[bar.id] = {};
      if (bar.carries.includes("dictation")) results[bar.id].dictated = await dictate(bar, root);
      if (!bar.carries.includes("files")) continue;
      const plus = `${root} ${bar.ui.plus}`;
      await clearGates(); // a cold engine can raise a first-run gate late, over the menu
      await topmost(plus, `${bar.name}'s "+"`);
      const p = await box(plus);
      await page.mouse.click(p.x, p.y);
      await page.waitForSelector(".att-menu-opt[data-att-menu]", { visible: true, timeout: 5000 });
      const row = await page.$$eval(".att-menu-opt[data-att-menu]", (els) => {
        const e = els.find((x) => /Add files or photos/.test(x.textContent ?? ""));
        if (!e) return null;
        const r = e.getBoundingClientRect();
        const at = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
        return { x: r.left + r.width / 2, y: r.top + r.height / 2, top: !!at && e.contains(at) };
      });
      assert(row, `${bar.name}'s "+" menu has no "Add files or photos" row`);
      assert(row.top, `${bar.name}'s "Add files or photos" row is covered`);
      const [chooser] = await Promise.all([
        page.waitForFileChooser({ timeout: 10_000 }).catch(() => { throw new Error(`${bar.name}: "Add files or photos" opened no file chooser`); }),
        page.mouse.click(row.x, row.y),
      ]);
      await chooser.accept([pdfPath, pngPath]);
      const chip = await until(() => page.evaluate((sel, name) => {
        const c = [...document.querySelectorAll(`${sel} .att-chip`)].find((x) => x.querySelector(".att-name")?.textContent === name);
        return c ? { state: c.dataset.state, tip: c.getAttribute("data-tip") ?? "" } : null;
      }, `${root} ${bar.ui.files}`, PDF_NAME), (v) => !!v && v.state !== "staging", 30_000, `${bar.name}: the PDF's chip did not appear or settle`);
      assert(chip.state === "ready", `${bar.name}: the PDF was ${chip.state}: ${chip.tip.split("\n").pop()}`);
      assert(/Pages: 2/.test(chip.tip), `${bar.name}: the PDF chip does not report its 2 pages: ${chip.tip}`);
      await until(() => page.$$eval(`${root} ${bar.ui.images} img`, (n) => n.length), (n) => n >= 1, 5000, `${bar.name}: the PNG did not reach its image strip`);
      await page.mouse.move(2, 2); // no tooltip over the boxes
      await pause(300);
      if (process.env.LUCID_DEMO_SHOTS) await (await page.$(root))?.screenshot({ path: join(process.env.LUCID_DEMO_SHOTS, `promptbars-${bar.id}.png`) });
      if (root !== ".composer-wrap") {
        const bad = await page.evaluate(auditBoxes, root, MIN_GAP);
        assert(bad.length === 0, `${bar.name}: auditBoxes: ${bad.join(" | ")}`);
      }
      Object.assign(results[bar.id], { pdf: chip.state, pages: 2, image: true });
      if (laneId && (bar.id === "fleet-lane" || bar.id === "worlds-panel")) {
        // A lane's bar sends the file with the prompt, either way the bar chooses: sent (the user turn carries the PDF's
        // chip) or staged while the bar reads the lane as busy (the engine's queued prompt carries the file). The tray
        // empties.
        await page.click(`${root} ${bar.ui.input}`);
        await page.keyboard.type("Read the attached check and say how many pages it has");
        await page.keyboard.press("Enter");
        // A staged prompt can also be drained at once by the panel (the lane went idle): its turn then reads "[1 file]".
        const went = await until(async () => ({
          sent: await page.evaluate((sel, name) => [...document.querySelectorAll(`${sel} [data-lane-turn] .att-sent .att-name`)].some((n) => n.textContent === name), root, PDF_NAME),
          staged: ((await laneView(laneId))?.queued ?? []).some((q) => q.files === 1),
          drained: await page.evaluate((sel) => [...document.querySelectorAll(`${sel} [data-lane-turn]`)].some((t) => /\[[^\]]*1 file[^\]]*\]/.test(t.textContent ?? "")), root),
        }), (v) => v.sent || v.staged || v.drained, 15_000, `${bar.name}: the prompt went without its PDF (no chip on the sent turn, no file on a staged or drained prompt)`);
        await until(() => page.$$eval(`${root} ${bar.ui.files} .att-chip`, (n) => n.length), (n) => n === 0, 15_000, `${bar.name}: the PDF stayed on the bar after the send`);
        results[bar.id].sent = went.sent ? "sent with the file" : went.staged ? "staged with the file" : "staged with the file, then run";
      }
      if (laneId) { // done with this bar's lane: one lane on screen keeps the next bar's node clickable
        await api("/api/fleet/cancel", { laneId });
        await api("/api/fleet/remove", { laneId, force: true });
        lanes.splice(lanes.indexOf(laneId), 1);
      }
      laneId = null;
    }
    assert(errors.length === 0, `page errors: ${errors.join(" | ")}`);
    return results;
  } finally {
    page.off("pageerror", onError);
    stt.close();
    if (voice) await api("/api/voice-settings", { sttProvider: voice.sttProvider, sttUrl: voice.sttUrl ?? "" }).catch(() => {});
    rmSync(dir, { recursive: true, force: true });
    for (const id of lanes) await api("/api/fleet/remove", { laneId: id, force: true }).catch(() => {});
  }
}

async function main() {
  const browserURL = process.env.LUCID_DEMO_BROWSER_URL;
  const wsEndpoint = process.env.LUCID_DEMO_CDP_URL;
  const base = process.env.LUCID_DEMO_URL;
  if ((!browserURL && !wsEndpoint) || !base) {
    console.log("demo_p_promptbars_1: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to an isolated QA engine.");
    return;
  }
  assert(new URL(base).hostname === "127.0.0.1", "LUCID_DEMO_URL must be an isolated QA engine on 127.0.0.1");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ ...(wsEndpoint ? { browserWSEndpoint: wsEndpoint } : { browserURL }), defaultViewport: null });
  try {
    const page = (await browser.pages())[0] ?? (await browser.newPage());
    await page.setViewport({ width: 1400, height: 900 });
    const r = await verifyPromptBars(page, base);
    console.log(JSON.stringify(r, null, 2));
    console.log(`P-PROMPTBARS.1 passed: ${Object.keys(r).join(", ")} each took a PDF (read, 2 pages) and an image through their own "+", and dictated words into their own box.`);
  } finally {
    browser.disconnect();
  }
}

if (import.meta.url === `file://${process.argv[1]?.replace(/\\/g, "/")}` || process.argv[1]?.endsWith("demo_p_promptbars_1.mjs")) {
  main().catch((e) => { console.error(e?.stack ?? e); process.exit(1); });
}
