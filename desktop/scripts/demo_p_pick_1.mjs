// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_pick_1.mjs
//
// P-PICK.1 (ADR-0786): real-UI proof of Pick element in the Preview panel, with real mouse and keyboard input against an
// isolated QA engine, wide (1600x1000) and narrow (1100x800):
//   1. a local fixture page opens in the Preview; the Pick button in the panel header is topmost at its center and
//      arms pick mode (aria-pressed, the hint shows); auditBoxes passes on the header;
//   2. hovering an element in the page draws the highlight box over exactly that element with a tag/class label, while
//      document.elementFromPoint at the element still hits the preview frame (the layer never takes the pointer);
//   3. a click picks it: the page's own click handler does NOT run, the card shows the expected unique selector, its
//      Attach button is topmost, auditBoxes passes on the card; a note is typed and Attach puts a chip on the main
//      composer labeled with that selector (staged and scanned: state "ready");
//   4. a second pick in the same session (multiple picks before sending), Esc stops picking, Ctrl+Shift+C arms it
//      again and Esc stops it; at the narrow size a third element is picked;
//   5. Send: the prompt the agent received (the scripted fake agent's session transcript) carries every pick's
//      selector and the note INSIDE UNTRUSTED_CONTENT_START/END, and the trusted header lines carry only LUCID's own
//      file names, never page text.
// Stills: out/demo-p-pick-1/<size>-*.png.
//
// Setup (never a user's session): bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7836, a disposable Chrome/Edge with
// --remote-debugging-port=9346 --user-data-dir=<fresh temp dir>.
// Run: LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9346 LUCID_DEMO_URL=http://127.0.0.1:7836/ node desktop/scripts/demo_p_pick_1.mjs
// The QA engine's root defaults to <tmp>/lucid-qa-fleet-<port> (start_qa_fleet.mjs); LUCID_DEMO_QA_ROOT overrides it.

import { existsSync, mkdirSync, readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const SIZES = [{ name: "wide", width: 1600, height: 1000 }, { name: "narrow", width: 1100, height: 800 }];
const OUT = "out/demo-p-pick-1";
const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], .toast .h button[aria-label^=dismiss i]";
const NOTE = "Make this the primary call to action";
// What to pick at each size: a query to find it in the page, the label the highlight shows, the selector LUCID must emit.
const PICKS = {
  wide: [
    { find: ".buy-now", label: "button.cta.buy-now", selector: "button.buy-now", note: NOTE },
    { find: "ul > li:nth-child(2)", label: "li", selector: "li:nth-of-type(2)", note: "" },
  ],
  narrow: [
    { find: "main > section:first-of-type > h2", label: "h2", selector: "section:nth-of-type(1) > h2", note: "" },
  ],
};
const FIXTURE = `<!doctype html>
<html><head><meta charset="utf-8"><title>Pick fixture</title>
<style>
body{font:16px system-ui,sans-serif;margin:24px;color:#1b1f2a;background:#fff}
.card{border:1px solid #c9ced8;border-radius:8px;padding:12px 16px;margin:10px 0;max-width:420px}
.cta{background:#2457ff;color:#fff;border:0;border-radius:6px;padding:8px 14px;font-weight:600}
ul{max-width:420px}
</style></head>
<body>
<header id="top"><h1 id="title">Plans</h1></header>
<main>
  <section class="card"><h2>Basic</h2><p>For one person.</p><button class="cta">Choose</button></section>
  <section class="card featured"><h2>Team</h2><p>For small teams.</p><button class="cta buy-now">Choose</button></section>
  <ul><li>One</li><li>Two</li><li>Three</li></ul>
</main>
<script>document.querySelector('.buy-now').addEventListener('click',function(){document.getElementById('title').textContent='Bought';});</script>
</body></html>
`;

const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (c, m) => { if (!c) throw new Error(m); };

