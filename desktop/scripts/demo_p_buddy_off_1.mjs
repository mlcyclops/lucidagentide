// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_buddy_off_1.mjs
//
// P-BUDDY.OFF1 (ADR-0731): real-UI proof that the floating Agent's red x turns floating Agents OFF everywhere,
// persisted, with an Undo + Settings toast. Real mouse input against an isolated QA engine, wide (1600x1000) and
// narrow (1100x800):
//   1. Main's buddy shows; hovering its brick shows the x, topmost at its center (elementFromPoint); a click removes
//      every buddy, and a toast "Floating Agents are off." offers Undo and Settings, both hit-testable (auditBoxes
//      clean on the toast);
//   2. Undo brings Main's buddy back and the stored setting reads show: true;
//   3. x again, then Settings: the Settings panel opens on the Floating Agents card, scrolled into view and flashed,
//      with "Show floating Agents" unchecked;
//   4. a reload: still off (no buddy, setting still false). Against the old P-BUDDY.HIDE1 build this step fails
//      (the x only wrote lucid.buddies.hidden.v1 and the settings kept show: true; step 1's toast text also fails).
// Stills: out/demo-p-buddy-off-1/<size>-*.png. The setting is turned back on at the end.
//
// Setup (never a user's session): bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7841, a disposable Chrome/Edge
// with --remote-debugging-port=9341 --user-data-dir=<fresh temp dir>, the QA page open past the first-run gates.
// Run: LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9341 LUCID_DEMO_URL=http://127.0.0.1:7841/ node desktop/scripts/demo_p_buddy_off_1.mjs

import { mkdirSync } from "node:fs";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const SIZES = [{ name: "wide", width: 1600, height: 1000 }, { name: "narrow", width: 1100, height: 800 }];
const SET_KEY = "lucid.buddies.settings.v1";
const ANY = ".abd[data-abd-surface]";
const MAIN = '.abd[data-abd-surface="main"]';
const OUT = "out/demo-p-buddy-off-1";
const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], .toast .h button[aria-label^=dismiss i]";
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (c, m) => { if (!c) throw new Error(m); };

