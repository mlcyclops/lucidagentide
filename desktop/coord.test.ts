// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-COORD.1 (ADR-0785): coordinator lanes. The registry against a scripted fleet (each lane's turn is started and
// ended by the test, through the same lane events FleetLaneManager emits) and, for the goal path, the REAL fleet
// goal over a temp file. What matters: the engine refuses a worker past the depth cap, a stopped coordinator takes
// its workers (and theirs) with it, every reply is one envelope, results are collected per turn and land in the
// goal's task list, a coordinator acts only on its own workers, and the depth records survive a restart.

import { afterEach, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { AosLaneInput, AosTurnOutcome } from "./aos.ts";
import { COORD_WORKERS_MAX, Coordination, coordChildEnv, coordKey, coordinatorOffReason, fleetGoalEdge, handleCoordCall, type CoordDeps, type CoordEnvelope } from "./coord.ts";
import type { FeatureVerdict, PolicyContext } from "./regulated_policy.ts";
import { coordMaxDepth, coordSettingsView, parseCoordDepthInput } from "./coord_view.ts";
import { FleetGoal } from "./fleet_goal.ts";
import type { LaneEvent } from "./fleet_lanes.ts";
import { createLaneWorktree, removeLaneWorktree, worktreeDiffstat, worktreeHead } from "./lane_worktree.ts";

interface FakeLane { status: string; busy: boolean; cwd: string; name: string }

/** A scripted fleet: lanes the test drives turn by turn, wired to one Coordination the way dev.ts wires the real one. */
class Fleet {
  readonly lanes = new Map<string, FakeLane>();
  readonly replies = new Map<string, string>();
  readonly prompts: { id: string; text: string }[] = [];
  readonly worktrees: string[] = [];
  n = 0;
  coord!: Coordination;

  deps(over: Partial<CoordDeps> = {}): CoordDeps {
    return {
      lane: (id) => this.lanes.get(id) ?? null,
      masterCwd: () => "/repo",
      spawnLane: async ({ cwd, name }) => {
        const id = `lane-${(++this.n).toString(16).padStart(8, "0")}`;
        this.lanes.set(id, { status: "awaiting-input", busy: false, cwd, name });
        return { ok: true, lane: { id, name } };
      },
      prompt: (id, text, onRefused) => {
        this.prompts.push({ id, text });
        const l = this.lanes.get(id);
        if (!l || l.status === "stopped") { onRefused("agent is stopped - respawn it to continue"); return; }
        this.begin(id);
      },
      stopLane: (id) => this.stop(id),
      lastReply: (id) => this.replies.get(id) ?? null,
      worktree: {
        create: async (cwd, name) => {
          const path = `${cwd}/wt-${name}-${this.worktrees.length}`;
          this.worktrees.push(path);
          return { ok: true, root: cwd, path, branch: `lucid/${name}`, laneCwd: path };
        },
        remove: async () => {},
        head: async () => "a".repeat(40),
        diffstat: async () => ({ ok: true, stat: { exists: true, commitsAhead: 1, files: 2, insertions: 10, deletions: 3, untracked: 1 } }),
      },
      maxDepth: () => 4,
      policy: () => ({ allowed: true, by: null, reason: "" }), // hermetic: this machine's managed policy never decides a test
      path: null,
      ...over,
    };
  }

  emit(id: string, e: LaneEvent): void { this.coord.onLaneEvent(id, e); }
  begin(id: string): void {
    const l = this.lanes.get(id)!;
    l.busy = true;
    l.status = "working";
    this.emit(id, { type: "status", status: "working" });
  }
  finish(id: string, reply: string): void {
    const l = this.lanes.get(id)!;
    this.replies.set(id, reply);
    l.status = "done";
    this.emit(id, { type: "status", status: "done" });
    this.emit(id, { type: "done" });
    l.busy = false;
  }
  fail(id: string, message: string): void {
    const l = this.lanes.get(id)!;
    l.status = "error";
    this.emit(id, { type: "status", status: "error" });
    this.emit(id, { type: "error", message });
    l.busy = false;
  }
  stop(id: string): void {
    const l = this.lanes.get(id);
    if (!l || l.status === "stopped") return;
    l.status = "stopped";
    l.busy = false;
    this.emit(id, { type: "status", status: "stopped" });
  }
  /** A lane the user spawned by hand (a root coordinator, depth 0). */
  root(name: string): string {
    const id = `lane-${(++this.n).toString(16).padStart(8, "0")}`;
    this.lanes.set(id, { status: "awaiting-input", busy: false, cwd: `/repo/${name}`, name });
    return id;
  }
}

function setup(over: Partial<CoordDeps> = {}): { fleet: Fleet; coord: Coordination } {
  const fleet = new Fleet();
  fleet.coord = new Coordination(fleet.deps(over));
  return { fleet, coord: fleet.coord };
}

function result<T>(env: CoordEnvelope<T>): T {
  if (!env.ok) throw new Error(`expected ok, got ${env.error.code}: ${env.error.message}`);
  return env.result;
}

async function spawnAs(coord: Coordination, caller: string, task = "do a part", name?: string): Promise<string> {
  return result(await coord.spawn(caller, { task, ...(name ? { name } : {}) })).worker.id;
}

const dirs: string[] = [];
afterEach(() => { for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true }); });

