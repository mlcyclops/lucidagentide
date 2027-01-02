// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_model_14.ts
//
// P-MODEL.14 (ADR-0875): a model per subagent, from how the models did here. Runs omp's real approval rules, its real
// config loader and a real omp session (scripted model, no network):
//
//   1. the switch alone grants nothing: with it on, omp refuses a cheaper model the user has used for weeks
//   2. with the grants LUCID now writes, omp accepts that model, still refuses one with no record here, and the
//      other overlays' roles survive; switched off, or under lockdown, no model is named
//   3. transcripts on disk are measured by the same child process the engine starts
//   4. an omp session calls model_plan and gets the model, the cost and what to tell the user
//
// Run: bun run desktop/scripts/demo_p_model_14.ts

import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { ModelRegistry } from "@oh-my-pi/pi-coding-agent/config/model-registry";
import { Settings } from "@oh-my-pi/pi-coding-agent/config/settings";
import { AuthStorage } from "@oh-my-pi/pi-coding-agent/session/auth-storage";
import { assertPerCallModelApproved, getPerCallModelAdvertisement } from "@oh-my-pi/pi-coding-agent/task/model-approval";
import { grantableModels } from "../../harness/brief/model_scorecard.ts";
import { CHANNEL_ENV } from "../../harness/omp/engine_channel.ts";
import { ENDPOINT_ENV } from "../../harness/omp/engine_endpoint.ts";
import modelPlanExtension from "../../harness/omp/model_plan_extension.ts";
import { createEchoSession } from "../../harness/testing/echo.ts";
import { ModelScorecards, parsePlanTasks, readScorecard } from "../model_scorecard.ts";
import { resolvePerCallModel, writePerCallModelOverlay, type PerCallModelSetting } from "../per_call_model.ts";

class DemoFailure extends Error {}
const fail = (m: string): never => { throw new DemoFailure(m); };
const ok = (m: string): void => console.log(`   ok - ${m}`);

const REPO = join(import.meta.dir, "..", "..");
const ACP_CONFIG = join(REPO, "harness", "omp", "acp_config.yml");
const work = mkdtempSync(join(tmpdir(), "lucid-model14-"));
const OPUS = "anthropic/claude-opus-5-6", HAIKU = "anthropic/claude-haiku-5-5", SONNET = "anthropic/claude-sonnet-5-5";

// ── transcripts, in omp's format: 20 explorations by each of two models ─────
const sessions = join(work, "sessions");
const now = Date.now();
function transcript(model: string, cost: number, tokens: number): string {
  const at = (s: number): string => new Date(now - 60_000 + s * 1000).toISOString();
  const [provider, id] = model.split("/") as [string, string];
  const lines: unknown[] = [{ type: "session_init", timestamp: at(0), agent: "scout" }];
  for (let i = 0; i < 30; i++) {
    lines.push({ type: "message", timestamp: at(i + 1), message: { role: "assistant", provider, model: id, stopReason: "toolUse", content: [{ type: "toolCall", id: `c${i}`, name: "read", arguments: { path: "a" } }], usage: { input: 10, output: 500, cacheRead: tokens, cacheWrite: 1000, cost: { total: cost / 30 } } } });
    lines.push({ type: "message", timestamp: at(i + 1), message: { role: "toolResult", toolCallId: `c${i}`, toolName: "read", isError: false, content: [{ type: "text", text: "ok" }] } });
  }
  return `${lines.map((l) => JSON.stringify(l)).join("\n")}\n`;
}
mkdirSync(join(sessions, "--project--", "s1"), { recursive: true });
for (let i = 0; i < 20; i++) {
  writeFileSync(join(sessions, "--project--", "s1", `Opus${i}.jsonl`), transcript(OPUS, 2, 60_000));
  writeFileSync(join(sessions, "--project--", "s1", `Haiku${i}.jsonl`), transcript(HAIKU, 0.05, 60_000));
}

const jsonPath = join(work, "scorecard.json"), mdPath = join(work, "scorecard.md");
async function measure(): Promise<boolean> {
  const child = Bun.spawn([process.execPath, join(REPO, "tools", "model_scorecard.ts"), "--root", sessions, "--out", jsonPath], { cwd: REPO, stdin: "ignore", stdout: "ignore", stderr: "pipe", windowsHide: true });
  const [code, err] = await Promise.all([child.exited, new Response(child.stderr).text()]);
  if (code !== 0) fail(`the measuring child failed: ${err}`);
  return true;
}