export async function verifyPick(page, qaRoot) {
  mkdirSync(OUT, { recursive: true });
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e?.message ?? e)));
  const until = async (read, what, ms = 20_000) => {
    for (const end = Date.now() + ms; ; await pause(150)) {
      const v = await read();
      if (v) return v;
      assert(Date.now() < end, typeof what === "function" ? await what() : what);
    }
  };
  const shot = (label, name) => page.screenshot({ path: `${OUT}/${label}-${name}.png` });
  const clearGates = async () => {
    for (let n = 0, idle = 0; n < 50 && idle < 6; n++) {
      const t = await page.evaluate((s) => {
        for (const g of document.querySelectorAll(s)) { const r = g.getBoundingClientRect(); if (!r.width || !r.height || g.disabled) continue; const x = r.left + r.width / 2, y = r.top + r.height / 2; if (g.contains(document.elementFromPoint(x, y))) return { x, y }; }
        return null;
      }, GATES);
      if (!t) { idle++; await pause(250); continue; }
      idle = 0; await page.mouse.click(t.x, t.y); await pause(350);
    }
  };
  // The center of `sel` and whether it is the topmost thing there (what the user can actually click).
  const hit = (sel) => page.evaluate((s) => {
    const n = document.querySelector(s);
    if (!n || n.closest("[hidden]")) return null;
    const r = n.getBoundingClientRect();
    if (!r.width || !r.height) return null;
    const x = r.left + r.width / 2, y = r.top + r.height / 2;
    const at = document.elementFromPoint(x, y);
    return { x, y, top: !!at && n.contains(at), at: at ? `${at.tagName.toLowerCase()}${at.id ? `#${at.id}` : ""}.${String(at.className?.baseVal ?? at.className ?? "").split(" ")[0]}` : "none" };
  }, sel);
  const clickTop = async (sel, what) => {
    await clearGates();
    const h = await until(() => hit(sel), `${what}: ${sel} is not on screen`, 8000);
    assert(h.top, `${what}: ${sel} is covered at its center by ${h.at}`);
    await page.mouse.click(h.x, h.y);
  };
  const audit = async (root, what) => {
    const out = await page.evaluate(auditBoxes, root, MIN_GAP);
    assert(out.length === 0, `${what}: auditBoxes on ${root}:\n${out.join("\n")}`);
  };
  const pickState = () => page.evaluate(() => {
    const b = document.querySelector("#prevPick");
    const layer = document.querySelector("#prevPickLayer");
    return { pressed: b?.getAttribute("aria-pressed") === "true", layer: !!layer && !layer.hidden };
  });
  const previewFrame = () => until(async () => {
    for (const f of page.frames()) {
      if (!f.url().includes("/api/preview/serve")) continue;
      if (await f.evaluate(() => !!document.querySelector(".buy-now")).catch(() => false)) return f;
    }
    return null;
  }, "the fixture page never loaded in the Preview", 20_000);
  // An element of the page in window coordinates, through the preview's own scale (Fit, zoom).
  const inWindow = async (frame, find) => {
    const r = await frame.evaluate((s) => {
      const e = document.querySelector(s);
      if (!e) return null;
      e.scrollIntoView({ block: "center" });
      const b = e.getBoundingClientRect();
      return { x: b.left, y: b.top, w: b.width, h: b.height };
    }, find);
    assert(r, `no ${find} in the fixture page`);
    const g = await page.evaluate(() => {
      const f = document.querySelector("#prevFrame");
      const b = f.getBoundingClientRect();
      return { left: b.left, top: b.top, width: b.width, offsetWidth: f.offsetWidth, clientLeft: f.clientLeft, clientTop: f.clientTop };
    });
    const s = g.offsetWidth ? g.width / g.offsetWidth : 1;
    return { x: g.left + (g.clientLeft + r.x) * s, y: g.top + (g.clientTop + r.y) * s, w: r.w * s, h: r.h * s };
  };
  const chips = () => page.evaluate(() => [...document.querySelectorAll("#composerFiles .att-chip")].map((c) => ({
    name: c.querySelector(".att-name")?.textContent ?? "", state: c.dataset.state ?? "", tip: c.getAttribute("data-tip") ?? "",
  })));

  const doPick = async (label, frame, p) => {
    await clearGates(); // a toast over the panel would take the pointer
    const t = await inWindow(frame, p.find);
    const cx = t.x + t.w / 2, cy = t.y + t.h / 2;
    await page.mouse.move(cx - 30, cy - 20);
    await page.mouse.move(cx, cy, { steps: 6 });
    // 2. the highlight sits on the element, labeled, and the frame (not the layer) is what the pointer hits
    let last = null;
    await until(async () => {
      last = await page.evaluate(() => {
        const b = document.querySelector("#prevPickLayer .pick-box");
        const tag = document.querySelector("#prevPickLayer .pick-tag");
        if (!b || b.hidden || !tag || tag.hidden) return null;
        const r = b.getBoundingClientRect();
        return { x: r.left, y: r.top, w: r.width, h: r.height, label: tag.textContent ?? "" };
      });
      return !!last && last.label.startsWith(`${p.label} `)
        && Math.abs(last.x - t.x) <= 3 && Math.abs(last.y - t.y) <= 3 && Math.abs(last.w - t.w) <= 3 && Math.abs(last.h - t.h) <= 3;
    }, () => `${label}: the highlight is not on ${p.find} ${JSON.stringify(t)} labeled "${p.label}" (last: ${JSON.stringify(last)})`, 6000);
    const under = await page.evaluate((x, y) => document.elementFromPoint(x, y)?.id ?? "", cx, cy);
    assert(under === "prevFrame", `${label}: the pointer at ${p.find} hits #${under}, not the preview frame`);
    await shot(label, `hover-${p.selector.replace(/[^a-z0-9]+/gi, "_")}`);
    // 3. a real click picks it
    await page.mouse.down();
    await page.mouse.up();
    const card = await until(() => page.evaluate(() => {
      const c = document.querySelector("#prevPickLayer .pick-card");
      return c ? { sel: c.querySelector(".pick-card-sel")?.textContent ?? "", title: c.querySelector(".pick-card-title")?.textContent ?? "", focus: document.activeElement?.classList.contains("pick-card-note") ?? false } : null;
    }), `${label}: clicking ${p.find} opened no card`, 8000);
    assert(card.sel === p.selector, `${label}: the card's selector is "${card.sel}", expected "${p.selector}"`);
    assert(card.title === "Picked element", `${label}: the card says "${card.title}" (the selector was not confirmed unique)`);
    assert(card.focus, `${label}: the note field does not have focus`);
    assert(await frame.evaluate(() => document.getElementById("title")?.textContent === "Plans"), `${label}: the page's own click handler ran during the pick`);
    const go = await until(() => hit("#prevPickLayer [data-pick-attach]"), `${label}: no Attach button`, 4000);
    assert(go.top, `${label}: the card's Attach button is covered by ${go.at}`);
    await audit("#prevPickLayer .pick-card", `${label} card`);
    if (p.note) await page.keyboard.type(p.note);
    await shot(label, `card-${p.selector.replace(/[^a-z0-9]+/gi, "_")}`);
    await page.mouse.click(go.x, go.y);
    const chip = await until(async () => (await chips()).find((c) => c.name === p.selector && c.state !== "staging") ?? null,
      async () => `${label}: no composer chip labeled ${p.selector} (chips: ${JSON.stringify(await chips())})`, 30_000);
    assert(chip.state === "ready", `${label}: the ${p.selector} chip is ${chip.state}: ${chip.tip}`);
    assert(/File: picked-element-\d+\.md/.test(chip.tip), `${label}: the chip's tooltip does not name LUCID's file (${chip.tip})`);
    const chipHit = await hit(`#composerFiles .att-chip[aria-label^="${p.selector.replace(/\\/g, "\\\\").replace(/"/g, '\\"')},"]`);
    assert(chipHit?.top, `${label}: the ${p.selector} chip is covered (${JSON.stringify(chipHit)})`);
    assert((await pickState()).pressed, `${label}: picking stopped after Attach (it should stay on for more picks)`);
  };

  const cdp = await page.target().createCDPSession();
  const results = [];
  const picked = [];
  try {
    // The fixture lives in the QA engine's throwaway root, never in a user folder.
    mkdirSync(join(qaRoot, "pick-demo"), { recursive: true });
    const fixture = join(qaRoot, "pick-demo", "pick-fixture.html");
    writeFileSync(fixture, FIXTURE);
    await page.reload({ waitUntil: "domcontentloaded" });
    await page.waitForSelector("#input", { timeout: 60_000 });
    for (const size of SIZES) {
      const label = size.name;
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 0, mobile: false });
      await pause(700);
      await clearGates();
      // 1. open the fixture in the Preview (once), arm Pick with the real button
      if (await page.evaluate(() => document.querySelector("#preview")?.hidden !== false)) await clickTop('.rail-btn[data-rail="preview"]', `${label} preview rail`);
      await until(() => page.evaluate(() => document.querySelector("#preview")?.hidden === false), `${label}: the Preview panel did not open`, 6000);
      if (!picked.length) {
        await clickTop("#prevPath", `${label} path field`);
        await page.keyboard.down("Control"); await page.keyboard.press("KeyA"); await page.keyboard.up("Control");
        await page.keyboard.type(fixture);
        await page.keyboard.press("Enter");
      }
      const frame = await previewFrame();
      await pause(600);
      await audit("#preview .set-head", `${label} preview header`);
      // The header stays one row with the Pick button in it, and Close is still reachable (P-PREVIEW.20).
      const head = await page.evaluate(() => {
        const panel = document.querySelector("#preview").getBoundingClientRect();
        const mids = [...document.querySelectorAll("#preview .set-head .kg-tools > button")].filter((b) => !b.hidden).map((b) => { const r = b.getBoundingClientRect(); return r.top + r.height / 2; });
        const pick = document.querySelector("#prevPick").getBoundingClientRect();
        return { rows: Math.max(...mids) - Math.min(...mids) < 8 ? 1 : 2, inside: pick.left >= panel.left && pick.right <= panel.right };
      });
      assert(head.rows === 1 && head.inside, `${label}: the Preview header wrapped or pushed Pick out of the panel (${JSON.stringify(head)})`);
      const close = await hit("#prevClose");
      assert(close?.top, `${label}: the Preview's Close button is covered or off screen (${JSON.stringify(close)})`);
      await clickTop("#prevPick", `${label} Pick button`);
      await until(async () => { const s = await pickState(); return s.pressed && s.layer; }, `${label}: the Pick button did not arm pick mode`, 5000);
      const hintHit = await hit("#prevPickLayer .pick-hint");
      assert(hintHit, `${label}: the pick hint is not showing`);
      await shot(label, "armed");
      for (const p of PICKS[label]) { await doPick(label, frame, p); picked.push(p); }
      // 4. Esc stops; the shortcut arms again; Esc stops again
      await page.keyboard.press("Escape");
      await until(async () => { const s = await pickState(); return !s.pressed && !s.layer; }, `${label}: Esc did not stop picking`, 3000);
      if (label === "wide") {
        await page.keyboard.down("Control"); await page.keyboard.down("Shift"); await page.keyboard.press("KeyC"); await page.keyboard.up("Shift"); await page.keyboard.up("Control");
        await until(async () => (await pickState()).pressed, `${label}: Ctrl+Shift+C did not arm pick mode`, 3000);
        await page.keyboard.press("Escape");
        await until(async () => !(await pickState()).pressed, `${label}: Esc did not stop picking after the shortcut`, 3000);
      }
      await shot(label, "picked");
      results.push({ size: label, picks: PICKS[label].map((p) => p.selector), chips: (await chips()).map((c) => `${c.name} (${c.state})`) });
    }

    // 5. send, then read what the agent was given
    const all = await chips();
    for (const p of picked) assert(all.some((c) => c.name === p.selector && c.state === "ready"), `the ${p.selector} chip is gone before Send`);
    const sentAt = Date.now();
    await clickTop("#input", "composer");
    await page.keyboard.type("Review the elements I picked in the preview.");
    await page.keyboard.press("Enter");
    const sessions = join(qaRoot, "home", ".omp", "agent", "sessions");
    const prompt = await until(() => latestUserPrompt(sessions, sentAt), `no prompt with the picked elements reached the agent (looked in ${sessions})`, 30_000);
    for (const p of picked) {
      const at = prompt.indexOf(`Selector: \`${p.selector}\``);
      assert(at >= 0, `the prompt does not carry ${p.selector}`);
      assertFenced(prompt, at, p.selector);
      if (p.note) assertFenced(prompt, prompt.indexOf(p.note), "the note");
    }
    const headers = prompt.split("\n").filter((l) => l.startsWith("[Attached file"));
    assert(headers.length >= picked.length, `expected ${picked.length} attached-file headers, found ${headers.length}`);
    for (const line of headers) {
      assert(/"picked-element-\d+\.md"/.test(line), `an attached-file header does not name LUCID's file: ${line}`);
      for (const p of picked) assert(!line.includes(p.selector), `page text leaked into a trusted header line: ${line}`);
    }
    await until(async () => (await chips()).length === 0, "the composer chips did not clear after Send", 8000);
    await shot("wide", "sent");
    results.push({ sent: true, fencedSelectors: picked.map((p) => p.selector), headers: headers.length });
    assert(errors.length === 0, `page errors:\n${errors.join("\n")}`);
  } finally {
    await page.keyboard.press("Escape").catch(() => {});
    await cdp.send("Emulation.clearDeviceMetricsOverride").catch(() => {});
    await cdp.detach().catch(() => {});
  }
  return results;
}

