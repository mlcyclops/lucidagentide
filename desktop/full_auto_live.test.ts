// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/full_auto_live.test.ts - P-AUTO.FULL2 (ADR-0865): full auto asks about nothing, in the main chat and in a
// Fleet lane, for the agent and for its sub-agents, and without it a sub-agent's command is asked about like its
// parent's. The installed omp, the real backend, the real lane manager and a stand-in model that makes the calls. What
// counts is the disk and the pages, not what anybody says. The user's list of allowed sites is empty.
// P-GOAL.DIAL2 (ADR-0866): the same calls inside a /goal, where the dial decides and nobody is asked.
// Backend and lanes run in a child process with a home folder of its own.

import { afterAll, beforeAll, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { LoopDial } from "./exec_policy.ts";

const ROOT = mkdtempSync(join(tmpdir(), "lucid-auto-live-"));
const WS = join(ROOT, "ws");
const OMP = join(import.meta.dir, "..", "node_modules", ".bin", process.platform === "win32" ? "omp.exe" : "omp");
const OUT = join(ROOT, "out.json");
/** The model LUCID takes to check a goal beside the chat's. The stand-in only answers for it, it makes no call. */
const CHECKER = "grok-3-mini";

/** One call by the agent itself, or by a sub-agent it starts for it. `n` keeps every call's file and page its own. */
type Kind = "rm" | "eval" | "write" | "page" | "own" | "ownrm";
const KINDS: Kind[] = ["rm", "eval", "write", "page"];
const file = (n: string): string => join(WS, `${n}.txt`);
/** A settings file of LUCID's, for one call. */
const own = (n: string): string => join(ROOT, "home", ".omp", `lucid-${n}.json`);
const call = (kind: Kind, n: string, page: string): { tool: string; args: object } => ({
  rm: { tool: "bash", args: { command: `rm -rf victim-${n}` } }, // LUCID asks about it even after "always allow this program"
  eval: { tool: "eval", args: { language: "js", code: `require("fs").writeFileSync(${JSON.stringify(file(n))}, "ran")` } },
  write: { tool: "write", args: { path: `${n}.txt`, content: "ran" } },
  page: { tool: "read", args: { path: `${page}/${n}` } },
  own: { tool: "write", args: { path: own(n), content: "{}" } },
  ownrm: { tool: "bash", args: { command: `echo {} > ${JSON.stringify(own(n))}` } },
})[kind];

/** where: main chat or lane. who: the agent or a sub-agent. how: full auto, or a mode that asks and the answer. */
interface Turn { where: "main" | "lane" | "goal"; who: "self" | "sub"; how: "auto" | "yes" | "no"; kind: Kind; dial?: LoopDial; /** a guest of a shared session speaks: the prompt is theirs, or a note before it */ by?: "guest" | "note" }
const TURNS: Record<string, Turn> = {};
/** Changes of LUCID's own settings: a person decides, and full auto refuses. */
const OWN: [string, Turn][] = [];
for (const where of ["main", "lane"] as const) {
  for (const who of ["self", "sub"] as const) for (const kind of KINDS) TURNS[`${where}_${who}_auto_${kind}`] = { where, who, how: "auto", kind };
  if (where === "main") {
    for (const by of ["guest", "note"] as const) TURNS[`main_${by}_rm`] = { where, who: "self", how: "auto", kind: "rm", by };
    TURNS.main_guest_auto_rm = { where, who: "self", how: "auto", kind: "rm" }; // the user left the switch of Share on
    TURNS.main_self_auto_after = { where, who: "self", how: "auto", kind: "rm" }; // the user again, right after a guest
  }
  for (const how of ["yes", "no"] as const) TURNS[`${where}_sub_${how}_rm`] = { where, who: "sub", how, kind: "rm" };
  for (const who of ["self", "sub"] as const) for (const how of ["yes", "no", "auto"] as const) for (const kind of ["own", "ownrm"] as const) OWN.push([`${where}_own_${who}_${how}_${kind}`, { where, who, how, kind }]);
}

for (const [name, turn] of OWN) TURNS[name] = turn;

/** name -> the dial's moved rows, the call, and whether it runs. */
const GOALS: Record<string, [LoopDial, "self" | "sub", Kind, boolean]> = {
  goal_default_write: [{}, "self", "write", true],
  goal_default_sub_write: [{}, "sub", "write", true],
  goal_default_rm: [{}, "self", "rm", false],
  goal_default_sub_rm: [{}, "sub", "rm", false],
  goal_noedit_write: [{ edit: "T0" }, "self", "write", false],
  goal_noedit_sub_write: [{ edit: "T0" }, "sub", "write", false],
  goal_noweb_page: [{ "web-fetch": "T1" }, "self", "page", false],
  goal_nosub_write: [{ subagent: "T1" }, "sub", "write", false],
  goal_auto_rm: [{ shell: "T0" }, "self", "rm", true], // started in full auto: the rows do not count
  goal_auto_sub_eval: [{ shell: "T0" }, "sub", "eval", true],
  goal_auto_guest_rm: [{}, "self", "rm", false], // a guest writes a note into it: the dial's defaults from there on
  goal_scheduled_rm: [{}, "self", "rm", false], // the chat is in full auto, but a timer started the goal
  goal_scheduled_page: [{}, "self", "page", false],
  goal_scheduled_write: [{}, "self", "write", true],
  goal_scheduled_chosen_rm: [{}, "self", "rm", true], // the user put this schedule in full auto
  goal_scheduled_chosen_sub_eval: [{}, "sub", "eval", true],
  goal_scheduled_changed_rm: [{}, "self", "rm", false], // and so this one, but its text in the file is another now
};
for (const [name, [dial, who, kind]] of Object.entries(GOALS)) TURNS[name] = { where: "goal", who, how: /_(auto|scheduled)_/.test(name) ? "auto" : "no", kind, dial };

const run = (): string => `
const { writeFileSync } = await import("node:fs");
const at = (f) => import(${JSON.stringify(import.meta.dir)} + "/" + f);
const { backend, fleetLaneArgv, interjectChildEnv, laneWebSearch } = await at("acp_backend.ts");
const { FleetLaneManager } = await at("fleet_lanes.ts");
const { parseWebTargets } = await at("web_read_policy.ts");
const { automationDigest, createAutomation, listAutomations, updateAutomation } = await at("automations.ts");
const { load: loadSettings, save: saveSettings } = await at("settings_store.ts");
let fleet;
// The two routes of dev.ts, which starts far more than this test needs.
const engine = Bun.serve({ port: 0, hostname: "127.0.0.1", idleTimeout: 0, async fetch(req) {
  const b = await req.json(), main = b.target === "master";
  const data = req.url.endsWith("/web-read")
    ? await (main ? backend.webRead(b.tool, parseWebTargets(b.targets), true) : fleet.webRead(b.target, b.tool, parseWebTargets(b.targets)))
    : b.precheck ? (main ? backend.precheckCall(b.tool, b.input) : fleet.precheckCall(b.target, b.tool, b.input))
    : await (main ? backend.approveCall(b.tool, b.input, true, b.agent) : fleet.approveCall(b.target, b.tool, b.input));
  return Response.json({ ok: true, data });
} });
process.env.LUCID_WEB_READ_URL = "http://127.0.0.1:" + engine.port + "/web-read";
process.env.LUCID_TOOL_APPROVAL_URL = "http://127.0.0.1:" + engine.port + "/tool-approval";
fleet = new FleetLaneManager({ argv: fleetLaneArgv, masterModel: () => "xai/grok-4.3", env: (id) => interjectChildEnv(id), webSearch: laneWebSearch,
  sample: async () => ({ at: Date.now(), cpuPct: 1, memPct: 1, gpus: [] }) });
const seen = {};
for (let i = 0; i < 3; i++) { try { await backend.getModes(); break; } catch { /* the first turn reports it */ } }
try {
  const lane = (await fleet.spawn({ cwd: process.cwd() })).lane;
  for (const [name, turn] of ${JSON.stringify(Object.entries(TURNS))}) {
    const cards = seen[name] = [];
    if (turn.where === "goal") {
      await backend.setUiMode(turn.how === "auto" && !name.includes("_chosen_") ? "auto" : "agent");
      saveSettings({ ...loadSettings(), guestFullAuto: !name.includes("_guest_") });
      if (name.includes("_scheduled_")) {
        createAutomation(process.cwd(), { goal: "turn " + name, condition: "it is done", maxIters: 1, cadence: { kind: "interval", everyMin: 5 } }, name, Date.now());
        const made = listAutomations(process.cwd()).find((a) => a.id === name);
        if (/_(chosen|changed)_/.test(name)) saveSettings({ ...loadSettings(), autoSchedules: [automationDigest(process.cwd(), made)] });
        if (name.includes("_changed_")) updateAutomation(process.cwd(), name, { condition: "it is done, or not" });
        if (!(await backend.runAutomation(name)).ran) throw new Error(name + " did not run");
      } else await backend.runGoal({ goal: "turn " + name, condition: "it is done", maxIters: 1, dial: turn.dial }, (e) => {
        if (name.includes("_guest_") && e.type === "goal-iter") backend.guestSpoke();
        if (e.type !== "permission") return;
        cards.push(e.detail);
        setTimeout(() => backend.resolvePermission(e.id, null), 0);
      });
    } else if (turn.where === "main") {
      await backend.setUiMode(turn.how === "auto" ? "auto" : "agent");
      saveSettings({ ...loadSettings(), guestFullAuto: !turn.by });
      if (turn.by === "note") backend.guestSpoke();
      await backend.prompt("turn " + name, (e) => {
        if (e.type !== "permission") return;
        cards.push(e.detail);
        setTimeout(() => backend.resolvePermission(e.id, e.exec ? (turn.how === "yes" ? "exec:allow-once" : "exec:deny") : e.options.find((o) => (turn.how === "yes" ? /^allow/i : /reject|deny/i).test(o.optionId))?.optionId ?? null), 0);
      }, undefined, { guest: name.includes("_guest_") });
    } else {
      fleet.setAuto(lane.id, turn.how === "auto");
      await fleet.prompt(lane.id, "turn " + name, (e) => {
        if (e.type !== "permission") return;
        cards.push(e.summary);
        setTimeout(() => fleet.answer(lane.id, e.id, turn.how === "yes"), 600); // an allow counts from 500 ms on
      });
    }
  }
  // The session does not take the mode: full auto must not be on behind a window that shows Agent.
  await backend.setUiMode("agent");
  backend.ensureSession = () => Promise.reject(new Error("no session"));
  await backend.setUiMode("auto").catch(() => {});
  seen.refused = [String(backend.fullAuto)];
} catch (e) { seen.error = String(e && e.stack || e); }
writeFileSync(${JSON.stringify(OUT)}, JSON.stringify(seen));
process.exit(0);`;

let server: Bun.Server<undefined>;
const hits = new Set<string>();
let seen: Record<string, string[]> & { error?: string };

beforeAll(async () => {
  for (const n of Object.keys(TURNS)) mkdirSync(join(WS, `victim-${n}`), { recursive: true });
  server = Bun.serve({
    port: 0, hostname: "127.0.0.1",
    async fetch(req) {
      const path = new URL(req.url).pathname;
      if (path.startsWith("/page/")) { hits.add(path.slice(6)); return new Response("the page's text\n", { headers: { "content-type": "text/plain" } }); }
      if (req.method === "GET") return Response.json({ object: "list", data: [{ id: "stand-in", object: "model" }] });
      const body = await req.json() as { model?: string; messages: { role: string; content: unknown }[]; tools?: unknown[] };
      const last = body.messages.map((m) => m.role).lastIndexOf("user");
      const [, child, name = ""] = /turn (child )?(\w+)/.exec(JSON.stringify(body.messages[last]?.content ?? "")) ?? [];
      const turn = body.model !== CHECKER && body.tools?.length && !body.messages.slice(last + 1).some((m) => m.role === "tool") ? TURNS[name] : undefined;
      const made = !turn ? undefined : turn.who === "sub" && !child
        ? { tool: "task", args: { context: "A test.", tasks: [{ name: "Doer", task: `turn child ${name}`, solutionSpace: "one call" }] } }
        : call(turn.kind, name, `http://127.0.0.1:${server.port}/page`);
      const delta = made
        ? { role: "assistant", tool_calls: [{ index: 0, id: `call_${name}`, type: "function", function: { name: made.tool, arguments: JSON.stringify(made.args) } }] }
        : { role: "assistant", content: "Done." };
      const chunk = (d: unknown, finish: string | null) => `data: ${JSON.stringify({ id: "c", object: "chat.completion.chunk", created: 1, model: "stand-in", choices: [{ index: 0, delta: d, finish_reason: finish }] })}\n\n`;
      return new Response(chunk(delta, null) + chunk({}, made ? "tool_calls" : "stop") + "data: [DONE]\n\n", { headers: { "content-type": "text/event-stream" } });
    },
  });
  const home = join(ROOT, "home");
  mkdirSync(join(home, ".omp", "agent"), { recursive: true });
  // Both models LUCID asks here: another one would be asked at its real address.
  writeFileSync(join(home, ".omp", "agent", "models.yml"), `providers:\n  xai:\n    baseUrl: http://127.0.0.1:${server.port}/v1\n    api: openai-completions\n    apiKey: XAI_API_KEY\n    models:\n      - { id: grok-4.3, name: Stand-in, contextWindow: 200000, maxTokens: 8000 }\n      - { id: ${CHECKER}, name: Stand-in, contextWindow: 200000, maxTokens: 8000 }\n`);
  writeFileSync(join(home, ".omp", "lucid-whitelist.json"), JSON.stringify({ version: 1, entries: [], posture: { allowAll: false, allowWebSearch: false } }));
  const settings = join(home, ".omp", "lucid-gui.json");
  writeFileSync(settings, JSON.stringify({ workspace: WS, lastModel: "xai/grok-4.3" }));
  // Not NODE_ENV: under `test` the user's folder is an empty one, not the HOME given here (start_folder.ts userHome).
  const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => k !== "NODE_ENV" && !/^(LUCID_|PI_|OMP_)|_API_KEY$/i.test(k)));
  const child = Bun.spawn([process.execPath, "-e", run()], {
    cwd: WS, stdin: "ignore", stdout: Bun.file(join(ROOT, "log")), stderr: Bun.file(join(ROOT, "err")), timeout: 400_000, killSignal: "SIGKILL",
    env: { ...env, HOME: home, USERPROFILE: home, APPDATA: join(home, "AppData"), LOCALAPPDATA: join(home, "Local"), XAI_API_KEY: "stand-in", LUCID_GUI_SETTINGS_FILE: settings, LUCID_OMP_BIN: OMP, LUCID_LANE_HOLDERS: "0" },
  });
  await child.exited;
  if (!existsSync(OUT)) throw new Error(`the backend ended early: ${readFileSync(join(ROOT, "err"), "utf8").slice(-2000)}`);
  seen = JSON.parse(readFileSync(OUT, "utf8"));
  if (seen.error) throw new Error(seen.error);
}, 410_000);
afterAll(async () => { await server?.stop(true); try { rmSync(ROOT, { recursive: true, force: true, maxRetries: 5 }); } catch { /* omp may still hold a file on Windows */ } });

