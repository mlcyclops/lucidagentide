// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_egress_3.mjs
//
// P-EGRESS.3 (ADR-0864): real-browser check of the website card for pages the agent opens with `read`, on the real
// engine with an empty list of allowed sites. The pages are on this machine and counted.
//   1. the agent reads a page: the card comes first, wide (1440) and narrow (820), dark and light, every button is on
//      top at its middle (document.elementFromPoint) and auditBoxes (P-SPACING.1) passes; Block opens nothing;
//   2. a sub-agent reads a page: the same card, Allow once opens it;
//   3. a Fleet lane reads a page: the question is on that lane, a no opens nothing;
//   4. two reads at once: one card, and "Always allow this site" lets both through.
// It starts its own engine on a free port with its own HOME and an offline stand-in model, and its own Chromium.
//
// Run: CHROME_PATH=<a Chromium, not your own Chrome> bun desktop/scripts/demo_p_egress_3.mjs
// LUCID_DEMO_SHOTS=<folder> also keeps a still of every card, size and theme.

import { mkdirSync, mkdtempSync, openSync, readFileSync, rmSync, writeFileSync } from "node:fs";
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

const root = mkdtempSync(join(tmpdir(), "lucid-web-"));
const HOME = join(root, "home"), WS = join(root, "ws"), DATA = join(root, "data"), SETTINGS = join(HOME, ".omp", "lucid-gui.json");
for (const d of [join(HOME, ".omp", "agent"), WS, DATA]) mkdirSync(d, { recursive: true });

const hits = [];
let PAGES = "";
const read = (...names) => names.map((n) => ({ tool: "read", args: { path: `${PAGES}/${n}` } }));
const CALLS = {
  "read-no": { calls: () => read("read-no"), pages: ["read-no"], press: "Block", opens: false },
  "child": { calls: () => [{ tool: "task", args: { context: "A test.", tasks: [{ name: "Reader", task: "CALL: child-read", solutionSpace: "one call" }] } }], pages: ["child-read"], press: "Allow once", opens: true },
  "two": { calls: () => read("two-a", "two-b"), pages: ["two-a", "two-b"], press: "Always allow this site", opens: true },
};
const OTHERS = { "child-read": () => read("child-read"), "lane": () => read("lane-read") };

const model = Bun.serve({ port: 0, hostname: "127.0.0.1", async fetch(req) {
  const path = new URL(req.url).pathname;
  if (path.startsWith("/page/")) { hits.push(path.slice(6)); return new Response("the page's text\n", { headers: { "content-type": "text/plain" } }); }
  if (!new URL(req.url).pathname.endsWith("/chat/completions")) return Response.json({ object: "list", data: [{ id: "scripted", object: "model" }] });
  const { messages, tools } = await req.json();
  const from = messages.findLastIndex((m) => m.role === "user");
  const name = /CALL: ([\w-]+)/.exec(JSON.stringify(messages[from]?.content ?? ""))?.[1];
  const call = tools?.length && !messages.slice(from + 1).some((m) => m.role === "tool") ? (CALLS[name]?.calls ?? OTHERS[name])?.() : undefined;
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
  const opened = (names) => names.filter((n) => hits.includes(n));
  const lane = async () => {
    const id = (await post("/api/fleet/spawn", { cwd: WS, name: "reader" })).data?.lane?.id;
    check(!!id, "lane: it started");
    if (!id) return;
    const turn = fetch(`${base}/api/fleet/prompt`, { method: "POST", headers, body: JSON.stringify({ laneId: id, text: "CALL: lane" }) }).then((r) => r.text()).catch(() => "");
    let open;
    for (let i = 0; i < 240 && !open; i++) {
      open = (await (await fetch(`${base}/api/fleet/status`, { headers })).json()).data?.lanes?.find((l) => l.id === id)?.pendingApproval;
      if (!open) await pause(250);
    }
    check(open?.summary === `Open ${PAGES}/lane-read`, `lane: it asks on its own card (got ${JSON.stringify(open)?.slice(0, 200)})`);
    check(opened(["lane-read"]).length === 0, "lane: nothing was opened before the answer");
    if (open) check((await post("/api/fleet/answer", { laneId: id, askId: open.id, allow: false })).data?.ok === true, "lane: it took the answer");
    await turn;
    check(opened(["lane-read"]).length === 0, "lane: a no opened nothing");
    console.log("  lane: checked");
  };
  for (const [name, call] of Object.entries(CALLS)) {
    if (name === "two") await lane(); // before the site is on the list
    await gates();
    await page.click("#input");
    await page.type("#input", `CALL: ${name}`);
    await page.keyboard.press("Enter");
    await page.waitForSelector(`${CARD} .perm-btn`, { timeout: 90_000 });
    await pause(500);
    check(opened(call.pages).length === 0, `${name}: nothing was opened before the answer`);
    check((await page.$$(CARD)).length === 1, `${name}: there is one card`);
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
        const tall = await page.$eval(CARD, (c) => c.getBoundingClientRect().height);
        check(tall < 700, `${where}: the card leaves the window readable (${Math.round(tall)} px)`);
        if (shots) await page.screenshot({ path: join(shots, `${where.replaceAll(" ", "-")}.png`) });
      }
    }
    await page.setViewport({ width: 1440, height: 900 });
    const press = await page.evaluateHandle((sel, label) => [...document.querySelectorAll(`${sel} .perm-btn`)].find((b) => b.textContent.trim() === label), CARD, call.press);
    check(!!press.asElement(), `${name}: there is a "${call.press}" button`);
    await press.asElement()?.click();
    await page.waitForFunction(() => !document.querySelector(".perm[data-streaming]"), { timeout: 60_000 }).catch(() => check(false, `${name}: the card closed`));
    await page.waitForFunction(() => document.querySelector("#thread")?.textContent.includes("finished"), { timeout: 60_000 }).catch(() => check(false, `${name}: the turn ended`));
    await pause(1500);
    check(opened(call.pages).length === (call.opens ? call.pages.length : 0), `${name}: "${call.press}" ${call.opens ? "opened every page" : "opened nothing"} (${JSON.stringify(hits)})`);
    console.log(`  ${name}: checked`);
    await post("/api/newSession", { force: true });
    await page.reload({ waitUntil: "domcontentloaded" });
    await pause(2500);
    await gates();
  }
} finally {
  await browser?.close().catch(() => {});
  engine.kill();
  await engine.exited;
  await model.stop(true);
  try { rmSync(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 300 }); } catch { /* omp may still hold a file on Windows */ }
}

if (problems.length) console.error(`P-EGRESS.3 FAILED: ${problems.length} problems.`);
else console.log("P-EGRESS.3 passed: a page read by the agent, a sub-agent or a lane waits for the user, a no opens nothing, and one answer for a site covers the reads behind it.");
process.exit(problems.length ? 1 : 0);