/** `at` (a position in the prompt) lies inside one UNTRUSTED_CONTENT_START/END envelope. */
function assertFenced(prompt, at, what) {
  assert(at >= 0, `the prompt does not carry ${what}`);
  const start = prompt.lastIndexOf("UNTRUSTED_CONTENT_START", at);
  const endBefore = prompt.lastIndexOf("UNTRUSTED_CONTENT_END", at);
  const endAfter = prompt.indexOf("UNTRUSTED_CONTENT_END", at);
  assert(start >= 0 && endBefore < start && endAfter > at, `${what} is not inside the untrusted delimiters (start ${start}, end before ${endBefore}, end after ${endAfter})`);
}

/** The newest user prompt (written after `since`) in the fake agent's session transcripts that carries a pick. */
function latestUserPrompt(dir, since) {
  if (!existsSync(dir)) return null;
  const files = [];
  const walk = (d) => {
    for (const n of readdirSync(d, { withFileTypes: true })) {
      const p = join(d, n.name);
      if (n.isDirectory()) walk(p);
      else if (n.name.endsWith(".jsonl") && statSync(p).mtimeMs >= since - 1000) files.push(p);
    }
  };
  walk(dir);
  let best = null;
  for (const f of files) {
    for (const line of readFileSync(f, "utf8").split("\n")) {
      let o;
      try { o = JSON.parse(line); } catch { continue; }
      const m = o?.message;
      if (o?.type !== "message" || m?.role !== "user" || !Array.isArray(m.content)) continue;
      const text = m.content.map((c) => (typeof c?.text === "string" ? c.text : "")).join("");
      if (text.includes("picked-element-") && Date.parse(o.timestamp ?? "") >= since - 1000) best = text;
    }
  }
  return best;
}

