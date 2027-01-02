// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_model_14_live.mjs - P-MODEL.14 (ADR-0875), the whole path in the real engine.
//
// Boots desktop/dev.ts in a throwaway home with a scripted model on a loopback port. The chat asks for a plan, omp runs
// the real model_plan tool through the real gate, the tool calls the engine with the agent's own token, the engine
// starts the measuring child on that home's transcripts, and the scripted model receives the plan.
//
// Run: bun desktop/scripts/demo_p_model_14_live.mjs

import { existsSync, mkdirSync, mkdtempSync, openSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const REPO = join(import.meta.dir, "..", "..");
const root = mkdtempSync(join(tmpdir(), "lucid-model14-live-"));
const HOME = join(root, "home"), WS = join(root, "ws"), DATA = join(root, "data"), SETTINGS = join(HOME, ".omp", "lucid-gui.json");
const subs = join(HOME, ".omp", "agent", "sessions", "--p--", "s1");
for (const d of [subs, WS, DATA]) mkdirSync(d, { recursive: true });

const DEAR = "xai/grok-4.3", CHEAP = "xai/grok-mini";
const transcript = (model, cost) => {
  const [provider, id] = model.split("/"), timestamp = new Date(Date.now() - 60_000).toISOString();
  const lines = [{ type: "session_init", timestamp, agent: "scout" }];
  for (let i = 0; i < 20; i++) lines.push(
    { type: "message", timestamp, message: { role: "assistant", provider, model: id, stopReason: "toolUse", content: [{ type: "toolCall", id: `c${i}`, name: "read", arguments: { path: "a" } }], usage: { input: 10, output: 500, cacheRead: 50_000, cacheWrite: 0, cost: { total: cost / 20 } } } },
    { type: "message", timestamp, message: { role: "toolResult", toolCallId: `c${i}`, toolName: "read", isError: false, content: [{ type: "text", text: "ok" }] } });
  return `${lines.map((l) => JSON.stringify(l)).join("\n")}\n`;
};
for (let i = 0; i < 20; i++) { writeFileSync(join(subs, `Dear${i}.jsonl`), transcript(DEAR, 2)); writeFileSync(join(subs, `Cheap${i}.jsonl`), transcript(CHEAP, 0.05)); }

let offered = false, plan = "", taskSchema = "";
const model = Bun.serve({ port: 0, hostname: "127.0.0.1", idleTimeout: 120, async fetch(req) {
  if (!req.url.endsWith("/chat/completions")) return Response.json({ data: [] });
  const { messages = [], tools = [] } = await req.json();
  offered ||= tools.some((t) => t.function?.name === "model_plan");
  taskSchema ||= JSON.stringify(tools.find((t) => t.function?.name === "task") ?? "");
  const answer = messages.findLast((m) => m.role === "tool");
  if (answer) plan = typeof answer.content === "string" ? answer.content : JSON.stringify(answer.content);
  const chunk = (delta, finish_reason) => `data: ${JSON.stringify({ id: "c", object: "chat.completion.chunk", created: 0, model: "scripted", choices: [{ index: 0, delta, finish_reason }] })}\n\n`;
  const ask = offered && !answer && /PLAN IT/.test(JSON.stringify(messages));
  const parts = ask
    ? [chunk({ role: "assistant", content: null, tool_calls: [{ index: 0, id: "call_plan", type: "function", function: { name: "model_plan", arguments: JSON.stringify({ tasks: [{ name: "MapRoutes", kind: "explore" }] }) } }] }, null), chunk({}, "tool_calls")]
    : [chunk({ role: "assistant", content: "finished" }, null), chunk({}, "stop")];
  return new Response(`${parts.join("")}data: [DONE]\n\n`, { headers: { "content-type": "text/event-stream" } });
} });
writeFileSync(join(HOME, ".omp", "agent", "models.yml"), `providers:\n  xai:\n    baseUrl: "http://127.0.0.1:${model.port}/v1"\n    api: openai-completions\n    apiKey: XAI_API_KEY\n    models:\n      - { id: grok-4.3, name: "Dear", contextWindow: 200000, maxTokens: 8000 }\n      - { id: grok-mini, name: "Cheap", contextWindow: 200000, maxTokens: 8000 }\n`);
writeFileSync(SETTINGS, JSON.stringify({ workspace: WS, lastModel: DEAR, chosenModel: DEAR, perCallModel: "on", modelsSeen: [DEAR, CHEAP] }));

const free = Bun.serve({ port: 0, hostname: "127.0.0.1", fetch: () => new Response() }), PORT = free.port;
await free.stop(true);
const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^(LUCID_|PI_|OMP_|FAKE_|XDG_)|_API_KEY$/i.test(k)));
Object.assign(env, {
  HOME, USERPROFILE: HOME, APPDATA: join(HOME, "AppData"), LOCALAPPDATA: join(HOME, "Local"), XAI_API_KEY: "stand-in", PORT: String(PORT), LUCID_DATA_ROOT: DATA,
  LUCID_GUI_SETTINGS_FILE: SETTINGS, LUCID_JOB_OS_TASKS: "0", LUCID_OMP_BIN: join(REPO, "node_modules", ".bin", process.platform === "win32" ? "omp.exe" : "omp"),
});
const boot = () => Bun.spawn([process.execPath, join(REPO, "desktop", "dev.ts")], { cwd: REPO, env, stdin: "ignore", stdout: openSync(join(root, "out.log"), "a"), stderr: openSync(join(root, "err.log"), "a") });
const base = `http://127.0.0.1:${PORT}`;
const ok = (cond, what) => { if (!cond) throw new Error(what); console.log(`   ok - ${what}`); };
async function until(what, ms, f) {
  for (const end = Date.now() + ms; Date.now() < end; await Bun.sleep(300)) { const v = await f(); if (v) return v; }
  throw new Error(`timed out: ${what}`);
}
const ready = () => until("the engine starts", 120_000, () => fetch(base).then(async (r) => /<meta name="lucid-token" content="([^"]+)"/.exec(await r.text())?.[1]).catch(() => ""));
async function chat(token, text) {
  const r = await fetch(`${base}/api/chat`, { method: "POST", headers: { "x-lucid-token": token, "content-type": "application/json", origin: base }, body: JSON.stringify({ text }) });
  await r.text();
}