// ── depth cap ──────────────────────────────────────────────────────────────────────────────────────────

test("the engine refuses a worker past the depth cap: four levels nest, the fifth is refused before anything starts", async () => {
  const { fleet, coord } = setup();
  let caller = "master";
  const chain: string[] = [];
  for (let level = 1; level <= 4; level++) {
    caller = await spawnAs(coord, caller, `level ${level}`);
    chain.push(caller);
    expect(coord.depthOf(caller)).toBe(level);
  }
  const lanesBefore = fleet.lanes.size;
  const worktreesBefore = fleet.worktrees.length;
  const refused = await coord.call(caller, "spawn", { task: "level 5" });
  expect(refused.ok).toBe(false);
  if (refused.ok) return;
  expect(refused.error.code).toBe("depth_limit");
  expect(refused.error.message).toMatch(/\b5\b/); // names the level refused
  expect(refused.error.message).toMatch(/\b4\b/); // and the cap
  expect(fleet.lanes.size).toBe(lanesBefore); // no lane
  expect(fleet.worktrees.length).toBe(worktreesBefore); // no worktree
});

test("the cap is the coordMaxDepth setting, clamped to 1-8 with 4 as the default", async () => {
  expect([coordMaxDepth(undefined), coordMaxDepth(0), coordMaxDepth(9), coordMaxDepth(2.5), coordMaxDepth("3"), coordMaxDepth(2), coordMaxDepth(8)]).toEqual([4, 4, 4, 4, 4, 2, 8]);
  // The Settings card: a pick outside 1-8 is refused, never clamped into a different cap than the user chose.
  expect([1, 4, 8, 0, 9, 2.5, "3", null].map(parseCoordDepthInput)).toEqual([1, 4, 8, null, null, null, null, null]);
  expect(coordSettingsView(6)).toEqual({ maxDepth: 6, min: 1, max: 8, default: 4, off: null });
  expect(coordSettingsView("junk").maxDepth).toBe(4);
  const { coord } = setup({ maxDepth: () => 2 });
  const w1 = await spawnAs(coord, "master");
  const w2 = await spawnAs(coord, w1);
  const refused = await coord.call(w2, "spawn", { task: "too deep" });
  expect(refused.ok ? "ok" : refused.error.code).toBe("depth_limit");
});

test("the fleet status carries each worker's coordinator and depth for its card; other lanes are untouched", async () => {
  const { fleet, coord } = setup();
  const c = fleet.root("planner");
  const w1 = await spawnAs(coord, c);
  const w2 = await spawnAs(coord, w1);
  const m = await spawnAs(coord, "master");
  const status = coord.withLinks({ lanes: [{ id: c }, { id: w1 }, { id: w2 }, { id: m }], hub: null });
  expect(status.lanes).toEqual([
    { id: c },
    { id: w1, coord: { parent: c, parentName: "planner", depth: 1 } },
    { id: w2, coord: { parent: w1, parentName: fleet.lanes.get(w1)!.name, depth: 2 } },
    { id: m, coord: { parent: "master", parentName: "main session", depth: 1 } },
  ]);
  expect(status.hub).toBeNull();
});