if (import.meta.main || (typeof process !== "undefined" && process.argv[1]?.endsWith("demo_p_pick_1.mjs"))) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const browserURL = process.env.LUCID_DEMO_BROWSER_URL;
  const url = process.env.LUCID_DEMO_URL;
  if ((!endpoint && !browserURL) || !url) throw new Error("Set LUCID_DEMO_CDP_URL (or LUCID_DEMO_BROWSER_URL) and LUCID_DEMO_URL.");
  const qaRoot = process.env.LUCID_DEMO_QA_ROOT || join(tmpdir(), `lucid-qa-fleet-${new URL(url).port}`);
  if (!existsSync(join(qaRoot, "fleet.json"))) throw new Error(`No QA engine root at ${qaRoot} (start one with bun desktop/scripts/fleet_demo/start_qa_fleet.mjs <port>, or set LUCID_DEMO_QA_ROOT).`);
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ ...(endpoint ? { browserWSEndpoint: endpoint } : { browserURL }), defaultViewport: null, protocolTimeout: 120_000 });
  try {
    let page = (await browser.pages()).find((p) => p.url().startsWith(url));
    if (!page) {
      page = await browser.newPage();
      await page.goto(url, { waitUntil: "domcontentloaded" });
    }
    console.log(JSON.stringify(await verifyPick(page, qaRoot), null, 2));
    console.log("P-PICK.1 passed: Pick arms from the button and Ctrl+Shift+C, the highlight follows the element without taking the pointer, a click picks without pressing the page's button, each pick lands on the composer as a chip named by its selector, Esc stops, and the sent prompt carries every pick inside the untrusted delimiters, wide and narrow.");
  } finally { await browser.disconnect(); }
}
