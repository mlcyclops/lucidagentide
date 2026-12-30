// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_auto_full2.mjs
//
// P-AUTO.FULL2 (ADR-0865): real-browser check of Agent's two kinds in the mode picker, on the real engine with an empty
// list of allowed sites. Wide (1440) and narrow (820), dark and light:
//   1. hovering Agent opens the two kinds, leaving closes them; a click and the keyboard open them too; every button is
//      on top at its middle (document.elementFromPoint) and auditBoxes (P-SPACING.1) passes;
//   2. choosing Full auto the first time shows the risk note, Cancel leaves Agent, Accept turns it on, the badge says so;
//   3. in full auto the agent removes a folder with rm -rf, a sub-agent too, and it opens a page: no card is shown;
//   4. a prompt from an edit link (the user's phone) runs without a card too; with the switch in the Share panel off it
//      asks, at rest and from the queue, and nothing runs before the answer, while the user's next prompt shows no card
//      (the share itself is played by the page's requests);
//   5. a reload and a restart of the engine keep it; choosing Agent turns it off and the same command asks again.
// It starts its own engine on a free port with its own HOME and an offline stand-in model, and its own Chromium.
//
// Run: CHROME_PATH=<a Chromium, not your own Chrome> bun desktop/scripts/demo_p_auto_full2.mjs
// LUCID_DEMO_SHOTS=<folder> also keeps the stills.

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

const root = mkdtempSync(join(tmpdir(), "lucid-auto-"));
const HOME = join(root, "home"), WS = join(root, "ws"), DATA = join(root, "data"), SETTINGS = join(HOME, ".omp", "lucid-gui.json");
for (const d of [join(HOME, ".omp", "agent"), WS, DATA]) mkdirSync(d, { recursive: true });

const hits = [];
let PAGES = "";
const rm = (n) => ({ tool: "bash", args: { command: `rm -rf victim-${n}` } });
const CALLS = {
  "self": () => [rm("self")],
  "sub": () => [{ tool: "task", args: { context: "A test.", tasks: [{ name: "Doer", task: "CALL: child", solutionSpace: "one call" }] } }],
  "child": () => [rm("child")],
  "page": () => [{ tool: "read", args: { path: `${PAGES}/page` } }],
  "asks": () => [rm("asks")],
  "phone": () => [rm("phone")], "guest": () => [rm("guest")], "queued": () => [rm("queued")], "mine": () => [rm("mine")],
  "slow": () => [{ tool: "bash", args: { command: "sleep 6" } }],
};
for (const n of ["self", "child", "asks", "phone", "guest", "queued", "mine"]) mkdirSync(join(WS, `victim-${n}`));
const there = (n) => existsSync(join(WS, `victim-${n}`));

const model = Bun.serve({ port: 0, hostname: "127.0.0.1", async fetch(req) {
  const path = new URL(req.url).pathname;
  if (path.startsWith("/page/")) { hits.push(path.slice(6)); return new Response("the page's text\n", { headers: { "content-type": "text/plain" } }); }
  if (!new URL(req.url).pathname.endsWith("/chat/completions")) return Response.json({ object: "list", data: [{ id: "scripted", object: "model" }] });
  const { messages, tools } = await req.json();
  const from = messages.findLastIndex((m) => m.role === "user");
  const name = /CALL: ([\w-]+)/.exec(JSON.stringify(messages[from]?.content ?? ""))?.[1];
  const call = tools?.length && !messages.slice(from + 1).some((m) => m.role === "tool") ? CALLS[name]?.() : undefined;
  const chunk = (delta, finish_reason) => `data: ${JSON.stringify({ id: "c", object: "chat.completion.chunk", created: 0, model: "scripted", choices: [{ index: 0, delta, finish_reason }] })}\n\n`;
  const parts = call
    ? [chunk({ role: "assistant", content: null, tool_calls: call.map((c, index) => ({ index, id: `call_${name}_${index}`, type: "function", function: { name: c.tool, arguments: JSON.stringify(c.args) } })) }, null), chunk({}, "tool_calls")]
    : [chunk({ role: "assistant", content: "finished" }, null), chunk({}, "stop")];
  return new Response(`${parts.join("")}data: [DONE]\n\n`, { headers: { "content-type": "text/event-stream" } });
} });
PAGES = `http://127.0.0.1:${model.port}/page`;
writeFileSync(join(HOME, ".omp", "lucid-whitelist.json"), JSON.stringify({ version: 1, entries: [], posture: { allowAll: false, allowWebSearch: false } }));
writeFileSync(join(HOME, ".omp", "agent", "models.yml"), `providers:\n  xai:\n    baseUrl: "http://127.0.0.1:${model.port}/v1"\n    api: openai-completions\n    apiKey: XAI_API_KEY\n    models:\n      - { id: grok-4.3, name: "Stand-in", contextWindow: 200000, maxTokens: 8000 }\n`);
writeFileSync(SETTINGS, JSON.stringify({ workspace: WS, lastModel: "xai/grok-4.3" }));

