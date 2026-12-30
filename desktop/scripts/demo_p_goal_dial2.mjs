// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_goal_dial2.mjs
//
// P-GOAL.DIAL2 (ADR-0866): real-browser check of the dial in the /goal setup sheet, on the real engine. Wide (1440) and
// narrow (820), dark and light:
//   1. each row stands at its default and says what that means (a shell row its tier, any other allowed or blocked);
//   2. moving a row with the keyboard changes its words, and the choice is there the next time the sheet opens;
//   3. every slider is on top at its middle (document.elementFromPoint);
//   4. in full auto every row stands at T4 and cannot be moved, and the sheet says why.
//   5. a schedule has a full auto of its own: off when saved in Agent, on when saved in full auto, one click changes it.
// It starts its own engine on a free port with its own HOME and an offline stand-in model, and its own Chromium.
//
// Run: CHROME_PATH=<a Chromium, not your own Chrome> bun desktop/scripts/demo_p_goal_dial2.mjs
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

const root = mkdtempSync(join(tmpdir(), "lucid-dial-"));
const HOME = join(root, "home"), WS = join(root, "ws"), DATA = join(root, "data"), SETTINGS = join(HOME, ".omp", "lucid-gui.json");
for (const d of [join(HOME, ".omp", "agent"), WS, DATA]) mkdirSync(d, { recursive: true });