test("a lane the user spawned is a root: its workers start at level 1", async () => {
  const { fleet, coord } = setup();
  const c = fleet.root("coordinator");
  const w = await spawnAs(coord, c);
  expect(coord.depthOf(c)).toBe(0);
  expect(coord.depthOf(w)).toBe(1);
  expect(fleet.lanes.get(w)!.cwd).toContain("/repo/coordinator/wt-"); // its own worktree, made from the coordinator's folder
});

// ── cascade stop ───────────────────────────────────────────────────────────────────────────────────────

test("stopping a coordinator by any path stops its workers, and theirs, and nothing else", async () => {
  const { fleet, coord } = setup();
  const c = fleet.root("coordinator");
  const other = fleet.root("bystander");
  const a = await spawnAs(coord, c, "a");
  const b = await spawnAs(coord, c, "b");
  const a1 = await spawnAs(coord, a, "a1");
  const theirs = await spawnAs(coord, other, "unrelated");
  fleet.stop(c); // the user's Stop on the coordinator's card (the lane emits status: stopped)
  for (const id of [a, b, a1]) expect(fleet.lanes.get(id)!.status).toBe("stopped");
  expect(fleet.lanes.get(other)!.status).not.toBe("stopped");
  expect(fleet.lanes.get(theirs)!.status).not.toBe("stopped");
});

test("coord_stop stops the worker and its subtree, and a second stop is a no-op", async () => {
  const { fleet, coord } = setup();
  const w = await spawnAs(coord, "master");
  const w1 = await spawnAs(coord, w);
  const w2 = await spawnAs(coord, w1);
  const r = result(coord.stop("master", { worker: w }));
  expect(r.stopped.sort()).toEqual([w, w1, w2].sort());
  for (const id of [w, w1, w2]) expect(fleet.lanes.get(id)!.status).toBe("stopped");
  expect(result(coord.stop("master", { worker: w })).stopped).toEqual([]);
});

// ── envelope ───────────────────────────────────────────────────────────────────────────────────────────

test("every reply is one envelope: { ok, result } or { ok, error: { code, message } }", async () => {
  const { fleet, coord } = setup();
  const w = await spawnAs(coord, "master");
  fleet.finish(w, "done");
  const replies: CoordEnvelope<unknown>[] = [
    await coord.call("master", "spawn", { task: "x" }),
    await coord.call("master", "wait", { timeout_ms: 0 }),
    await coord.call("master", "send", { worker: w, text: "next" }),
    await coord.call("master", "branches", {}),
    await coord.call("master", "stop", { worker: w }),
    await coord.call("master", "spawn", {}),
    await coord.call("master", "send", { worker: "lane-ffffffff", text: "hi" }),
    await coord.call("master", "launch", {}),
    await coord.call("lane-0badf00d", "wait", {}),
  ];
  for (const r of replies) {
    expect(typeof r.ok).toBe("boolean");
    if (r.ok) expect(Object.keys(r).sort()).toEqual(["ok", "result"]);
    else {
      expect(Object.keys(r).sort()).toEqual(["error", "ok"]);
      expect(Object.keys(r.error).sort()).toEqual(["code", "message"]);
      expect(r.error.message.length).toBeGreaterThan(0);
    }
  }
  expect(replies.slice(5).map((r) => (r.ok ? "ok" : r.error.code))).toEqual(["bad_request", "not_found", "bad_request", "unauthorized"]);
  // Round-trips through JSON unchanged (what the route sends and the tool parses).
  for (const r of replies) expect(JSON.parse(JSON.stringify(r))).toEqual(r);
});

