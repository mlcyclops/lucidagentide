// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/coord.ts - P-COORD.1 (ADR-0785): coordinator lanes. An agent (the master session or any fleet lane)
// decomposes its work and dispatches it to WORKER lanes, each in its own git worktree, through the coord_* tools
// (harness/omp/coord_extension.ts). Modeled on Orca's orchestration (runs, dispatches to workers in their own
// worktrees, messages, a stable JSON reply envelope, nesting capped at 4, stopping a coordinator stops its workers).
//
// What already existed and is reused, not duplicated: the fleet lane manager runs every worker (same gate,
// approvals, write claims and cards as a lane the user spawned), lane_worktree.ts makes each worker's worktree and
// branch, and the AOS fleet goal (aos.ts / fleet_goal.ts) is the task list: while a goal is open a worker's brief
// becomes a goal task assigned to that worker, so its result lands in the goal's task list and its acceptance
// checks run through the AOS rules. What was missing is this file: who spawned whom, how deep, the engine-side
// caps, messages to a worker, collecting its results, and the cascade when a coordinator stops.
//
// Load-bearing rules:
//   - The DEPTH CAP is the engine's, never the prompt's. A worker's depth is its coordinator's plus one; the master
//     and a lane the user spawned are depth 0. A spawn whose worker would sit deeper than the cap (setting
//     `coordMaxDepth`, default 4) is refused. The records are persisted, and an unreadable record file refuses every
//     spawn (fail-closed): losing them would turn a depth-4 worker into a root that may nest four more.
//   - IDENTITY is proven, not claimed. A caller is its LUCID_INTERJECT_TARGET (the dev.ts convention) plus a per-
//     caller key the engine derives from a per-launch secret and hands only to that child (coordChildEnv). A held
//     lane's request that the LH-03 channel already authenticated as that lane needs no key.
//   - A coordinator acts on its OWN direct workers only. Breadth is capped too (per coordinator and engine-wide).
//   - STOP CASCADES. A coordinator lane that stops, by any path (Stop, Dismiss, stop-for-update, coord_stop from its
//     own coordinator), stops its workers, and theirs. Merging a worker's branch stays the user's action: nothing
//     here merges, rebases or deletes a branch.
//   - An ADMIN may turn coordinator agents off (ADR-0804, managed `features.coordinator`, GPO FeatureCoordinator).
//     Then spawn, send, wait and branches answer the reason as an `unavailable` error and nothing starts; stop stays
//     open, so workers can always be wound down. Each refusal is audited by regulated_policy.featureAllowed.
//   - Every call answers ONE envelope: { ok: true, result } or { ok: false, error: { code, message } }.
//   - HOST GIT stays inside the ADR-0399 boundary. /api/coord/call is an agent route and the agent can write the
//     repository, so spawn and branches reach git only through lane_worktree.ts, whose every call goes through
//     host_git.ts: a repository whose config the agent's git broker would refuse is refused with the key named, and
//     no hook, filter or fsmonitor runs (ADR-0785 amendment).

import { readFileSync, renameSync, writeFileSync } from "node:fs";
import { hmacSha256, randomBytes } from "../harness/crypto/fips_crypto.ts";
import type { LaneEvent } from "./fleet_lanes.ts";
import type { WorktreeDiffstat, WorktreeResult } from "./lane_worktree.ts";
import { tokenValid } from "./origin_guard.ts";
import { featureAllowed, featureVerdict, livePolicyContext, type FeatureVerdict, type PolicyContext, type RegulatedFeature } from "./regulated_policy.ts";
import type { CoordLink } from "./coord_view.ts"; // the pure half (depth cap parsing, the card's link), shared with the renderer

export const COORD_ROUTE = "/api/coord/call";
export const COORD_KEY_ENV = "LUCID_COORD_KEY";
/** Live workers one coordinator may run at once, and live workers engine-wide. The fleet still refuses any lane
 *  under sustained machine pressure; these stop a runaway coordinator before the machine has to. */
export const COORD_WORKERS_MAX = 8;
export const COORD_TOTAL_MAX = 32;
/** Longest one coord_wait holds the request (the checkin long-poll's bound). */
export const COORD_WAIT_MAX_MS = 90_000;
export const COORD_TEXT_MAX = 8000;
/** Results kept per worker, each clamped to COORD_TEXT_MAX (the tail: a result's conclusion is at its end). */
export const COORD_RESULTS_KEPT = 20;
/** Results a view carries (the newest); `resultCount` says how many there were. */
export const COORD_VIEW_RESULTS = 5;
const RECORDS_MAX = 500;
const NAME_MAX = 40;
const CHECKS_MAX = 10;
const CHECK_MAX = 300;
const TITLE_MAX = 200;
const LANE_ID = /^lane-[0-9a-f]{8}$/;
const SHA = /^[0-9a-f]{40,64}$/;

