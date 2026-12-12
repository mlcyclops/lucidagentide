// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_fleet_promote_1.mjs
//
// P-FLEET.PROMOTE1: real-browser proof that "Talk to this agent from the main chat" on a Fleet card takes the
// user TO the composer, and that the composer shows the agent's tool calls at the fleet card's detail. Before,
// the card button attached the composer but left the Fleet dock open on top of it, and every past tool call
// read as one "[ran N tool calls: ...]" line (live ones as bare title chips). Against the scripted QA engine
// (start_qa_fleet.mjs), at a wide and a narrow window, with real mouse input, it proves:
//   1. the card's promote button is the topmost element at its center, and clicking it minimizes the dock to
//      its pill (agents keep running) and puts keyboard focus in the composer, which is on top at its center;
//   2. the seeded thread draws one expandable tool chip (.tchip) per recorded tool call and no "[ran" text;
//   3. opening a chip shows the drilldown: the plain-words doing line and the command or the code;
//   4. a turn started from outside the composer while attached (the lane's queue) streams into the composer as
//      the same chips, one per call (a call's settle update never adds a second chip), with no bare title notes;
//   5. the attached bubble passes the spacing audit (auditBoxes, ADR-0633).
//
// Run: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811, open the URL in a browser with remote debugging, then
//   LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_fleet_promote_1.mjs

import { readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const SIZES = [{ name: "wide", width: 1440, height: 840 }, { name: "narrow", width: 1000, height: 720 }];
const PROMPT = "[script release-notes] Write the release notes and changelog";
const HOME_KEY = "lucid.fleetHome.v1";

export async function verifyFleetPromote(page, workspace) {
  const assert = (condition, message) => { if (!condition) throw new Error(message); };
  const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const errors = [];
  const onError = (e) => errors.push(String(e?.message ?? e));
  page.on("pageerror", onError);
  const cdp = await page.createCDPSession();
  const until = async (read, what, ms = 8000) => {
    const end = Date.now() + ms;
    for (;;) {
      const v = await read();
      if (v) return v;
      if (Date.now() > end) throw new Error(what);
      await pause(80);
    }
  };
  const token = () => page.$eval('meta[name="lucid-token"]', (m) => m.content);
  const api = async (path, body) => {
    const t = await token();
    return page.evaluate(async (p, b, tk) => (await fetch(p, { method: b ? "POST" : "GET", headers: { "content-type": "application/json", "x-lucid-token": tk }, body: b ? JSON.stringify(b) : undefined })).json(), path, body ?? null, t);
  };
  const laneView = async (id) => ((await api("/api/fleet/status")).data?.lanes ?? []).find((l) => l.id === id);
  /** Run one scripted turn on the lane from OUTSIDE the composer (its own prompt stream, read to its end in the page
   *  the way the fleet card reads it, never through the composer), answering its one approval ask. */
  const runTurn = async (id) => {
    const before = (await api(`/api/fleet/transcript?laneId=${encodeURIComponent(id)}`)).data?.turns?.length ?? 0;
    const t = await token();
    await page.evaluate((laneId, text, tk) => {
      void fetch("/api/fleet/prompt", { method: "POST", headers: { "content-type": "application/json", "x-lucid-token": tk }, body: JSON.stringify({ laneId, text }) })
        .then(async (r) => { const rd = r.body.getReader(); for (;;) { const { done } = await rd.read(); if (done) break; } })
        .catch(() => {});
    }, id, PROMPT, t);
    await until(async () => {
      const l = await laneView(id);
      if (l?.status === "needs-approval") await api("/api/fleet/answer", { laneId: id, allow: true, scope: "session" });
      const n = (await api(`/api/fleet/transcript?laneId=${encodeURIComponent(id)}`)).data?.turns?.length ?? 0;
      return n >= before + 2 && l && l.status !== "working" && l.status !== "needs-approval";
    }, "the scripted lane turn never settled", 120_000);
    const turns = (await api(`/api/fleet/transcript?laneId=${encodeURIComponent(id)}`)).data.turns;
    return turns[turns.length - 1];
  };
  const dockState = () => page.evaluate(() => {
    const d = document.getElementById("fleetDock");
    return { dock: !d ? "none" : d.hidden ? "hidden" : "shown", genie: !!d?.classList.contains("genie-anim"), pill: !!document.getElementById("fleetDockPill")?.isConnected };
  });
  /** A fresh QA profile asks first-run questions (role, email, gov, provider, coach marks): skip each, a few rounds. */
  const passGates = async () => {
    for (let i = 0; i < 6; i++) {
      const hit = await page.evaluate((sel) => {
        const b = [...document.querySelectorAll(sel)].find((x) => x.getBoundingClientRect().width > 0);
        b?.click();
        return !!b;
      }, "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], #toasts .toast .h button");
      if (!hit) return;
      await pause(250);
    }
  };
  const openDock = async () => {
    await passGates();
    for (let i = 0; i < 3; i++) {
      const s = await dockState();
      if (s.dock === "shown" && !s.genie) return;
      const sel = s.pill ? "#fleetDockPill" : "#ctFleet";
      const c = await page.$eval(sel, (e) => { const r = e.getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2 }; });
      await page.mouse.click(c.x, c.y);
      try { await until(async () => { const t = await dockState(); return t.dock === "shown" && !t.genie; }, "", 3000); return; } catch { /* press again */ }
    }
    throw new Error("the Fleet dock did not open");
  };
  const threadReport = () => page.evaluate(() => {
    const thread = document.getElementById("thread");
    const text = thread?.innerText ?? "";
    return {
      chips: thread.querySelectorAll(".msg.assistant .tchip").length,
      ranText: /\[ran[ :]/.test(text),
      bareNotes: thread.querySelectorAll(".msg.assistant .note-chip").length,
    };
  });

  // a page left open across an engine restart holds a dead token: start from this engine's page
  await page.reload({ waitUntil: "domcontentloaded" });
  await page.waitForSelector('meta[name="lucid-token"]', { timeout: 20000 });
  const spawned = await api("/api/fleet/spawn", { cwd: workspace, name: "Promote QA" });
  assert(spawned.ok && spawned.data?.ok && spawned.data.lane, `could not spawn the QA lane: ${JSON.stringify(spawned)}`);
  const laneId = spawned.data.lane.id;
  await until(async () => { const l = await laneView(laneId); return l && l.status !== "starting"; }, "the QA lane never started", 30_000);
  const first = await runTurn(laneId);
  const firstTools = first.tools?.length ?? 0;
  assert(firstTools >= 3, `the scripted turn recorded too few tool calls to prove anything (${firstTools})`);

  const results = [];
  const homeBefore = await page.evaluate((k) => localStorage.getItem(k), HOME_KEY);
  try {
    await page.evaluate((k) => localStorage.setItem(k, "grid"), HOME_KEY); // the Fleet button opens the card grid
    for (const size of SIZES) {
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 1, mobile: false });
      await api("/api/fleet/demote", {});
      await page.reload({ waitUntil: "domcontentloaded" });
      await page.waitForSelector("#input", { visible: true, timeout: 20000 });
      await openDock();
      const card = `#fleetDock .fleet-card[data-lane="${laneId}"]`;
      const btnSel = `${card} [data-fleet-promote]`;
      await page.waitForSelector(btnSel, { visible: true, timeout: 15000 });
      await page.$eval(btnSel, (b) => b.scrollIntoView({ block: "nearest" }));
      // 1. the button is on top, and one real click lands the user in the composer
      const at = await page.$eval(btnSel, (b) => {
        const r = b.getBoundingClientRect();
        const x = r.left + r.width / 2, y = r.top + r.height / 2;
        const hit = document.elementFromPoint(x, y);
        return { x, y, onTop: !!hit && b.contains(hit) };
      });
      assert(at.onTop, `${size.name}: the promote button is covered at its center`);
      await page.mouse.click(at.x, at.y);
      await until(async () => { const s = await dockState(); return s.dock === "hidden" && s.pill && !s.genie; }, `${size.name}: the Fleet dock stayed open over the composer after promote (${JSON.stringify(await dockState())})`);
      const focus = await until(() => page.evaluate(() => {
        const input = document.getElementById("input");
        if (document.activeElement !== input) return null;
        const r = input.getBoundingClientRect();
        const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
        return { onTop: !!hit && (hit === input || input.contains(hit)) };
      }), `${size.name}: the composer did not take keyboard focus after promote`);
      assert(focus.onTop, `${size.name}: something covers the composer after promote`);
      // 2. one expandable chip per recorded tool call, no "[ran" bookkeeping text
      const seeded = await until(async () => { const r = await threadReport(); return r.chips ? r : null; }, `${size.name}: the seeded thread has no tool chips`);
      const recorded = ((await api(`/api/fleet/transcript?laneId=${encodeURIComponent(laneId)}`)).data.turns ?? []).reduce((n, t) => n + (t.tools?.length ?? 0), 0);
      assert(seeded.chips === recorded, `${size.name}: ${seeded.chips} chips for ${recorded} recorded tool calls`);
      assert(!seeded.ranText, `${size.name}: the thread still shows "[ran ..." bookkeeping text instead of chips`);
      assert(!seeded.bareNotes, `${size.name}: a tool call rendered as a bare note chip`);
      // 3. the drilldown: doing line + the command or code, opened with a real click
      const chip = await page.$eval("#thread .msg.assistant .tchip", (b) => { b.scrollIntoView({ block: "center" }); const r = b.getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2 }; });
      await page.mouse.click(chip.x, chip.y);
      const drill = await until(() => page.evaluate(() => {
        const p = document.querySelector("#thread .msg.assistant .tinline.open");
        if (!p) return null;
        return { doing: p.querySelector(".tinline-doing")?.textContent?.trim() ?? "", tool: p.querySelector(".tinline-tool")?.textContent?.trim() ?? "", body: (p.querySelector("pre, .code, table, .diff")?.textContent ?? "").trim() };
      }), `${size.name}: clicking a chip did not open its drilldown`);
      assert(drill.doing && drill.tool.startsWith("Tool:") && drill.body, `${size.name}: the drilldown is missing its detail (${JSON.stringify(drill)})`);
      // 5. spacing on the attached bubble
      await page.evaluate(() => {
        document.getElementById("demoPromoteMsg")?.removeAttribute("id");
        const m = [...document.querySelectorAll("#thread .msg.assistant")].filter((x) => x.querySelector(".tchip")).pop();
        if (m) { m.id = "demoPromoteMsg"; m.scrollIntoView({ block: "start" }); }
      });
      const spacing = await page.evaluate(auditBoxes, "#demoPromoteMsg", MIN_GAP);
      assert(!spacing.length, `${size.name}: spacing audit failed: ${spacing.slice(0, 4).join("; ")}`);
      results.push({ size: size.name, chips: seeded.chips, drill: { doing: drill.doing, tool: drill.tool } });
    }
    // 4. a turn started outside the composer streams in as the same chips, one per call
    const before = (await threadReport()).chips;
    const second = await runTurn(laneId);
    const want = second.tools?.length ?? 0;
    const live = await until(async () => { const r = await threadReport(); return r.chips >= before + want ? r : null; }, `the watched turn did not stream its ${want} tool calls into the composer as chips`, 20_000);
    assert(live.chips === before + want, `the watched turn drew ${live.chips - before} chips for ${want} calls (a settle update added a second chip)`);
    assert(!live.bareNotes && !live.ranText, "the watched turn drew a bare title note or [ran text");
    results.push({ watched: { calls: want, chips: live.chips - before } });
    assert(!errors.length, `page errors: ${errors.join(" | ")}`);
  } finally {
    page.off("pageerror", onError);
    await page.evaluate((k, v) => { if (v === null) localStorage.removeItem(k); else localStorage.setItem(k, v); }, HOME_KEY, homeBefore).catch(() => {});
    await api("/api/fleet/demote", {}).catch(() => {});
    await api("/api/fleet/stop", { laneId }).catch(() => {});
    await cdp.send("Emulation.clearDeviceMetricsOverride").catch(() => {});
    await cdp.detach().catch(() => {});
  }
  return results;
}