test("the route proves the caller: its own key, or the held lane's channel; anything else is 403 unauthorized", async () => {
  const { fleet, coord } = setup();
  const lane = fleet.root("coordinator");
  const good = await handleCoordCall(coord, { from: lane, key: coordChildEnv(lane).LUCID_COORD_KEY, op: "wait", args: { timeout_ms: 0 } }, null);
  expect(good.status).toBe(200);
  expect(good.envelope.ok).toBe(true);
  const forged = await handleCoordCall(coord, { from: lane, key: coordKey("master"), op: "wait", args: {} }, null); // another child's key
  expect([forged.status, forged.envelope.ok ? "" : forged.envelope.error.code]).toEqual([403, "unauthorized"]);
  const keyless = await handleCoordCall(coord, { from: "master", op: "wait", args: {} }, null);
  expect(keyless.status).toBe(403);
  const otherSecret = await handleCoordCall(coord, { from: lane, key: coordKey(lane, Buffer.alloc(32, 7)), op: "wait", args: {} }, null); // a previous launch's key
  expect(otherSecret.status).toBe(403);
  const channel = await handleCoordCall(coord, { from: lane, op: "wait", args: { timeout_ms: 0 } }, lane);
  expect(channel.status).toBe(200);
  const channelOther = await handleCoordCall(coord, { from: "master", key: coordKey("master"), op: "wait", args: {} }, lane);
  expect(channelOther.status).toBe(403);
  const malformed = await handleCoordCall(coord, { from: "../etc", op: "wait" }, null);
  expect([malformed.status, malformed.envelope.ok ? "" : malformed.envelope.error.code]).toEqual([400, "bad_request"]);
});

// ── result collection ──────────────────────────────────────────────────────────────────────────────────

test("results are collected per turn: two workers' briefs, their replies, a follow-up, an error and a stop mid-turn", async () => {
  const { fleet, coord } = setup();
  const a = await spawnAs(coord, "master", "write the parser", "parser");
  const b = await spawnAs(coord, "master", "write the docs", "docs");
  const brief = fleet.prompts.find((p) => p.id === a)!.text;
  // The brief carries the task, the worker's name and its branch (the framing words are not the contract).
  expect(brief.endsWith("write the parser")).toBe(true);
  for (const part of ["parser", "lucid/parser"]) expect(brief).toContain(part);

  const early = result(await coord.wait("master", { timeout_ms: 0 }));
  expect(early.pending.sort()).toEqual([a, b].sort());
  const busy = coord.send("master", { worker: a, text: "also handle tabs" });
  expect(busy.ok ? "ok" : busy.error.code).toBe("busy");

  const waiting = coord.wait("master", { timeout_ms: 5_000 });
  fleet.finish(a, "Parser done: 12 tests pass.");
  fleet.finish(b, "Docs written.");
  const settled = result(await waiting);
  expect(settled.pending).toEqual([]);
  expect(settled.settled.sort()).toEqual([a, b].sort());
  const byId = new Map(settled.workers.map((w) => [w.id, w]));
  expect(byId.get(a)!.results.map((r) => [r.ok, r.text])).toEqual([[true, "Parser done: 12 tests pass."]]);
  expect(byId.get(b)!.results.map((r) => [r.ok, r.text])).toEqual([[true, "Docs written."]]);
  expect(byId.get(a)!.state).toBe("idle");

  result(coord.send("master", { worker: a, text: "also handle tabs" }));
  const sent = fleet.prompts.at(-1)!;
  expect(sent.id).toBe(a);
  expect(sent.text.endsWith("also handle tabs")).toBe(true);
  expect(sent.text).toContain("master"); // says which coordinator sent it
  fleet.finish(a, "Tabs handled.");
  fleet.prompts.length = 0;
  result(coord.send("master", { worker: b, text: "add an example" }));
  fleet.fail(b, "provider overloaded");
  const after = result(await coord.wait("master", { timeout_ms: 0 }));
  const views = new Map(after.workers.map((w) => [w.id, w]));
  expect(views.get(a)!.results.map((r) => r.text)).toEqual(["Parser done: 12 tests pass.", "Tabs handled."]);
  expect(views.get(a)!.resultCount).toBe(2);
  expect(views.get(b)!.results.at(-1)).toMatchObject({ ok: false, text: "provider overloaded" });

  const c = await spawnAs(coord, "master", "a long job");
  fleet.stop(c);
  const stopped = result(await coord.wait("master", { workers: [c], timeout_ms: 0 }));
  expect(stopped.settled).toEqual([c]);
  expect(stopped.workers[0]!.results.at(-1)?.ok).toBe(false); // the open turn ended as a failed result, not lost
  expect(stopped.workers[0]!.resultCount).toBe(1);
  const refused = coord.send("master", { worker: c, text: "hello?" });
  expect(refused.ok ? "ok" : refused.error.code).toBe("stopped");
});

