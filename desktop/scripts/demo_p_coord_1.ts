// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_coord_1.ts
//
// P-COORD.1 (ADR-0785): coordinator lanes, end to end against the REAL parts: the fleet lane manager running real
// lane subprocesses (the deterministic fake ACP agent stands in for the model: it answers every prompt with
// "Hello from the fake hermes agent. You said: <prompt>"), real git worktrees in a temp repository, the real fleet
// goal, the real coordination registry behind the real route handler on a loopback port, and the real coord_*
// tool definitions the omp extension registers, called the way a coordinator's model calls them (scripted here).
// The scan seam is a clean stub (the scanner sidecar is Python and not part of this demo); coord_extension.test.ts
// proves the fail-closed side.
//   1. A coordinator lane spawns two workers, each in its own worktree on its own branch.
//   2. coord_wait collects both results (fenced as untrusted data), and they land in the fleet goal's task list.
//   3. coord_send gives a worker a follow-up; its second result is collected.
//   4. coord_branches lists each worker's branch and diffstat (merging stays the user's action).
//   5. Workers nest four levels deep; the engine refuses the fifth.
//   6. Stopping the coordinator stops every worker under it.
//
// Run: bun run desktop/scripts/demo_p_coord_1.ts   (an OS-assigned loopback port; LUCID_DEMO_PORT pins one). Needs git
// only: no lane holder, no model. It also runs inside a LUCID lane (the tools ignore that lane's channel key).

import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { gitExe } from "../../harness/runs/sandbox_exec.ts";
import { coordTools, type CoordToolDefinition, type ScanText } from "../../harness/omp/coord_extension.ts";
import { engineFetch } from "../../harness/omp/engine_channel.ts";
import { COORD_ROUTE, Coordination, coordChildEnv, fleetGoalEdge, fleetLaneEdges, handleCoordCall } from "../coord.ts";
import { coordMaxDepth } from "../coord_view.ts";
import { FleetGoal } from "../fleet_goal.ts";
import { FleetLaneManager } from "../fleet_lanes.ts";
import { createLaneWorktree, removeLaneWorktree, worktreeDiffstat, worktreeHead } from "../lane_worktree.ts";
import type { SystemSnapshot } from "../system_profile.ts";

function fail(msg: string): never {
  console.error(`   FAIL - ${msg}`);
  process.exit(1);
}
function ok(msg: string): void {
  console.log(`   ok - ${msg}`);
}

// An OS-assigned loopback port unless LUCID_DEMO_PORT names one, so the demo never collides with a QA engine.
let PORT = Number(process.env.LUCID_DEMO_PORT) || 0;
const FAKE = join(import.meta.dir, "..", "..", "harness", "mcp", "testing", "fake_acp_agent.ts");
const healthy: SystemSnapshot = { cpuModel: "demo", cores: 8, speedMHz: 4000, cpuBusyPct: 10, memTotalMB: 16_000, memFreeMB: 12_000 };
const cleanScan: ScanText = async () => ({ block: false, reason: "clean", trustLabel: "trusted", findings: [], failClosed: false });
// The tool schemas are omp's business; the demo calls execute() directly, so a minimal TypeBox stand-in is enough.
const T = { Object: (p: Record<string, unknown>) => p, String: () => ({}), Number: () => ({}), Array: (i: unknown) => i, Optional: (s: unknown) => s };

function git(dir: string, ...args: string[]): string {
  const p = Bun.spawnSync([gitExe(), "-c", "user.name=LUCID demo", "-c", "user.email=demo@lucid.invalid", "-c", "commit.gpgsign=false", "-C", dir, ...args], { stdout: "pipe", stderr: "pipe", env: { ...process.env, GIT_TERMINAL_PROMPT: "0" } });
  if (p.exitCode !== 0) fail(`git ${args.join(" ")}: ${p.stderr.toString().trim()}`);
  return p.stdout.toString().trim();
}

/** Call one tool as `me` and parse its envelope (the JSON text the model reads). */
async function useTool(me: string, tool: string, params: Record<string, unknown>): Promise<{ ok: boolean; result?: Record<string, unknown>; error?: { code: string; message: string } }> {
  // An empty env for engineFetch: run from inside a LUCID lane, this process inherits that lane's LUCID_LANE_CHANNEL,
  // and the tools would then expect this demo's server to prove it is the engine holding that lane. The demo's
  // callers are not held lanes; they prove themselves with their coord keys, as a lane the engine spawned does.
  const fetchPlain: typeof engineFetch = (url, init) => engineFetch(url, init, {});
  const tools: CoordToolDefinition[] = coordTools(T, { url: `http://127.0.0.1:${PORT}${COORD_ROUTE}`, me, key: coordChildEnv(me).LUCID_COORD_KEY! }, cleanScan, fetchPlain);
  const t = tools.find((x) => x.name === tool) ?? fail(`no tool ${tool}`);
  const out = await t.execute("demo", params);
  return JSON.parse(out.content[0]!.text);
}

