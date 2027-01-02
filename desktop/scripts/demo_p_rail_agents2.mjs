// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_rail_agents2.mjs
//
// P-RAIL.AGENTS2 and P-RAIL.BOARD1 (ADR-0876): real-browser check of the Agents panel and the agents' message board.
// Its own engine in a throwaway home, a scripted model, a stand-in World Watch and its own browser profile.
//   1. The rail's expand button opens Security and Memory while the rail shows the metrics, and the Agents panel
//      while it shows the Agents.
//   2. The panel lists Main and a Fleet lane with their subagents. A click on a subagent shows its assignment and
//      steps; the focus and the open row survive the polls, and new steps arrive.
//   3. Docked right, docked bottom and floating, wide and narrow, dark and light: every control is on top at its
//      middle, and auditBoxes (P-SPACING.1) passes.
//   4. With Ask Lucid up in the same place, each button brings its own window to the front; Esc closes only the one
//      with the focus, and the focus goes back to the button. Both minimized, the two pills do not touch.
//   5. A lane's agent posts with board_post, Main's agent reads it with board_read inside the untrusted envelope, and
//      the user's post from the panel reaches both. A team post is seen, a user's team post is sent, and an agent's is
//      refused until the user allows it.
//
// Run: bun desktop/scripts/demo_p_rail_agents2.mjs (CHROME_PATH picks the browser). LUCID_DEMO_SHOTS=<folder> keeps stills.

import { appendFileSync, existsSync, mkdirSync, mkdtempSync, openSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import puppeteer from "puppeteer-core";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const REPO = join(import.meta.dirname, "..", "..");
const chrome = [process.env.CHROME_PATH, "C:/Program Files/Google/Chrome/Application/chrome.exe", "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", "/usr/bin/google-chrome", "/usr/bin/chromium"].find((p) => p && existsSync(p));
if (!chrome) throw new Error("Set CHROME_PATH to a Chromium binary.");
const shots = process.env.LUCID_DEMO_SHOTS;
if (shots) mkdirSync(shots, { recursive: true });

const root = mkdtempSync(join(tmpdir(), "lucid-agents2-"));
const HOME = join(root, "home"), WS = join(root, "harbor"), DATA = join(root, "data"), SETTINGS = join(HOME, ".omp", "lucid-gui.json");
for (const d of [join(HOME, ".omp", "agent"), join(HOME, ".lucid-board"), WS, DATA]) mkdirSync(d, { recursive: true });

// The scripted model: "TOOL <name> <json>" in the newest user message calls that tool once; its answer is kept.
const answers = [], seen = [];
const model = Bun.serve({ port: 0, hostname: "127.0.0.1", async fetch(req) {
  if (!new URL(req.url).pathname.endsWith("/chat/completions")) return Response.json({ object: "list", data: [{ id: "scripted", object: "model" }] });
  const { messages, tools } = await req.json(), textOf = (m) => (typeof m?.content === "string" ? m.content : (m?.content ?? []).map((c) => c.text ?? "").join("\n"));
  seen.push(JSON.stringify(messages));
  const from = messages.findLastIndex((m) => m.role === "user" && /TOOL |hello/.test(textOf(m))), want = /TOOL (\w+) (\{.*\})/.exec(textOf(messages[from]));
  const done = messages.slice(from + 1).find((m) => m.role === "tool");
  if (want && done && !answers.some((a) => a.at === from && a.call === want[0])) answers.push({ at: from, call: want[0], text: textOf(done) });
  const chunk = (delta, finish_reason) => `data: ${JSON.stringify({ id: "c", object: "chat.completion.chunk", created: 0, model: "scripted", choices: [{ index: 0, delta, finish_reason }] })}\n\n`;
  const parts = want && !done && tools?.length
    ? [chunk({ role: "assistant", content: null, tool_calls: [{ index: 0, id: "call_1", type: "function", function: { name: want[1], arguments: want[2] } }] }, null), chunk({}, "tool_calls")]
    : [chunk({ role: "assistant", content: "The harbor map is **ready**." }, null), chunk({}, "stop")];
  return new Response(`${parts.join("")}data: [DONE]\n\n`, { headers: { "content-type": "text/event-stream" } });
} });
// World Watch on this PC, with one agent on another machine.
const teamSaid = [];
const watch = Bun.serve({ port: 0, hostname: "127.0.0.1", async fetch(req) {
  if (req.method === "POST") { if (req.headers.get("x-world-watch") !== "1") return new Response("", { status: 403 }); teamSaid.push(await req.json()); return Response.json({ ok: true }); }
  return Response.json({ board: {
    agents: [{ key: "ann@x/pc2/1", name: "Selene", machine: "ANN-PC", status: "working", task: "Cutting the coast tiles", conn: "c1", subagents: [{ name: "CoastTiles", status: "working", task: "Reading the coast line" }] }],
    messages: [{ id: 1, at: Date.now() - 300_000, from: "ann@x/pc2/1", to: "all", name: "Selene", text: "The coast tiles are mine today." }],
  } });
} });
writeFileSync(join(HOME, ".omp", "agent", "models.yml"), `providers:\n  xai:\n    baseUrl: "http://127.0.0.1:${model.port}/v1"\n    api: openai-completions\n    apiKey: XAI_API_KEY\n    models:\n      - { id: grok-4.3, name: "Stand-in", contextWindow: 200000, maxTokens: 8000 }\n`);
writeFileSync(SETTINGS, JSON.stringify({ workspace: WS, lastModel: "xai/grok-4.3", chosenModel: "xai/grok-4.3", userRole: "developer", attributionMode: "workstation" }));

const free = Bun.serve({ port: 0, hostname: "127.0.0.1", fetch: () => new Response() }), PORT = free.port;
await free.stop(true);
const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^(LUCID_|PI_|OMP_|FAKE_|XDG_)|_API_KEY$/i.test(k)));
Object.assign(env, {
  HOME, USERPROFILE: HOME, APPDATA: join(HOME, "AppData"), LOCALAPPDATA: join(HOME, "Local"), XAI_API_KEY: "stand-in", PORT: String(PORT), LUCID_DATA_ROOT: DATA, WORLD_WATCH_PORT: String(watch.port),
  LUCID_GUI_SETTINGS_FILE: SETTINGS, LUCID_JOB_OS_TASKS: "0", LUCID_OMP_BIN: join(REPO, "node_modules", ".bin", process.platform === "win32" ? "omp.exe" : "omp"),
});
const engine = Bun.spawn([process.execPath, join(REPO, "desktop", "dev.ts")], { cwd: REPO, env, stdin: "ignore", stdout: openSync(join(root, "out.log"), "w"), stderr: openSync(join(root, "err.log"), "w") });
const base = `http://127.0.0.1:${PORT}`, pause = (ms) => Bun.sleep(ms);
const problems = [];
const check = (ok, what) => { if (ok) console.log(`   ok - ${what}`); else { problems.push(what); console.log(`   x  ${what}`); } };
const quiet = (ok, what) => { if (!ok) check(false, what); };
async function until(what, ms, f) {
  for (const end = Date.now() + ms; Date.now() < end; await pause(250)) { const v = await f(); if (v) return v; }
  check(false, `timed out: ${what}`);
  return null;
}

