// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_coord_ui_1.mjs
//
// P-COORD.1 (ADR-0785): real-UI proof of the two coordinator surfaces, against an isolated QA engine:
//   1. Settings > Models & providers > Subagents (opened with a real click on its header): the worker depth row's
//      picker is the topmost element at its center, choosing 2 saves it (toast, the picker after its repaint, and the
//      engine's GET /api/coord/settings all say 2), auditBoxes is clean on the open card in both Settings layouts
//      (window and side panel), and the original depth is put back.
//   2. The fleet card badge: a QA lane runs the coordinator script (desktop/scripts/coord_demo/coord_demo.json), whose
//      coord steps call the engine's coord route for real as that lane, so two REAL worker lanes start in their own
//      worktrees. Each worker's card shows "worker of QA Coordinator, depth 1", topmost at its center, auditBoxes clean
//      on the card, in a wide (1600x1000) and a narrow (1100x800) window; the coordinator's own card has no badge.
//   3. Stopping the coordinator stops both workers (the engine's cascade, seen through /api/fleet/status).
// Every lane started is stopped and removed; the depth, Settings layout and Fleet home are restored.
//
// Setup (never a user's session):
//   QA_EXTRA_SCRIPTS=desktop/scripts/coord_demo bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7835
//   Chrome or Edge with --remote-debugging-port=9345 --user-data-dir=<fresh temp dir> on http://127.0.0.1:7835/,
//   past the first-run gates.
// Run: LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9345 LUCID_DEMO_URL=http://127.0.0.1:7835/ node desktop/scripts/demo_p_coord_ui_1.mjs

import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const SIZES = [{ name: "wide", width: 1600, height: 1000 }, { name: "narrow", width: 1100, height: 800 }];
const COORD_PROMPT = "[script coord-demo] Split the config work between two workers and report back.";
const COORD_NAME = "QA Coordinator";
const HOME_KEY = "lucid.fleetHome.v1";
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (c, m) => { if (!c) throw new Error(m); };

