// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_attn_1.mjs
//
// P-ATTN.1 (ADR-0781): real-browser proof of the "Needs you" bell (renderer/attention_bell.ts) against an isolated QA
// engine with the scripted fake agent. Two lanes are spawned on the QA workspace; each comes up into awaiting-input.
// In a wide (1600x1000) and a narrow (1100x800) window:
//   1. the bell (#tbAttn) counts both open items, and document.elementFromPoint at its center hits the bell;
//   2. a real click opens the dropdown with one row per lane ("Waiting on you"), every row topmost at its center, and
//      auditBoxes passes on the dropdown; Esc closes it.
// Once (wide): a real click on the first lane's row attaches the composer to that lane (the engine reports it promoted,
// the composer shows its name), and the count drops by one, in the bell and in /api/attention. Then Settings ->
// Appearance -> Notifications: a real click turns "Finished" off, /api/attention carries the saved setting, auditBoxes
// passes on the card, and the switch is put back.
//
// Setup (an isolated QA engine and browser, never a user's session):
//   bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7831
//   chrome --remote-debugging-port=9341 --user-data-dir=<fresh temp dir> http://127.0.0.1:7831/   (past the first-run gates)
// Run: LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9341 LUCID_DEMO_URL=http://127.0.0.1:7831/ node desktop/scripts/demo_p_attn_1.mjs
// The QA root defaults to <tmp>/lucid-qa-fleet-<port> (fleet.json); LUCID_DEMO_QA_ROOT overrides it.

import { readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const SIZES = [{ name: "wide", width: 1600, height: 1000 }, { name: "narrow", width: 1100, height: 800 }];
const pause = (ms) => new Promise((r) => setTimeout(r, ms));

export async function verifyAttention(page, opts = {}) {
  const assert = (c, m) => { if (!c) throw new Error(m); };
  const base = new URL(page.url()).origin + "/";
  const port = new URL(base).port;
  const fleet = JSON.parse(readFileSync(join(opts.qaRoot ?? process.env.LUCID_DEMO_QA_ROOT ?? join(tmpdir(), `lucid-qa-fleet-${port}`), "fleet.json"), "utf8"));
  const token = await page.$eval('meta[name="lucid-token"]', (m) => m.content);
  const headers = { "x-lucid-token": token, "content-type": "application/json" };
  const api = async (path, body) => {
    const res = await fetch(new URL(path, base), body === undefined ? { headers } : { method: "POST", headers, body: JSON.stringify(body) });
    const j = await res.json();
    return j?.data ?? j;
  };
  const results = [];
  const spawned = [];
  const cdp = await page.target().createCDPSession();

  const topmost = (sel) => page.$eval(sel, (n) => { const b = n.getBoundingClientRect(); return b.width > 0 && n.contains(document.elementFromPoint(b.left + b.width / 2, b.top + b.height / 2)); });
  const center = (sel) => page.$eval(sel, (n) => { const b = n.getBoundingClientRect(); return { x: b.left + b.width / 2, y: b.top + b.height / 2, w: b.width }; });
  const dismissToasts = async () => {
    await page.evaluate(() => {
      for (const t of document.querySelectorAll("#toasts .toast")) {
        const btns = [...t.querySelectorAll("button")];
        const x = t.querySelector(".h button, .toast-x, [aria-label='close' i], [aria-label='dismiss' i]") ?? btns.find((b) => /^(Not now|Got it|Dismiss|OK|Close)$/i.test(b.textContent.trim()));
        x?.click();
      }
    });
    await pause(300);
  };
  const clickReal = async (sel, what) => {
    if (!(await topmost(sel))) await dismissToasts();
    const c = await center(sel);
    assert(c.w > 0, `${what} is not visible`);
    assert(await topmost(sel), `${what} is covered (elementFromPoint at its center hits something else)`);
    await page.mouse.click(c.x, c.y);
  };
  const audit = async (sel, where) => {
    const found = await page.evaluate(auditBoxes, sel, MIN_GAP);
    assert(found.length === 0, `${where} spacing: ${found.join("; ")}`);
  };
  const bellCount = () => page.$eval("#tbAttn .attn-count", (c) => (c.hidden ? 0 : Number(c.textContent)));
  const waitFor = async (fn, what, ms = 20000) => {
    for (const deadline = Date.now() + ms; Date.now() < deadline; await pause(400)) if (await fn()) return;
    throw new Error(`timed out: ${what}`);
  };
  const popOpen = () => page.evaluate(() => !!document.querySelector(".popover.attn-pop.show"));
  const rows = () => page.$$eval(".attn-pop [data-attn-lane]", (rs) => rs.map((r) => ({
    lane: r.dataset.attnLane, name: r.querySelector(".nm")?.textContent ?? "", what: r.querySelector(".id")?.textContent ?? "",
    top: (() => { const b = r.getBoundingClientRect(); return r.contains(document.elementFromPoint(b.left + b.width / 2, b.top + b.height / 2)); })(),
  })));

  try {
    // ── a clean inbox and two lanes coming up into awaiting-input ──
    await api("/api/attention/ack", { all: true });
    // An empty inbox: the bell takes no title bar space (hidden, still in the DOM), like the Skills chip.
    await page.evaluate(() => window.dispatchEvent(new Event("focus")));
    await waitFor(() => page.$eval("#tbAttn", (b) => b.hidden && b.getBoundingClientRect().width === 0), "the bell is hidden while nothing needs you");
    results.push({ step: "bell hidden when the inbox is empty" });
    for (const name of ["Attn Alpha", "Attn Beta"]) {
      const r = await api("/api/fleet/spawn", { cwd: fleet.workspace, name });
      assert(r?.ok && r.lane?.id, `spawn ${name} refused: ${r?.reason ?? JSON.stringify(r)}`);
      spawned.push({ id: r.lane.id, name });
    }
    await waitFor(async () => {
      const s = await api("/api/fleet/status");
      return spawned.every((l) => s?.lanes?.find((x) => x.id === l.id)?.status === "awaiting-input");
    }, "both lanes in awaiting-input");
    await waitFor(async () => {
      const a = await api("/api/attention");
      return spawned.every((l) => a?.items?.some((i) => i.lane_id === l.id && i.kind === "needs-input"));
    }, "the engine inbox lists both lanes as needs-input");
    await waitFor(() => page.$eval("#tbAttn", (b) => !b.hidden && b.getBoundingClientRect().width > 0), "the bell appears once an agent needs you");

    for (const size of SIZES) {
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 0, mobile: false });
      await pause(500);
      const entry = { layout: size.name };
      await waitFor(async () => (await bellCount()) >= 2, `${size.name}: the bell counts 2`);
      entry.count = await bellCount();
      assert(entry.count === 2, `${size.name}: the bell counts ${entry.count}, expected 2`);
      assert(await topmost("#tbAttn"), `${size.name}: the bell is covered at its center`);
      await clickReal("#tbAttn", `${size.name}: the bell`);
      await waitFor(popOpen, `${size.name}: the dropdown opens`, 3000);
      await pause(250); // the open animation settles before measuring
      const rs = await rows();
      for (const l of spawned) {
        const row = rs.find((r) => r.lane === l.id);
        assert(row, `${size.name}: no dropdown row for ${l.name}`);
        assert(row.name === l.name, `${size.name}: the row names "${row.name}", expected "${l.name}"`);
        assert(row.what.startsWith("Waiting on you"), `${size.name}: the row says "${row.what}", expected "Waiting on you"`);
        assert(row.top, `${size.name}: the row for ${l.name} is covered at its center`);
      }
      await audit(".popover.attn-pop", `${size.name} dropdown`);
      entry.rows = rs.map((r) => `${r.name}: ${r.what}`);
      await page.keyboard.press("Escape");
      await waitFor(async () => !(await popOpen()), `${size.name}: Esc closes the dropdown`, 3000);
      results.push(entry);
    }

    // ── choosing an item opens the lane and drops the count ──
    await cdp.send("Emulation.setDeviceMetricsOverride", { width: 1600, height: 1000, deviceScaleFactor: 0, mobile: false });
    await pause(400);
    const first = spawned[0];
    await clickReal("#tbAttn", "the bell");
    await waitFor(popOpen, "the dropdown opens", 3000);
    await pause(250);
    await clickReal(`.attn-pop [data-attn-lane="${first.id}"]`, `the row for ${first.name}`);
    await waitFor(async () => (await api("/api/fleet/status"))?.lanes?.find((l) => l.id === first.id)?.promoted === true, `${first.name} is attached to the composer`, 10000);
    await waitFor(() => page.evaluate((name) => document.querySelector(".composer-wrap")?.classList.contains("on-lane") && (document.querySelector(".composer-target-label")?.textContent ?? "").includes(name), first.name), "the composer shows the lane", 5000);
    await waitFor(async () => (await bellCount()) === 1, "the bell count drops to 1", 8000);
    const after = await api("/api/attention");
    assert(after.unread === 1 && !after.items.some((i) => i.lane_id === first.id), `the inbox still holds ${first.name} (unread ${after.unread})`);
    results.push({ opened: first.name, countAfter: await bellCount(), unreadAfter: after.unread });
    if (await page.$(".composer-target-back")) await page.click(".composer-target-back"); // back to Main

    // ── Settings -> Notifications: a switch persists to the engine ──
    const wasOpen = await page.evaluate(() => document.body.classList.contains("set-open"));
    if (!wasOpen) await clickReal('.rail-btn[data-rail="settings"]', "the Settings rail button");
    await page.waitForSelector('#settings .set-nav-it[data-set-cat="appearance"]', { visible: true, timeout: 5000 });
    await clickReal('#settings .set-nav-it[data-set-cat="appearance"]', "the Appearance category");
    await pause(400);
    const card = '#settings .set-coll[data-sec="notifications"]';
    if (!(await page.$eval(card, (c) => c.classList.contains("open")))) {
      await page.$eval(`${card} > .set-coll-h`, (h) => h.scrollIntoView({ block: "center" }));
      await pause(150);
      await clickReal(`${card} > .set-coll-h`, "the Notifications card header");
      await pause(450);
    }
    const doneBox = `${card} input[data-attn-kind="done"]`;
    await page.$eval(doneBox, (b) => b.scrollIntoView({ block: "center" }));
    await pause(150);
    const before = await page.$eval(doneBox, (b) => b.checked);
    await clickReal(doneBox, "the Finished switch");
    await waitFor(async () => (await api("/api/attention"))?.prefs?.kinds?.done === !before, "the engine keeps the Finished switch", 5000);
    await audit(card, "Notifications card");
    await page.$eval(doneBox, (b) => b.scrollIntoView({ block: "center" }));
    await clickReal(doneBox, "the Finished switch (put back)");
    await waitFor(async () => (await api("/api/attention"))?.prefs?.kinds?.done === before, "the Finished switch is put back", 5000);
    results.push({ settings: `Finished ${before ? "on -> off -> on" : "off -> on -> off"}, kept by the engine` });
    if (!wasOpen) await page.keyboard.press("Escape");
  } finally {
    await api("/api/fleet/demote", {}).catch(() => {});
    for (const l of spawned) await api("/api/fleet/stop", { laneId: l.id }).catch(() => {});
    await api("/api/attention/ack", { all: true }).catch(() => {});
    await cdp.send("Emulation.clearDeviceMetricsOverride").catch(() => {});
    await cdp.detach().catch(() => {});
  }
  return results;
}

if (process.argv[1]?.endsWith("demo_p_attn_1.mjs")) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const browserURL = process.env.LUCID_DEMO_BROWSER_URL;
  const url = process.env.LUCID_DEMO_URL;
  if ((!endpoint && !browserURL) || !url) throw new Error("Set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to an already-running isolated QA browser and engine.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ ...(endpoint ? { browserWSEndpoint: endpoint } : { browserURL }), defaultViewport: null });
  try {
    const page = (await browser.pages()).find((p) => p.url().startsWith(url));
    if (!page) throw new Error(`No existing QA page at ${url}`);
    console.log(JSON.stringify(await verifyAttention(page), null, 2));
    console.log("P-ATTN.1 passed: the Needs you bell counts lanes that come up waiting, its dropdown lists them topmost and evenly spaced in a wide and a narrow window, choosing one opens that lane and drops the count, and the Notifications switches are kept by the engine.");
  } finally { await browser.disconnect(); }
}