export type CoordErrorCode =
  | "bad_request" | "unauthorized" | "not_found" | "not_owner" | "depth_limit" | "worker_limit" | "busy" | "stopped" | "spawn_failed" | "unavailable";
export type CoordEnvelope<T> = { ok: true; result: T } | { ok: false; error: { code: CoordErrorCode; message: string } };
export const ok = <T>(result: T): CoordEnvelope<T> => ({ ok: true, result });
export const fail = <T = never>(code: CoordErrorCode, message: string): CoordEnvelope<T> => ({ ok: false, error: { code, message } });

// ── identity ────────────────────────────────────────────────────────────────────────────────────────────

/** Per-launch: a child's key is only valid against the engine that spawned it. */
const SECRET = randomBytes(32);

/** The key a caller id proves itself with: HMAC(per-launch secret, id). */
export function coordKey(id: string, secret: Buffer = SECRET): string {
  return hmacSha256(secret, Buffer.from(`lucid-coord/v1\0${id}`, "utf8")).toString("hex");
}

/** The env overlay that lets ONE omp child call the coord route as `target` (merged into interjectChildEnv). */
export function coordChildEnv(target: string, secret: Buffer = SECRET): Record<string, string> {
  return { [COORD_KEY_ENV]: coordKey(target, secret) };
}

export function coordKeyValid(id: string, key: string | null, secret: Buffer = SECRET): boolean {
  return tokenValid(key, coordKey(id, secret));
}

// ── records ─────────────────────────────────────────────────────────────────────────────────────────────

export interface CoordResult { seq: number; at: number; ok: boolean; text: string }
export interface CoordWorktree { root: string; path: string; branch: string }
interface CoordWorker {
  id: string;
  name: string;
  /** Who spawned it: "master" or a lane id. */
  parent: string;
  depth: number;
  /** The brief it was given, clamped for display. */
  task: string;
  worktree: CoordWorktree;
  /** The commit its worktree started at. */
  base: string;
  /** The goal task it runs under, when a fleet goal was open at spawn. */
  goal: { goalId: string; taskId: string } | null;
  createdAt: number;
  results: CoordResult[];
  seq: number;
  /** In memory only: a turn has started that has not produced a result yet. */
  turnOpen: boolean;
  /** In memory only: a brief or message was sent and its turn has not ended yet. */
  awaiting: boolean;
}

export type CoordWorkerState = "starting" | "working" | "needs-approval" | "idle" | "stopped" | "error" | "gone";

export interface CoordGoalTaskView { goalId: string; taskId: string; status: string; result: string | null; checks: { text: string; kind: string; passed: boolean | null }[] }

export interface CoordWorkerView {
  id: string;
  name: string;
  parent: string;
  depth: number;
  task: string;
  state: CoordWorkerState;
  branch: string;
  worktree: string;
  goalTask: CoordGoalTaskView | null;
  resultCount: number;
  results: CoordResult[];
}

export interface CoordBranchView {
  worker: string;
  name: string;
  branch: string;
  worktree: string;
  base: string;
  diffstat: WorktreeDiffstat | null;
  /** Why there is no diffstat (git refused). */
  note: string | null;
}

// ── what the engine gives this module ───────────────────────────────────────────────────────────────────

/** `status` is the fleet's LaneStatus (closed set), carried as the string the goal's lane view gives. */
export interface CoordLane { status: string; busy: boolean; cwd: string; name: string }

/** The AOS goal as the coordinator sees it: is one open, add a task, read one task back. */
export interface CoordGoal {
  openGoalId(): string | null;
  addTask(raw: Record<string, unknown>): { ok: true; goalId: string; taskId: string } | { ok: false; error: string };
  task(goalId: string, taskId: string): CoordGoalTaskView | null;
}

