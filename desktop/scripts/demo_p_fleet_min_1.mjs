// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_fleet_min_1.mjs
//
// P-FLEET.MIN1 (ADR-0741): real-browser proof for the Fleet dock's Minimize button and its pill. Before, a dock
// dragged to the top of the window sat over the titlebar's -webkit-app-region:drag, and the desktop shell ate every
// click on the button except the strip below the titlebar. For a wide and a narrow window, and the dock floating,
// dragged against the top and snapped left, with real mouse input:
//   1. the dock opts out of the titlebar's drag region (computed app-region no-drag), and elementFromPoint at every
//      point of the Minimize button hits the button;
//   2. a click on a CORNER of the button (not the arrow) minimizes; the dock pours into the pill (genie running),
//      then hides, and the pill is in the status bar;
//   3. a click just OUTSIDE the pill's border (its padded hit area) restores the dock, again animated;
//   4. under OS reduced motion, and while the engine reports CPU at 95%, minimize and restore are instant;
//   5. auditBoxes passes on the dock header and on the status bar with the pill in it.
// The caller owns the page (first-run done, a QA engine; lanes optional) and the browser; run it against an isolated
// QA engine or a second instance, never a user's working session.
//
// Run: LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:<port>/ node desktop/scripts/demo_p_fleet_min_1.mjs

import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const HOME_KEY = "lucid.fleetHome.v1";
const SIZES = [{ name: "wide", width: 1440, height: 840 }, { name: "narrow", width: 1000, height: 720 }];