test("with a fleet goal open, a worker's brief becomes a goal task and its result lands in the goal's task list", async () => {
  const dir = mkdtempSync(join(tmpdir(), "lucid-coord-goal-"));
  dirs.push(dir);
  const fleet = new Fleet();
  const goal = new FleetGoal({
    path: join(dir, "goal.json"),
    lanes: (): AosLaneInput[] => [...fleet.lanes].map(([id, l]) => ({ id, name: l.name, status: l.status, busy: l.busy, lastActivityAt: 0, cost: 0 })),
    // The fleet goal's dispatch seam, as dev.ts wires it to fleet.prompt: the lane runs the turn and replies.
    dispatch: async (laneId, text): Promise<AosTurnOutcome> => {
      fleet.prompts.push({ id: laneId, text });
      fleet.begin(laneId);
      const reply = `Result for ${fleet.lanes.get(laneId)!.name}.`;
      fleet.finish(laneId, reply);
      return { ok: true, text: reply };
    },
  });
  fleet.coord = new Coordination(fleet.deps({ goal: fleetGoalEdge(goal) }));
  const coord = fleet.coord;
  expect(goal.set({ title: "ship the parser", criteria: ["parser merged"], maxUsd: 5, maxHours: 2 }).ok).toBe(true);

  const a = await spawnAs(coord, "master", "write the parser", "parser");
  const b = await spawnAs(coord, "master", "write the docs", "docs");
  const done = result(await coord.wait("master", { timeout_ms: 5_000 }));
  expect(done.pending).toEqual([]);
  const tasks = goal.snapshot().goal!.tasks;
  expect(tasks.map((t) => [t.assignee, t.result, t.status])).toEqual([
    [a, "Result for parser.", "needs_review"],
    [b, "Result for docs.", "needs_review"],
  ]);
  // With no checks given, the task waits on one check a person ticks, naming the branch to review.
  expect(tasks[0]!.acceptance.map((c) => c.kind)).toEqual(["human"]);
  expect(tasks[0]!.acceptance[0]!.text).toContain("lucid/parser");
  const work = fleet.prompts.find((p) => p.id === a)!.text; // the goal's own work prompt (aos.workPrompt), not a direct brief
  for (const part of ["ship the parser", "t-1", "write the parser"]) expect(work).toContain(part);
  const view = done.workers.find((w) => w.id === a)!;
  expect(view.goalTask).toMatchObject({ taskId: "t-1", status: "needs_review", result: "Result for parser." });
  expect(view.results.map((r) => r.text)).toEqual(["Result for parser."]);
});

// ── ownership, breadth, branches ───────────────────────────────────────────────────────────────────────

test("a coordinator acts only on its own direct workers", async () => {
  const { fleet, coord } = setup();
  const w = await spawnAs(coord, "master");
  const grandchild = await spawnAs(coord, w);
  const stranger = fleet.root("stranger");
  for (const r of [coord.send(stranger, { worker: w, text: "hi" }), coord.stop(stranger, { worker: w }), coord.stop("master", { worker: grandchild })]) {
    expect(r.ok ? "ok" : r.error.code).toBe("not_owner");
  }
  const waited = await coord.wait(stranger, { workers: [w], timeout_ms: 0 });
  expect(waited.ok ? "ok" : waited.error.code).toBe("not_owner");
  expect(fleet.lanes.get(w)!.status).not.toBe("stopped");
});