export interface CoordDeps {
  lane(id: string): CoordLane | null;
  masterCwd(): string;
  spawnLane(opts: { cwd: string; name: string; model?: string }): Promise<{ ok: boolean; lane?: { id: string; name: string }; reason?: string }>;
  /** Start a turn on the lane. Its end is seen through onLaneEvent; `onRefused` hears a prompt refused before
   *  any turn started (busy, stopped, unknown). */
  prompt(laneId: string, text: string, onRefused: (message: string) => void): void;
  stopLane(laneId: string): void;
  /** The text of the lane's last assistant turn, or null. */
  lastReply(laneId: string): string | null;
  worktree: {
    create(cwd: string, name: string): Promise<WorktreeResult>;
    remove(wt: CoordWorktree): Promise<void>;
    head(path: string): Promise<string | null>;
    diffstat(wt: CoordWorktree, base: string): Promise<{ ok: true; stat: WorktreeDiffstat } | { ok: false; reason: string }>;
  };
  goal?: CoordGoal;
  maxDepth(): number;
  /** May the coordinator feature run (ADR-0804). Defaults to the live, audited verdict (featureAllowed). */
  policy?: (feature: RegulatedFeature, tool: string) => FeatureVerdict;
  /** Where the records live; null keeps them in memory (tests). */
  path: string | null;
  now?: () => number;
}

const str = (v: unknown): string => (typeof v === "string" ? v : "");
const oneLine = (s: string): string => s.replace(/\s+/g, " ").trim();
function prop(v: unknown, key: string): unknown {
  if (!v || typeof v !== "object" || !(key in v)) return undefined;
  return Reflect.get(v, key);
}

/** Parse the persisted records; null when the file is not ours or is damaged (the caller fails closed). */
export function parseRecords(text: string): CoordWorker[] | null {
  let raw: unknown;
  try { raw = JSON.parse(text); } catch { return null; }
  if (prop(raw, "version") !== 1) return null;
  const list = prop(raw, "workers");
  if (!Array.isArray(list)) return null;
  const out: CoordWorker[] = [];
  for (const w of list) {
    const id = str(prop(w, "id"));
    const parent = str(prop(w, "parent"));
    const depth = prop(w, "depth");
    const wt = prop(w, "worktree");
    const base = str(prop(w, "base"));
    const createdAt = prop(w, "createdAt");
    if (!LANE_ID.test(id) || !(parent === "master" || LANE_ID.test(parent))) return null;
    if (typeof depth !== "number" || !Number.isInteger(depth) || depth < 1) return null;
    if (!SHA.test(base) || typeof createdAt !== "number") return null;
    const worktree = { root: str(prop(wt, "root")), path: str(prop(wt, "path")), branch: str(prop(wt, "branch")) };
    if (!worktree.root || !worktree.path || !worktree.branch) return null;
    const g = prop(w, "goal");
    const goal = g === null || g === undefined ? null : { goalId: str(prop(g, "goalId")), taskId: str(prop(g, "taskId")) };
    if (goal && (!goal.goalId || !goal.taskId)) return null;
    const resultsRaw = prop(w, "results");
    const results: CoordResult[] = [];
    if (Array.isArray(resultsRaw)) {
      for (const r of resultsRaw) {
        const seq = prop(r, "seq"), at = prop(r, "at"), okv = prop(r, "ok"), text = prop(r, "text");
        if (typeof seq === "number" && typeof at === "number" && typeof okv === "boolean" && typeof text === "string") results.push({ seq, at, ok: okv, text });
      }
    }
    out.push({
      id, parent, depth, worktree, base, goal, createdAt, results,
      name: str(prop(w, "name")).slice(0, NAME_MAX) || id,
      task: str(prop(w, "task")).slice(0, TITLE_MAX),
      seq: results.reduce((m, r) => Math.max(m, r.seq), 0),
      turnOpen: false,
      awaiting: false,
    });
  }
  return out;
}

export class Coordination {
  readonly #deps: CoordDeps;
  readonly #now: () => number;
  readonly #workers = new Map<string, CoordWorker>();
  /** Spawns in flight per coordinator (counted against the breadth caps before their awaits). */
  readonly #reserved = new Map<string, number>();
  readonly #waiters = new Set<() => void>();
  /** Why the records could not be read; every spawn is refused while it is set. */
  #loadError: string | null = null;