export async function verifyFleetMin(page) {
  const assert = (condition, message) => { if (!condition) throw new Error(message); };
  const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const errors = [];
  const onError = (e) => errors.push(String(e?.message ?? e));
  page.on("pageerror", onError);
  const cdp = await page.createCDPSession();
  const until = async (read, what, ms = 3000) => {
    const end = Date.now() + ms;
    for (;;) {
      const v = await read();
      if (v) return v;
      if (Date.now() > end) throw new Error(what);
      await pause(40);
    }
  };
  const center = (sel) => page.$eval(sel, (e) => { const r = e.getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2, w: r.width }; });
  const state = () => page.evaluate(() => {
    const d = document.getElementById("fleetDock");
    const p = document.getElementById("fleetDockPill");
    return { dock: !d ? "none" : d.hidden ? "hidden" : "shown", genie: !!d?.classList.contains("genie-anim"), pill: !!p?.isConnected };
  });
  const dismissToasts = () => page.evaluate(() => document.querySelectorAll("#toasts .toast .h button").forEach((b) => b.click()));
  const openDock = async () => {
    await dismissToasts();
    // a page still booting can swallow the first press: press again, never more than three times
    for (let i = 0; i < 3; i++) {
      const s = await state();
      if (s.dock === "shown" && !s.genie) return;
      const c = await center(s.pill ? "#fleetDockPill" : "#ctFleet");
      await page.mouse.click(c.x, c.y);
      try { await until(async () => { const t = await state(); return t.dock === "shown" && !t.genie; }, "", 3000); return; } catch { /* press again */ }
    }
    throw new Error("the Fleet dock did not open");
  };
  /** Drag the dock by its title so its top-left lands near (x, y), the way a person moves it. */
  const dragDock = async (x, y) => {
    const t = await page.$eval("#fleetDock .share-dock-title", (e) => { const r = e.getBoundingClientRect(); const d = document.getElementById("fleetDock").getBoundingClientRect(); return { x: r.left + 6, y: r.top + r.height / 2, ox: r.left + 6 - d.left, oy: r.top + r.height / 2 - d.top }; });
    await page.mouse.move(t.x, t.y);
    await page.mouse.down();
    await page.mouse.move(x + t.ox, y + t.oy, { steps: 10 });
    await page.mouse.up();
    await pause(250);
  };
  /** 1. the button is on top everywhere, and the dock is out of any drag region. */
  const probeButton = () => page.evaluate(() => {
    const d = document.getElementById("fleetDock");
    const b = d.querySelector("[data-dock-min]");
    const r = b.getBoundingClientRect();
    const rad = parseFloat(getComputedStyle(b).borderTopLeftRadius) || 0;
    // inside the button's rounded outline (hit testing follows border-radius)
    const inside = (x, y) => {
      const dx = Math.max(r.left + rad - x, 0, x - (r.right - rad)), dy = Math.max(r.top + rad - y, 0, y - (r.bottom - rad));
      return dx * dx + dy * dy <= (rad - 0.75) ** 2;
    };
    const missed = [];
    for (let y = r.top + 1; y < r.bottom - 0.5; y += 2) {
      for (let x = r.left + 1; x < r.right - 0.5; x += 2) {
        if (!inside(x, y)) continue;
        const at = document.elementFromPoint(x, y);
        if (!at || !b.contains(at)) missed.push(`${Math.round(x - r.left)},${Math.round(y - r.top)} -> ${at ? `${at.tagName}.${at.className}` : "nothing"}`);
      }
    }
    const tb = document.querySelector(".titlebar")?.getBoundingClientRect();
    return { region: getComputedStyle(d).getPropertyValue("app-region").trim() || getComputedStyle(d).webkitAppRegion, missed, overTitlebar: !!tb && r.top < tb.bottom, rect: { left: r.left, top: r.top, width: r.width, height: r.height } };
  });
  const corners = (r) => [[r.left + 3, r.top + 3], [r.right - 3, r.top + 3], [r.left + 3, r.bottom - 3], [r.right - 3, r.bottom - 3]];
  /** 2 + 3: minimize from a corner of the button, restore from just outside the pill's border. */
  const cycle = async (label, cornerIx, animated) => {
    const p = await probeButton();
    const r = { ...p.rect, right: p.rect.left + p.rect.width, bottom: p.rect.top + p.rect.height };
    const [cx, cy] = corners(r)[cornerIx % 4];
    await page.mouse.click(cx, cy);
    const after = await state();
    if (animated) {
      assert(after.genie && after.dock === "shown" && after.pill, `${label}: a click on the Minimize button's corner did not start the genie (${JSON.stringify(after)})`);
      await until(async () => { const s = await state(); return s.dock === "hidden" && !s.genie; }, `${label}: the dock did not finish pouring into the pill`);
    } else {
      assert(after.dock === "hidden" && !after.genie && after.pill, `${label}: minimize was not instant (${JSON.stringify(after)})`);
    }
    if (animated) await until(() => page.evaluate(() => document.getElementById("fleetDockPill")?.getAnimations().length === 0), `${label}: the pill's landing pop never ended`);
    const pill = await page.$eval("#fleetDockPill", (e) => { const b = e.getBoundingClientRect(); return { left: b.left, top: b.top, right: b.right, bottom: b.bottom, w: b.width, h: b.height }; });
    assert(pill.w >= 40 && pill.h >= 24, `${label}: the pill is a small target (${pill.w}x${pill.h})`);
    // the padded hit area: 2px outside each edge still lands on the pill
    const edgeMiss = await page.evaluate((b) => {
      const pts = [[b.left + b.w / 2, b.top - 2], [b.left + b.w / 2, b.bottom + 2], [b.left - 2, b.top + b.h / 2], [b.right + 2, b.top + b.h / 2]];
      const p = document.getElementById("fleetDockPill");
      return pts.filter(([x, y]) => { const at = document.elementFromPoint(x, y); return !at || !p.contains(at); }).map(([x, y]) => `${Math.round(x)},${Math.round(y)}`);
    }, pill);
    assert(!edgeMiss.length, `${label}: points just outside the pill's border miss it: ${edgeMiss.join(" ")}`);
    await page.mouse.click(pill.left + pill.w / 2, pill.top - 2);
    const back = await state();
    if (animated) {
      assert(back.genie && back.dock === "shown" && !back.pill, `${label}: clicking the pill's edge did not grow the dock back out (${JSON.stringify(back)})`);
      await until(async () => !(await state()).genie, `${label}: the restore animation did not end`);
    } else {
      assert(back.dock === "shown" && !back.genie && !back.pill, `${label}: restore was not instant (${JSON.stringify(back)})`);
    }
    return `${label}: minimized from corner ${cornerIx % 4}, restored from the pill's edge${animated ? ", animated" : ", instant"}`;
  };

  const results = [];
  // the Fleet button opens whichever view is pinned: pin the grid for the run, put the user's choice back after
  const homeBefore = await page.evaluate((k) => localStorage.getItem(k), HOME_KEY);
  try {
    await page.evaluate((k) => localStorage.setItem(k, "grid"), HOME_KEY);
    await openDock();
    let n = 0;
    for (const size of SIZES) {
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 0, mobile: false });
      await pause(700);
      await openDock();
      const placements = [
        ["floating", async () => dragDock(size.width * 0.35, size.height * 0.3)],
        ["against the top", async () => dragDock(size.width * 0.3, 0)],
        ["snapped left", async () => dragDock(0, 120)],
      ];
      for (const [where, place] of placements) {
        await place();
        const label = `${size.name}, ${where}`;
        const p = await probeButton();
        assert(p.region === "no-drag", `${label}: the dock is app-region "${p.region}", so the desktop shell's titlebar drag can eat its clicks`);
        assert(!p.missed.length, `${label}: points of the Minimize button are covered: ${p.missed.slice(0, 6).join(" | ")}`);
        if (where === "against the top") assert(p.overTitlebar, `${label}: the drag did not bring the button over the titlebar, so this case proves nothing`);
        const head = await page.evaluate(auditBoxes, "#fleetDock .share-dock-head", MIN_GAP);
        assert(!head.length, `${label}: spacing in the dock header: ${head.join(" | ")}`);
        results.push(await cycle(label, n++, true));
      }
      // the status bar with the pill in it
      const c = await center("#fleetDock [data-dock-min]");
      await page.mouse.click(c.x, c.y);
      await until(async () => (await state()).dock === "hidden", `${size.name}: minimize for the status bar audit`);
      const bar = await page.evaluate(auditBoxes, "#statusbar", MIN_GAP);
      assert(!bar.length, `${size.name}: spacing in the status bar: ${bar.join(" | ")}`);
      await openDock();
    }

    // 4a. OS reduced motion: instant both ways
    await cdp.send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-reduced-motion", value: "reduce" }] });
    results.push(await cycle("reduced motion", n++, false));
    await cdp.send("Emulation.setEmulatedMedia", { features: [] });

    // 4b. the engine reports CPU at 95%: instant; back to its real numbers: animated again
    await cdp.send("Fetch.enable", { patterns: [{ urlPattern: "*/api/fleet/status*", requestStage: "Response" }] });
    const onPaused = async (e) => {
      try {
        const raw = await cdp.send("Fetch.getResponseBody", { requestId: e.requestId });
        const text = raw.base64Encoded ? Buffer.from(raw.body, "base64").toString("utf8") : raw.body;
        const j = JSON.parse(text);
        const res = j?.data?.resources ?? j?.resources;
        if (res) res.cpuPct = 95;
        await cdp.send("Fetch.fulfillRequest", { requestId: e.requestId, responseCode: e.responseStatusCode ?? 200, responseHeaders: e.responseHeaders ?? [], body: Buffer.from(JSON.stringify(j)).toString("base64") });
      } catch { await cdp.send("Fetch.continueRequest", { requestId: e.requestId }).catch(() => {}); }
    };
    cdp.on("Fetch.requestPaused", onPaused);
    await until(() => page.evaluate(() => /9[45]%/.test(document.getElementById("fleetHeadroom")?.textContent ?? "")), "the dock never showed the stubbed 95% CPU", 8000);
    results.push(await cycle("CPU at 95%", n++, false));
    cdp.off("Fetch.requestPaused", onPaused);
    await cdp.send("Fetch.disable");
    await until(() => page.evaluate(() => !/9[45]%/.test(document.getElementById("fleetHeadroom")?.textContent ?? "")), "the dock kept the stubbed CPU after the stub was removed", 8000);
    results.push(await cycle("CPU back to normal", n++, true));

    assert(!errors.length, `page errors: ${errors.join(" | ")}`);
  } finally {
    page.off("pageerror", onError);
    await page.evaluate((k, v) => { if (v === null) localStorage.removeItem(k); else localStorage.setItem(k, v); }, HOME_KEY, homeBefore).catch(() => {});
    await cdp.send("Fetch.disable").catch(() => {});
    await cdp.send("Emulation.setEmulatedMedia", { features: [] }).catch(() => {});
    await cdp.send("Emulation.clearDeviceMetricsOverride").catch(() => {});
    await cdp.detach().catch(() => {});
  }
  return results;
}

if (import.meta.main || (typeof process !== "undefined" && process.argv[1]?.endsWith("demo_p_fleet_min_1.mjs"))) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const browserURL = process.env.LUCID_DEMO_BROWSER_URL;
  const url = process.env.LUCID_DEMO_URL;
  if ((!endpoint && !browserURL) || !url) throw new Error("Set LUCID_DEMO_CDP_URL (or LUCID_DEMO_BROWSER_URL) and LUCID_DEMO_URL.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ ...(endpoint ? { browserWSEndpoint: endpoint } : { browserURL }), defaultViewport: null, protocolTimeout: 120_000 });
  try {
    const page = (await browser.pages()).find((p) => p.url().startsWith(url));
    if (!page) throw new Error(`No page at ${url}`);
    console.log(JSON.stringify(await verifyFleetMin(page), null, 2));
    console.log("P-FLEET.MIN1 passed: the Fleet dock's Minimize button answers on every pixel, also over the titlebar; the dock pours into its pill and grows back out of it; the pill's padded edge restores it; reduced motion and a busy machine get the instant swap.");
  } finally { await browser.disconnect(); }
}