const hits = [];
let PAGES = "";
const CALLS = {};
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
writeFileSync(SETTINGS, JSON.stringify({ workspace: WS, lastModel: "xai/grok-4.3", fleetAutoRiskAcceptedAt: 1 }));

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
  check((await (await fetch(`${base}/app.js`)).text()).includes("goalDialFoot"), "the served app.js has the new dial");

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

  const open = async () => {
    await gates();
    await page.click("#input");
    await page.type("#input", "/goal");
    await page.keyboard.press("Enter");
    await page.waitForSelector("#goalDial", { timeout: 20_000 });
    if (await page.$eval(".goal-modal", (m) => m.dataset.mode === "guided")) await page.click("#goalModeToggle"); // every step at once
    await page.$eval("#goalDial", (d) => { d.open = true; d.scrollIntoView({ block: "center" }); });
    await pause(300);
  };
  const shut = async () => { await page.$eval("#goalCancel", (b) => b.scrollIntoView({ block: "nearest" })); await page.click("#goalCancel"); await page.waitForFunction(() => !document.querySelector("#goalDial"), { timeout: 5_000 }).catch(() => check(false, "Cancel closes the sheet")); };
  const rows = () => page.$$eval(".goal-dial-row", (rs) => Object.fromEntries(rs.map((r) => [r.querySelector("[data-dk]").dataset.dk, r.querySelector(".goal-dial-tier").innerText.replace(/\s+/g, " ").trim()])));
  const DEFAULTS = { shell: "T0 read-only", edit: "T1 allowed", delete: "T0 blocked", "web-fetch": "T2 allowed", "web-search": "T2 allowed", subagent: "T2 allowed" };
  const same = (a, b, what) => check(JSON.stringify(a) === JSON.stringify(b), `${what}: ${JSON.stringify(a)}`);

  for (const [size, width] of SIZES) {
    await page.setViewport({ width, height: 900 });
    for (const theme of THEMES) {
      await page.evaluate((v) => { document.documentElement.dataset.theme = v; }, `lucid-${theme}`);
      await open();
      const where = `${size} ${theme}`;
      same(await rows(), DEFAULTS, `${where}: the defaults`);
      const hidden = await page.$$eval(".goal-dial-slider", (ss) => ss.filter((s) => { s.scrollIntoView({ block: "center" }); const r = s.getBoundingClientRect(); return document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2) !== s; }).map((s) => s.dataset.dk));
      check(hidden.length === 0, `${where}: every slider is on top (${hidden})`);
      const cut = await page.$$eval(".goal-dial-row, .goal-dial-foot", (els) => els.filter((e) => e.scrollWidth > e.clientWidth + 1).map((e) => e.textContent.trim().slice(0, 40)));
      check(cut.length === 0, `${where}: nothing is cut off (${cut})`);
      if (shots) await page.screenshot({ path: join(shots, `dial-${size}-${theme}.png`) });
      await shut();
    }
  }
  await page.setViewport({ width: 1440, height: 900 });
  await open();
  await page.focus(".goal-dial-slider[data-dk=edit]");
  await page.keyboard.press("ArrowLeft");
  await page.focus(".goal-dial-slider[data-dk=delete]");
  for (let i = 0; i < 3; i++) await page.keyboard.press("ArrowRight");
  const moved = { ...DEFAULTS, edit: "T0 blocked", delete: "T3 allowed" };
  same(await rows(), moved, "two rows moved");
  await shut();
  await open();
  same(await rows(), moved, "the next time they stand where they were left");
  await shut();
  console.log("  dial: checked");

  // A schedule has a full auto of its own: off when it is saved in Agent, one click turns it on, for this schedule only.
  const save = async (goal) => {
    await page.$eval("#goalGoal", (t) => { t.value = ""; });
    await page.type("#goalGoal", goal);
    await page.select("#goalCadKind", "interval");
    await page.waitForFunction(() => document.querySelector("#goalAutoRow").getBoundingClientRect().height > 0, { timeout: 5_000 }).catch(() => check(false, "a cadence shows the schedule's full auto"));
    const on = await page.$eval("#goalAutoOn", (c) => c.checked);
    await page.$eval("#goalSave", (b) => b.scrollIntoView({ block: "center" }));
    await page.click("#goalSave");
    await page.waitForFunction((g) => [...document.querySelectorAll(".goal-auto .ga-goal")].some((x) => x.textContent === g), { timeout: 10_000 }, goal);
    return on;
  };
  const autoOf = (goal) => page.$$eval(".goal-auto", (rs, g) => rs.find((x) => x.querySelector(".ga-goal").textContent === g)?.querySelector(".ga-auto")?.getAttribute("aria-pressed"), goal);
  const stored = () => (JSON.parse(readFileSync(SETTINGS, "utf8")).autoSchedules ?? []).length;
  const press = async (goal) => {
    const row = await page.evaluateHandle((g) => [...document.querySelectorAll(".goal-auto")].find((x) => x.querySelector(".ga-goal").textContent === g).querySelector(".ga-auto"), goal);
    const at = await row.asElement().evaluate((b) => { b.scrollIntoView({ block: "center" }); const q = b.getBoundingClientRect(), x = q.x + q.width / 2, y = q.y + q.height / 2; return { x, y, hit: document.elementFromPoint(x, y) === b }; });
    check(at.hit, "the schedule's switch is on top");
    await page.mouse.click(at.x, at.y);
    await pause(800);
  };
  await open();
  check((await save("nightly one")) === false, "in Agent a new schedule is not in full auto");
  await save("nightly two");
  check((await autoOf("nightly one")) === "false" && (await autoOf("nightly two")) === "false" && stored() === 0, "both start with it off");
  await press("nightly one");
  check((await autoOf("nightly one")) === "true" && (await autoOf("nightly two")) === "false" && stored() === 1, "one click puts this one in full auto, not the other");
  for (const [size, width] of SIZES) for (const theme of THEMES) {
    await page.setViewport({ width, height: 900 });
    await page.evaluate((v) => { document.documentElement.dataset.theme = v; }, `lucid-${theme}`);
    await page.$eval(".goal-auto", (e) => e.scrollIntoView({ block: "center" }));
    const cut = await page.$$eval(".goal-auto, .ga-auto", (els) => els.filter((e) => e.scrollWidth > e.clientWidth + 1).length);
    check(cut === 0, `${size} ${theme}: nothing in the schedules is cut off`);
    await pause(200);
    if (shots) await page.screenshot({ path: join(shots, `schedules-${size}-${theme}.png`) });
  }
  await page.setViewport({ width: 1440, height: 900 });
  await press("nightly one");
  check((await autoOf("nightly one")) === "false" && stored() === 0, "a second click takes it back");
  await shut();
  console.log("  schedules: checked");

  const set = await (await fetch(`${base}/api/uimode`, { method: "POST", headers: { "x-lucid-token": await page.$eval("meta[name=lucid-token]", (m) => m.content), "content-type": "application/json", origin: base }, body: JSON.stringify({ uiMode: "auto" }) })).json();
  check(set.data?.ui === "auto", "full auto is on");
  await page.reload({ waitUntil: "domcontentloaded" });
  await pause(3000);
  await gates();
  await page.waitForSelector("#modelBadge .mb-auto", { timeout: 60_000 });
  await open();
  same(await rows(), Object.fromEntries(Object.keys(DEFAULTS).map((k) => [k, "T4 full auto"])), "full auto: every row at T4");
  check(await page.$$eval(".goal-dial-slider", (ss) => ss.every((s) => s.disabled)), "full auto: no row can be moved");
  check((await page.$eval("#goalDialFoot", (f) => f.textContent)).includes("Full auto is on"), "full auto: the sheet says why");
  if (shots) await page.screenshot({ path: join(shots, "dial-full-auto.png") });
  check((await save("nightly three")) === true && (await autoOf("nightly three")) === "true" && stored() === 1, "a schedule saved in full auto is in full auto");
  console.log("  full auto: checked");
} finally {
  await browser?.close().catch(() => {});
  engine.kill();
  await engine.exited;
  await model.stop(true);
  try { rmSync(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 300 }); } catch { /* omp may still hold a file on Windows */ }
}

if (problems.length) console.error(`P-GOAL.DIAL2 FAILED: ${problems.length} problems.`);
else console.log("P-GOAL.DIAL2 passed: each row stands at its default and says what it does, a moved row stays, a schedule has a full auto of its own, and full auto sets every row.");
process.exit(problems.length ? 1 : 0);