let engine = boot();
try {
  let token = await ready();
  await chat(token, "PLAN IT");
  ok(offered, "omp loaded the extension and offered model_plan to the model");
  ok(plan.includes(`MapRoutes [explore]: ${CHEAP}`) && plan.includes(`all on ${DEAR}`), "the model received a plan measured from this home's transcripts");
  console.log(plan.split("\n").map((l) => `      ${l}`).join("\n"));
  ok(existsSync(join(HOME, ".omp", "lucid-model-scorecard.md")), "the markdown scorecard is beside LUCID's other files");
  const overlay = join(HOME, ".omp", "lucid-per-call-model.yml");
  ok(!readFileSync(overlay, "utf8").includes(CHEAP), "this child started before there was a record, so nothing was granted to it");

  const agentRoute = await fetch(`${base}/api/agent/model-plan?t=wrong`, { method: "POST", body: JSON.stringify({ target: "master", tasks: [{ kind: "explore" }] }) });
  ok(agentRoute.status === 403, "the route refuses a caller without a token");

  engine.kill(); await engine.exited;
  engine = boot(); taskSchema = "";
  token = await ready();
  await chat(token, "hello again");
  ok(readFileSync(overlay, "utf8").includes(CHEAP), "the next start grants the measured models");
  ok(taskSchema.includes(CHEAP), "and omp's task tool tells the model it may use them");
  console.log("\nP-MODEL.14 live demo: all checks passed");
} catch (e) {
  console.error(`FAIL: ${e.message}\n--- last tool answer\n${plan}\n--- engine\n${readFileSync(join(root, "err.log"), "utf8").slice(-2500)}`);
  process.exitCode = 1;
} finally {
  engine.kill(); await engine.exited;
  model.stop(true);
  for (let i = 0; i < 20; i++) { try { rmSync(root, { recursive: true, force: true }); break; } catch { await Bun.sleep(500); } } // Windows frees the children's files late
}
process.exit();
