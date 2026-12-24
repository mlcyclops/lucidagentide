// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_fleet_ask_1.mjs
//
// P-FLEET.ASK1 (ADR-0862): real-browser check of an agent's request in every window that shows it: the grid card,
// the composer dock, the vitals popover, the orbit, the Visualize pop-out (mouse and keyboard) and the Knowledge
// World. In each, an agent asks twice and the first request is answered late: the window's press is held on its way
// while the request is answered elsewhere and the second one opens. Then, wide (1440) and narrow (820), dark and
// light (the grid card's note leaves after 6 s, so the grid card gets one late answer per size and theme):
//   1. the second request is shown with "The request has changed. The new one is shown.";
//   2. document.elementFromPoint at the middle of Allow and Deny hits that button;
//   3. auditBoxes (P-SPACING.1) passes on the surface;
//   4. the second command has not run.
// Visualize by keyboard: Enter, a and d answer the painted request only, and Esc closes and gives the focus back.
// A held key: in every window, Enter is held on Allow (in the Visualize pop-out also a) while the request changes
// and for 1.5 s after; the key's repeats answer nothing, the second request stays open and its command does not run.
// It starts its own engine on a free port with its own HOME and an offline stand-in model, and its own Chromium.
//
// Run: CHROME_PATH=<a Chromium, not your own Chrome> bun desktop/scripts/demo_p_fleet_ask_1.mjs
// LUCID_DEMO_SHOTS=<folder> also keeps a still of every window, size and theme.
// LUCID_DEMO_WINDOWS=grid,dock,vitals,orbit,visualize,keys,world,held checks only those (vitals needs dock before it).
// LUCID_DEMO_HELD=<n> runs each held-key row n times (default 1).
// LUCID_DEMO_MODEL_DELAY=<ms> makes the stand-in model wait that long before each request after a turn's first.

import { existsSync, mkdirSync, mkdtempSync, openSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import puppeteer from "puppeteer-core";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const REPO = join(import.meta.dirname, "..", "..");
const NOTE = "The request has changed. The new one is shown.";
const SIZES = [["wide", 1440], ["narrow", 820]];
const THEMES = ["dark", "light"];
const chrome = process.env.CHROME_PATH;
if (!chrome) throw new Error("Set CHROME_PATH to a Chromium binary.");
const only = process.env.LUCID_DEMO_WINDOWS?.split(",");
const wants = (w) => !only || only.includes(w);
const delay = Number(process.env.LUCID_DEMO_MODEL_DELAY) || 0;
const shots = process.env.LUCID_DEMO_SHOTS;
if (shots) mkdirSync(shots, { recursive: true });

const root = mkdtempSync(join(tmpdir(), "lucid-fleet-ask-"));
const HOME = join(root, "home"), WS = join(root, "ws"), DATA = join(root, "data"), SETTINGS = join(HOME, ".omp", "lucid-gui.json");
for (const d of [join(HOME, ".omp", "agent"), WS, DATA]) mkdirSync(d, { recursive: true });

// The stand-in model: one bash call per "CMD:" line of the latest prompt that has any, then "finished".
let calls = 0;
const text = (c) => typeof c === "string" ? c : Array.isArray(c) ? c.map((x) => x.text ?? "").join("") : "";
const model = Bun.serve({ port: 0, hostname: "127.0.0.1", async fetch(req) {
  if (!new URL(req.url).pathname.endsWith("/chat/completions")) return Response.json({ object: "list", data: [{ id: "scripted", object: "model" }] });
  const { messages } = await req.json();
  const from = messages.findLastIndex((m) => m.role === "user" && text(m.content).includes("CMD:"));
  const cmds = from < 0 ? [] : [...text(messages[from].content).matchAll(/CMD: (.*)$/gm)].map((m) => m[1]);
  const after = messages.slice(from + 1);
  const ours = new Set(after.flatMap((m) => (m.tool_calls ?? []).filter((c) => c.function?.name === "bash").map((c) => c.id)));
  const done = after.filter((m) => m.role === "tool" && ours.has(m.tool_call_id)).length;
  if (done > 0 && done < cmds.length) await Bun.sleep(delay);
  const chunk = (delta, finish_reason) => `data: ${JSON.stringify({ id: `c${calls}`, object: "chat.completion.chunk", created: 0, model: "scripted", choices: [{ index: 0, delta, finish_reason }] })}\n\n`;
  const parts = done < cmds.length
    ? [chunk({ role: "assistant", content: null, tool_calls: [{ index: 0, id: `call_${++calls}`, type: "function", function: { name: "bash", arguments: JSON.stringify({ i: "Making a marker file", command: cmds[done] }) } }] }, null), chunk({}, "tool_calls")]
    : [chunk({ role: "assistant", content: "finished" }, null), chunk({}, "stop")];
  return new Response(`${parts.join("")}data: [DONE]\n\n`, { headers: { "content-type": "text/event-stream" } });
} });
writeFileSync(join(HOME, ".omp", "agent", "models.yml"), `providers:\n  offline:\n    baseUrl: "http://127.0.0.1:${model.port}/v1"\n    api: openai-completions\n    auth: none\n    models:\n      - id: "scripted"\n        name: "scripted"\n        reasoning: false\n        input: [text]\n        supportsTools: true\n        cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 }\n        contextWindow: 200000\n        maxTokens: 2048\n`);
writeFileSync(join(HOME, ".omp", "agent", "config.yml"), "modelRoles:\n  default: offline/scripted\n");
writeFileSync(SETTINGS, JSON.stringify({ workspace: WS }));

const free = Bun.serve({ port: 0, hostname: "127.0.0.1", fetch: () => new Response() });
const PORT = free.port;
await free.stop(true);
const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^(LUCID_|PI_|OMP_|FAKE_|ANTHROPIC|OPENAI|XDG_)/i.test(k)));
Object.assign(env, { HOME, PORT: String(PORT), LUCID_DATA_ROOT: DATA, LUCID_GUI_SETTINGS_FILE: SETTINGS, LUCID_JOB_OS_TASKS: "0", LUCID_OMP_BIN: join(REPO, "node_modules", ".bin", "omp") });
const engine = Bun.spawn([process.execPath, join(REPO, "desktop", "dev.ts")], { cwd: REPO, env, stdin: "ignore", stdout: openSync(join(root, "out.log"), "w"), stderr: openSync(join(root, "err.log"), "w") });
const base = `http://127.0.0.1:${PORT}`;

