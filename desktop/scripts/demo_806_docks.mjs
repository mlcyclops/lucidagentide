// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_806_docks.mjs
//
// #806: real-browser regression for the Fleet and Timeline docks. Both are .share-dock at one z-index, so before the
// fix the later one in the DOM always won, their header glyphs were 13px and 15px, and the Timeline ignored Escape.
// With real mouse and keyboard input this proves, via getBoundingClientRect and document.elementFromPoint:
//   1. the Fleet minimize glyph and the Timeline close glyph are 16x16, centered in a 26px button, and topmost;
//   2. the dock opened or clicked last is on top where the two overlap (open Timeline then Fleet, click Timeline,
//      click Fleet). Timeline opens first because the open Fleet dock covers the composer's Timeline chip at <=960px;
//   3. one Escape acts on the top dock only: Fleet focused -> Fleet minimizes, Timeline stays; Escape in the
//      Timeline search first only blurs, the next Escape closes the Timeline.
// Needs the Fleet grid (not Orbit) as the Fleet home. Run against an isolated QA engine, never a working session.
//
// Run: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:8066/ node desktop/scripts/demo_806_docks.mjs

export async function verifyDocks806(page) {
  const assert = (c, m) => { if (!c) throw new Error(m); };
  const pause = (ms) => new Promise((r) => setTimeout(r, ms));
  const shown = (id) => page.evaluate((i) => { const d = document.getElementById(i); return !!d && !d.hidden && d.getBoundingClientRect().width > 0; }, id);
  const out = {};

  // The Timeline opens at its default geometry for this size: a shape saved at a larger size can cover the Fleet chip.
  if (await shown("timelineDock")) await page.click("#ctTimeline");
  await page.evaluate(() => localStorage.removeItem("lucid.timelineDock.v1"));
  await page.click("#ctTimeline");
  await page.waitForSelector("#timelineDock", { visible: true, timeout: 5000 });
  if (!(await shown("fleetDock"))) await page.click("#ctFleet");
  await page.waitForFunction(() => { const d = document.getElementById("fleetDock"); return d && !d.hidden; }, { timeout: 5000 })
    .catch(() => { throw new Error("Fleet grid did not open (is the Fleet home set to Orbit or its chip covered?)"); });
  await pause(250);

  const glyph = (sel) => page.evaluate((s) => {
    const b = document.querySelector(s); if (!b) return null;
    const g = b.querySelector("svg").getBoundingClientRect(), r = b.getBoundingClientRect();
    const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
    return { w: g.width, h: g.height, bw: r.width, dx: Math.abs((g.left + g.width / 2) - (r.left + r.width / 2)), dy: Math.abs((g.top + g.height / 2) - (r.top + r.height / 2)), hit: !!hit && b.contains(hit) };
  }, sel);
  const overlap = () => page.evaluate(() => {
    const a = document.getElementById("fleetDock").getBoundingClientRect(), b = document.getElementById("timelineDock").getBoundingClientRect();
    const l = Math.max(a.left, b.left), r = Math.min(a.right, b.right), t = Math.max(a.top, b.top), btm = Math.min(a.bottom, b.bottom);
    if (r - l < 4 || btm - t < 4) return null;
    const hit = document.elementFromPoint((l + r) / 2, (t + btm) / 2);
    return hit?.closest("#fleetDock") ? "fleet" : hit?.closest("#timelineDock") ? "timeline" : `other:${hit?.className}`;
  });
  // A real mouse click on any visible, non-interactive point of a dock (scan its box), or fail.
  const clickDock = async (id) => {
    const spot = await page.evaluate((i) => {
      const r = document.getElementById(i).getBoundingClientRect();
      for (let y = r.top + 6; y < r.bottom - 6; y += 12) for (let x = r.left + 6; x < r.right - 6; x += 12) {
        const hit = document.elementFromPoint(x, y);
        if (hit?.closest(`#${i}`) && !hit.closest("button, a, input, select, textarea, [data-dock-rz], [data-tl-id]")) return { x, y };
      }
      return null;
    }, id);
    assert(spot, `${id} is fully covered, no visible part to click with the mouse`);
    await page.mouse.click(spot.x, spot.y);
    await pause(100);
  };

  // 1+2. z-order in the overlap: Fleet (opened last) on top; a click raises Timeline, another raises Fleet.
  // Each glyph is measured while its dock is on top.
  const first = await overlap();
  if (first) assert(first === "fleet", `Fleet opened last but ${first} is on top`);
  await clickDock("timelineDock");
  if (first) assert((await overlap()) === "timeline", "clicking Timeline did not bring it to the front");
  const tl = await glyph("#timelineDock [data-tl-close]");
  assert(tl && tl.w === 16 && tl.h === 16 && tl.bw === 26 && tl.dx < 1 && tl.dy < 1, `Timeline close glyph wrong: ${JSON.stringify(tl)}`);
  assert(tl.hit, "Timeline close button is covered");
  out.timelineGlyph = tl;
  await clickDock("fleetDock");
  if (first) assert((await overlap()) === "fleet", "clicking Fleet did not bring it to the front");
  out.zOrder = first ? "fleet, then timeline, then fleet" : "docks do not overlap at this size";

  const fl = await glyph("#fleetDock [data-dock-min]");
  assert(fl && fl.w === 16 && fl.h === 16 && fl.bw === 26 && fl.dx < 1 && fl.dy < 1, `Fleet minimize glyph wrong: ${JSON.stringify(fl)}`);
  assert(fl.hit, "Fleet minimize button is covered");
  out.fleetGlyph = fl;

  // 3. Escape: focus in Fleet -> only Fleet minimizes
  await page.focus("#fleetDock [data-dock-min]");
  await page.keyboard.press("Escape");
  await pause(100);
  assert(!(await shown("fleetDock")), "Escape with focus in Fleet did not minimize it");
  assert(await shown("timelineDock"), "one Escape also closed the Timeline");
  // Escape in the search blurs first, the next one closes the Timeline
  await page.focus("#tlSearch");
  await page.keyboard.press("Escape");
  await pause(100);
  assert(await shown("timelineDock"), "Escape in the search closed the Timeline instead of blurring");
  await page.keyboard.press("Escape");
  await pause(100);
  assert(!(await page.$("#timelineDock")), "second Escape did not close the Timeline");
  out.escape = "fleet minimized alone; search blur then close";
  await page.click("#fleetDockPill").catch(() => {});
  return out;
}

if (import.meta.main || (typeof process !== "undefined" && process.argv[1]?.endsWith("demo_806_docks.mjs"))) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const url = process.env.LUCID_DEMO_URL;
  if (!endpoint || !url) throw new Error("Set LUCID_DEMO_CDP_URL and LUCID_DEMO_URL to an already-running isolated QA browser and engine.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ browserWSEndpoint: endpoint, defaultViewport: null });
  try {
    const page = (await browser.pages()).find((p) => p.url() === url);
    if (!page) throw new Error(`No existing QA page at ${url}`);
    const res = {};
    for (const [w, h] of [[1440, 900], [960, 640], [940, 600]]) {
      await page.setViewport({ width: w, height: h });
      await page.waitForNetworkIdle({ idleTime: 200, timeout: 3000 }).catch(() => {});
      res[`${w}x${h}`] = await verifyDocks806(page);
    }
    console.log(JSON.stringify(res, null, 2));
    console.log("#806 passed: 16px dock glyphs, last-used dock on top, one Escape acts on one dock.");
  } finally { await browser.disconnect(); }
}
