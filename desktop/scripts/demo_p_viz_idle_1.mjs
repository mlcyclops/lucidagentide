// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_viz_idle_1.mjs
//
// P-VIZ.IDLE1: the Agent Worlds panel read an idle agent as busy. viz_model folds a lane's "awaiting-input" (idle,
// ready for the next prompt) and "needs-approval" into one node status, "waiting", and the panel staged whenever a
// node was waiting, so a freshly started agent's Send said Stage, its prompt went to the queue, "Stop turn" was
// enabled and the transcript said "Working on a turn". Against an isolated QA engine (scripted fake agent) it:
//   1. spawns a lane and waits until the engine reports it idle (awaiting-input or done);
//   2. opens Visualize with the real control, clicks the lane's node, picks Direct;
//   3. asserts the panel reads idle: the send button is "Send" (not Stage), the box says "Prompt <name>", "Stop turn"
//      is disabled, and the empty transcript says "No output yet"; the send button is topmost;
//   4. types a prompt and presses Enter: the prompt is SENT (its user turn appears in the panel and the engine's queue
//      stays empty), not staged; before the fix the note read "Staged: it runs when ... finishes this turn";
//   5. no page error; the lane's turn is cancelled and the lane removed at the end.
// demo_p_viz_lane_1.mjs keeps proving the other half: a busy lane's Send still stages.
//
// Run (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7851, and a Chrome with a CDP port):
//   LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7851/ node desktop/scripts/demo_p_viz_idle_1.mjs

const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (c, m) => { if (!c) throw new Error(m); };
const PANEL = "#vizView [data-viz-panel]";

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

