// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-CHATFLEET.1: run against start_qa_fleet.mjs and a CDP browser, not a working session.
// LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7843/ node desktop/scripts/demo_p_chatfleet_1.mjs
// The same command on the old renderer fails the fractional-width case: flex wraps before shrinking.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const pause = ms => new Promise(resolve => setTimeout(resolve, ms));
const cards = "#fleetGrid > .fleet-card[data-lane]:not([data-board-off]):not(.grp-hidden)";

async function openDock(page, base) {
  await page.setViewport({ width: 1600, height: 900, deviceScaleFactor: 0 }); // preserve the host's fractional scale
  await page.goto(base, { waitUntil: "domcontentloaded" });
  await page.waitForSelector("#input");
  await page.evaluate(() => localStorage.setItem("lucid.fleetHome.v1", "grid"));
  // A fresh QA browser can get the work e-mail question several seconds after first paint.
  const prompts = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], #toasts .toast .h button";
  for (let quiet = 0, tries = 0; quiet < 24; await pause(350)) {
    assert(++tries < 60, "a first-run question did not close");
    const point = await page.$$eval(prompts, nodes => {
      for (const n of nodes) {
        const r = n.getBoundingClientRect(), x = r.x + r.width / 2, y = r.y + r.height / 2;
        if (r.width && n.contains(document.elementFromPoint(x, y))) return { x, y };
      }
    });
    if (point) { await page.mouse.click(point.x, point.y); quiet = 0; } else quiet++;
  }
  await page.click("#ctFleet");
  await page.waitForSelector(cards, { visible: true });
  await page.waitForSelector("#fleetDock:not(.genie-anim) [data-fleet-more]", { visible: true });
}

async function assertOnTop(handle, label) {
  assert(await handle.evaluate(e => {
    const r = e.getBoundingClientRect();
    return e.contains(document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2));
  }), `${label} is covered`);
}

async function resize(page, width, height) {
  await assertOnTop(await page.$('#fleetDock [data-dock-rz="nw"]'), "Dock resize handle");
  const { x, y, dx, dy } = await page.$eval('#fleetDock [data-dock-rz="nw"]', (handle, w, h) => {
    const r = handle.getBoundingClientRect(), d = handle.parentElement.getBoundingClientRect();
    return { x: r.x + r.width / 2, y: r.y + r.height / 2, dx: d.width - w, dy: d.height - h };
  }, width, height);
  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.move(x + dx, y + dy, { steps: 8 });
  await page.mouse.up();
  await page.waitForFunction(w => Math.abs(document.querySelector("#fleetDock").offsetWidth - w) <= 1, { timeout: 3000 }, width);
}

async function choose(page, mode) {
  const more = await page.$("#fleetDock [data-fleet-more]");
  await assertOnTop(more, "Fleet More");
  await more.click();
  const menu = ".popover.att-menu-pop.show [data-att-menu]";
  await page.waitForSelector(menu, { visible: true });
  const label = mode === "side" ? "Side by side" : "Grid of four";
  const item = (await page.$$(menu))[await page.$$eval(menu, (items, text) => items.findIndex(n => n.querySelector(".nm").textContent.trim() === text), label)];
  assert(item, `missing ${label}`);
  await assertOnTop(item, label);
  const [response] = await Promise.all([
    page.waitForResponse(r => new URL(r.url()).pathname === "/api/fleet/boards/layout" && r.request().method() === "POST", { timeout: 5000 }),
    item.click(),
  ]);
  assert(response.ok(), `saving ${label}: HTTP ${response.status()}`);
  await page.waitForSelector(`#fleetGrid.lay-${mode}`);
  await page.waitForSelector(menu, { hidden: true });
}