const free = Bun.serve({ port: 0, hostname: "127.0.0.1", fetch: () => new Response() });
const PORT = free.port;
await free.stop(true);
const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^(LUCID_|PI_|OMP_|FAKE_|XDG_)|_API_KEY$/i.test(k)));
Object.assign(env, {
  HOME, USERPROFILE: HOME, APPDATA: join(HOME, "AppData"), LOCALAPPDATA: join(HOME, "Local"), XAI_API_KEY: "stand-in", PORT: String(PORT), LUCID_DATA_ROOT: DATA,
  LUCID_GUI_SETTINGS_FILE: SETTINGS, LUCID_JOB_OS_TASKS: "0", LUCID_LANE_HOLDERS: "0", LUCID_OMP_BIN: join(REPO, "node_modules", ".bin", process.platform === "win32" ? "omp.exe" : "omp"),
});
const startEngine = () => Bun.spawn([process.execPath, join(REPO, "desktop", "dev.ts")], { cwd: REPO, env, stdin: "ignore", stdout: openSync(join(root, "out.log"), "a"), stderr: openSync(join(root, "err.log"), "a") });
let engine = startEngine();
const base = `http://127.0.0.1:${PORT}`;

const problems = [];
const check = (ok, what) => { if (!ok) { problems.push(what); console.log(`  x ${what}`); } };
const pause = (ms) => Bun.sleep(ms);
let browser;
try {
  const ready = async () => {
    for (let i = 0; i < 240; i++) {
      if (await fetch(base).then((r) => r.ok).catch(() => false)) return;
      await pause(500);
    }
    throw new Error(`the engine did not start:\n${readFileSync(join(root, "err.log"), "utf8").slice(-2000)}`);
  };
  await ready();
  check((await (await fetch(`${base}/app.js`)).text()).includes("data-agent-kinds"), "the served app.js has the two kinds of Agent");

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

  const badge = () => page.$eval("#modelBadge", (b) => !!b.querySelector(".mb-auto"));
  const kindsOpen = () => page.$eval("#agentKinds", (k) => !k.hidden && k.getBoundingClientRect().height > 0);
  const openPicker = async () => { await gates(); await page.mouse.move(5, 400); await page.click("#modelBadge"); await page.waitForSelector(".popover.show [data-agent-kinds]"); await pause(350); };
  const closePicker = async () => { await page.keyboard.press("Escape"); await page.mouse.click(5, 600); await pause(300); };
  const onTop = (sel) => page.$$eval(sel, (bs) => bs.map((b) => {
    b.scrollIntoView({ block: "nearest" });
    const r = b.getBoundingClientRect(), hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
    return { label: b.textContent.trim().slice(0, 40), ok: hit === b || b.contains(hit) };
  }));

  for (const [size, width] of SIZES) {
    await page.setViewport({ width, height: 900 });
    for (const theme of THEMES) {
      await page.evaluate((v) => { document.documentElement.dataset.theme = v; }, `lucid-${theme}`);
      const where = `${size} ${theme}`;
      await openPicker();
      check(!(await kindsOpen()), `${where}: the kinds start closed`);
      await page.hover("[data-agent-kinds]");
      await page.waitForFunction(() => !document.querySelector("#agentKinds").hidden, { timeout: 3000 }).catch(() => {});
      check(await kindsOpen(), `${where}: hovering Agent opens them`);
      const buttons = await onTop(".popover .seg[data-cfg=mode] button, #agentKinds button");
      check(buttons.length >= 5, `${where}: Agent, Ask, Plan and the two kinds are there (${buttons.length})`);
      for (const b of buttons) check(b.ok, `${where}: "${b.label}" is on top at its middle`);
      for (const v of await page.evaluate(auditBoxes, ".mode-pick", MIN_GAP)) check(false, `${where}: ${v}`);
      await pause(250);
      if (shots) await page.screenshot({ path: join(shots, `kinds-${size}-${theme}.png`) });
      await page.mouse.move(5, 600);
      await pause(250);
      check(!(await kindsOpen()), `${where}: leaving closes them`);
      await page.focus("[data-agent-kinds]");
      await page.keyboard.press("Enter");
      check(await kindsOpen(), `${where}: the keyboard opens them`);
      await closePicker();
    }
  }
  await page.setViewport({ width: 1440, height: 900 });
  console.log("  picker: checked");

  const choose = async (kind) => { await openPicker(); await page.hover("[data-agent-kinds]"); await pause(250); await page.click(`#agentKinds [data-val=${kind}]`); await pause(500); };
  await choose("auto");
  check(!!(await page.$("#fleetAutoRisk")), "the first time shows the risk note");
  if (shots) await page.screenshot({ path: join(shots, "risk.png") });
  await page.click("[data-auto-cancel]");
  await pause(400);
  check(!(await badge()), "Cancel leaves Agent as it was");
  await choose("auto");
  await page.click("[data-auto-accept]");
  await page.waitForFunction(() => document.querySelector("#modelBadge .mb-auto"), { timeout: 10_000 }).catch(() => check(false, "the badge says full auto is on"));
  console.log("  risk note: checked");

  // Any card that shows up during a turn counts, however short.
  await page.evaluate(() => { window.cards = 0; new MutationObserver((ms) => { for (const m of ms) for (const n of m.addedNodes) if (n.nodeType === 1 && (n.matches(".perm") || n.querySelector(".perm"))) window.cards++; }).observe(document.body, { childList: true, subtree: true }); });
  const say = async (name) => {
    await gates();
    const before = await page.$$eval("#thread .msg.assistant, #thread .assistant", (m) => m.length);
    await page.click("#input");
    await page.type("#input", `CALL: ${name}`);
    await page.keyboard.press("Enter");
    return before;
  };
  const ended = () => page.waitForFunction(() => { const t = document.querySelector("#thread")?.textContent ?? ""; const n = t.split("finished").length - 1; const ok = n > (window.done ?? 0); if (ok) window.done = n; return ok; }, { timeout: 90_000 }).catch(() => check(false, "the turn ended"));
  for (const [name, did] of [["self", () => !there("self")], ["sub", () => !there("child")], ["page", () => hits.includes("page")]]) {
    await say(name);
    await ended();
    await pause(800);
    check(did(), `full auto, ${name}: the call ran`);
  }
  check((await page.evaluate(() => window.cards)) === 0, "full auto: no card was shown");
  if (shots) await page.screenshot({ path: join(shots, "full-auto.png") });
  console.log("  full auto: checked");

  let inbox = null;
  await page.setRequestInterception(true);
  page.on("request", (q) => {
    const path = new URL(q.url()).pathname;
    const answer = (data) => q.respond({ contentType: "application/json", body: JSON.stringify({ ok: true, data }) });
    if (path === "/api/collab/status") return answer({ active: true, allowEdit: true, participants: [], roomId: "demo" });
    if (path === "/api/collab/guest-inbox") { const prompt = inbox; inbox = null; return answer({ prompt, abort: false, model: null, workspace: null }); }
    return q.continue();
  });
  await page.reload({ waitUntil: "domcontentloaded" });
  await pause(3000);
  await gates();
  await page.evaluate(() => { window.done = document.querySelector("#thread")?.textContent.split("finished").length - 1 || 0; });
  const asked = async (name) => {
    await page.waitForSelector(".perm[data-streaming] .perm-btn", { timeout: 60_000 }).catch(() => check(false, `${name}: a guest's command asks`));
    check(there(name), `${name}: nothing ran before the answer`);
    if (shots) await page.screenshot({ path: join(shots, `${name}.png`) });
    const block = await page.evaluateHandle(() => [...document.querySelectorAll(".perm[data-streaming] .perm-btn")].find((b) => b.textContent.trim() === "Block"));
    await block.asElement()?.click();
    await ended();
    check(there(name), `${name}: a no ran nothing`);
  };
  const countCards = () => page.evaluate(() => { window.cards = 0; window.cardWatch?.disconnect(); window.cardWatch = new MutationObserver((ms) => { for (const m of ms) for (const n of m.addedNodes) if (n.nodeType === 1 && (n.matches(".perm") || n.querySelector(".perm"))) window.cards++; }); window.cardWatch.observe(document.body, { childList: true, subtree: true }); });
  await countCards();
  inbox = { text: "CALL: phone", from: "Phone" };
  await ended();
  await pause(800);
  check(!there("phone") && (await page.evaluate(() => window.cards)) === 0, "a prompt from the edit link runs without a card");

  await page.click("#railShare");
  await page.waitForSelector("#shareGuestAuto", { timeout: 15_000 });
  await pause(500);
  await page.$eval("#shareGuestAuto", (e) => e.scrollIntoView({ block: "center" }));
  await pause(300);
  if (shots) await page.screenshot({ path: join(shots, "share-switch.png") });
  const box = await page.$eval("#shareGuestAuto", (e) => { const r = e.getBoundingClientRect(); const x = r.x + r.width / 2, y = r.y + r.height / 2; return { x, y, on: e.checked, hit: document.elementFromPoint(x, y) === e }; });
  check(box.on && box.hit, "Share shows the switch, on, with nothing over it");
  const saved = page.waitForResponse((a) => a.url().endsWith("/api/collab/guest-auto"), { timeout: 10_000 });
  await page.mouse.click(box.x, box.y);
  check((await (await saved).json()).data?.guests === false, "the engine has the switch off");
  await page.reload({ waitUntil: "domcontentloaded" });
  await pause(3000);
  await gates();
  await page.evaluate(() => { window.done = document.querySelector("#thread")?.textContent.split("finished").length - 1 || 0; });
  inbox = { text: "CALL: guest", from: "Guest" };
  await asked("guest");
  await say("slow");
  await pause(1500);
  inbox = { text: "CALL: queued", from: "Guest" };
  await page.waitForSelector("#queueChooser [data-qc-hold]", { timeout: 20_000 });
  await page.click("#queueChooser [data-qc-hold]");
  await ended();
  await asked("queued");
  await countCards();
  await say("mine");
  await ended();
  await pause(800);
  check(!there("mine") && (await page.evaluate(() => window.cards)) === 0, "the user's next prompt is in full auto again");
  await page.setRequestInterception(false);
  page.removeAllListeners("request");
  console.log("  guest: checked");

  engine.kill();
  await engine.exited;
  engine = startEngine();
  await ready();
  await page.goto(base, { waitUntil: "domcontentloaded" });
  await pause(3000);
  await gates();
  await page.waitForFunction(() => document.querySelector("#modelBadge .mb-auto"), { timeout: 60_000 }).catch(() => check(false, "a restart keeps full auto"));
  await choose("agent");
  await pause(500);
  check(!(await badge()), "choosing Agent turns it off");
  await say("asks");
  await page.waitForSelector(".perm[data-streaming] .perm-btn", { timeout: 90_000 }).catch(() => check(false, "Agent asks again"));
  check(there("asks"), "Agent: nothing ran before the answer");
  console.log("  restart and back: checked");
} finally {
  await browser?.close().catch(() => {});
  engine.kill();
  await engine.exited;
  await model.stop(true);
  try { rmSync(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 300 }); } catch { /* omp may still hold a file on Windows */ }
}

if (problems.length) console.error(`P-AUTO.FULL2 FAILED: ${problems.length} problems.`);
else console.log("P-AUTO.FULL2 passed: Agent opens its two kinds, full auto takes one risk note, then runs rm -rf, a sub-agent's too, and opens a page without a card, runs a prompt from an edit link the same way until Share's switch is off, and survives a restart.");
process.exit(problems.length ? 1 : 0);