export async function verifyCoordUi(page) {
  const token = await page.$eval('meta[name="lucid-token"]', (m) => m.content);
  const api = (path, body) => page.evaluate(async (p, b, t) => {
    const r = await fetch(p, { method: b ? "POST" : "GET", headers: { "content-type": "application/json", "x-lucid-token": t }, ...(b ? { body: JSON.stringify(b) } : {}) });
    const j = await r.json();
    return j?.data ?? j;
  }, path, body ?? null, token);
  const until = async (read, what, ms = 20_000) => {
    for (const end = Date.now() + ms; ; await pause(200)) {
      const v = await read();
      if (v) return v;
      assert(Date.now() < end, what);
    }
  };
  const shown = (sel) => page.evaluate((s) => { const v = document.querySelector(s); if (!v || v.closest("[hidden]")) return false; const r = v.getBoundingClientRect(); return r.width > 0 && r.height > 0; }, sel);
  /** Is the element topmost at its own center? Returns what covers it otherwise. */
  const topmost = (sel) => page.evaluate((s) => {
    const n = document.querySelector(s);
    if (!n) return { ok: false, why: `no ${s}` };
    n.scrollIntoView({ block: "nearest" });
    const r = n.getBoundingClientRect();
    const at = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
    return { ok: !!at && (at === n || n.contains(at)), why: at ? `${at.tagName.toLowerCase()}.${String(at.className?.baseVal ?? at.className ?? "").split(" ")[0]}` : "nothing" };
  }, sel);
  const audit = async (rootSel, label) => {
    const found = await page.evaluate(auditBoxes, rootSel, MIN_GAP);
    assert(found.length === 0, `${label}: auditBoxes:\n${found.join("\n")}`);
  };
  const toast = (re) => page.evaluate((src) => [...document.querySelectorAll(".toast")].some((n) => new RegExp(src).test(n.textContent || "")), re.source);
  const dismissToasts = async () => { for (const b of await page.$$("#toasts .toast .h button")) await b.click().catch(() => {}); await pause(250); };

  const cdp = await page.target().createCDPSession();
  const savedHome = await page.evaluate((h) => localStorage.getItem(h), HOME_KEY);
  const startDepth = (await api("/api/coord/settings"))?.maxDepth;
  assert(Number.isInteger(startDepth), "GET /api/coord/settings did not answer a depth (is this engine built with P-COORD.1?)");
  const lanes = [];
  const results = [];
  let startLayout = null;
  try {
    await cdp.send("Emulation.setDeviceMetricsOverride", { width: SIZES[0].width, height: SIZES[0].height, deviceScaleFactor: 0, mobile: false });
    await pause(500);

    // ── 1. the worker depth row in the Subagents card ──
    const card = '#settings .set-body .set-coll[data-sec="subagents"]';
    const select = `${card} [data-coord-host] [data-coord-depth]`;
    if (!(await page.evaluate(() => document.body.classList.contains("set-open")))) await page.click('.rail-btn[data-rail="settings"]');
    await page.waitForSelector("#settings .set-nav-it", { visible: true, timeout: 5000 });
    startLayout = await page.$eval("#settings", (s) => s.dataset.layout);
    const pick = async (depth, label) => {
      const hit = await topmost(select);
      assert(hit.ok, `${label}: the depth picker is covered by ${hit.why}`);
      await page.focus(select);
      await page.select(select, String(depth));
      await until(() => toast(/Worker nesting depth saved/), `${label}: no "saved" toast after picking ${depth}`, 6000);
      await until(async () => (await api("/api/coord/settings"))?.maxDepth === depth, `${label}: the engine did not store depth ${depth}`, 6000);
      await until(() => page.$eval(select, (s, d) => !s.disabled && s.value === String(d), depth).catch(() => false), `${label}: the repainted picker does not show ${depth}`, 4000);
      await dismissToasts();
    };
    for (const want of ["window", "panel"]) {
      if (await page.$eval("#settings", (s) => s.dataset.layout) !== want) { await page.click("#setLayoutBtn"); await pause(450); }
      await page.click('#settings .set-nav-it[data-set-cat="models"]');
      await pause(450);
      await page.waitForSelector(card, { timeout: 5000 });
      if (!(await page.$eval(card, (c) => c.classList.contains("open")))) {
        await page.$eval(`${card} > .set-coll-h`, (h) => h.scrollIntoView({ block: "start" }));
        await page.click(`${card} > .set-coll-h`);
      }
      await until(() => shown(select), `${want}: the depth picker never showed`, 6000);
      const target = startDepth === 2 ? 3 : 2;
      await pick(target, `${want} layout`);
      await audit("#settings .set-body", `${want} layout, Subagents open`);
      await pick(startDepth, `${want} layout (restore)`);
      results.push({ settings: want, picked: target, restored: startDepth });
    }
    // The retired card is gone, and search still lands on the setting: close Subagents with a real click, search
    // "nesting depth", click the hit; it opens Subagents expanded with the picker on screen (UX checklist items 1, 2).
    assert(!(await page.$('#setBody [data-sec="coordWorkers"]')), "the retired Coordinator workers card is still rendered");
    if (await page.$eval(card, (c) => c.classList.contains("open"))) {
      await page.$eval(`${card} > .set-coll-h`, (h) => h.scrollIntoView({ block: "start" }));
      await page.click(`${card} > .set-coll-h`);
      await until(async () => !(await shown(select)), "the Subagents header click did not close the card", 4000);
    }
    await page.click("#setSearch", { clickCount: 3 });
    await page.keyboard.type("nesting depth");
    const hitSel = '#setNav [data-set-jump="subagents"]';
    await page.waitForSelector(hitSel, { visible: true, timeout: 4000 });
    const hitTop = await topmost(hitSel);
    assert(hitTop.ok, `the "nesting depth" search hit is covered by ${hitTop.why}`);
    await page.click(hitSel);
    await until(() => page.$eval(card, (c) => c.classList.contains("open")).catch(() => false), "the search hit did not open Subagents", 4000);
    await until(() => shown(select), "the search hit did not show the depth picker", 6000);
    results.push({ search: "nesting depth -> Subagents, open" });
    if (await page.$eval("#settings", (s) => s.dataset.layout) !== startLayout) await page.click("#setLayoutBtn");
    await page.keyboard.press("Escape");
    await pause(400);

    // ── 2. real workers and their badges ──
    const ws = (await api("/api/workspace"))?.current;
    assert(ws, "the QA engine reports no workspace");
    let sp = null;
    for (const end = Date.now() + 180_000; ;) {
      sp = await api("/api/fleet/spawn", { cwd: ws, name: COORD_NAME });
      if (sp?.ok !== false || !/has been at \d+%/.test(sp?.reason ?? "") || Date.now() > end) break;
      await pause(5000);
    }
    const coordId = sp?.lane?.id;
    assert(coordId, `the coordinator lane did not spawn (${JSON.stringify(sp).slice(0, 200)})`);
    lanes.push(coordId);
    const status = async () => (await api("/api/fleet/status"))?.lanes ?? [];
    await until(async () => (await status()).some((l) => l.id === coordId && !["starting"].includes(l.status)), "the coordinator lane never started", 60_000);
    await page.evaluate((id, text, t) => {
      window.__coordPrompt = fetch("/api/fleet/prompt", { method: "POST", headers: { "content-type": "application/json", "x-lucid-token": t }, body: JSON.stringify({ laneId: id, text }) }).then((r) => r.text()).catch((e) => `failed: ${String(e)}`);
    }, coordId, COORD_PROMPT, token);
    const workers = await until(async () => {
      const ws2 = (await status()).filter((l) => l.coord?.parent === coordId);
      return ws2.length >= 2 ? ws2 : null;
    }, "the coordinator's script did not start two workers through the coord route", 120_000);
    for (const w of workers) {
      lanes.push(w.id);
      assert(w.coord.depth === 1 && w.coord.parentName === COORD_NAME, `worker ${w.id} carries ${JSON.stringify(w.coord)}`);
      assert(/\.lucid-worktrees[\\/]/.test(w.cwd), `worker ${w.id} does not run in its own worktree (${w.cwd})`);
    }
    // The coordinator's turn waits for both workers, lists their branches and ends.
    await until(async () => (await status()).find((l) => l.id === coordId)?.status === "done", "the coordinator's turn never finished", 150_000);
    // The prompt answers NDJSON lane events; the script says this only after its coord_wait and coord_branches returned.
    const said = String(await page.evaluate(() => window.__coordPrompt)).split("\n").map((l) => { try { const e = JSON.parse(l); return e.type === "token" ? e.text : ""; } catch { return ""; } }).join("");
    assert(/Both workers reported back/.test(said), `the coordinator's turn did not finish its script: ${said.slice(-300)}`);

    if (!(await shown("#fleetGrid"))) {
      await page.evaluate((k) => localStorage.setItem(k, "grid"), HOME_KEY);
      await page.$eval("#ctFleet", (b) => b.click());
    }
    await until(() => shown("#fleetGrid"), "the Fleet button did not open the grid", 6000);
    for (const size of SIZES) {
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 0, mobile: false });
      await pause(700);
      for (const w of workers) {
        const cardSel = `#fleetGrid .fleet-card[data-lane="${w.id}"]`;
        const badge = `${cardSel} [data-coord-badge]`;
        await until(() => shown(badge), `${size.name}: worker ${w.id} shows no badge`, 10_000);
        const text = await page.$eval(badge, (b) => b.textContent);
        assert(text === `worker of ${COORD_NAME}, depth 1`, `${size.name}: badge says "${text}"`);
        const hit = await topmost(badge);
        assert(hit.ok, `${size.name}: worker ${w.id}'s badge is covered by ${hit.why}`);
        const oneLine = await page.$eval(badge, (b) => b.scrollWidth <= b.clientWidth + 1 || getComputedStyle(b).textOverflow === "ellipsis");
        assert(oneLine, `${size.name}: the badge wraps instead of ellipsizing`);
        await audit(cardSel, `${size.name} worker card ${w.id}`);
      }
      assert(!(await shown(`#fleetGrid .fleet-card[data-lane="${coordId}"] [data-coord-badge]`)), `${size.name}: the coordinator's own card shows a worker badge`);
      results.push({ fleet: size.name, badges: workers.length });
    }

    // ── 3. the cascade ──
    await api("/api/fleet/stop", { laneId: coordId });
    await until(async () => { const s = await status(); return workers.every((w) => s.find((l) => l.id === w.id)?.status === "stopped"); }, "stopping the coordinator did not stop its workers", 15_000);
    results.push({ cascade: `${workers.length} workers stopped with their coordinator` });
  } finally {
    for (const id of lanes) { await api("/api/fleet/stop", { laneId: id }).catch(() => {}); await api("/api/fleet/remove", { laneId: id, force: true }).catch(() => {}); }
    if (Number.isInteger(startDepth)) await api("/api/coord/settings", { maxDepth: startDepth }).catch(() => {});
    if (await shown("#fleetGrid").catch(() => false)) await page.$eval("#ctFleet", (b) => b.click()).catch(() => {});
    if (startLayout && await page.$eval("#settings", (s) => s.dataset.layout).catch(() => startLayout) !== startLayout) await page.click("#setLayoutBtn").catch(() => {});
    await page.evaluate((h, v) => { if (v === null) localStorage.removeItem(h); else localStorage.setItem(h, v); }, HOME_KEY, savedHome).catch(() => {});
    await cdp.send("Emulation.clearDeviceMetricsOverride").catch(() => {});
    await cdp.detach().catch(() => {});
  }
  return results;
}

if (import.meta.main || (typeof process !== "undefined" && process.argv[1]?.endsWith("demo_p_coord_ui_1.mjs"))) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const browserURL = process.env.LUCID_DEMO_BROWSER_URL;
  const url = process.env.LUCID_DEMO_URL;
  if ((!endpoint && !browserURL) || !url) throw new Error("Set LUCID_DEMO_CDP_URL (or LUCID_DEMO_BROWSER_URL) and LUCID_DEMO_URL.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ ...(endpoint ? { browserWSEndpoint: endpoint } : { browserURL }), defaultViewport: null, protocolTimeout: 180_000 });
  try {
    const page = (await browser.pages()).find((p) => p.url().startsWith(url));
    if (!page) throw new Error(`No page at ${url}`);
    console.log(JSON.stringify(await verifyCoordUi(page), null, 2));
    console.log("P-COORD.1 UI passed: the worker depth picker in Settings > Subagents saves in both Settings layouts and search lands on it, real worker lanes show \"worker of <coordinator>, depth 1\" on their cards wide and narrow, and stopping the coordinator stops them.");
  } finally { await browser.disconnect(); }
}