const problems = [];
const check = (ok, what) => { if (!ok) { problems.push(what); console.log(`  x ${what}`); } };
const pause = (ms) => Bun.sleep(ms);
const ran = (f) => existsSync(join(WS, f));
let browser;
let dismiss = async () => {}; // the agent's holder outlives the engine unless the agent is dismissed first
try {
  let token = "";
  for (let i = 0; i < 240 && !token; i++) {
    token = await fetch(base).then(async (r) => /<meta name="lucid-token" content="([^"]+)"/.exec(await r.text())?.[1] ?? "").catch(() => "");
    if (!token) await pause(500);
  }
  if (!token) throw new Error(`the engine did not start:\n${readFileSync(join(root, "err.log"), "utf8").slice(-2000)}`);
  const headers = { "x-lucid-token": token, "content-type": "application/json", origin: base };
  const post = async (p, body) => (await fetch(base + p, { method: "POST", headers, body: JSON.stringify(body) })).json();
  const until = async (what, f) => {
    for (let i = 0; i < 600; i++) { const v = await f(); if (v) return v; await pause(100); }
    throw new Error(`timeout: ${what}`);
  };

  const spawned = await post("/api/fleet/spawn", { cwd: WS, name: "w", model: "offline/scripted" });
  if (!spawned.data?.ok) throw new Error(`spawn: ${JSON.stringify(spawned)}`);
  const laneId = spawned.data.lane.id;
  dismiss = () => post("/api/fleet/remove", { laneId, force: true });
  const lane = async () => (await (await fetch(`${base}/api/fleet/status`, { headers })).json()).data.lanes[0];
  const openAsk = (want) => until(`request ${want}`, async () => { const a = (await lane()).pendingApproval; return a?.summary.includes(want) && a; });

  browser = await puppeteer.launch({ executablePath: chrome, headless: true, userDataDir: join(root, "chrome"), protocolTimeout: 240_000, args: ["--no-sandbox", "--force-device-scale-factor=1", "--use-angle=swiftshader", "--enable-unsafe-swiftshader"] });
  const page = await browser.newPage();
  page.on("pageerror", (e) => check(false, `page error: ${String(e).slice(0, 300)}`));
  let hold = null; // while set, the window's answers wait here
  await page.setRequestInterception(true);
  page.on("request", async (r) => {
    if (hold && r.method() === "POST" && r.url().endsWith("/api/fleet/answer")) { hold.sent.push(JSON.parse(r.postData())); await hold.gate; }
    r.continue().catch(() => {});
  });

  // first-run cards and toasts are put away, as a user would
  const gates = async () => {
    for (let i = 0; i < 8; i++) {
      const hit = await page.evaluate(() => {
        const b = [...document.querySelectorAll("#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], #toasts .toast .h button")].find((x) => x.getBoundingClientRect().width > 0);
        b?.click();
        return !!b;
      });
      if (!hit) return;
      await pause(300);
    }
  };
  /** Where `sel` is, and whether it is the topmost thing at its own middle. */
  const at = (sel) => page.$eval(sel, (b) => {
    b.scrollIntoView({ block: "nearest", inline: "nearest" });
    const r = b.getBoundingClientRect(), x = r.left + r.width / 2, y = r.top + r.height / 2;
    const h = document.elementFromPoint(x, y);
    return { x, y, top: !!h && b.contains(h), under: h ? `${h.tagName}.${h.className} "${h.innerText?.replace(/\s+/g, " ").slice(0, 160)}"` : "nothing" };
  });
  const click = async (sel) => {
    await page.waitForSelector(sel, { visible: true, timeout: 30_000 });
    let p = await at(sel);
    // a first-run card can arrive late, and a scene that is still moving can carry its badge under the header
    for (let i = 0; i < 20 && !p.top; i++) { await gates(); await pause(250); p = await at(sel); }
    if (!p.top) throw new Error(`${sel} is under ${p.under}`);
    await page.mouse.click(p.x, p.y);
  };
  const theme = (t) => page.evaluate((v) => { document.documentElement.dataset.theme = v; }, `lucid-${t}`);
  const fresh = async (fleetHome) => {
    await page.setViewport({ width: 1440, height: 840 });
    await page.goto(base, { waitUntil: "domcontentloaded" });
    await page.evaluate((v) => localStorage.setItem("lucid.fleetHome.v1", v), fleetHome);
    await page.reload({ waitUntil: "domcontentloaded" });
    await page.waitForSelector("#input", { timeout: 60_000 });
    await pause(2500);
    await gates();
    await theme("dark");
  };

  /** A turn that asks twice; returns once the window shows the first request. */
  const twoRequests = async (tag, show, allow) => {
    const turn = fetch(`${base}/api/fleet/prompt`, { method: "POST", headers, body: JSON.stringify({ laneId, text: `CMD: touch ${tag}-1\nCMD: touch ${tag}-2` }) }).then((r) => r.text());
    const one = await openAsk(`${tag}-1`);
    await show();
    await page.waitForSelector(allow, { visible: true, timeout: 30_000 });
    await pause(900);
    return { turn, one };
  };
  /** `press` is held on its way; request 1 is answered elsewhere and request 2 opens; then the press arrives. */
  const answeredLate = async (tag, one, surface, press) => {
    const gate = Promise.withResolvers();
    const h = hold = { gate: gate.promise, sent: [] };
    await press();
    await until(`${tag}: the window's answer`, () => h.sent.length > 0);
    hold = null;
    await post("/api/fleet/answer", { laneId, askId: one.id, allow: true });
    await openAsk(`${tag}-2`);
    gate.resolve();
    check(h.sent[0].askId === one.id, `${tag}: the window did not send the id it showed`);
    await page.waitForFunction((s, note) => document.querySelector(s)?.innerText.includes(note), { timeout: 15_000, polling: 100 }, surface, NOTE)
      .catch(async () => {
        const state = await page.$eval(surface, (e) => (e.hidden || !e.getBoundingClientRect().width ? "not on screen" : "on screen")).catch(() => "not there");
        check(false, `${tag}: no "${NOTE}" (${surface} is ${state})`);
      });
    await pause(300);
    check(!ran(`${tag}-2`), `${tag}: the second command ran`);
  };
  /** The given sizes and themes (all four by default) of the surface as it stands. */
  const look = async (tag, surface, buttons, sizes = SIZES, themes = THEMES, name = tag) => {
    for (const [size, width] of sizes) {
      await page.setViewport({ width, height: 840 });
      await pause(600);
      for (const t of themes) {
        await theme(t);
        await pause(200);
        const where = `${name} ${size} ${t}`;
        const shown = await page.$eval(surface, (e) => e.innerText.replace(/\s+/g, " ")).catch(() => "");
        check(shown.includes(`${tag}-2`), `${where}: the open request is not shown`);
        check(shown.includes(NOTE), `${where}: the note is not shown`);
        for (const [button, sel] of Object.entries(buttons)) {
          let p = await at(sel).catch(() => null);
          for (let i = 0; i < 30 && p && !p.top; i++) { await pause(200); p = await at(sel).catch(() => null); } // a popover follows a resize
          check(p?.top, `${where}: ${button} ${p ? `is under ${p.under}` : "is not there"}`);
        }
        for (const f of await page.evaluate(auditBoxes, surface, MIN_GAP)) check(false, `${where}: ${f}`);
        if (shots) await page.screenshot({ path: join(shots, `${name}-${size}-${t}.png`) });
        console.log(`  checked ${where}`);
      }
    }
    await page.setViewport({ width: 1440, height: 840 });
    await theme("dark");
    await pause(600);
  };
  const finish = async (tag, turn) => {
    await until(`${tag}: the second request closed`, async () => !(await lane()).pendingApproval).catch(async (e) => {
      check(false, `${tag}: the window's Deny did not close the request (${e.message})`);
      const open = (await lane()).pendingApproval;
      if (open) await post("/api/fleet/answer", { laneId, askId: open.id, allow: false });
    });
    await turn;
    check(!ran(`${tag}-2`), `${tag}: the second command ran`);
    console.log(`${tag}: done`);
  };
  /** One window by mouse: show it, press Allow late, look, then Deny the request now shown. A window that stops
   *  part way is reported, its open request is denied and the next window is still checked. */
  const window_ = async (tag, { show, surface, allow, deny }) => {
    let turn;
    try {
      const two = await twoRequests(tag, show, allow);
      turn = two.turn;
      await answeredLate(tag, two.one, surface, () => click(allow));
      await look(tag, surface, { Allow: allow, Deny: deny });
      await click(deny);
    } catch (e) {
      check(false, `${tag}: ${String(e?.message ?? e)}`);
      const open = (await lane()).pendingApproval;
      if (open) await post("/api/fleet/answer", { laneId, askId: open.id, allow: false });
    }
    if (turn) await finish(tag, turn);
  };

  /** A held key: `key` goes down on the focused `allow` (its answer is held on its way), request 1 is answered
   *  elsewhere, request 2 opens, the answer arrives, and the key keeps repeating for 1.5 s. Request 2 must still be
   *  open and its command not run; then the key goes up and the request is denied. */
  const heldKey = async (tag, key, { show, allow }) => {
    let turn;
    try {
      const two = await twoRequests(tag, show, allow);
      turn = two.turn;
      const gate = Promise.withResolvers();
      const h = hold = { gate: gate.promise, sent: [] };
      await page.focus(allow);
      await page.keyboard.down(key);
      await until(`${tag}: the window's answer`, () => h.sent.length > 0);
      await post("/api/fleet/answer", { laneId, askId: two.one.id, allow: true });
      await openAsk(`${tag}-2`);
      hold = null;
      gate.resolve();
      for (let i = 0; i < 30; i++) { await page.keyboard.down(key); await pause(50); } // a second down of a held key is a repeat
      const open = (await lane()).pendingApproval;
      check(open?.summary.includes(`${tag}-2`), `${tag}: the held key answered the second request`);
      check(!ran(`${tag}-2`), `${tag}: the second command ran`);
      await page.keyboard.up(key);
      if (open) await post("/api/fleet/answer", { laneId, askId: open.id, allow: false });
    } catch (e) {
      check(false, `${tag}: ${String(e?.message ?? e)}`);
      await page.keyboard.up(key).catch(() => {});
      const open = (await lane()).pendingApproval;
      if (open) await post("/api/fleet/answer", { laneId, askId: open.id, allow: false });
    }
    if (turn) await finish(tag, turn);
  };
  const heldRuns = wants("held") ? Number(process.env.LUCID_DEMO_HELD) || 1 : 0;
  const held = async (name, keys, win) => {
    for (const key of keys) for (let n = 1; n <= heldRuns; n++) await heldKey(`held-${name}-${key.toLowerCase()}-${n}`, key, win);
  };

  const card = `#fleetDock .fleet-card[data-lane="${laneId}"]`;
  const grid = async () => { await click("#ctFleet"); await page.waitForSelector(card, { visible: true, timeout: 30_000 }); await pause(1200); await gates(); };
  await fresh("grid");
  for (const size of wants("grid") ? SIZES : []) {
    for (const t of THEMES) {
      const tag = `grid-${size[0]}-${t}`, allow = `${card} [data-fleet-allow]`, denyBtn = `${card} [data-fleet-deny]`;
      await page.setViewport({ width: size[1], height: 840 });
      await theme(t);
      const { turn, one } = await twoRequests(tag, async () => { if (!(await page.$(card))) await grid(); }, allow);
      await answeredLate(tag, one, card, () => click(allow));
      await look(tag, card, { Allow: allow, Deny: denyBtn }, [size], [t], "grid");
      await page.setViewport({ width: size[1], height: 840 });
      await theme(t);
      await click(denyBtn);
      await finish(tag, turn);
    }
  }
  await held("grid", ["Enter"], { show: async () => { if (!(await page.$(card))) await grid(); }, allow: `${card} [data-fleet-allow]` });

  // the composer's dock and the vitals popover, with the agent attached (in the same page: vitals follows the dock)
  const attach = async () => { await grid(); await click(`${card} [data-fleet-promote]`); await pause(1500); await gates(); };
  await fresh("grid");
  let attached = false;
  const attachOnce = async () => { if (!attached) { await attach(); attached = true; } };
  if (wants("dock")) await window_("dock", { show: attachOnce, surface: "#spokeAskDock", allow: `#spokeAskDock [data-spoke-ask="once"]`, deny: `#spokeAskDock [data-spoke-ask="deny"]` });
  if (wants("vitals")) await window_("vitals", {
    show: async () => { await page.waitForSelector("#spokeAskDock", { visible: true }); await click("#spokeBanner .spoke-chip-sec"); },
    surface: ".spoke-vit", allow: `.spoke-vit [data-vit-answer="once"]`, deny: `.spoke-vit [data-vit-answer="deny"]`,
  });
  await held("dock", ["Enter"], { show: attachOnce, allow: `#spokeAskDock [data-spoke-ask="once"]` });
  await held("vitals", ["Enter"], {
    show: async () => { await attachOnce(); await page.waitForSelector("#spokeAskDock", { visible: true }); if (!(await page.$(`.spoke-vit [data-vit-answer="once"]`))) await click("#spokeBanner .spoke-chip-sec"); },
    allow: `.spoke-vit [data-vit-answer="once"]`,
  });

  const node = `#orbitView .orbit-node[data-lane-id="${laneId}"]`;
  const orbit = async () => { await click("#ctFleet"); await page.waitForSelector(node, { visible: true, timeout: 30_000 }); await pause(1500); await gates(); };
  await fresh("orbit");
  let orbitOpen = false;
  const orbitOnce = async () => { if (!orbitOpen) { await orbit(); orbitOpen = true; } };
  if (wants("orbit")) await window_("orbit", { show: orbitOnce, surface: node, allow: `${node} [data-orbit-allow]`, deny: `${node} [data-orbit-deny]` });
  await held("orbit", ["Enter"], { show: orbitOnce, allow: `${node} [data-orbit-allow]` });

  const pop = "[data-viz-ask]", badge = "[data-viz-ask-badge]", once = `${pop} [data-viz-ask-act=once]`, deny = `${pop} [data-viz-ask-act=deny]`;
  const viz = async () => { await click("#ctViz"); await page.waitForSelector(badge, { visible: true, timeout: 60_000 }); await pause(1500); await gates(); };
  await fresh("grid");
  if (wants("visualize")) await window_("visualize", { show: async () => { await viz(); await click(badge); }, surface: pop, allow: once, deny });

  // the same pop-out by keyboard: opened from its badge, answered with Enter, a and d, closed with Esc
  await fresh("grid");
  const focused = (sel) => page.evaluate((s) => !!document.activeElement?.matches(s), sel);
  const openByKey = async () => {
    await page.waitForSelector(badge, { visible: true, timeout: 30_000 });
    await page.focus(badge);
    await page.keyboard.press("Enter");
  };
  let shown = false;
  for (const [tag, key] of wants("keys") ? [["enter", "Enter"], ["key-a", "a"], ["key-d", "d"]] : []) {
    let turn;
    try {
      const two = await twoRequests(tag, async () => { if (!shown) { await viz(); shown = true; } await openByKey(); }, once);
      turn = two.turn;
      check(await focused("[data-viz-ask-act=once]"), `${tag}: the focus did not move into the pop-out`);
      await page.keyboard.press("Escape");
      check(await page.$eval(pop, (e) => e.hidden), `${tag}: Esc did not close the pop-out`);
      check(await focused(badge), `${tag}: Esc did not give the focus back to the badge`);
      await openByKey();
      await answeredLate(tag, two.one, pop, () => page.keyboard.press(key));
      check(await focused("[data-viz-ask-act=once]"), `${tag}: the focus is not on the pop-out's first button after the late answer`);
      await page.keyboard.press("d");
    } catch (e) {
      check(false, `${tag}: ${String(e?.message ?? e)}`);
      const open = (await lane()).pendingApproval;
      if (open) await post("/api/fleet/answer", { laneId, askId: open.id, allow: false });
    }
    if (turn) await finish(tag, turn);
  }
  await held("visualize", ["Enter", "a"], { show: async () => { if (!shown) { await viz(); shown = true; } await openByKey(); }, allow: once });

  // the same pop-out with the key kept down: it repeats, as a keyboard does, while the answer is on its way and
  // for two seconds after the next request is shown
  for (const [tag, key] of wants("held") ? [["held-enter", "Enter"], ["held-a", "a"]] : []) {
    let turn, down = false, repeats;
    try {
      const two = await twoRequests(tag, async () => { if (!shown) { await viz(); shown = true; } await openByKey(); }, once);
      turn = two.turn;
      await answeredLate(tag, two.one, pop, async () => {
        await page.keyboard.down(key);
        down = true;
        repeats = (async () => { while (down) { await pause(40); if (down) await page.keyboard.down(key); } })();
      });
      await pause(2000);
      check(!ran(`${tag}-2`), `${tag}: the second command ran while the key was down`);
      check((await lane()).pendingApproval?.summary.includes(`${tag}-2`), `${tag}: the request shown did not stay open while the key was down`);
    } catch (e) {
      check(false, `${tag}: ${String(e?.message ?? e)}`);
    } finally {
      down = false;
      await repeats;
      await page.keyboard.up(key);
    }
    const open = (await lane()).pendingApproval;
    if (open) await post("/api/fleet/answer", { laneId, askId: open.id, allow: false });
    if (turn) await finish(tag, turn);
  }

  // the Knowledge World, opened from the Knowledge panel
  await fresh("grid");
  const world = ".kgw-asks";
  let worldOpen = false;
  const worldOnce = async () => {
    if (worldOpen) return;
    await click('.rail-btn[data-rail="knowledge"]'); await pause(1500); await gates(); await click("#kgWorld"); await pause(3000); await gates();
    worldOpen = true;
  };
  if (wants("world")) await window_("world", { show: worldOnce, surface: world, allow: `${world} [data-kgw-ask-act=once]`, deny: `${world} [data-kgw-ask-act=deny]` });
  await held("world", ["Enter"], { show: worldOnce, allow: `${world} [data-kgw-ask-act=once]` });
} catch (e) {
  check(false, String(e?.stack ?? e));
} finally {
  await browser?.close().catch(() => {});
  await dismiss().catch(() => {});
  engine.kill();
  await engine.exited;
  await model.stop(true);
  rmSync(root, { recursive: true, force: true });
}

if (problems.length) console.error(`P-FLEET.ASK1 FAILED: ${problems.length} problems.`);
else console.log("P-FLEET.ASK1 passed: in every window a late answer shows the open request, Allow and Deny are on top, the second command did not run and the boxes are spaced.");
process.exit(problems.length ? 1 : 0);