// ── omp's own approval of a per-call model ──────────────────────────────────
mkdirSync(join(work, "agent"));
const auth = await AuthStorage.create(join(work, "auth.db"));
const offline = (() => Promise.reject(new Error("offline demo"))) as unknown as typeof fetch;
const otherRoles = join(work, "roles.yml"); // what the judgment and Gemini overlays write before this one
writeFileSync(otherRoles, 'modelRoles:\n  judge: "lucid-none/none"\n');

async function approvals(stored: PerCallModelSetting, models: readonly string[], locked = false): Promise<{ allowed: (m: string) => string | null; roles: Record<string, unknown>; told: string[] }> {
  const overlay = join(work, "per-call.yml");
  writePerCallModelOverlay(overlay, resolvePerCallModel(stored, { asksageLocked: locked, models: undefined }).effective, models);
  const settings = await Settings.loadReadOnly({ cwd: work, agentDir: join(work, "agent"), configFiles: [ACP_CONFIG, otherRoles, overlay] });
  const registry = new ModelRegistry(auth, join(work, "models.yml"), { settings, cacheDbPath: join(work, "models.db"), fetch: offline });
  const catalog = { getAll: () => registry.getAll(), getAvailable: () => registry.getAll() }; // as if signed in
  return {
    roles: settings.getModelRoles() as Record<string, unknown>,
    told: getPerCallModelAdvertisement(settings, undefined, catalog).roles.filter((r) => r.role.startsWith("lucid-")).flatMap((r) => r.patterns),
    allowed: (m) => {
      const slash = m.indexOf("/"), model = registry.find(m.slice(0, slash), m.slice(slash + 1)) ?? fail(`${m} is not in omp's catalog`);
      try { assertPerCallModelApproved(model, { settings, agentName: "scout", agentSource: "bundled", parentModelPattern: OPUS }, catalog); return null; }
      catch (e) { return e instanceof Error ? e.message : String(e); }
    },
  };
}