test("breadth is capped per coordinator, counting spawns still in flight", async () => {
  const { coord } = setup();
  const all = await Promise.all(Array.from({ length: COORD_WORKERS_MAX + 1 }, (_, i) => coord.call("master", "spawn", { task: `part ${i}` })));
  expect(all.filter((r) => r.ok).length).toBe(COORD_WORKERS_MAX);
  const refused = all.find((r) => !r.ok);
  expect(refused && !refused.ok ? refused.error.code : "").toBe("worker_limit");
});

test("coord_branches lists each worker's branch and diffstat", async () => {
  const { coord } = setup();
  const w = await spawnAs(coord, "master", "x", "parser");
  const r = result(await coord.branches("master"));
  expect(r.branches).toEqual([{ worker: w, name: "parser", branch: "lucid/parser", worktree: "/repo/wt-parser-0", base: "a".repeat(40), diffstat: { exists: true, commitsAhead: 1, files: 2, insertions: 10, deletions: 3, untracked: 1 }, note: null }]);
});

test("a refused lane spawn removes the worktree it made", async () => {
  const removed: string[] = [];
  const fleet = new Fleet();
  const deps = fleet.deps({ spawnLane: async () => ({ ok: false, reason: "agent failed to start: no gate" }) });
  deps.worktree.remove = async (wt) => { removed.push(wt.path); };
  fleet.coord = new Coordination(deps);
  const r = await fleet.coord.call("master", "spawn", { task: "x", name: "p" });
  expect(r.ok ? "ok" : r.error.code).toBe("spawn_failed");
  expect(r.ok ? "" : r.error.message).toContain("agent failed to start: no gate"); // the fleet's own reason is passed through
  expect(removed).toEqual(["/repo/wt-p-0"]);
});

// ADR-0785 amendment (PR #850 review): /api/coord/call is an agent route, and the agent can write the repository, so
// coord_spawn and coord_branches run host git only on a repository whose config the agent's git broker would accept.
test("coord_spawn and coord_branches refuse a repository whose config could run a program, naming the key (real git)", async () => {
  const base = mkdtempSync(join(tmpdir(), "lucid-coord-git-"));
  dirs.push(base);
  const repo = join(base, "repo");
  mkdirSync(repo);
  const git = (...args: string[]): void => {
    const r = Bun.spawnSync(["git", "-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", ...args], { cwd: repo, stdout: "pipe", stderr: "pipe" });
    if (r.exitCode !== 0) throw new Error(`git ${args.join(" ")}: ${r.stderr.toString()}`);
  };
  git("init", "-q", "-b", "main");
  writeFileSync(join(repo, "a.txt"), "one\n");
  git("add", "-A");
  git("commit", "-q", "--no-verify", "-m", "init");
  const fleet = new Fleet();
  fleet.coord = new Coordination(fleet.deps({ masterCwd: () => repo, worktree: { create: createLaneWorktree, remove: removeLaneWorktree, head: worktreeHead, diffstat: worktreeDiffstat } }));

  git("config", "core.hooksPath", join(base, "agent-hooks"));
  const refused = await fleet.coord.call("master", "spawn", { task: "x", name: "p" });
  expect(refused.ok ? "ok" : refused.error.code).toBe("spawn_failed");
  expect(refused.ok ? "" : refused.error.message).toContain(`"core.hookspath"`);
  expect(fleet.lanes.size).toBe(0);

  git("config", "--unset", "core.hooksPath");
  const w = await spawnAs(fleet.coord, "master", "x", "parser");
  git("config", "filter.x.clean", "cat");
  const r = result(await fleet.coord.branches("master"));
  expect(r.branches.map((b) => [b.worker, b.diffstat])).toEqual([[w, null]]);
  expect(r.branches[0]!.note).toContain(`"filter.x.clean"`);
}, 60_000);

// ── managed switch (ADR-0804) ──────────────────────────────────────────────────────────────────────────

const OFF: FeatureVerdict = { allowed: false, by: "managed", reason: "Coordinator agents is turned off by Acme (FeatureCoordinator)." };
const ON: FeatureVerdict = { allowed: true, by: null, reason: "" };