if (import.meta.main || (typeof process !== "undefined" && process.argv[1]?.endsWith("demo_p_fleet_promote_1.mjs"))) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const browserURL = process.env.LUCID_DEMO_BROWSER_URL;
  const url = process.env.LUCID_DEMO_URL;
  if ((!endpoint && !browserURL) || !url) throw new Error("Set LUCID_DEMO_CDP_URL (or LUCID_DEMO_BROWSER_URL) and LUCID_DEMO_URL.");
  const port = new URL(url).port;
  const workspace = process.env.LUCID_DEMO_WORKSPACE || JSON.parse(readFileSync(join(tmpdir(), `lucid-qa-fleet-${port}`, "fleet.json"), "utf8")).workspace;
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ ...(endpoint ? { browserWSEndpoint: endpoint } : { browserURL }), defaultViewport: null, protocolTimeout: 180_000 });
  try {
    const page = (await browser.pages()).find((p) => p.url().startsWith(url));
    if (!page) throw new Error(`No page at ${url}`);
    console.log(JSON.stringify(await verifyFleetPromote(page, workspace), null, 2));
    console.log("P-FLEET.PROMOTE1 passed: promoting a Fleet card minimizes the dock and focuses the composer; the composer shows every tool call as an expandable chip with its detail, seeded and live, one chip per call.");
  } finally { await browser.disconnect(); }
}
