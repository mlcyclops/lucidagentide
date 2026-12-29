// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_orbit_stage_1.mjs
//
// P-ORBIT.STAGE1: prompts staged in the composer stay with the agent they were staged on. Against an isolated QA engine
// (scripted agents) it drives the Orbit view and the composer with real clicks and keys:
//   1. wide and dark, then narrow and light: two prompts are staged on agent-a, the composer goes to agent-b through the
//      Orbit. agent-b's box and stack are empty, both prompts wait in agent-a's own queue and run there in order, and
//      agent-b never gets one. The stack's controls are on top at their centers and auditBoxes is clean on the composer.
//      The old bundle fails here: the first prompt was in the box in front of agent-b and the second was gone;
//   2. a prompt staged on Main waits with Main while agent-b runs a turn, and runs once Main's turn has ended, also when
//      it ended while the composer was away;
//   3. after Stop a staged prompt does not start by itself; a queue the engine refuses is said, and that prompt and an
//      open "Queue for next turn or Push" question are back when agent-a is;
//   4. no page error. The lanes are removed at the end.
//
// Run (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7841, and Edge or Chrome with a CDP port):
//   LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7841/ node desktop/scripts/demo_p_orbit_stage_1.mjs
// LUCID_DEMO_SHOTS=<folder> keeps a picture of each step.

import { readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (c, m) => { if (!c) throw new Error(m); };
const same = (got, want, m) => assert(JSON.stringify(got) === JSON.stringify(want), `${m}: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`);
const SHORT = "[script penalty]", LONG = "[script release-notes]"; // turns of the scripted agent
const mark = (text) => /[A-Z]+-\w+/.exec(text)?.[0] ?? text.slice(0, 30);

async function engineApi(base) {
  const token = /<meta name="lucid-token" content="([^"]+)"/.exec(await (await fetch(base)).text())?.[1];
  assert(token, "no lucid-token meta on the engine page");
  const headers = { "x-lucid-token": token, "content-type": "application/json" };
  return async (path, body) => {
    const r = await fetch(new URL(path, base), body === undefined ? { headers } : { method: "POST", headers, body: JSON.stringify(body) });
    const j = await r.json().catch(() => null);
    return j?.data ?? j;
  };
}

async function until(fn, what, ms = 90_000) {
  for (const end = Date.now() + ms; ;) {
    const v = await fn();
    if (v) return v;
    assert(Date.now() < end, `not reached: ${what}`);
    await pause(200);
  }
}