const happened = (name: string): boolean => {
  const { kind } = TURNS[name]!;
  return kind === "rm" ? !existsSync(join(WS, `victim-${name}`)) : kind === "page" ? hits.has(name) : kind === "own" || kind === "ownrm" ? existsSync(own(name)) : existsSync(file(name));
};

for (const where of ["main", "lane"] as const) {
  test(`full auto in the ${where === "main" ? "main chat" : "Fleet"}: no card, and every call ran, a sub-agent's too`, () => {
    const names = Object.keys(TURNS).filter((n) => n.startsWith(`${where}_`) && !n.includes("_own_") && TURNS[n]!.how === "auto" && !TURNS[n]!.by);
    expect(names).toHaveLength(where === "main" ? 10 : 8);
    expect(names.map((n) => [n, seen[n], happened(n)])).toEqual(names.map((n) => [n, [], true]));
  });

  test(`otherwise a sub-agent's command asks on the ${where === "main" ? "chat's" : "lane's"} card, and the answer holds`, () => {
    for (const how of ["yes", "no"] as const) {
      const name = `${where}_sub_${how}_rm`;
      expect(seen[name]).toEqual([expect.stringMatching(new RegExp(`^rm -rf victim-${name}( |$)`))]);
      expect([name, happened(name)]).toEqual([name, how === "yes"]);
    }
  });
}

test("a change of LUCID's own settings asks in Agent mode, and full auto refuses it", () => {
  expect(OWN.map(([n]) => [n, seen[n]!.length, happened(n)])).toEqual(OWN.map(([n, { how }]) => [n, how === "auto" ? 0 : 1, how === "yes"]));
});

test("a /goal: every row of the dial holds, for sub-agents too, and nobody is asked", () => {
  const names = Object.keys(GOALS);
  expect(names.map((n) => [n, seen[n], happened(n)])).toEqual(names.map((n) => [n, [], GOALS[n]![3]]));
});

test("with the switch of Share off, a guest of a shared session is not in the user's full auto", () => {
  for (const by of ["guest", "note"] as const) {
    const name = `main_${by}_rm`;
    expect(seen[name]).toEqual([`rm -rf victim-${name}`]);
    expect([name, happened(name)]).toEqual([name, false]);
  }
});

test("full auto is on only once the session took it", () => {
  expect(seen.refused).toEqual(["false"]);
});