async function inspect(page, count, size, mode, shots) {
  // Let ResizeObserver + the scheduler settle, including a vertical scrollbar appearing or disappearing.
  await page.evaluate(async () => { for (let i = 0; i < 5; i++) await new Promise(requestAnimationFrame); });
  const name = `fleet-${count}-${size}-${mode}`;
  const m = await page.$$eval(cards, nodes => {
    const grid = document.querySelector("#fleetGrid"), body = grid.parentElement, g = grid.getBoundingClientRect();
    return { width: g.width, offset: grid.offsetWidth, overflowX: body.scrollWidth - body.clientWidth,
      overflowY: body.scrollHeight - body.clientHeight, gap: parseFloat(getComputedStyle(grid).columnGap),
      tiles: nodes.map(n => { const r = n.getBoundingClientRect(); return { x: r.x - g.x, y: r.y - g.y, w: r.width, h: r.height }; }) };
  });
  console.log(name, JSON.stringify(m));
  if (shots) await page.screenshot({ path: join(shots, `${name}.png`) });
  const narrow = size === "narrow";
  assert(narrow ? m.width < 530 : m.width > 1300, `${name}: wrong dock size`);
  if (size === "fractional") assert(m.offset > m.width, `${name}: missing round-up condition`);
  assert.equal(m.tiles.length, count, name);
  assert.equal(m.overflowX, 0, `${name}: horizontal overflow`);
  const cols = narrow ? 1 : mode === "grid4" ? 2 : count === 3 ? 3 : 2;
  const first = m.tiles[0];
  for (const [i, t] of m.tiles.entries()) {
    const row = Math.floor(i / cols), col = i % cols;
    assert(Math.abs(t.y - row * (first.h + m.gap)) <= 1 && Math.abs(t.x - col * (first.w + m.gap)) <= 2,
      `${name}: card ${i + 1} should be in row ${row + 1}, column ${col + 1}`);
    assert(Math.abs(t.w - first.w) <= 1 && Math.abs(t.h - first.h) <= 1, `${name}: unequal tiles`);
    if (col === cols - 1) assert(Math.abs(t.x + t.w - m.width) <= 1, `${name}: incomplete row`);
  }
  assert(narrow ? m.overflowY > 0 : m.overflowY <= 1, `${name}: unexpected vertical scroll range`);
  for (const root of ["#fleetDock .share-dock-head", "#fleetGrid"]) assert.deepEqual(await page.evaluate(auditBoxes, root, MIN_GAP), [], `${name}: ${root}`);
}

export async function verifyFleetLayout(page, base, shots) {
  const { workspace } = JSON.parse(readFileSync(join(tmpdir(), `lucid-qa-fleet-${new URL(base).port}`, "fleet.json"), "utf8"));
  const token = /<meta name="lucid-token" content="([^"]+)"/.exec(await (await fetch(base)).text())?.[1];
  assert(token && workspace, "expected start_qa_fleet.mjs");
  const api = async (path, body) => {
    const res = await fetch(new URL(`/api/fleet/${path}`, base), { method: body ? "POST" : "GET", headers: { "x-lucid-token": token, "content-type": "application/json" }, body: JSON.stringify(body) });
    const j = await res.json();
    assert(res.ok && j.ok !== false, `${path}: ${j.error ?? res.status}`);
    return j.data ?? j;
  };
  const errors = [], spawned = [];
  page.on("pageerror", e => errors.push(e.message));
  const original = (await api("boards")).everything;
  let count = (await api("status")).lanes.length;
  assert(count <= 4, "use an isolated QA engine with at most four lanes");
  try {
    for (const target of count === 4 ? [4] : [3, 4]) {
      while (count < target) {
        const { lane } = await api("spawn", { cwd: workspace, name: `Layout ${count + 1}` });
        spawned.push(lane.id);
        count++;
      }
      if (page.url() === "about:blank") await openDock(page, base);
      await page.waitForFunction((selector, n) => document.querySelectorAll(selector).length === n, {}, cards, target);
      await resize(page, 1403, 630);
      for (const size of ["wide", "fractional", "narrow"]) {
        // Keep native fractional widths. On hosts without round-up, consume a fraction of a
        // pixel in the surrounding padding, without changing the flex container, cards or gap.
        if (size !== "wide") await page.$eval("#fleetGrid", (grid, fractional) => {
          const body = grid.parentElement;
          if (!fractional) { body.style.paddingRight = ""; return; }
          const width = parseFloat(getComputedStyle(grid).width);
          if (grid.offsetWidth <= width) body.style.paddingRight = `${parseFloat(getComputedStyle(body).paddingRight) + width % 1 + 0.25}px`;
        }, size === "fractional");
        if (size === "narrow") await resize(page, 500, 630);
        for (const mode of ["grid4", "side"]) {
          await choose(page, mode);
          await inspect(page, count, size, mode, shots);
        }
      }
    }
    assert.deepEqual(errors, []);
  } finally {
    await Promise.all([api("boards/layout", { id: "all", ...original }), ...spawned.map(laneId => api("remove", { laneId }))]);
  }
  console.log("P-CHATFLEET.1 Fleet passed: Side by side and Grid of four tile wide and fractional docks, stack full-width when narrow, spacing clean.");
}

if (process.argv[1]?.endsWith("demo_p_chatfleet_1.mjs")) {
  const { default: puppeteer } = await import("puppeteer-core");
  const { LUCID_DEMO_BROWSER_URL: browserURL, LUCID_DEMO_CDP_URL: browserWSEndpoint, LUCID_DEMO_URL: base, LUCID_DEMO_SHOTS: shots } = process.env;
  assert(base && (browserWSEndpoint || browserURL), "Set LUCID_DEMO_BROWSER_URL and LUCID_DEMO_URL");
  const browser = await puppeteer.connect(browserWSEndpoint ? { browserWSEndpoint } : { browserURL });
  try {
    const context = await browser.createBrowserContext();
    try { await verifyFleetLayout(await context.newPage(), base, shots); }
    finally { await context.close(); }
  } finally { await browser.disconnect(); }
}