  constructor(deps: CoordDeps) {
    this.#deps = deps;
    this.#now = deps.now ?? Date.now;
    if (!deps.path) return;
    let text: string | null = null;
    try { text = readFileSync(deps.path, "utf8"); } catch (e) {
      if (!(e && typeof e === "object" && "code" in e && e.code === "ENOENT")) this.#loadError = `the coordination records at ${deps.path} cannot be read`;
    }
    if (text === null) return;
    const parsed = parseRecords(text);
    if (!parsed) { this.#loadError = `the coordination records at ${deps.path} are damaged; move the file aside to start over`; return; }
    for (const w of parsed) this.#workers.set(w.id, w);
  }

  /** How deep `id` sits: a worker's recorded depth, else 0 (the master, or a lane the user spawned). */
  depthOf(id: string): number {
    return this.#workers.get(id)?.depth ?? 0;
  }

  // ── the one entry point the route calls ─────────────────────────────────────────────────────────────

  async call(caller: string, op: unknown, args: unknown): Promise<CoordEnvelope<unknown>> {
    if (caller !== "master") {
      const lane = this.#deps.lane(caller);
      if (!lane || lane.status === "stopped") return fail("unauthorized", `the caller "${caller}" is not a running agent`);
    }
    // ADR-0804: an admin may turn coordinator agents off. Starting, messaging, waiting on and listing the branches of
    // workers is refused; stop stays open so a coordinator can always wind its workers down.
    if (op === "spawn" || op === "send" || op === "wait" || op === "branches") {
      const policy = this.#deps.policy ?? ((f: RegulatedFeature, tool: string): FeatureVerdict => featureAllowed(f, tool));
      const v = policy("coordinator", `coord_${op}`);
      if (!v.allowed) return fail("unavailable", `${v.reason} No worker is started or messaged; coord_stop still stops your running workers.`);
    }
    const a = args && typeof args === "object" ? args : {};
    switch (op) {
      case "spawn": return this.spawn(caller, a);
      case "send": return this.send(caller, a);
      case "wait": return this.wait(caller, a);
      case "stop": return this.stop(caller, a);
      case "branches": return this.branches(caller);
      default: return fail("bad_request", "op must be spawn, send, wait, stop or branches");
    }
  }

  async spawn(caller: string, args: object): Promise<CoordEnvelope<{ worker: CoordWorkerView; note: string | null }>> {
    if (this.#loadError) return fail("unavailable", `${this.#loadError}. No worker is started until the records can be read.`);
    const brief = str(prop(args, "task")).trim();
    if (!brief) return fail("bad_request", "task is required: tell the worker what to do");
    if (brief.length > COORD_TEXT_MAX) return fail("bad_request", `task is longer than ${COORD_TEXT_MAX} characters`);
    const checksRaw = prop(args, "checks");
    const checks = Array.isArray(checksRaw) ? checksRaw.filter((c): c is string => typeof c === "string").map((c) => c.trim()).filter(Boolean) : [];
    if (checks.length > CHECKS_MAX || checks.some((c) => c.length > CHECK_MAX)) return fail("bad_request", `at most ${CHECKS_MAX} checks, each under ${CHECK_MAX} characters`);
    const modelRaw = prop(args, "model");
    const model = typeof modelRaw === "string" && modelRaw.trim() ? modelRaw.trim().slice(0, 200) : undefined;
    const depth = this.depthOf(caller) + 1;
    const max = this.#deps.maxDepth();
    if (depth > max) return fail("depth_limit", `a worker here would sit at nesting level ${depth}; the engine caps worker nesting at ${max} levels (setting coordMaxDepth). Do this part yourself or report back to your coordinator.`);
    const cwd = caller === "master" ? this.#deps.masterCwd() : this.#deps.lane(caller)?.cwd ?? "";
    if (!cwd) return fail("not_found", "the caller has no folder to start a worker from");
    const mine = this.#live().filter((w) => w.parent === caller).length + (this.#reserved.get(caller) ?? 0);
    if (mine >= COORD_WORKERS_MAX) return fail("worker_limit", `this coordinator already runs ${COORD_WORKERS_MAX} workers; wait for one and stop it before starting another`);
    const total = this.#live().length + [...this.#reserved.values()].reduce((s, n) => s + n, 0);
    if (total >= COORD_TOTAL_MAX) return fail("worker_limit", `${COORD_TOTAL_MAX} coordinator workers already run on this machine`);
    const name = oneLine(str(prop(args, "name"))).slice(0, NAME_MAX) || `worker-${mine + 1}`;
    this.#reserved.set(caller, (this.#reserved.get(caller) ?? 0) + 1);
    try {
      const wt = await this.#deps.worktree.create(cwd, name);
      if (!wt.ok) return fail("spawn_failed", `no worktree for the worker: ${wt.reason}`);
      const worktree = { root: wt.root, path: wt.path, branch: wt.branch };
      const base = await this.#deps.worktree.head(wt.path);
      if (!base) { await this.#deps.worktree.remove(worktree); return fail("spawn_failed", "git could not read the new worktree's starting commit"); }
      const r = await this.#deps.spawnLane({ cwd: wt.laneCwd, name, ...(model ? { model } : {}) });
      if (!r.ok || !r.lane) { await this.#deps.worktree.remove(worktree); return fail("spawn_failed", r.reason ?? "the worker lane did not start"); }
      const w: CoordWorker = { id: r.lane.id, name: r.lane.name, parent: caller, depth, task: oneLine(brief).slice(0, TITLE_MAX), worktree, base, goal: null, createdAt: this.#now(), results: [], seq: 0, turnOpen: false, awaiting: false };
      this.#workers.set(w.id, w);
      this.#prune();
      // The depth record must be durable before the worker can act: an unrecorded worker would be a root after a restart.
      const saved = this.#save();
      if (!saved.ok) {
        this.#workers.delete(w.id);
        this.#deps.stopLane(w.id);
        return fail("unavailable", `the worker was stopped because its record could not be saved: ${saved.error}`);
      }
      const framed = this.#brief(caller, w, max, brief);
      let note: string | null = null;
      const goalId = this.#deps.goal?.openGoalId() ?? null;
      if (goalId && this.#deps.goal) {
        const t = this.#deps.goal.addTask({
          title: `${name}: ${oneLine(brief)}`.slice(0, TITLE_MAX),
          prompt: framed,
          outputContract: `A one-paragraph result for the coordinator, with the work committed on branch ${worktree.branch}.`,
          checks: checks.length ? checks : [`A person reviews branch ${worktree.branch} before it is merged`],
          assignee: w.id,
          dependsOn: [],
        });
        if (t.ok) { w.goal = { goalId: t.goalId, taskId: t.taskId }; this.#save(); }
        else note = `not added to the fleet goal (${t.error}); the brief was sent directly`;
      }
      if (!w.goal) this.#dispatch(w, framed);
      return ok({ worker: this.#view(w), note });
    } finally {
      const n = (this.#reserved.get(caller) ?? 1) - 1;
      if (n > 0) this.#reserved.set(caller, n); else this.#reserved.delete(caller);
    }
  }

  send(caller: string, args: object): CoordEnvelope<{ worker: CoordWorkerView }> {
    const found = this.#owned(caller, prop(args, "worker"));
    if (!found.ok) return found;
    const w = found.result;
    const text = str(prop(args, "text")).trim();
    if (!text) return fail("bad_request", "text is required");
    if (text.length > COORD_TEXT_MAX) return fail("bad_request", `text is longer than ${COORD_TEXT_MAX} characters`);
    const state = this.#state(w);
    if (state === "stopped" || state === "gone" || state === "error") return fail("stopped", `worker ${w.id} is ${state}; start a new worker instead`);
    if (!this.#settled(w)) return fail("busy", `worker ${w.id} is still on its last turn; coord_wait for it first`);
    this.#dispatch(w, `[Message from your coordinator ${caller}]\n\n${text}`);
    return ok({ worker: this.#view(w) });
  }

  /** Wait until every named worker (default: all of the caller's) has settled, or the timeout; then report them. */
  async wait(caller: string, args: object): Promise<CoordEnvelope<{ settled: string[]; pending: string[]; workers: CoordWorkerView[] }>> {
    const idsRaw = prop(args, "workers");
    let list: CoordWorker[];
    if (Array.isArray(idsRaw) && idsRaw.length) {
      list = [];
      for (const id of idsRaw) {
        const found = this.#owned(caller, id);
        if (!found.ok) return found;
        list.push(found.result);
      }
    } else {
      list = [...this.#workers.values()].filter((w) => w.parent === caller && this.#state(w) !== "gone");
    }
    const t = prop(args, "timeout_ms");
    const timeout = typeof t === "number" && Number.isFinite(t) ? Math.max(0, Math.min(COORD_WAIT_MAX_MS, t)) : 30_000;
    const deadline = Date.now() + timeout; // the wall clock: `now` only stamps records
    while (!list.every((w) => this.#settled(w)) && Date.now() < deadline) {
      const { promise, resolve } = Promise.withResolvers<void>();
      this.#waiters.add(resolve);
      // A wake on any worker event, and a slow poll for what no event announces (a goal task's status).
      await Promise.race([promise, Bun.sleep(Math.min(1000, Math.max(1, deadline - Date.now())))]);
      this.#waiters.delete(resolve);
    }
    const settled = list.filter((w) => this.#settled(w)).map((w) => w.id);
    return ok({ settled, pending: list.map((w) => w.id).filter((id) => !settled.includes(id)), workers: list.map((w) => this.#view(w)) });
  }

  /** Stop one of the caller's workers and, through the cascade, every worker under it. */
  stop(caller: string, args: object): CoordEnvelope<{ stopped: string[] }> {
    const found = this.#owned(caller, prop(args, "worker"));
    if (!found.ok) return found;
    // The subtree first, so the worker's own stop (whose lane event cascades too) finds it already stopped.
    const stopped = this.cascade(found.result.id);
    const lane = this.#deps.lane(found.result.id);
    if (lane && lane.status !== "stopped") { this.#deps.stopLane(found.result.id); stopped.push(found.result.id); }
    return ok({ stopped });
  }

  /** Each of the caller's workers' branch with its diffstat against the commit it started from. Read-only. */
  async branches(caller: string): Promise<CoordEnvelope<{ branches: CoordBranchView[] }>> {
    const mine = [...this.#workers.values()].filter((w) => w.parent === caller);
    const out = await Promise.all(mine.map(async (w): Promise<CoordBranchView> => {
      const d = await this.#deps.worktree.diffstat(w.worktree, w.base);
      return { worker: w.id, name: w.name, branch: w.worktree.branch, worktree: w.worktree.path, base: w.base, diffstat: d.ok ? d.stat : null, note: d.ok ? null : d.reason };
    }));
    return ok({ branches: out });
  }

  /** Stop every live worker under `id`, deepest first (so each stop's own lane event finds its subtree already
   *  stopped and the returned list is complete). Returns the ids it stopped. Idempotent. */
  cascade(id: string): string[] {
    const stopped: string[] = [];
    const seen = new Set<string>([id]);
    const walk = (parent: string): void => {
      for (const w of [...this.#workers.values()]) {
        if (w.parent !== parent || seen.has(w.id)) continue;
        seen.add(w.id);
        walk(w.id);
        const lane = this.#deps.lane(w.id);
        if (lane && lane.status !== "stopped") { this.#deps.stopLane(w.id); stopped.push(w.id); }
      }
    };
    walk(id);
    return stopped;
  }

  /** Every lane event (fleet.observe). A worker's turn end becomes a result; any lane that stops takes its workers with it. */
  onLaneEvent(laneId: string, e: LaneEvent): void {
    const w = this.#workers.get(laneId);
    if (e.type === "status" && e.status === "stopped") {
      if (w && (w.turnOpen || w.awaiting)) this.#record(w, false, "the worker was stopped before it finished");
      this.cascade(laneId);
    }
    if (!w) return;
    if (e.type === "status" && e.status === "working") w.turnOpen = true;
    else if (e.type === "done" && w.turnOpen) this.#record(w, true, this.#deps.lastReply(laneId) ?? "");
    else if (e.type === "error" && (w.turnOpen || w.awaiting)) this.#record(w, false, e.message);
    this.#wake();
  }

  /** Who coordinates `laneId` and how deep it sits (the fleet card's badge), or null when it is not a worker. */
  link(laneId: string): CoordLink | null {
    const w = this.#workers.get(laneId);
    if (!w) return null;
    const parentName = w.parent === "master" ? "main session" : this.#deps.lane(w.parent)?.name || w.parent;
    return { parent: w.parent, parentName, depth: w.depth };
  }

  /** The fleet status with each worker lane's link added (`coord`), for the renderer's lane cards. */
  withLinks<S extends { lanes: { id: string }[] }>(status: S): S {
    return { ...status, lanes: status.lanes.map((l) => { const c = this.link(l.id); return c ? { ...l, coord: c } : l; }) };
  }

  /** The worker views a coordinator would see (for a status surface or a test). */
  workersOf(caller: string): CoordWorkerView[] {
    return [...this.#workers.values()].filter((w) => w.parent === caller).map((w) => this.#view(w));
  }

  // ── internals ───────────────────────────────────────────────────────────────────────────────────────

  #brief(caller: string, w: CoordWorker, max: number, brief: string): string {
    const who = caller === "master" ? "the main session" : `${this.#deps.lane(caller)?.name ?? caller} (${caller})`;
    return `[You are worker "${w.name}" of coordinator ${who}, nesting level ${w.depth} of at most ${max}. You work in your own git worktree on branch ${w.worktree.branch}: commit your work there and do not merge it, merging is the user's decision. When you are done, reply with a one-paragraph result.]\n\n${brief}`;
  }

  #dispatch(w: CoordWorker, text: string): void {
    w.awaiting = true;
    this.#deps.prompt(w.id, text, (message) => {
      if (w.awaiting && !w.turnOpen) { this.#record(w, false, message); this.#wake(); }
    });
  }

  #record(w: CoordWorker, okv: boolean, text: string): void {
    w.turnOpen = false;
    w.awaiting = false;
    w.seq += 1;
    w.results.push({ seq: w.seq, at: this.#now(), ok: okv, text: text.slice(-COORD_TEXT_MAX) });
    if (w.results.length > COORD_RESULTS_KEPT) w.results.splice(0, w.results.length - COORD_RESULTS_KEPT);
    this.#save();
  }

  #wake(): void {
    for (const resolve of this.#waiters) resolve();
    this.#waiters.clear();
  }

  #owned(caller: string, idRaw: unknown): CoordEnvelope<CoordWorker> {
    const id = str(idRaw);
    const w = this.#workers.get(id);
    if (!w) return fail("not_found", `no worker "${id}"`);
    if (w.parent !== caller) return fail("not_owner", `worker "${id}" belongs to another coordinator`);
    return ok(w);
  }

  #state(w: CoordWorker): CoordWorkerState {
    const lane = this.#deps.lane(w.id);
    if (!lane) return "gone";
    if (lane.status === "stopped" || lane.status === "error" || lane.status === "starting" || lane.status === "needs-approval") return lane.status;
    return lane.busy ? "working" : "idle";
  }

  #goalTask(w: CoordWorker): CoordGoalTaskView | null {
    return w.goal && this.#deps.goal ? this.#deps.goal.task(w.goal.goalId, w.goal.taskId) : null;
  }

  /** Nothing more will come from this worker until someone acts: it is idle with no open turn, brief or goal turn. */
  #settled(w: CoordWorker): boolean {
    const state = this.#state(w);
    if (state === "stopped" || state === "gone" || state === "error") return true;
    if (state !== "idle" || w.turnOpen || w.awaiting) return false;
    const t = this.#goalTask(w);
    return !t || !(t.status === "pending" || t.status === "ready" || t.status === "running");
  }

  #live(): CoordWorker[] {
    return [...this.#workers.values()].filter((w) => { const s = this.#state(w); return s !== "stopped" && s !== "gone"; });
  }

  #view(w: CoordWorker): CoordWorkerView {
    return {
      id: w.id, name: w.name, parent: w.parent, depth: w.depth, task: w.task, state: this.#state(w),
      branch: w.worktree.branch, worktree: w.worktree.path, goalTask: this.#goalTask(w),
      resultCount: w.seq, results: w.results.slice(-COORD_VIEW_RESULTS).map((r) => ({ ...r })),
    };
  }

  /** Past RECORDS_MAX, forget the oldest workers whose lanes are gone (a live worker is never forgotten). */
  #prune(): void {
    if (this.#workers.size <= RECORDS_MAX) return;
    const gone = [...this.#workers.values()].filter((w) => this.#state(w) === "gone").sort((a, b) => a.createdAt - b.createdAt);
    for (const w of gone.slice(0, this.#workers.size - RECORDS_MAX)) this.#workers.delete(w.id);
  }

  /** Temp file then rename, so a crash mid-write leaves the previous records, never a torn file. */
  #save(): { ok: true } | { ok: false; error: string } {
    const path = this.#deps.path;
    if (!path) return { ok: true };
    const workers = [...this.#workers.values()].map(({ turnOpen: _t, awaiting: _a, seq: _s, ...rest }) => rest);
    const tmp = `${path}.${process.pid}.tmp`;
    try {
      writeFileSync(tmp, JSON.stringify({ version: 1, workers }), { mode: 0o600 });
      renameSync(tmp, path);
      return { ok: true };
    } catch (e) {
      return { ok: false, error: e instanceof Error ? e.message : String(e) };
    }
  }
}

// ── the route ───────────────────────────────────────────────────────────────────────────────────────────

/** POST /api/coord/call { from, key, op, args } -> one envelope. `channelLane` is the lane a held lane's LH-03
 *  channel authenticated (channelAdmits already checked the body's `from` is that lane), else null. */
export async function handleCoordCall(coord: Coordination, body: unknown, channelLane: string | null): Promise<{ status: number; envelope: CoordEnvelope<unknown> }> {
  const from = str(prop(body, "from"));
  if (!(from === "master" || LANE_ID.test(from))) return { status: 400, envelope: fail("bad_request", "from must be the caller's id") };
  const keyRaw = prop(body, "key");
  const proven = channelLane !== null ? channelLane === from : coordKeyValid(from, typeof keyRaw === "string" ? keyRaw : null);
  if (!proven) return { status: 403, envelope: fail("unauthorized", "the caller could not prove its identity") };
  const envelope = await coord.call(from, prop(body, "op"), prop(body, "args"));
  return { status: 200, envelope };
}

/** Why coordinator agents are off (the Settings card's note, coordSettingsView `off`), or null when they may run.
 *  The pure verdict: loading the card is not a refusal, so it is not audited. */
export function coordinatorOffReason(ctx: PolicyContext = livePolicyContext()): string | null {
  const v = featureVerdict("coordinator", ctx);
  return v.allowed ? null : v.reason;
}

// ── adapters over the real fleet and goal (dev.ts and the demo wire these) ──────────────────────────────

/** The fleet lane manager's surface this module uses (structural, so a test can stand one in). */
export interface CoordFleet {
  goalLanes(): { id: string; name: string; status: string; busy: boolean }[];
  sessionsView(): { id: string; cwd: string }[];
  spawn(opts: { cwd: string; name?: string; model?: string }): Promise<{ ok: boolean; lane?: { id: string; name: string }; reason?: string }>;
  prompt(laneId: string, text: string, sink: (e: LaneEvent) => void): Promise<void>;
  stop(laneId: string): { ok: boolean };
  laneTranscript(laneId: string): { role: string; text: string }[];
  observe(fn: (laneId: string, e: LaneEvent) => void): () => void;
}

/** CoordDeps lane edges over a FleetLaneManager. `cwd` comes from sessionsView (live lanes only). */
export function fleetLaneEdges(fleet: CoordFleet): Pick<CoordDeps, "lane" | "spawnLane" | "prompt" | "stopLane" | "lastReply"> {
  return {
    lane: (id) => {
      const l = fleet.goalLanes().find((x) => x.id === id);
      if (!l) return null;
      return { status: l.status, busy: l.busy, name: l.name, cwd: fleet.sessionsView().find((s) => s.id === id)?.cwd ?? "" };
    },
    spawnLane: (opts) => fleet.spawn(opts),
    prompt: (laneId, text, onRefused) => {
      void fleet.prompt(laneId, text, (e) => { if (e.type === "error") onRefused(e.message); });
    },
    stopLane: (laneId) => { fleet.stop(laneId); },
    lastReply: (laneId) => {
      const t = fleet.laneTranscript(laneId);
      const last = t[t.length - 1];
      return last && last.role === "assistant" ? last.text : null;
    },
  };
}

/** The fleet goal's surface this module uses. */
export interface CoordFleetGoal {
  snapshot(): { goal: { id: string; status: string; tasks: { id: string; status: string; result: string | null; acceptance: { text: string; kind: string; passed: boolean | null }[] }[] } | null };
  addTask(raw: unknown): { ok: true; data: { goal: { id: string; tasks: { id: string }[] } | null } } | { ok: false; error: string };
}

/** CoordGoal over the AOS fleet goal: an open goal is active or blocked; a task is read back only under its own goal. */
export function fleetGoalEdge(fleetGoal: CoordFleetGoal): CoordGoal {
  return {
    openGoalId: () => {
      const g = fleetGoal.snapshot().goal;
      return g && (g.status === "active" || g.status === "blocked") ? g.id : null;
    },
    addTask: (raw) => {
      const r = fleetGoal.addTask(raw);
      if (!r.ok) return r;
      const g = r.data.goal;
      const last = g?.tasks[g.tasks.length - 1];
      return g && last ? { ok: true, goalId: g.id, taskId: last.id } : { ok: false, error: "the goal did not keep the task" };
    },
    task: (goalId, taskId) => {
      const g = fleetGoal.snapshot().goal;
      if (!g || g.id !== goalId) return null;
      const t = g.tasks.find((x) => x.id === taskId);
      return t ? { goalId, taskId, status: t.status, result: t.result, checks: t.acceptance.map((c) => ({ text: c.text, kind: c.kind, passed: c.passed })) } : null;
    },
  };
}