export async function verifyBuddyOff(page) {
  mkdirSync(OUT, { recursive: true });
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e?.message ?? e)));
  const until = async (read, what, ms = 20_000) => {
    for (const end = Date.now() + ms; ; await pause(150)) {
      const v = await read();
      if (v) return v;
      assert(Date.now() < end, what);
    }
  };
  const boxOf = (sel) => page.evaluate((s) => {
    const n = document.querySelector(s);
    if (!n || n.closest("[hidden]")) return null;
    const r = n.getBoundingClientRect();
    return r.width > 0 ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null;
  }, sel);
  const stored = () => page.evaluate((k) => localStorage.getItem(k), SET_KEY);
  const showOn = async () => { const raw = await stored(); try { return JSON.parse(raw ?? "{}").show !== false; } catch { return true; } };
  const shot = (label, name) => page.screenshot({ path: `${OUT}/${label}-${name}.png` });
  // First-run gates (role, email, provider, coach) and stray toasts: click each topmost one away, like a person would.
  // Run before every hit test (toasts arrive late), never while the off toast is under test.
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
  const reload = async () => {
    await page.reload({ waitUntil: "domcontentloaded" });
    await page.waitForSelector("#input", { timeout: 60_000 });
    await clearGates();
  };
  const clickX = async (label) => {
    await clearGates();
    let x = null;
    for (let i = 0; i < 5 && !x?.hit; i++) {
      const b = await boxOf(MAIN);
      assert(b, `${label}: Main's buddy is gone before its x was clicked`);
      await page.mouse.move(b.x - 2, b.y);
      await page.mouse.move(b.x, b.y);
      await pause(300);
      x = await page.evaluate((s) => {
        const el = document.querySelector(s)?.closest(".abd-brick")?.querySelector(".abd-x");
        if (!el) return null;
        const r = el.getBoundingClientRect();
        const at = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
        const name = (e) => e ? `${e.tagName.toLowerCase()}${e.id ? `#${e.id}` : ""}.${String(e.className?.baseVal ?? e.className ?? "").split(" ")[0]}` : "none";
        return { x: r.left + r.width / 2, y: r.top + r.height / 2, hit: !!at && el.contains(at), vis: getComputedStyle(el).visibility, atCenter: name(at), atParent: name(at?.closest("[id]") ?? null), label: el.getAttribute("aria-label") };
      }, MAIN);
      if (!x?.hit) await clearGates();
    }
    assert(x?.hit, `${label}: hovering the buddy did not show a clickable x (${JSON.stringify(x)})`);
    assert(/off/i.test(x.label || ""), `${label}: the x's label does not say it turns them off (${x.label})`);
    await page.mouse.move(x.x, x.y);
    await page.mouse.down();
    await page.mouse.up();
    await until(async () => !(await page.$(ANY)), `${label}: buddies are still on screen after the x`, 5000);
    assert(!(await showOn()), `${label}: the x did not turn the setting off`);
  };
  // The toast slides in: read a button once two reads 200 ms apart agree, so the click lands on it.
  const toastBtn = async (label, name) => {
    let prev = "";
    const t = await until(async () => {
      const v = await page.evaluate((nm) => {
        const toast = [...document.querySelectorAll(".toast")].find((n) => /Floating Agents are off\./.test(n.textContent || ""));
        const btn = toast && [...toast.querySelectorAll("button")].find((b) => (b.textContent || "").trim() === nm);
        if (!btn) return null;
        const r = btn.getBoundingClientRect();
        const at = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
        return { x: r.left + r.width / 2, y: r.top + r.height / 2, top: !!at && btn.contains(at) };
      }, name);
      const k = v ? `${Math.round(v.x)},${Math.round(v.y)}` : "";
      const ok = v && k === prev;
      prev = k;
      await pause(200);
      return ok ? v : null;
    }, `${label}: no "Floating Agents are off." toast with ${name}`, 6000);
    assert(t.top, `${label}: the toast's ${name} is covered`);
    return t;
  };

  const cdp = await page.target().createCDPSession();
  const results = [];
  try {
    await page.evaluate((keys) => { for (const k of keys) localStorage.removeItem(k); }, [SET_KEY, "lucid.buddies.v1", "lucid.buddies.hidden.v1"]);
    await reload();
    for (const size of SIZES) {
      const label = size.name;
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 0, mobile: false });
      await pause(700);
      if (await boxOf("#fleetGrid")) { await page.click("#ctFleet"); await pause(500); }
      await clearGates();
      await until(() => boxOf(MAIN), `${label}: Main's buddy never showed`);
      await shot(label, "1-buddy");
      // 1. the x turns them off
      await clickX(label);
      const undo = await toastBtn(label, "Undo");
      await toastBtn(label, "Settings");
      const boxes = await page.evaluate(auditBoxes, ".toast", MIN_GAP);
      assert(boxes.length === 0, `${label}: auditBoxes on the toast:\n${boxes.join("\n")}`);
      await shot(label, "2-off-toast");
      // 2. Undo
      await page.mouse.click(undo.x, undo.y);
      await until(() => boxOf(MAIN), `${label}: Undo did not bring Main's buddy back`, 5000);
      assert(await showOn(), `${label}: Undo did not turn the setting back on`);
      await page.mouse.move(5, 5);
      await pause(400);
      // 3. x again, then Settings
      await clickX(`${label} again`);
      const set = await toastBtn(`${label} again`, "Settings");
      await page.mouse.click(set.x, set.y);
      const card = await until(() => page.evaluate(() => {
        const c = document.querySelector('#setBody [data-sec="floatingAgents"]');
        const cb = document.querySelector("#buddyShow");
        if (!c || !cb || c.closest("[hidden]")) return null;
        const r = c.getBoundingClientRect();
        return { open: c.classList.contains("open"), inView: r.top >= -2 && r.top < innerHeight - 40, flash: c.classList.contains("set-flash"), checked: cb.checked };
      }), `${label}: Settings did not open the Floating Agents card`, 5000);
      await pause(500);
      assert(card.open && card.inView, `${label}: the Floating Agents card is not open and in view (${JSON.stringify(card)})`);
      assert(!card.checked, `${label}: "Show floating Agents" is still checked`);
      await shot(label, "3-settings");
      // 4. a reload: still off
      await reload();
      await pause(4000);
      assert(!(await page.$(ANY)), `${label}: a buddy came back after a reload`);
      assert(!(await showOn()), `${label}: the setting reads on after a reload`);
      await shot(label, "4-reloaded-off");
      results.push({ size: label, x: "all off + toast", undo: "back", settings: "card open, switch off", reload: "still off" });
      await page.evaluate((k) => localStorage.removeItem(k), SET_KEY);
      await reload();
    }
    assert(errors.length === 0, `page errors:\n${errors.join("\n")}`);
  } finally {
    await page.evaluate((k) => localStorage.removeItem(k), SET_KEY).catch(() => {});
    await cdp.send("Emulation.clearDeviceMetricsOverride").catch(() => {});
    await cdp.detach().catch(() => {});
  }
  return results;
}

if (import.meta.main || (typeof process !== "undefined" && process.argv[1]?.endsWith("demo_p_buddy_off_1.mjs"))) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const browserURL = process.env.LUCID_DEMO_BROWSER_URL;
  const url = process.env.LUCID_DEMO_URL;
  if ((!endpoint && !browserURL) || !url) throw new Error("Set LUCID_DEMO_CDP_URL (or LUCID_DEMO_BROWSER_URL) and LUCID_DEMO_URL.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ ...(endpoint ? { browserWSEndpoint: endpoint } : { browserURL }), defaultViewport: null, protocolTimeout: 120_000 });
  try {
    let page = (await browser.pages()).find((p) => p.url().startsWith(url));
    if (!page) {
      page = await browser.newPage();
      await page.goto(url, { waitUntil: "domcontentloaded" });
    }
    console.log(JSON.stringify(await verifyBuddyOff(page), null, 2));
    console.log("P-BUDDY.OFF1 passed: the red x turns floating Agents off everywhere; the toast's Undo brings them back, its Settings opens the Floating Agents card switched off; off survives a reload, wide and narrow.");
  } finally { await browser.disconnect(); }
}
