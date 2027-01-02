// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_ask_2.mjs
//
// P-ASK.2 (ADR-0863): real-browser check of the request cards for calls omp asks about with a form. In Ask mode the
// agent writes a 400-line file, in Agent mode it runs a long eval. For each, wide (1440) and narrow (820), dark and
// light:
//   1. the card is shown and nothing has run yet;
//   2. document.elementFromPoint at the middle of every button hits that button, though the text is long;
//   3. auditBoxes (P-SPACING.1) passes on the card.
//   4. P-CHAT.COMPACT1 (ADR-0874): a tool request is one line over its buttons, and the command of an exec request
//      shows about four lines; a click on the line opens the whole call, the buttons stay in reach, a second click
//      closes it.
// Then a real click on Reject or Block leaves the disk as it was, and one on Allow runs the call. An answered tool
// request is one line that says what was decided, and still opens.
// Last, a model that thinks: in the main chat and on a Fleet card the thinking is one line while it streams, a click
// opens it and it stays open as more arrives, and once the answer is there it is one line.
// It starts its own engine on a free port with its own HOME and an offline stand-in model, and its own Chromium.
//
// Run: CHROME_PATH=<a Chromium, not your own Chrome> bun desktop/scripts/demo_p_ask_2.mjs
// LUCID_DEMO_SHOTS=<folder> also keeps a still of every card, size and theme.

import { existsSync, mkdirSync, mkdtempSync, openSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import puppeteer from "puppeteer-core";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const REPO = join(import.meta.dirname, "..", "..");
const SIZES = [["wide", 1440], ["narrow", 820]];
const THEMES = ["dark", "light"];
const chrome = process.env.CHROME_PATH;
if (!chrome) throw new Error("Set CHROME_PATH to a Chromium binary.");
const shots = process.env.LUCID_DEMO_SHOTS;
if (shots) mkdirSync(shots, { recursive: true });

const root = mkdtempSync(join(tmpdir(), "lucid-ask-"));
const HOME = join(root, "home"), WS = join(root, "ws"), DATA = join(root, "data"), SETTINGS = join(HOME, ".omp", "lucid-gui.json");
for (const d of [join(HOME, ".omp", "agent"), WS, DATA]) mkdirSync(d, { recursive: true });

const lines = (n) => Array.from({ length: n }, (_, i) => `// line ${i + 1} of a long text the user has to be able to read before saying yes`).join("\n");
const evalCode = (file) => `${lines(40)}\nrequire("fs").writeFileSync(${JSON.stringify(join(WS, file))}, "ran")`;
const CALLS = {
  "write-no": { mode: "ask", tool: "write", args: { path: "write-no.txt", content: lines(400) }, file: "write-no.txt", press: "Reject" },
  "write-yes": { mode: "ask", tool: "write", args: { path: "write-yes.txt", content: lines(400) }, file: "write-yes.txt", press: "Allow once" },
  "eval-no": { mode: "agent", tool: "eval", args: { language: "js", code: evalCode("eval-no.txt") }, file: "eval-no.txt", press: "Block" },
  "eval-yes": { mode: "agent", tool: "eval", args: { language: "js", code: evalCode("eval-yes.txt") }, file: "eval-yes.txt", press: "Allow once (this command)" },
};

const THINK = "the whole of this thought should take no room until somebody asks for it";
const model = Bun.serve({ port: 0, hostname: "127.0.0.1", async fetch(req) {
  if (!new URL(req.url).pathname.endsWith("/chat/completions")) return Response.json({ object: "list", data: [{ id: "scripted", object: "model" }] });
  const { messages, tools } = await req.json();
  const from = messages.findLastIndex((m) => m.role === "user");
  const name = /CALL: ([\w-]+)/.exec(JSON.stringify(messages[from]?.content ?? ""))?.[1];
  const call = tools?.length && !messages.slice(from + 1).some((m) => m.role === "tool") ? CALLS[name] : undefined;
  const chunk = (delta, finish_reason) => `data: ${JSON.stringify({ id: "c", object: "chat.completion.chunk", created: 0, model: "scripted", choices: [{ index: 0, delta, finish_reason }] })}\n\n`;
  if (/THINK/.test(JSON.stringify(messages[from]?.content ?? "")) && tools?.length) {
    const slow = new ReadableStream({ async start(c) {
      const put = (s) => c.enqueue(new TextEncoder().encode(s));
      put(chunk({ role: "assistant", content: null }, null));
      for (let i = 0; i < 60; i++) { put(chunk({ reasoning_content: `${i}: ${THINK}\n` }, null)); await Bun.sleep(200); }
      put(chunk({ content: "finished thinking" }, null)); put(chunk({}, "stop")); put("data: [DONE]\n\n"); c.close();
    } });
    return new Response(slow, { headers: { "content-type": "text/event-stream" } });
  }
  const parts = call
    ? [chunk({ role: "assistant", content: null, tool_calls: [{ index: 0, id: `call_${name}`, type: "function", function: { name: call.tool, arguments: JSON.stringify(call.args) } }] }, null), chunk({}, "tool_calls")]
    : [chunk({ role: "assistant", content: "finished" }, null), chunk({}, "stop")];
  return new Response(`${parts.join("")}data: [DONE]\n\n`, { headers: { "content-type": "text/event-stream" } });
} });
writeFileSync(join(HOME, ".omp", "agent", "models.yml"), `providers:\n  xai:\n    baseUrl: "http://127.0.0.1:${model.port}/v1"\n    api: openai-completions\n    apiKey: XAI_API_KEY\n    models:\n      - { id: grok-4.3, name: "Stand-in", reasoning: true, contextWindow: 200000, maxTokens: 8000 }\n`);
writeFileSync(SETTINGS, JSON.stringify({ workspace: WS, lastModel: "xai/grok-4.3" }));

const free = Bun.serve({ port: 0, hostname: "127.0.0.1", fetch: () => new Response() });
const PORT = free.port;
await free.stop(true);
const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^(LUCID_|PI_|OMP_|FAKE_|XDG_)|_API_KEY$/i.test(k)));
Object.assign(env, {
  HOME, USERPROFILE: HOME, APPDATA: join(HOME, "AppData"), LOCALAPPDATA: join(HOME, "Local"), XAI_API_KEY: "stand-in", PORT: String(PORT), LUCID_DATA_ROOT: DATA,
  LUCID_GUI_SETTINGS_FILE: SETTINGS, LUCID_JOB_OS_TASKS: "0", LUCID_OMP_BIN: join(REPO, "node_modules", ".bin", process.platform === "win32" ? "omp.exe" : "omp"),
});
const engine = Bun.spawn([process.execPath, join(REPO, "desktop", "dev.ts")], { cwd: REPO, env, stdin: "ignore", stdout: openSync(join(root, "out.log"), "w"), stderr: openSync(join(root, "err.log"), "w") });
const base = `http://127.0.0.1:${PORT}`;