interface View { id: string; branch: string; worktree: string; state: string; results: { ok: boolean; text: string; trust: string }[]; goalTask: { taskId: string; status: string; result: string } | null }
function views(r: { result?: Record<string, unknown> }): View[] {
  const workers = r.result?.workers;
  return Array.isArray(workers) ? (workers as View[]) : [];
}

const dir = mkdtempSync(join(tmpdir(), "lucid-pcoord1-"));
const repo = join(dir, "repo");
mkdirSync(repo);
git(repo, "init", "-q");
writeFileSync(join(repo, "README.md"), "# demo\n");
git(repo, "add", "README.md");
git(repo, "commit", "-q", "-m", "init");
delete process.env.FAKE_ACP_MODE; // the fake agent's default: echo the prompt

const fleet = new FleetLaneManager({ argv: () => ({ cmd: process.execPath, args: [FAKE] }), masterModel: () => "demo-model", sample: async () => healthy });
const goal = new FleetGoal({
  path: join(dir, "goal.json"),
  lanes: () => fleet.goalLanes(),
  dispatch: async (laneId, text) => { // dev.ts's seam: the fleet's own prompt path
    const turn = { text: "", error: "" };
    await fleet.prompt(laneId, text, (e) => { if (e.type === "token") turn.text += e.text; else if (e.type === "error") turn.error = e.message; });
    return turn.error ? { ok: false, error: turn.error } : { ok: true, text: turn.text };
  },
});
const coord = new Coordination({
  ...fleetLaneEdges(fleet),
  masterCwd: () => repo,
  worktree: { create: createLaneWorktree, remove: removeLaneWorktree, head: worktreeHead, diffstat: worktreeDiffstat },
  goal: fleetGoalEdge(goal),
  maxDepth: () => coordMaxDepth(undefined),
  path: join(dir, "lucid-coord.json"),
});
fleet.observe((laneId, e) => coord.onLaneEvent(laneId, e));
const server = Bun.serve({
  port: PORT,
  hostname: "127.0.0.1",
  idleTimeout: 120,
  async fetch(req) {
    if (new URL(req.url).pathname !== COORD_ROUTE || req.method !== "POST") return new Response("not found", { status: 404 });
    const r = await handleCoordCall(coord, await req.json().catch(() => null), null);
    return Response.json(r.envelope, { status: r.status });
  },
});
PORT = server.port ?? PORT;