export async function verifyVizIdle(page, base) {
  const api = await engineApi(base);
  const errors = [];
  const onError = (e) => errors.push(String(e?.message ?? e));
  page.on("pageerror", onError);
  const until = async (fn, ok, ms, msg) => {
    const end = Date.now() + ms;
    for (;;) {
      const v = await fn();
      if (ok(v)) return v;
      if (Date.now() > end) throw new Error(`${msg} (last: ${JSON.stringify(v)?.slice(0, 300)})`);
      await pause(200);
    }
  };
  const box = (sel) => page.$eval(sel, (e) => { const r = e.getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2 }; });
  const laneView = async (id) => ((await api("/api/fleet/status")).data?.lanes ?? []).find((l) => l.id === id);
  const name = "viz-idle-one";
  let laneId = null;
  try {
    // 1. a fresh lane, idle by the engine's word
    const ws = (await api("/api/workspace")).data?.current;
    const sp = await api("/api/fleet/spawn", { name, ...(ws ? { cwd: ws } : {}) });
    laneId = sp.data?.lane?.id ?? sp.data?.id;
    assert(laneId, `spawn failed: HTTP ${sp.status} ${JSON.stringify(sp.data).slice(0, 200)}`);
    const idle = await until(() => laneView(laneId), (l) => l?.status === "awaiting-input" || l?.status === "done", 60_000, "the lane did not become idle");

    // 2. Visualize, its node, its panel, Direct
    await page.goto(new URL("?vizScript=1", base).href, { waitUntil: "domcontentloaded" });
    await page.waitForSelector("#ctViz", { timeout: 30_000 });
    for (let i = 0, quiet = 0; i < 40 && quiet < 6; i++) { // a fresh QA profile raises first-run gates, sometimes late
      const skip = await page.$("#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip]");
      if (!skip) { quiet++; await pause(400); continue; }
      quiet = 0;
      await skip.click().catch(() => {});
      await pause(400);
    }
    for (const t of await page.$$("#toasts .toast .h button")) await t.click().catch(() => {});
    const viz = await box("#ctViz");
    await page.mouse.click(viz.x, viz.y);
    await page.waitForSelector("#vizView [data-viz-ledger]", { visible: true, timeout: 15_000 });
    await page.evaluate(() => { const c = document.querySelector("#vizView [data-viz-auto]"); if (c?.checked) c.click(); });
    let opened = false;
    for (let i = 0; i < 20 && !opened; i++) {
      // onboarding can still raise a gate (the work email step) after Visualize opened: skip it, then click
      const gate = await page.$("#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip]");
      if (gate) { await gate.click().catch(() => {}); await pause(400); continue; }
      const n = await page.evaluate((id) => window.__vizProbe?.nodes?.().find((x) => x.id === id)?.box ?? null, laneId);
      if (n) {
        await page.mouse.click(n.x, n.y);
        opened = !!(await page.waitForFunction((sel, nm) => { const p = document.querySelector(sel); return !!p && !p.hidden && p.querySelector("[data-viz-panel-name]")?.textContent === nm; }, { timeout: 1500 }, PANEL, name).catch(() => null));
      }
      if (!opened) await pause(500);
    }
    assert(opened, `the panel of ${name} did not open from a click on its node`);
    const direct = await page.$(`${PANEL} [data-viz-panel-tab="direct"]`);
    if (direct && (await direct.evaluate((t) => t.getAttribute("aria-selected") !== "true"))) await direct.click();
    await page.waitForSelector(`${PANEL} [data-viz-panel-input]`, { visible: true, timeout: 5000 });

    // 3. the panel reads idle, like the Fleet card
    const head = await until(() => page.evaluate((sel) => {
      const p = document.querySelector(sel);
      const send = p.querySelector("[data-viz-panel-send]");
      const stop = p.querySelector('[data-viz-act="cancel"]');
      const r = send.getBoundingClientRect();
      const at = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
      return {
        send: send.getAttribute("aria-label"), staging: send.classList.contains("staging"), top: !!at && send.contains(at),
        place: p.querySelector("[data-viz-panel-input]").placeholder, stopOff: !!stop?.disabled,
        empty: p.querySelector("[data-fleet-out]")?.textContent?.trim().slice(0, 80) ?? "",
      };
    }, PANEL), (v) => v.send === "Send" && !v.staging, 10_000, `the idle agent's Send does not read Send (the engine says ${idle.status})`);
    assert(head.top, "the panel's send button is covered at its center");
    assert(head.place.startsWith(`Prompt ${name}`), `the box reads "${head.place}", not "Prompt ${name}..."`);
    assert(head.stopOff, "\"Stop turn\" is enabled on an agent that is not running a turn");
    assert(!/Working on a turn/.test(head.empty), `the idle transcript reads "${head.empty}"`);

    // 4. Enter sends it now: a user turn in the panel, nothing in the engine's queue
    await page.click(`${PANEL} [data-viz-panel-input]`);
    const text = "[script release-notes] Write the release notes";
    await page.keyboard.type(text);
    await page.keyboard.press("Enter");
    const went = await until(async () => ({
      turn: await page.evaluate((sel, t) => [...document.querySelectorAll(`${sel} [data-lane-turn]`)].some((n) => (n.textContent ?? "").includes(t)), PANEL, text),
      note: await page.$eval(`${PANEL} [data-viz-panel-note]`, (n) => n.textContent ?? ""),
      queued: ((await laneView(laneId))?.queued ?? []).length,
    }), (v) => v.turn || /Staged/.test(v.note), 15_000, "the prompt neither appeared as a turn nor was staged");
    assert(!/Staged/.test(went.note), `the prompt to an idle agent was staged: "${went.note}"`);
    assert(went.queued === 0, `the engine's queue holds ${went.queued} prompt(s) after a send to an idle agent`);
    assert(errors.length === 0, `page errors: ${errors.join(" | ")}`);
    return { engine: idle.status, send: head.send, placeholder: head.place, stopTurn: "disabled", sent: went.note };
  } finally {
    page.off("pageerror", onError);
    if (laneId) {
      await api("/api/fleet/cancel", { laneId }).catch(() => {});
      await api("/api/fleet/remove", { laneId, force: true }).catch(() => {});
    }
  }
}

async function main() {
  const browserURL = process.env.LUCID_DEMO_BROWSER_URL;
  const wsEndpoint = process.env.LUCID_DEMO_CDP_URL;
  const base = process.env.LUCID_DEMO_URL;
  if ((!browserURL && !wsEndpoint) || !base) {
    console.log("demo_p_viz_idle_1: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to an isolated QA engine.");
    return;
  }
  assert(new URL(base).hostname === "127.0.0.1", "LUCID_DEMO_URL must be an isolated QA engine on 127.0.0.1");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ ...(wsEndpoint ? { browserWSEndpoint: wsEndpoint } : { browserURL }), defaultViewport: null });
  try {
    const page = (await browser.pages())[0] ?? (await browser.newPage());
    await page.setViewport({ width: 1400, height: 900 });
    console.log(JSON.stringify(await verifyVizIdle(page, base), null, 2));
    console.log("P-VIZ.IDLE1 passed: an idle agent's Agent Worlds panel says Send, has no turn to stop, and sends the prompt at once like the Fleet card.");
  } finally {
    browser.disconnect();
  }
}

if (import.meta.url === `file://${process.argv[1]?.replace(/\\/g, "/")}` || process.argv[1]?.endsWith("demo_p_viz_idle_1.mjs")) {
  main().catch((e) => { console.error(e?.stack ?? e); process.exit(1); });
}
