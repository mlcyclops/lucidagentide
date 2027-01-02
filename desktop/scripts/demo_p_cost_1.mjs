// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_cost_1.mjs
//
// P-COST.1 (ADR-0877): what things cost, measured on the real engine and omp in a throwaway home. The stand-in model
// charges exactly $1 for every turn.
//   1. Three turns in one session: each is logged and reported at $1, not at $1, $2 and $3.
//   2. A /goal with a $2.50 cap, in that session: it runs three rounds and says it spent $3. It used to count the
//      session's total each time, and stopped after one round at $4.
//   3. The ledger counts a subagent's transcript, and the Memory panel says how much of the spend was subagents', wide
//      and narrow, dark and light, with the boxes apart (P-SPACING.1).
//
// Run: bun desktop/scripts/demo_p_cost_1.mjs (CHROME_PATH picks the browser; without one step 3 reads the engine only).

import { existsSync, mkdirSync, mkdtempSync, openSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import puppeteer from "puppeteer-core";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const REPO = join(import.meta.dirname, "..", "..");
const chrome = [process.env.CHROME_PATH, "C:/Program Files/Google/Chrome/Application/chrome.exe", "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", "/usr/bin/google-chrome", "/usr/bin/chromium"].find((p) => p && existsSync(p));
const shots = process.env.LUCID_DEMO_SHOTS;
if (shots) mkdirSync(shots, { recursive: true });
const root = mkdtempSync(join(tmpdir(), "lucid-cost1-"));
const HOME = join(root, "home"), WS = join(root, "ws"), DATA = join(root, "data"), SETTINGS = join(HOME, ".omp", "lucid-gui.json");
for (const d of [join(HOME, ".omp", "agent"), WS, DATA]) mkdirSync(d, { recursive: true });

// $1000 per million input tokens: 1,000 tokens in are $1. A round of the goal reads a file first, for free.
let checks = 0;
const model = Bun.serve({ port: 0, hostname: "127.0.0.1", async fetch(req) {
  if (!new URL(req.url).pathname.endsWith("/chat/completions")) return Response.json({ object: "list", data: [{ id: "scripted", object: "model" }] });
  const { messages, tools } = await req.json(), textOf = (m) => (typeof m?.content === "string" ? m.content : (m?.content ?? []).map((c) => c.text ?? "").join("\n"));
  const from = messages.findLastIndex((m) => m.role === "user"), asked = textOf(messages[from]), checker = /Is the goal fully met\?/.test(asked);
  const acts = /toward (this|the) goal/.test(asked) && tools?.length && !messages.slice(from + 1).some((m) => m.role === "tool");
  const chunk = (delta, finish_reason, tokens) => `data: ${JSON.stringify({ id: "c", object: "chat.completion.chunk", created: 0, model: "scripted", choices: [{ index: 0, delta, finish_reason }], ...(tokens === undefined ? {} : { usage: { prompt_tokens: tokens, completion_tokens: 0, total_tokens: tokens } }) })}\n\n`;
  const parts = acts
    ? [chunk({ role: "assistant", content: null, tool_calls: [{ index: 0, id: `c${Date.now()}`, type: "function", function: { name: "read", arguments: JSON.stringify({ path: "note.txt" }) } }] }, null), chunk({}, "tool_calls", 0)]
    : [chunk({ role: "assistant", content: checker ? JSON.stringify({ done: false, reason: `part ${["one", "two", "three", "four", "five", "six"][checks++]} is missing` }) : "One more step is done." }, null), chunk({}, "stop", 1000)];
  return new Response(`${parts.join("")}data: [DONE]\n\n`, { headers: { "content-type": "text/event-stream" } });
} });
writeFileSync(join(WS, "note.txt"), "a note\n");
writeFileSync(join(HOME, ".omp", "agent", "models.yml"), `providers:\n  xai:\n    baseUrl: "http://127.0.0.1:${model.port}/v1"\n    api: openai-completions\n    apiKey: XAI_API_KEY\n    models:\n      - { id: grok-4.3, name: "Stand-in", contextWindow: 200000, maxTokens: 8000, cost: { input: 1000, output: 0, cacheRead: 0, cacheWrite: 0 } }\n`);
writeFileSync(SETTINGS, JSON.stringify({ workspace: WS, lastModel: "xai/grok-4.3", chosenModel: "xai/grok-4.3" }));

const free = Bun.serve({ port: 0, hostname: "127.0.0.1", fetch: () => new Response() }), PORT = free.port;
await free.stop(true);
const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^(LUCID_|PI_|OMP_|FAKE_|XDG_)|_API_KEY$/i.test(k)));
Object.assign(env, {
  HOME, USERPROFILE: HOME, APPDATA: join(HOME, "AppData"), LOCALAPPDATA: join(HOME, "Local"), XAI_API_KEY: "stand-in", PORT: String(PORT), LUCID_DATA_ROOT: DATA,
  LUCID_GUI_SETTINGS_FILE: SETTINGS, LUCID_JOB_OS_TASKS: "0", LUCID_OMP_BIN: join(REPO, "node_modules", ".bin", process.platform === "win32" ? "omp.exe" : "omp"),
});
const engine = Bun.spawn([process.execPath, join(REPO, "desktop", "dev.ts")], { cwd: REPO, env, stdin: "ignore", stdout: openSync(join(root, "out.log"), "w"), stderr: openSync(join(root, "err.log"), "w") });
const base = `http://127.0.0.1:${PORT}`, pause = (ms) => Bun.sleep(ms);
const problems = [];
const check = (ok, what) => { if (ok) console.log(`   ok - ${what}`); else { problems.push(what); console.log(`   x  ${what}`); } };