let server: { port?: number; stop: (force?: boolean) => unknown } | undefined;
try {
  console.log("1) the switch on, as it was before this increment");
  {
    const a = await approvals("on", []);
    const no = a.allowed(HAIKU);
    if (!no?.includes("is not approved")) fail(`omp was expected to refuse ${HAIKU}, it said: ${no ?? "approved"}`);
    if (a.allowed(OPUS) !== null) fail("the session's own model must be accepted");
    ok(`an Opus session, switch on: omp refuses ${HAIKU} ("${no!.slice(0, 78)}...")`);
  }

  console.log("2) the switch on, with the measured models named");
  {
    await measure();
    const models = grantableModels(readScorecard(jsonPath), [OPUS, HAIKU, SONNET]);
    const a = await approvals("on", models);
    if (a.allowed(HAIKU) !== null) fail(`omp must accept ${HAIKU}: ${a.allowed(HAIKU)}`);
    if (a.allowed(SONNET) === null) fail(`${SONNET} has no record here and must be refused`);
    if (a.roles.judge !== "lucid-none/none") fail("the judgment overlay's role must survive");
    ok(`omp accepts ${HAIKU}, tells the agent so (${a.told.join(", ")}), and refuses ${SONNET}, which has no record here`);
    for (const [name, b] of [["switched off", await approvals("off", models)], ["AskSage lockdown", await approvals("on", models, true)]] as const) {
      if (Object.keys(b.roles).some((r) => r.startsWith("lucid-"))) fail(`${name}: no model may be named`);
      ok(`${name}: no model is named`);
    }
  }

  console.log("3) the transcripts, measured by a child process");
  {
    const card = readScorecard(jsonPath) ?? fail("no scorecard was written");
    if (card.runs !== 40) fail(`40 runs expected, got ${card.runs}`);
    ok(`${card.runs} runs, ${card.stats.map((s) => `${s.model}: $${(100 * s.callCost!).toFixed(2)} per 100 calls`).join("; ")}`);
  }

  console.log("4) an omp session asks for a plan");
  {
    const scorecards = new ModelScorecards({ jsonPath, mdPath, measure, now: () => Date.now() });
    let fullAuto = false;
    server = Bun.serve({
      port: 0, hostname: "127.0.0.1",
      async fetch(req) {
        const b = (await req.json()) as { target?: unknown; tasks?: unknown };
        const parsed = parsePlanTasks(b.tasks);
        if (b.target !== "master" || !parsed.ok) return Response.json({ ok: false, error: parsed.ok ? "wrong target" : parsed.error });
        return Response.json({ ok: true, data: { text: await scorecards.plan(parsed.tasks, { current: OPUS, available: [OPUS, HAIKU, SONNET, "openai-codex/gpt-6.3-astra"], localProviders: new Set(), perCall: resolvePerCallModel("on", { asksageLocked: false, models: undefined }), fullAuto }) } });
      },
    });
    process.env.LUCID_MODEL_PLAN_URL = `http://127.0.0.1:${server.port}/api/agent/model-plan?t=demo`;
    process.env.LUCID_INTERJECT_TARGET = "master";
    for (const k of [CHANNEL_ENV, ENDPOINT_ENV]) delete process.env[k]; // run from inside a lane, the tool would ask that lane's engine
    const ask = async (tasks: unknown): Promise<{ text: string; isError: boolean }> => {
      const { session, model, cleanup } = await createEchoSession({ extensions: [modelPlanExtension as never], responses: [{ content: [{ type: "toolCall" as const, name: "model_plan", arguments: { tasks } }] }, { content: ["done"] }] as never });
      try {
        await session.prompt("go");
        const calls = (model as unknown as { calls: { context?: { messages: unknown[] }; messages?: unknown[] }[] }).calls, last = calls[calls.length - 1]!;
        const r = ((last.context?.messages ?? last.messages ?? []) as { role?: string; isError?: boolean; content?: { text?: string }[] }[]).find((m) => m.role === "toolResult") ?? fail("omp did not run model_plan");
        return { text: (r.content ?? []).map((c) => c.text ?? "").join(""), isError: r.isError === true };
      } finally { cleanup(); }
    };
    const cheap = await ask([{ name: "MapRoutes", kind: "explore" }, { name: "CheckFix", kind: "review" }]);
    if (cheap.isError || !cheap.text.includes(`MapRoutes [explore]: ${HAIKU}`) || !cheap.text.includes(`CheckFix [review]: ${OPUS}`)) fail(`unexpected plan: ${cheap.text}`);
    console.log(cheap.text.split("\n").map((l) => `      ${l}`).join("\n"));
    ok("exploring goes to the cheaper model with a good record, the review stays");

    const dear = [{ name: "MapRoutes", kind: "explore", model: "openai-codex/gpt-6.3-astra" }];
    const asks = (await ask(dear)).text;
    if (!asks.includes("COST OR FIT CONCERN") || !asks.includes("wait for their answer")) fail(`a dearer model must raise its cost: ${asks}`);
    fullAuto = true;
    const tells = (await ask(dear)).text;
    if (!tells.includes("go on without waiting")) fail("in full auto the concern is said and the work goes on");
    console.log(asks.split("\n").filter((l) => l.startsWith("COST")).map((l) => `      ${l}`).join("\n"));
    ok("a dearer model is raised with the user first; in full auto it is said and the work goes on");

    const bad = await ask([{ name: "x", kind: "anything" }]);
    if (!bad.isError) fail("an unknown kind of work must be an error");
    ok(`a malformed request is an error: ${bad.text.slice(0, 90)}`);
    if (!readFileSync(mdPath, "utf8").startsWith("# Model scorecard")) fail("the markdown scorecard must be on disk");
    ok("the markdown scorecard is on disk for the agent to read");
  }
  console.log("\nP-MODEL.14 demo: all checks passed");
} catch (e) {
  console.error(`FAIL: ${e instanceof Error ? e.message : String(e)}`);
  process.exitCode = 1;
} finally {
  server?.stop(true);
  auth.close(); // Windows cannot remove the work folder while auth.db is open
  rmSync(work, { recursive: true, force: true });
}