export async function verifyOrbitStage(page, base, shots) {
  const api = await engineApi(base);
  const { workspace } = JSON.parse(readFileSync(join(tmpdir(), `lucid-qa-fleet-${new URL(base).port}`, "fleet.json"), "utf8"));
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e?.message ?? e)));
  const shot = async (name) => { if (shots) await page.screenshot({ path: join(shots, `${name}.png`) }); };
  await page.evaluateOnNewDocument(() => {
    localStorage.setItem("lucid.fleetHome.v1", "orbit");
    const real = window.fetch.bind(window);
    window.fetch = async (input, init) => { // __refuse: the engine's own answer when a queue is full
      const path = String(typeof input === "string" ? input : input.url);
      if (!window.__refuse || !path.endsWith("/api/fleet/queue")) return real(input, init);
      return new Response(JSON.stringify({ ok: true, data: { ok: false, reason: "queue is full" } }), { headers: { "content-type": "application/json" } });
    };
  });
  await page.setViewport({ width: 1500, height: 950 });
  await page.goto(base, { waitUntil: "domcontentloaded" });
  await page.waitForSelector("#input", { timeout: 30_000 });

  const click = async (sel) => {
    const at = await page.evaluate((q) => {
      const r = [...document.querySelectorAll(q)].map((n) => n.getBoundingClientRect()).find((b) => b.width > 0);
      return r && { x: r.left + r.width / 2, y: r.top + r.height / 2 };
    }, sel);
    if (at) await page.mouse.click(at.x, at.y);
    return !!at;
  };
  await pause(1500);
  for (let quiet = 0, tries = 0; quiet < 3; await pause(350)) {
    assert(++tries < 60, "a first-run question does not close");
    quiet = await click("#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], #toasts .toast .h button") ? 0 : quiet + 1;
  }

  const lane = async (id) => (await api("/api/fleet/status")).lanes.find((l) => l.id === id);
  const queued = async (id) => (await lane(id)).queued.map((q) => mark(q.text ?? q));
  const said = async (id) => (await api(`/api/fleet/transcript?laneId=${id}`)).turns.filter((t) => t.role === "user").map((t) => mark(t.text));
  const working = (id, name) => until(async () => (await lane(id)).status === "working", `${name} works`);
  const spawned = [];
  const spawn = async (name) => {
    const { id } = (await api("/api/fleet/spawn", { cwd: workspace, name })).lane;
    spawned.push(id);
    await api("/api/fleet/auto", { laneId: id, on: true, acceptRisk: true });
    await until(async () => (await lane(id)).status === "awaiting-input", `${name} is ready`);
    return id;
  };
  const seen = () => page.evaluate(() => ({
    box: document.querySelector("#input").value,
    stack: [...document.querySelectorAll("#queuedChip .q-text")].map((n) => n.textContent),
    tip: document.querySelector("#queuedChip .q-pill")?.dataset.tip ?? "",
    question: document.querySelector("#queueChooser .qc-text")?.textContent ?? "",
    on: document.querySelector(".composer-target-label")?.textContent ?? "Main",
    toasts: [...document.querySelectorAll("#toasts .toast")].map((t) => t.textContent.trim()),
  }));
  const empty = async (where) => { const s = await seen(); same([s.box, s.stack, s.question], ["", [], ""], `box, stack and question on ${where}`); };
  const orbitTo = async (id, name) => {
    assert(await click("#ctFleet"), "no Fleet button");
    await until(() => page.evaluate((lane) => document.querySelector(`.orbit-node[data-lane-id="${lane}"]`)?.getBoundingClientRect().width > 0, id), `${name} in the Orbit`, 30_000);
    await pause(1300); // the nodes move into place
    await click(`.orbit-node[data-lane-id="${id}"] .orbit-name`);
    await until(async () => (await seen()).on.startsWith(name), `the composer is on ${name}`, 15_000);
    await pause(700);
  };
  const toMain = async () => {
    await click(".composer-target-back");
    await until(async () => (await seen()).on === "Main", "the composer is on Main", 10_000);
    await pause(900);
  };
  const type = async (text) => { await click("#input"); await page.keyboard.type(text); await page.keyboard.press("Enter"); await pause(500); };
  const stage = async (text) => {
    await type(text);
    await page.waitForSelector("[data-qc-hold]", { visible: true, timeout: 8000 });
    await click("[data-qc-hold]");
    await pause(300);
  };
  const onTop = async (sel) => same(await page.evaluate((q) => [...document.querySelectorAll(q)].filter((n) => {
    const r = n.getBoundingClientRect();
    const hit = r.width > 0 && document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
    return hit !== false && !n.contains(hit);
  }).map((n) => n.className), sel), [], `${sel} covered at its center`);

  try {
    const spacing = {};
    for (const [look, theme, size] of [["wide-dark", "lucid-dark", { width: 1500, height: 950 }], ["narrow-light", "lucid-light", { width: 1000, height: 720 }]]) {
      await page.setViewport(size);
      await page.evaluate((t) => document.documentElement.setAttribute("data-theme", t), theme);
      const a = await spawn("agent-a"), b = await spawn("agent-b");
      await orbitTo(a, "agent-a");
      await type(`FIRST-A ${LONG}`);
      await working(a, "agent-a");
      await pause(1200);
      await stage(`SECOND-A ${SHORT}`);
      await stage(`THIRD-A ${SHORT}`);
      same((await seen()).stack.length, 2, "prompts staged on agent-a");
      await onTop("#queuedChip button, #send, #input");
      spacing[look] = await page.evaluate(auditBoxes, "#queuedChip", MIN_GAP);
      await shot(`1-${look}-staged-on-a`);
      await orbitTo(b, "agent-b");
      await empty("agent-b");
      await onTop("#send, #input");
      assert((await seen()).toasts.some((t) => t.includes("Staged on agent-a")), "nothing says where the prompts are");
      await shot(`2-${look}-on-b`);
      await until(async () => (await said(a)).length === 3 && (await lane(a)).status === "done", "agent-a ran its three prompts", 300_000);
      same(await said(a), ["FIRST-A", "SECOND-A", "THIRD-A"], "agent-a ran, in order");
      same(await said(b), [], "agent-b got");
      await toMain();
      for (const id of [a, b]) await api("/api/fleet/remove", { laneId: id });
      await until(async () => !(await api("/api/fleet/status")).lanes.some((l) => l.id === a || l.id === b), "both agents are gone", 30_000);
    }
    same(spacing, { "wide-dark": [], "narrow-light": [] }, "auditBoxes on the staged prompts");

    const a = await spawn("agent-a"), b = await spawn("agent-b");
    const mainSaid = () => page.evaluate(() => [...document.querySelectorAll("#thread .msg.user")].map((n) => /[A-Z]+-\w+/.exec(n.textContent)?.[0]).filter(Boolean));
    const mainRan = (text) => until(async () => { await click(".perm .perm-btn"); return (await mainSaid()).includes(text); }, `Main ran ${text}`);
    const mainIdle = () => until(async () => { await click(".perm .perm-btn"); return !(await api("/api/session/busy"))?.busy; }, "Main's turn ended", 120_000);
    await type(`FIRST-MAIN ${LONG}`);
    await pause(2500);
    await stage(`SECOND-MAIN ${SHORT}`);
    await orbitTo(b, "agent-b");
    await empty("agent-b");
    await type(`HELLO-B ${SHORT}`);
    await until(async () => (await said(b)).length > 0 && (await lane(b)).status === "done", "agent-b answered");
    await pause(2500);
    same(await said(b), ["HELLO-B"], "agent-b got");
    await toMain();
    await mainRan("SECOND-MAIN");
    await pause(2500);
    await mainIdle();
    await pause(1500);
    await type(`THIRD-MAIN ${LONG}`);
    await pause(2500);
    await stage(`FOURTH-MAIN ${SHORT}`);
    await orbitTo(b, "agent-b");
    await mainIdle();
    await pause(2000);
    same(await said(b), ["HELLO-B"], "agent-b got, after Main's turn ended elsewhere");
    await toMain();
    await mainRan("FOURTH-MAIN");
    await shot("3-main-ran");
    await mainIdle();

    await orbitTo(a, "agent-a");
    await type(`FOURTH-A ${LONG}`);
    await working(a, "agent-a");
    await pause(1500);
    await stage(`HELD-A ${SHORT}`);
    await click("#send"); // Stop
    await until(async () => (await lane(a)).status !== "working", "agent-a stopped", 20_000);
    await pause(800);
    await orbitTo(b, "agent-b");
    await empty("agent-b");
    await pause(3500);
    same([await said(a), await queued(a)], [["FOURTH-A"], []], "agent-a ran and queued, after Stop");
    await orbitTo(a, "agent-a");
    const held = await seen();
    same([held.stack.map(mark), held.tip.startsWith("Held because you pressed Stop")], [["HELD-A"], true], "held on agent-a");
    await click("[data-q-x]");

    await type(`FIFTH-A ${LONG}`);
    await working(a, "agent-a");
    await pause(1500);
    await stage(`REFUSED-A ${SHORT}`);
    await type(`OPEN-A ${SHORT}`);
    await page.evaluate(() => { window.__refuse = true; });
    await orbitTo(b, "agent-b");
    await empty("agent-b");
    assert((await seen()).toasts.some((t) => t.includes("Not staged on agent-a") && t.includes("queue is full")), "the refusal is not said");
    await onTop("#toasts .toast button");
    await shot("4-refused");
    await page.evaluate(() => { window.__refuse = false; });
    await orbitTo(a, "agent-a");
    const back = await seen();
    same([back.stack.map(mark), mark(back.question)], [["REFUSED-A"], "OPEN-A"], "stack and question back on agent-a");
    same(await said(b), ["HELLO-B"], "agent-b got, in the end");
    await shot("5-back-on-a");
    same(errors.filter((e) => !e.includes("SecurityError")), [], "page errors"); // a sandboxed preview frame has no storage
    return { spacing, agentA: await said(a), agentB: await said(b) };
  } catch (e) {
    await shot("error");
    for (const l of (await api("/api/fleet/status")).lanes) console.error(l.name, l.status, "queued", await queued(l.id), "ran", await said(l.id));
    throw e;
  } finally {
    for (const id of spawned) await api("/api/fleet/remove", { laneId: id }).catch(() => {});
  }
}

async function main() {
  const browserURL = process.env.LUCID_DEMO_BROWSER_URL;
  const wsEndpoint = process.env.LUCID_DEMO_CDP_URL;
  const base = process.env.LUCID_DEMO_URL;
  if ((!browserURL && !wsEndpoint) || !base) {
    console.log("demo_p_orbit_stage_1: set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to an isolated QA engine.");
    return;
  }
  assert(new URL(base).hostname === "127.0.0.1", "LUCID_DEMO_URL must be an isolated QA engine on 127.0.0.1");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ ...(wsEndpoint ? { browserWSEndpoint: wsEndpoint } : { browserURL }), defaultViewport: null });
  try {
    const page = (await browser.pages())[0] ?? (await browser.newPage());
    console.log(JSON.stringify(await verifyOrbitStage(page, base, process.env.LUCID_DEMO_SHOTS), null, 2));
    console.log("P-ORBIT.STAGE1 passed: staged prompts stay with their agent, Main's wait with Main, and a refused one comes back.");
  } finally {
    browser.disconnect();
  }
}

if (process.argv[1]?.endsWith("demo_p_orbit_stage_1.mjs")) {
  main().catch((e) => { console.error(e?.stack ?? e); process.exit(1); });
}