let browser;
try {
  let token = "";
  for (let i = 0; i < 400 && !token; i++) { token = await fetch(base).then(async (r) => /<meta name="lucid-token" content="([^"]+)"/.exec(await r.text())?.[1] ?? "").catch(() => ""); if (!token) await pause(300); }
  if (!token) throw new Error("the engine did not start");
  const headers = { "x-lucid-token": token, "content-type": "application/json", origin: base };
  const stream = async (p, body) => (await (await fetch(base + p, { method: "POST", headers, body: JSON.stringify(body) })).text()).split("\n").filter(Boolean).map((l) => JSON.parse(l));

  console.log("1. One session, three turns at $1");
  const turns = [];
  for (const text of ["first", "second", "third"]) turns.push(await stream("/api/chat", { text }));
  const last = (events, type) => events.findLast((e) => e.type === type);
  check(turns.map((t) => last(t, "usage")?.cost).join() === "1,2,3", "omp reports the session's running total: 1, 2, 3");
  check(turns.map((t) => last(t, "done")?.costUsd).join() === "1,1,1", `each turn is reported at what it cost (${turns.map((t) => last(t, "done")?.costUsd).join()})`);
  const log = () => readFileSync(join(HOME, ".omp", "lucid-latency.jsonl"), "utf8").trim().split("\n").map((l) => JSON.parse(l));
  check(log().map((l) => `${l.costUsd}${l.costOf}`).join() === "1turn,1turn,1turn", "and logged so");

  console.log("2. A goal with a $2.50 cap in the same session");
  const goal = await stream("/api/goal", { goal: "write the note", condition: "the note is whole", maxIters: 6, budgetUsd: 2.5 });
  const rounds = goal.filter((e) => e.type === "goal-iter").length, stop = last(goal, "goal-stop")?.reason ?? "";
  check(rounds === 3 && /budget cap \$2\.50 reached \(spent \$3\.00\)/.test(stop), `it stops after three rounds: ${stop} (${rounds} rounds)`);

  console.log("3. Subagents in the ledger");
  const sessions = join(HOME, ".omp", "agent", "sessions"), files = readdirSync(sessions, { recursive: true }).map((f) => join(sessions, String(f))).filter((f) => f.endsWith(".jsonl"));
  const main = files.find((f) => readFileSync(f, "utf8").includes('"first"'));
  mkdirSync(main.slice(0, -6));
  writeFileSync(join(main.slice(0, -6), "Scout.jsonl"), `${JSON.stringify({ type: "message", timestamp: new Date().toISOString(), message: { role: "assistant", model: "claude-haiku-5-5", usage: { input: 10, output: 5, totalTokens: 15, cost: { total: 12.5 } } } })}\n`);
  let usage;
  for (let i = 0; i < 40; i++) { usage = (await (await fetch(`${base}/api/usage`, { headers })).json()).data; if (usage.subagents.runs > 0) break; await pause(1000); }
  check(usage.subagents.cost === 12.5 && usage.subagents.pending === 0 && usage.models[0].model === "claude-haiku-5-5", `the subagent's $12.50 is counted (${JSON.stringify(usage.subagents)})`);
  if (!chrome) { console.log("   no browser: the panel was not looked at"); }
  else {
    browser = await puppeteer.launch({ executablePath: chrome, headless: true, userDataDir: join(root, "chrome"), protocolTimeout: 240_000, args: ["--no-sandbox", "--force-device-scale-factor=1"] });
    const page = await browser.newPage();
    await page.setViewport({ width: 1440, height: 900 });
    page.on("pageerror", (e) => check(false, `page error: ${String(e).slice(0, 300)}`));
    await page.goto(base, { waitUntil: "domcontentloaded" });
    await page.waitForSelector("#roleGateSkip", { visible: true, timeout: 30_000 }).catch(() => {});
    for (let i = 0; i < 14; i++) {
      await page.evaluate(() => [...document.querySelectorAll("#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], #toasts .toast .h button")].find((x) => x.getBoundingClientRect().width > 0)?.click());
      await pause(250);
    }
    for (const width of [1440, 820]) {
      await page.setViewport({ width, height: 900 });
      await pause(700);
      if (width < 940) { await page.click("#compactRight"); await pause(500); }
      if (await page.$eval("#inspector", (i) => i.classList.contains("rail"))) { await page.evaluate(() => localStorage.getItem("lucid.rail.view") === "agents" && document.querySelector("#railAgents").click()); await page.click("#railExpand"); await pause(400); }
      await page.click('.insp-tab[data-insp="memory"]');
      await page.waitForFunction(() => document.querySelector(".ledger-card")?.textContent.includes("of it by subagents"), { timeout: 20_000 }).catch(() => check(false, `${width}: the panel names the subagents' part`));
      for (const theme of ["dark", "light"]) {
        await page.evaluate((v) => { document.documentElement.dataset.theme = v; }, `lucid-${theme}`);
        await pause(300);
        const row = await page.$$eval(".ledger-card .lc-row", (rows) => { const r = rows.find((x) => x.textContent.includes("by subagents")), k = r?.querySelector(".lc-k"); return r && { text: r.textContent, line: k.getBoundingClientRect().height < 24, inside: r.scrollWidth <= r.clientWidth + 1 }; });
        check(row?.text.includes("$12.50") && row.line && row.inside, `${width} ${theme}: one line, $12.50 (${JSON.stringify(row)})`);
        for (const v of await page.evaluate(auditBoxes, ".ledger-peek", MIN_GAP)) check(false, `${width} ${theme}: ${v}`);
        if (shots) await page.screenshot({ path: join(shots, `cost-${width}-${theme}.png`) });
      }
    }
  }
} catch (e) {
  check(false, e.stack ?? String(e));
  console.log(readFileSync(join(root, "err.log"), "utf8").slice(-2000));
} finally {
  await browser?.close().catch(() => {});
  engine.kill(); await engine.exited;
  await model.stop(true);
  for (let i = 0; i < 20; i++) { try { rmSync(root, { recursive: true, force: true }); break; } catch { await pause(500); } } // Windows frees the children's files late
}
console.log(problems.length ? `\nP-COST.1 FAILED: ${problems.length} problems.` : "\nP-COST.1 demo: all checks passed");
process.exit(problems.length ? 1 : 0);