try {
  const c = await fleet.spawn({ cwd: repo, name: "coordinator" });
  if (!c.ok || !c.lane) fail(`the coordinator lane did not start: ${c.reason}`);
  const C = c.lane.id;
  if (!goal.set({ title: "parser and docs", criteria: ["both parts reviewed"], maxUsd: 5, maxHours: 1 }).ok) fail("the fleet goal was not set");

  console.log("1) the coordinator spawns two workers, each in its own worktree on its own branch");
  const parser = await useTool(C, "coord_spawn", { task: "Write the config parser.", name: "parser" });
  const docs = await useTool(C, "coord_spawn", { task: "Write the config docs.", name: "docs" });
  if (!parser.ok || !docs.ok) fail(`spawn: ${JSON.stringify(parser.error ?? docs.error)}`);
  const P = (parser.result!.worker as View);
  const D = (docs.result!.worker as View);
  if (!P.branch.startsWith("lucid/parser-") || !D.branch.startsWith("lucid/docs-") || P.worktree === D.worktree || P.worktree.startsWith(repo + "\\") || P.worktree.startsWith(repo + "/")) fail(`worktrees: ${P.worktree} ${D.worktree}`);
  ok(`${P.id} on ${P.branch}, ${D.id} on ${D.branch}, each in its own folder beside the repo`);

  console.log("2) coord_wait collects both results, fenced as untrusted data, and they land in the goal's task list");
  const waited = await useTool(C, "coord_wait", { timeout_ms: 30_000 });
  if (!waited.ok) fail(`wait: ${JSON.stringify(waited.error)}`);
  const pending = waited.result!.pending as string[];
  if (pending.length) fail(`still pending: ${pending.join(", ")}`);
  for (const [w, task] of [[P, "Write the config parser."], [D, "Write the config docs."]] as const) {
    const v = views(waited).find((x) => x.id === w.id) ?? fail(`${w.id} missing from the wait`);
    const r = v.results.at(-1) ?? fail(`${w.id} has no result`);
    if (!r.text.startsWith("UNTRUSTED_CONTENT_START") || !r.text.includes("Hello from the fake hermes agent") || !r.text.includes(task) || r.trust !== "untrusted") fail(`${w.id} result: ${r.text.slice(0, 200)}`);
    if (!v.goalTask || v.goalTask.status !== "needs_review" || !v.goalTask.result.includes(task)) fail(`${w.id} goal task: ${JSON.stringify(v.goalTask)}`);
  }
  const tasks = goal.snapshot().goal!.tasks;
  if (tasks.length !== 2 || tasks[0]!.assignee !== P.id || tasks[1]!.assignee !== D.id || !tasks.every((t) => t.result && t.status === "needs_review")) fail(`goal tasks: ${JSON.stringify(tasks.map((t) => [t.assignee, t.status]))}`);
  ok(`both settled; the goal lists ${tasks.map((t) => `${t.id} (${t.status})`).join(" and ")} with each worker's result, waiting for a person's review`);

  console.log("3) coord_send gives the parser a follow-up and its second result is collected");
  const sent = await useTool(C, "coord_send", { worker: P.id, text: "Also accept tabs." });
  if (!sent.ok) fail(`send: ${JSON.stringify(sent.error)}`);
  const second = await useTool(C, "coord_wait", { workers: [P.id], timeout_ms: 30_000 });
  const pv = views(second)[0] ?? fail("no parser view");
  if (pv.results.length !== 2 || !pv.results[1]!.text.includes("Also accept tabs.")) fail(`parser results: ${JSON.stringify(pv.results.map((r) => r.text.slice(0, 80)))}`);
  ok("two results on the parser, the second answering the message");

  console.log("4) coord_branches lists each worker's branch and diffstat; nothing is merged");
  writeFileSync(join(P.worktree, "parser.ts"), "export function parse(s: string) {\n  return s.split(\"\\t\");\n}\n");
  git(P.worktree, "add", "parser.ts");
  git(P.worktree, "commit", "-q", "-m", "parser");
  writeFileSync(join(D.worktree, "DOCS.md"), "draft\n");
  const branches = await useTool(C, "coord_branches", {});
  const rows = (branches.result?.branches ?? []) as { worker: string; branch: string; diffstat: { commitsAhead: number; files: number; insertions: number; untracked: number } | null }[];
  const pb = rows.find((b) => b.worker === P.id)?.diffstat;
  const db = rows.find((b) => b.worker === D.id)?.diffstat;
  if (!pb || pb.commitsAhead !== 1 || pb.files !== 1 || pb.insertions !== 3) fail(`parser diffstat: ${JSON.stringify(pb)}`);
  if (!db || db.commitsAhead !== 0 || db.untracked < 1) fail(`docs diffstat: ${JSON.stringify(db)}`);
  if (git(repo, "log", "--oneline").split("\n").length !== 1) fail("the repo's branch moved: something merged");
  ok(`parser: ${pb.commitsAhead} commit, ${pb.files} file, +${pb.insertions}; docs: ${db.untracked} untracked file; the main branch is untouched`);

  console.log("5) workers nest four levels deep; the engine refuses the fifth");
  let caller = P.id;
  for (let level = 2; level <= 4; level++) {
    const r = await useTool(caller, "coord_spawn", { task: `Level ${level} part.`, name: `level${level}` });
    if (!r.ok) fail(`level ${level}: ${JSON.stringify(r.error)}`);
    caller = (r.result!.worker as View).id;
  }
  const lanesBefore = fleet.goalLanes().length;
  const fifth = await useTool(caller, "coord_spawn", { task: "Level 5 part.", name: "level5" });
  if (fifth.ok || fifth.error?.code !== "depth_limit") fail(`the fifth level was not refused: ${JSON.stringify(fifth)}`);
  if (fleet.goalLanes().length !== lanesBefore) fail("a lane started for the refused level");
  ok(`levels 1-4 started; level 5: {"ok":false,"error":{"code":"depth_limit","message":"${fifth.error.message.slice(0, 70)}..."}}`);

  console.log("6) stopping the coordinator stops every worker under it");
  const before = coord.workersOf(C).length;
  fleet.stop(C);
  const lanes = new Map(fleet.goalLanes().map((l) => [l.id, l.status]));
  const all = [...lanes.keys()].filter((id) => id !== C);
  const running = all.filter((id) => lanes.get(id) !== "stopped");
  if (running.length) fail(`still running after the coordinator stopped: ${running.join(", ")}`);
  if (!git(repo, "branch", "--list", "lucid/*").includes(P.branch.slice("lucid/".length))) fail("the worker's branch is gone");
  ok(`all ${all.length} workers (${before} direct, ${all.length - before} nested) stopped; their branches are kept for the user`);

  console.log("\ndemo_p_coord_1 OK - a coordinator lane spawned two workers in their own worktrees, collected both results into the goal's task list, messaged one, listed branches with diffstats, nested to the cap with the fifth level refused by the engine, and took every worker down when it stopped.");
} finally {
  fleet.stopAll();
  goal.stop();
  server.stop(true);
  try { rmSync(dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 }); } catch { /* a lane child may still hold a folder on Windows */ }
}