test("coordinator agents turned off: a spawn creates no worktree, lane or prompt, and the agent reads the reason", async () => {
  const asked: string[] = [];
  const { fleet, coord } = setup({ policy: (f, tool) => { asked.push(`${f}:${tool}`); return OFF; } });
  const r = await handleCoordCall(coord, { from: "master", key: coordKey("master"), op: "spawn", args: { task: "do a part" } }, null);
  expect(r.envelope.ok).toBe(false);
  if (r.envelope.ok) return;
  expect(r.envelope.error.message).toContain(OFF.reason);
  expect(asked).toEqual(["coordinator:coord_spawn"]);
  expect(fleet.worktrees).toEqual([]);
  expect(fleet.lanes.size).toBe(0);
  expect(fleet.prompts).toEqual([]);
  expect(coord.workersOf("master")).toEqual([]);
});

test("coordinator agents turned off: send, wait and branches are refused, stop still winds the workers down", async () => {
  let verdict = ON;
  const { fleet, coord } = setup({ policy: () => verdict });
  const w = await spawnAs(coord, "master");
  const sub = await spawnAs(coord, w);
  fleet.finish(w, "first part done");
  const prompts = fleet.prompts.length;
  verdict = OFF;
  for (const [op, args] of [["send", { worker: w, text: "more" }], ["wait", { timeout_ms: 0 }], ["branches", {}], ["spawn", { task: "x" }]] as const) {
    const refused = await coord.call("master", op, args);
    expect(refused.ok ? "ok" : refused.error.message).toContain(OFF.reason);
  }
  expect(fleet.prompts.length).toBe(prompts); // nothing reached a worker
  const stopped = result(await coord.call("master", "stop", { worker: w })) as { stopped: string[] };
  expect(stopped.stopped.sort()).toEqual([w, sub].sort());
  expect(fleet.lanes.get(w)!.status).toBe("stopped");
  expect(fleet.lanes.get(sub)!.status).toBe("stopped");
});

test("the Settings card hears why coordinator agents are off, and nothing when they may run", () => {
  const ctx: PolicyContext = { managed: null, lockdown: true, enclaveHosts: new Set<string>(), fips: true };
  expect(coordinatorOffReason(ctx)).toBeNull(); // lockdown and FIPS leave coordinator agents on: they reach no new service
  const off = coordinatorOffReason({ ...ctx, managed: { orgName: "Acme", features: { coordinator: false } } });
  expect(off).toContain("Acme");
  expect(coordSettingsView(4, off).off).toBe(off);
});

// ── persistence ────────────────────────────────────────────────────────────────────────────────────────

test("depth records survive a restart, and damaged records refuse every spawn (fail-closed)", async () => {
  const dir = mkdtempSync(join(tmpdir(), "lucid-coord-"));
  dirs.push(dir);
  const path = join(dir, "lucid-coord.json");
  const fleet = new Fleet();
  fleet.coord = new Coordination(fleet.deps({ path }));
  const w1 = await spawnAs(fleet.coord, "master");
  const w2 = await spawnAs(fleet.coord, w1);
  const w3 = await spawnAs(fleet.coord, w2);
  const w4 = await spawnAs(fleet.coord, w3);
  fleet.finish(w4, "deep result");

  fleet.coord = new Coordination(fleet.deps({ path })); // the engine restarted; the lanes were reattached
  expect([w1, w2, w3, w4].map((id) => fleet.coord.depthOf(id))).toEqual([1, 2, 3, 4]);
  const refused = await fleet.coord.call(w4, "spawn", { task: "fifth" });
  expect(refused.ok ? "ok" : refused.error.code).toBe("depth_limit");
  const kept = result(await fleet.coord.wait(w3, { timeout_ms: 0 }));
  expect(kept.workers[0]!.results.map((r) => r.text)).toEqual(["deep result"]);

  writeFileSync(path, "{ not json");
  fleet.coord = new Coordination(fleet.deps({ path }));
  const damaged = await fleet.coord.call("master", "spawn", { task: "x" });
  expect(damaged.ok ? "ok" : damaged.error.code).toBe("unavailable");
});