const problems = [];
const check = (ok, what) => { if (!ok) { problems.push(what); console.log(`  x ${what}`); } };
const pause = (ms) => Bun.sleep(ms);
let browser;
try {
  let token = "";
  for (let i = 0; i < 240 && !token; i++) {
    token = await fetch(base).then(async (r) => /<meta name="lucid-token" content="([^"]+)"/.exec(await r.text())?.[1] ?? "").catch(() => "");
    if (!token) await pause(500);
  }
  if (!token) throw new Error(`the engine did not start:\n${readFileSync(join(root, "err.log"), "utf8").slice(-2000)}`);
  const css = await (await fetch(`${base}/styles.css`)).text();
  check(css.includes(".perm-line .perm-actions{"), "the served styles.css has the one-line request");
  const headers = { "x-lucid-token": token, "content-type": "application/json", origin: base };
  const post = async (p, body) => (await fetch(base + p, { method: "POST", headers, body: JSON.stringify(body) })).json();

  browser = await puppeteer.launch({ executablePath: chrome, headless: true, userDataDir: join(root, "chrome"), protocolTimeout: 240_000, args: ["--no-sandbox", "--force-device-scale-factor=1"] });
  const page = await browser.newPage();
  await page.setViewport({ width: 1440, height: 900 });
  page.on("pageerror", (e) => check(false, `page error: ${String(e).slice(0, 300)}`));
  await page.goto(base, { waitUntil: "domcontentloaded" });
  // First-run cards and toasts are put away, as a user would.
  const gates = async () => {
    for (let i = 0; i < 10; i++) {
      const hit = await page.evaluate(() => {
        const b = [...document.querySelectorAll("#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], #toasts .toast .h button")].find((x) => x.getBoundingClientRect().width > 0);
        b?.click();
        return !!b;
      });
      await pause(hit ? 300 : 150);
    }
  };
  await pause(3000);
  await gates();

  const CARD = ".perm[data-streaming]";
  for (const [name, call] of Object.entries(CALLS)) {
    const set = await post("/api/uimode", { uiMode: call.mode });
    check(set.data?.ui === call.mode, `${name}: the mode is ${call.mode} (got ${JSON.stringify(set).slice(0, 160)})`);
    await gates();
    await page.click("#input");
    await page.type("#input", `CALL: ${name}`);
    await page.keyboard.press("Enter");
    await page.waitForSelector(`${CARD} .perm-btn`, { timeout: 90_000 });
    await pause(500);
    check(!existsSync(join(WS, call.file)), `${name}: nothing ran before the answer`);
    for (const [size, width] of SIZES) {
      await page.setViewport({ width, height: 900 });
      for (const theme of THEMES) {
        await page.evaluate((v) => { document.documentElement.dataset.theme = v; }, `lucid-${theme}`);
        await gates();
        const where = `${name} ${size} ${theme}`;
        const buttons = await page.$$eval(`${CARD} .perm-btn`, (bs) => bs.map((b) => {
          b.scrollIntoView({ block: "nearest" });
          const r = b.getBoundingClientRect(), hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
          return { label: b.textContent, ok: hit === b || b.contains(hit) };
        }));
        check(buttons.length >= 2, `${where}: the card has its buttons`);
        for (const b of buttons) check(b.ok, `${where}: "${b.label}" is on top at its middle`);
        for (const v of await page.evaluate(auditBoxes, CARD, MIN_GAP)) check(false, `${where}: ${v}`);
        const size1 = await page.$eval(CARD, (c) => ({ card: c.getBoundingClientRect().height, cmd: c.querySelector(".perm-url")?.getBoundingClientRect().height ?? 0, line: c.classList.contains("perm-line") }));
        if (call.tool === "write") check(size1.line && size1.card < 100, `${where}: the request is one line over its buttons (${Math.round(size1.card)} px)`);
        else check(size1.cmd <= 80 && size1.card < (size === "wide" ? 220 : 270), `${where}: the command takes about four lines and the choices wrap in rows (${Math.round(size1.cmd)} of ${Math.round(size1.card)} px)`);
        if (shots) await page.screenshot({ path: join(shots, `${where.replaceAll(" ", "-")}.png`) });
        if (call.tool !== "write") continue;
        await page.click(`${CARD} .perm-head`);
        const open = await page.$eval(CARD, (c) => {
          const b = c.querySelector(".perm-body");
          const ok = [...c.querySelectorAll(".perm-btn")].every((x) => { x.scrollIntoView({ block: "nearest" }); const r = x.getBoundingClientRect(); return x.contains(document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2)); });
          return { h: b.getBoundingClientRect().height, long: b.textContent.length > 19_000, scrolls: b.scrollHeight > b.clientHeight, ok };
        });
        check(open.h > 100 && open.h <= 262 && open.long && open.scrolls && open.ok, `${where}: a click opens the whole call, the buttons stay in reach (${JSON.stringify(open)})`);
        for (const v of await page.evaluate(auditBoxes, CARD, MIN_GAP)) check(false, `${where}, open: ${v}`);
        await page.click(`${CARD} .perm-head`);
        check(await page.$eval(`${CARD} .perm-body`, (b) => b.getBoundingClientRect().height === 0), `${where}: a second click closes it`);
      }
    }
    await page.setViewport({ width: 1440, height: 900 });
    const press = await page.evaluateHandle((sel, label) => [...document.querySelectorAll(`${sel} .perm-btn`)].find((b) => b.textContent.trim() === label), CARD, call.press);
    check(!!press.asElement(), `${name}: there is a "${call.press}" button`);
    await press.asElement()?.click();
    await page.waitForFunction(() => !document.querySelector(".perm[data-streaming]"), { timeout: 60_000 }).catch(() => check(false, `${name}: the card closed`));
    await page.waitForFunction(() => document.querySelector("#thread")?.textContent.includes("finished"), { timeout: 60_000 }).catch(() => check(false, `${name}: the turn ended`));
    await pause(1500);
    if (call.tool === "write") {
      const done = await page.$eval(".perm-line", (c) => ({ h: c.getBoundingClientRect().height, says: c.querySelector(".perm-state").textContent.trim() }));
      check(done.h < 44 && done.says === (call.press === "Reject" ? "Denied" : "Allowed"), `${name}: an answered request is one line that says so (${JSON.stringify(done)})`);
      await page.click(".perm-line .perm-head");
      check(await page.$eval(".perm-line .perm-body", (b) => b.getBoundingClientRect().height > 100), `${name}: an answered request still opens`);
      if (shots) await page.screenshot({ path: join(shots, `${name}-answered.png`) });
    }
    check(existsSync(join(WS, call.file)) === call.press.startsWith("Allow"), `${name}: "${call.press}" ${call.press.startsWith("Allow") ? "ran the call" : "ran nothing"}`);
    console.log(`  ${name}: checked`);
    await post("/api/newSession", { force: true });
    await page.reload({ waitUntil: "domcontentloaded" });
    await pause(2500);
    await gates();
  }

  // Thinking, in the main chat and on a Fleet card. `box` is the block, `head` what a person clicks, `text` its words.
  const thinking = async (where, box, head, text, settled) => {
    const look = (b) => page.$eval(b, (e, t) => ({ h: Math.round(e.getBoundingClientRect().height), n: e.querySelector(t).textContent.length, seen: e.querySelector(t).getBoundingClientRect().height > 30 }), text).catch(() => null);
    const until = async (b, ok, what) => { let v; for (let i = 0; i < 150; i++) { v = await look(b); if (v && ok(v)) return v; await pause(100); } check(false, `${where}: ${what} (${JSON.stringify(v)})`); return v; };
    const first = await until(box, (v) => v.n > 300, "the thinking streams in");
    check(!!first && first.h < 44, `${where}: thinking is one line while it streams (${JSON.stringify(first)})`);
    if (shots) await page.screenshot({ path: join(shots, `think-${where}-closed.png`) });
    await page.click(`${box} ${head}`);
    await pause(500);
    const open = await look(box);
    check(open?.seen, `${where}: a click opens it (${JSON.stringify(open)})`);
    if (shots) await page.screenshot({ path: join(shots, `think-${where}-open.png`) });
    const later = await until(box, (v) => v.n > (open?.n ?? 0) + 300, "more thinking arrives");
    check(later?.seen, `${where}: it stays open as more arrives`);
    await until(settled, (v) => v.h < 44 && v.n > 0, "thinking is one line once the answer is there");
  };
  await page.setViewport({ width: 1440, height: 900 });
  await page.click("#input");
  await page.type("#input", "THINK about it");
  await page.keyboard.press("Enter");
  await page.waitForSelector(".reasoning", { timeout: 90_000 });
  await thinking("main", ".reasoning", ".reasoning-head", ".reasoning-body", ".reasoning.done");
  console.log("  thinking, main chat: checked");

  const lane = (await post("/api/fleet/spawn", { cwd: WS, name: "Thinker" })).data?.lane;
  check(!!lane?.id, "a Fleet lane started");
  await page.evaluate(() => localStorage.setItem("lucid.fleetHome.v1", "grid"));
  await gates();
  await page.click("#ctFleet");
  const cardSel = `#fleetDock .fleet-card[data-lane="${lane?.id}"]`;
  await page.waitForSelector(cardSel, { timeout: 20_000 });
  void post("/api/fleet/prompt", { laneId: lane.id, text: "THINK about it" }).catch(() => {});
  await page.waitForSelector(`${cardSel} [data-lane-think]:not([hidden])`, { timeout: 60_000 });
  await thinking("lane", `${cardSel} [data-lane-think]`, "summary", ".fleet-think-body", `${cardSel} [data-lane-turn] .fleet-think`);
  console.log("  thinking, Fleet card: checked");
} finally {
  await browser?.close().catch(() => {});
  engine.kill();
  await engine.exited;
  await model.stop(true);
  try { rmSync(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 300 }); } catch { /* omp may still hold a file on Windows */ }
}

if (problems.length) console.error(`P-ASK.2 FAILED: ${problems.length} problems.`);
else console.log("P-ASK.2 passed: a write in Ask mode and eval in Agent mode wait for the user, the buttons stay in reach under a long text, a no runs nothing and a yes runs the call; requests and thinking take one line until they are opened.");
process.exit(problems.length ? 1 : 0);