let browser;
try {
  const token = await until("the engine starts", 120_000, () => fetch(base).then(async (r) => /<meta name="lucid-token" content="([^"]+)"/.exec(await r.text())?.[1]).catch(() => ""));
  if (!token) throw new Error("no engine");
  const [app, css] = await Promise.all(["/app.js", "/styles.css"].map(async (p) => (await fetch(base + p)).text()));
  check(app.includes("Open the Agents panel") && css.includes(".ap-av.work::after"), "the served app.js and styles.css have the Agents panel");
  const headers = { "x-lucid-token": token, "content-type": "application/json", origin: base };
  const post = async (p, body) => (await fetch(base + p, { method: "POST", headers, body: JSON.stringify(body) })).json();
  const chat = async (text) => { await (await fetch(`${base}/api/chat`, { method: "POST", headers, body: JSON.stringify({ text }) })).text(); };
  await chat("hello");

  // Main's session, with the transcripts two subagents would have written beside it.
  const sessions = join(HOME, ".omp", "agent", "sessions");
  const file = await until("Main's session is on disk", 20_000, () => (existsSync(sessions) ? readdirSync(sessions, { recursive: true }).map(String).filter((f) => f.endsWith(".jsonl")).map((f) => join(sessions, f))[0] : null));
  const runs = file.slice(0, -6);
  mkdirSync(runs, { recursive: true });
  const line = (o) => `${JSON.stringify({ id: "x", parentId: null, timestamp: new Date().toISOString(), ...o })}\n`;
  const call = (name, args) => line({ type: "message", message: { role: "assistant", content: [{ type: "toolCall", id: "t", name, arguments: args }] } });
  const start = (kind, task, ago) => line({ type: "session", version: 3, cwd: WS, timestamp: new Date(Date.now() - ago).toISOString() }) + line({ type: "session_init", systemPrompt: "x", agent: kind }) + line({ type: "model_change", model: "anthropic/claude-haiku-5-5" }) + line({ type: "message", message: { role: "user", content: [{ type: "text", text: task }] } });
  const scout = join(runs, "HarborDepthReader.jsonl");
  writeFileSync(scout, start("scout", "Find where the harbor depth comes from, and list the files.", 80_000) + line({ type: "message", message: { role: "assistant", content: [{ type: "thinking", thinking: "The depth is probably in the tile reader." }] } }) + call("grep", { i: "Finding the depth reader", pattern: "depth" }) + call("read", { i: "Reading the tile reader", path: "tiles.ts" }));
  writeFileSync(join(runs, "PierWriter.jsonl"), start("task", "Write the pier labels.", 400_000) + call("edit", { path: "pier.ts" }));
  writeFileSync(join(runs, "PierWriter.md"), "done");

  const lane = (await post("/api/fleet/spawn", { cwd: WS, name: "Maps" })).data?.lane;
  check(!!lane?.id, "a Fleet lane started");
  const prompt = async (text) => { await (await fetch(`${base}/api/fleet/prompt`, { method: "POST", headers, body: JSON.stringify({ laneId: lane.id, text }) })).text(); };

  browser = await puppeteer.launch({ executablePath: chrome, headless: true, userDataDir: join(root, "chrome"), protocolTimeout: 240_000, args: ["--no-sandbox", "--force-device-scale-factor=1"] });
  const page = await browser.newPage();
  await page.setViewport({ width: 1440, height: 900 });
  page.on("console", (m) => { if (process.env.LUCID_DEMO_LOG) console.log("   [page]", m.text().slice(0, 400)); });
  page.on("pageerror", (e) => check(false, `page error: ${String(e).slice(0, 300)}`));
  await page.evaluateOnNewDocument(() => { if (window === top && !localStorage.getItem("lucid.rail.view")) localStorage.setItem("lucid.rail.view", "metrics"); });
  await page.goto(base, { waitUntil: "domcontentloaded" });
  const gates = async () => {
    for (let i = 0; i < 12; i++) {
      const hit = await page.evaluate(() => {
        const b = [...document.querySelectorAll("#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], #toasts .toast .h button")].find((x) => x.getBoundingClientRect().width > 0);
        b?.click();
        return !!b;
      });
      await pause(hit ? 300 : 120);
    }
  };
  // The first start keeps all six of the browser's connections busy for a while: this request is answered once they are free.
  await pause(3000); await page.evaluate(() => fetch("/api/managed").then((r) => r.arrayBuffer()));
  await gates(); await pause(1500); await gates();
  const shot = async (name) => { if (shots) await page.screenshot({ path: join(shots, `${name}.png`) }); };
  const shown = (sel) => page.evaluate((s) => { const e = document.querySelector(s); return !!e && !e.hidden && e.getBoundingClientRect().width > 0; }, sel);
  const P = ".ap-dock", ready = () => until("the panel lists the agents", 15_000, () => page.evaluate(() => document.querySelectorAll(".ap-dock .ap-card").length >= 3));

  console.log("1. What the expand button opens");
  if (!(await page.$eval("#inspector", (i) => i.classList.contains("rail")))) await page.click("#inspCollapse");
  await pause(500);
  await page.click("#railExpand"); await pause(500);
  check(!(await page.$eval("#inspector", (i) => i.classList.contains("rail"))) && !(await shown(P)), "with the metrics shown, Security and Memory expand");
  await page.click("#inspCollapse"); await pause(500);
  await page.click("#railAgents"); await pause(300);
  check((await page.$eval("#railExpand", (b) => b.getAttribute("aria-label"))) === "Open the Agents panel", "with the Agents shown, the button says it opens the Agents panel");
  // Opened while the window counts as hidden (covered by another one), it catches up as soon as the window is seen.
  await page.evaluate(() => { Object.defineProperty(document, "hidden", { configurable: true, get: () => true }); });
  await page.click("#railExpand"); await pause(1500);
  check(await page.evaluate(() => document.querySelectorAll(".ap-dock .ap-card").length === 0), "opened in a hidden window it asks for nothing");
  await page.evaluate(() => { delete document.hidden; document.dispatchEvent(new Event("visibilitychange")); });
  check(await page.waitForFunction(() => document.querySelectorAll(".ap-dock .ap-card").length >= 3, { timeout: 4000 }).then(() => true, () => false), "and is up to date at once when the window is seen");
  await ready(); await pause(600);
  check((await shown(P)) && (await page.$eval("#inspector", (i) => i.classList.contains("rail"))), "and it does, over the page; the rail stays");

  console.log("2. Agents, subagents and their steps");
  const text = () => page.$eval("#apAgents", (e) => e.innerText);
  let t = await text();
  if (!t.includes("Main")) { console.log(await page.evaluate(() => JSON.stringify({ hidden: document.hidden, asked: performance.getEntriesByType("resource").filter((r) => /agents.live|api.board/.test(r.name)).map((r) => [r.name.slice(-30), r.responseStatus, Math.round(r.duration)]), line: document.querySelector("[data-ap-line]").textContent }))); throw new Error("empty panel"); }
  for (const w of ["Main", "Maps", "Waiting on subagents", "HarborDepthReader", "Reading the tile reader", "1 finished subagent in the last day", "On other machines", "Selene", "ANN-PC"]) check(t.includes(w), `the list shows "${w}"`);
  check(!t.includes("PierWriter"), "a finished subagent is folded away");
  await page.click("[data-past=master]"); await pause(200);
  check((await text()).includes("PierWriter"), "a click lists it");
  const openRow = '[data-open="master/HarborDepthReader"]';
  await page.click(openRow);
  await until("its steps arrive", 8000, async () => (await text()).includes("Find where the harbor depth comes from"));
  t = await text();
  check(["The depth is probably in the tile reader.", "Finding the depth reader", "scout", "haiku-5-5"].every((w) => t.includes(w)), "a click on a subagent shows its assignment, kind, model, thinking and tools");
  appendFileSync(scout, call("bash", { i: "Counting the harbor tiles", command: "ls" }));
  await until("a new step arrives while the row is open", 12_000, async () => (await text()).includes("Counting the harbor tiles"));
  check(await page.evaluate((s) => document.activeElement?.matches(s), openRow), "the focus stays on the row through the polls");
  await page.click("[data-open=master]");
  await until("Main's own steps", 8000, async () => (await text()).includes("The harbor map is"));
  check((await page.$eval("[data-k=master] .ap-said", (e) => e.textContent)) === "The harbor map is ready.", "Main's last words are shown without markup");

  console.log("3. Every layout");
  const before3 = problems.length;
  const controls = `${P} :is(button,select,textarea,input)`;
  const audit = async (where) => {
    const bad = await page.evaluate((sel) => [...document.querySelectorAll(sel)].filter((b) => b.getClientRects().length > 0).flatMap((b) => {
      b.scrollIntoView({ block: "nearest" });
      const r = b.getBoundingClientRect(), x = r.left + r.width / 2, y = r.top + r.height / 2, hit = document.elementFromPoint(x, y);
      return hit === b || b.contains(hit) ? [] : [`${b.getAttribute("aria-label") || b.textContent.trim().slice(0, 30) || b.className} under ${hit?.className || hit?.tagName}`];
    }), controls);
    for (const b of bad) check(false, `${where}: ${b}`);
    for (const v of await page.evaluate(auditBoxes, P, MIN_GAP)) check(false, `${where}: ${v}`);
    const wide = await page.$eval(P, (e) => [...e.querySelectorAll("*")].filter((x) => x.scrollWidth > x.clientWidth + 1 && getComputedStyle(x).overflowX === "auto").map((x) => x.className));
    quiet(wide.length === 0, `${where}: scrolls sideways: ${wide.join(", ")}`);
  };
  for (const [size, width] of [["wide", 1440], ["narrow", 820]]) for (const mode of ["right", "bottom", "floating"]) {
    await page.setViewport({ width, height: 900 });
    await page.click(`${P} .ald-tool[data-mode=${mode}]`);
    for (const theme of ["dark", "light"]) for (const tab of ["agents", "board"]) {
      await page.evaluate((v) => { document.documentElement.dataset.theme = v; }, `lucid-${theme}`);
      await page.click(`${P} .ap-tab[data-tab=${tab}]`); await pause(450);
      await audit(`${size} ${mode} ${theme} ${tab}`);
      if (size === "narrow" && mode === "right") quiet((await page.$eval(P, (e) => Math.round(innerWidth - e.getBoundingClientRect().right))) === 0, `narrow right: the panel stands at the window's edge`);
      await page.$$eval(`${P} .ap-list`, (l) => l.forEach((x) => { x.scrollTop = 0; }));
      await shot(`${tab}-${size}-${mode}-${theme}`);
    }
  }
  check(problems.length === before3, "right, bottom and floating, wide and narrow, dark and light: controls on top, boxes apart");
  await page.evaluate(() => { document.documentElement.dataset.theme = "lucid-dark"; });
  await page.setViewport({ width: 1440, height: 900 });
  await page.click(`${P} .ald-tool[data-mode=right]`);

  console.log("4. Beside Ask Lucid");
  const A = ".al-dock:not(.ap-dock)";
  const top = () => page.evaluate((p) => { const r = document.querySelector(p).getBoundingClientRect(), e = document.elementFromPoint(r.left + r.width / 2, r.top + 300)?.closest(".ald"); return e?.classList.contains("ap-dock") ? "agents" : e ? "ask" : "page"; }, P);
  const ask = async () => { await page.keyboard.down("Control"); await page.keyboard.down("Shift"); await page.keyboard.press("L"); await page.keyboard.up("Shift"); await page.keyboard.up("Control"); await pause(500); };
  await ask();
  check((await top()) === "ask", "Ask Lucid opens over the panel");
  await page.click("#railExpand"); await pause(500);
  check((await top()) === "agents" && (await shown(A)), "the expand button brings the panel back on top, Ask Lucid stays open");
  await ask();
  check((await top()) === "ask", "and Ask Lucid's key brings Ask Lucid back");
  await page.click("#railExpand"); await pause(500);
  await page.focus(`${P} .ap-tab[aria-selected=true]`);
  await page.keyboard.press("Escape"); await pause(500);
  check(!(await shown(P)) && (await shown(A)), "Esc in the panel closes the panel only");
  check(await page.evaluate(() => document.activeElement?.id === "railExpand"), "the focus is back on the expand button");
  await page.click("#railExpand"); await pause(500);
  for (const mode of ["right", "bottom"]) {
    for (const d of [P, A]) {
      await page.$eval(`${d} .ald-tool[data-mode=${mode}]`, (b) => b.click());
      await page.$eval(`${d} .ald-tool[aria-label=Minimize]`, (b) => b.click());
    }
    await pause(700);
    const pills = await page.$$eval(".ald-pill:not([hidden])", (ps) => ps.map((p) => p.getBoundingClientRect().toJSON()));
    const apart = pills.length === 2 && (pills[0].right + 6 <= pills[1].left || pills[1].right + 6 <= pills[0].left || pills[0].bottom + 6 <= pills[1].top || pills[1].bottom + 6 <= pills[0].top);
    check(apart, `minimized on the ${mode}, the two pills do not touch`);
    await shot(`pills-${mode}`);
    await page.$$eval(".ald-pill:not([hidden])", (ps) => ps.forEach((p) => p.click())); await pause(500);
  }
  // One minimized while the other is up: its pill is not under it.
  for (const [min, other] of [[P, A], [A, P]]) for (const mode of ["right", "bottom", "floating"]) {
    await page.$eval(`${other} .ald-tool[data-mode=${mode}]`, (b) => b.click());
    await page.$eval(`${min} .ald-tool[data-mode=right]`, (b) => b.click());
    await page.$eval(`${min} .ald-tool[aria-label=Minimize]`, (b) => b.click()); await pause(600);
    const seen = await page.$eval(".ald-pill:not([hidden])", (p) => { const r = p.getBoundingClientRect(); return [[0.06, 0.5], [0.5, 0.5], [0.94, 0.5]].every(([x, y]) => p.contains(document.elementFromPoint(r.left + r.width * x, r.top + r.height * y))); });
    check(seen, `${min === P ? "the Agents" : "Ask Lucid's"} pill is clear of the other window docked ${mode}`);
    await page.$eval(".ald-pill:not([hidden])", (p) => p.click()); await pause(500);
  }
  await page.$eval(`${P} .ald-tool[data-mode=right]`, (b) => b.click());
  await page.$eval(`${A} .ald-close`, (b) => b.click()); await pause(400);
  check(!(await page.evaluate(() => document.documentElement.classList.contains("ask-b"))), "a closed dock gives its space back");

  console.log("5. The board");
  await page.click(`${P} .ap-tab[data-tab=board]`);
  const board = () => page.$eval(".ap-posts", (e) => e.innerText);
  await until("the team's post is shown", 10_000, async () => (await board()).includes("The coast tiles are mine today."));
  await prompt(`TOOL board_post ${JSON.stringify({ text: "I take the harbor map. Nobody else please." })}`);
  check(answers.at(-1)?.text.includes("1 other agent reads it"), `the lane's agent posted for everybody (${answers.at(-1)?.text.slice(0, 90)})`);
  await until("the lane's post is on the board", 12_000, async () => (await board()).includes("I take the harbor map."));
  await chat(`TOOL board_read {}`);
  const read = answers.at(-1)?.text ?? "";
  check(/UNTRUSTED_CONTENT_START[\s\S]*Maps to everybody: I take the harbor map[\s\S]*UNTRUSTED_CONTENT_END/.test(read), "Main's agent reads it inside the untrusted envelope");
  check(read.includes("Selene [team]") && read.includes(`Maps (${lane.id})`), "with the team's post and the addresses it can use");

  await page.select("#apTo", lane.id);
  await page.click(".ap-input"); await page.type(".ap-input", "Stop at the pier, please."); await page.keyboard.press("Enter");
  await until("the user's post is on the board", 8000, async () => (await board()).includes("Stop at the pier, please."));
  check((await page.$eval("[data-ap-note]", (e) => e.textContent)) === "Posted. 1 agent reads it at the next step." && (await page.$eval(".ap-input", (e) => e.value)) === "", "the user posts to one agent from the panel");
  const before = seen.length;
  await prompt(`TOOL board_read {}`);
  check(seen.slice(before).some((m) => m.includes("Stop at the pier, please.")), "and that agent gets it");

  await prompt(`TOOL board_post ${JSON.stringify({ text: "Hello team.", to: "team" })}`);
  check(answers.at(-1)?.text.includes("has not allowed") && teamSaid.length === 0, "an agent's team post is refused before the user allows it");
  await page.click(".ap-allow input"); await pause(500);
  await prompt(`TOOL board_post ${JSON.stringify({ text: "Hello team, from the lane.", to: "team" })}`);
  check(teamSaid.length === 1 && teamSaid[0].as === "Maps (LUCID)" && teamSaid[0].to === "all", `once allowed it is sent, under the agent's name (${JSON.stringify(teamSaid[0])})`);
  await page.select("#apTo", "team");
  check((await page.$eval("[data-ap-note]", (e) => e.textContent)).includes("Everybody on the team"), "the panel says who reads a team post");
  await page.click(".ap-input"); await page.type(".ap-input", "Good work."); await page.click(`${P} .al-send`);
  await until("the user's team post is sent", 8000, () => teamSaid.some((m) => m.human === true && m.text === "Good work."));
  await shot("board-final");
  const wrong = await fetch(`${base}/api/agent/board-read?t=wrong`, { method: "POST", body: JSON.stringify({ target: "master" }) });
  check(wrong.status === 403, "the board refuses a caller without a token");

  await page.click(`${P} .ald-close`); await pause(600);
  const asked = await page.evaluate(async () => { const n = () => performance.getEntriesByType("resource").filter((r) => r.name.includes("/api/agents/live")).length, a = n(); await new Promise((r) => setTimeout(r, 6000)); return n() - a; });
  check(asked === 0, "a closed panel asks the engine for nothing");
} catch (e) {
  check(false, e.stack ?? String(e));
  console.log(readFileSync(join(root, "err.log"), "utf8").slice(-2000));
} finally {
  await browser?.close().catch(() => {});
  engine.kill(); await engine.exited;
  await model.stop(true); await watch.stop(true);
  for (let i = 0; i < 20; i++) { try { rmSync(root, { recursive: true, force: true }); break; } catch { await pause(500); } } // Windows frees the children's files late
}
console.log(problems.length ? `\nP-RAIL.AGENTS2 FAILED: ${problems.length} problems.` : "\nP-RAIL.AGENTS2 demo: all checks passed");
process.exit(problems.length ? 1 : 0);
