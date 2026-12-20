// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/controller/changes.ts - P-REMOTECHG.1 (ADR-0799): Review changes, commit help and worktree setup for a
// REMOTE controller lane, computed on the engine the lane runs on (the spoke) by that engine's own code.
//
// The hub's user presses Changes on a remote agent's card; the request crosses the add-on's end-to-end sealed
// channel to the spoke agent, which calls these controller routes with its controller token. Nothing here trusts
// the controller to decide anything a human must: every route is lane-scoped exactly like `status` (another
// pairing's lane is the same 404), and every action the tier policy would park is parked here too.
//
//   GET  review          ?laneId&snapshot&part   the same LaneReviewResult /api/fleet/review answers locally
//                        (lane_review.readLaneReview on the lane's folder), serialized once per snapshot and
//                        answered in parts of at most REVIEW_PART_BYTES (base64), each with the whole sha256, so
//                        the add-on's sealed envelope (192 KiB) carries it and the hub can verify the joined bytes.
//   GET  commit-status   ?laneId                 branch, the files the commit would take, a hook failure not
//                        sent yet, the hooks a commit would run, and the state of a commit waiting on approval.
//   POST commit-draft    {laneId}                Draft with AI on this engine's model (git_ai.GitAi.draft).
//   POST commit          {laneId, message}       the user's commit on the lane's review branch. With no commit hook
//                        it runs at once. When the repository has hooks a commit would run (programs the agent
//                        may have written and the tier policy cannot see), the commit is a T3 action: it parks as
//                        a RemoteAsk on the lane (fleet.parkEngineAsk) and runs, hooks on, only after a decision
//                        the engine verified (`decide`). A deny or the approval window ending commits nothing.
//   POST commit-fix      {laneId}                Fix with AI: ONE constrained repair prompt (git_ai.hookRepairPrompt,
//                        scanned fail-closed) started as a controller turn on the lane.
//
// The commit actions serve only a lane with its own review worktree (ADR-0502): a local pairing's lane works in
// the user's own checkout, which a controller must never stage or commit. Nobody can stage on a headless spoke, so
// every commit action first stages the whole worktree (`git add -A`, what close's snapshot commit takes). Every git
// call here except an approved commit runs with hooks switched off (`core.hooksPath` at a folder that does not
// exist): staging writes the index, which can fire `post-index-change`. An approved commit runs only the hooks in
// `<common git dir>/hooks` (host_git `repoHooks`), the folder the approval named. All of it goes through host_git.ts,
// so a repository whose config could make git run a program (git_broker.refusedConfigKey) is refused, with the key
// named, before any git touches the worktree.
//
// Worktree setup (ADR-0787) for a remote lane runs here, on the spoke, when its review worktree is made. The
// spoke's own Settings commands need no approval (saving them there was it). A repository list this machine has
// not approved parks ONE RemoteAsk listing every command; a verified allow runs them for this lane only (no
// standing approval is stored), a deny runs none. The lane's first prompt waits for the setup (it is deferred,
// never staged: nothing drains a staged prompt on a headless spoke) and starts with one LUCID line when the setup
// did not finish. `status` and `result` report such a lane as running, so the spoke agent keeps polling it and
// surfaces the parked ask like any other.
//
// Untrusted content (invariant 5): the diff, file names and hook output are agent-written. They leave this engine
// only as data for the hub, which scans them again before showing them; the only text this module sends to a
// model is git_ai's draft and repair prompts, scanned fail-closed and fenced there.

import { createHash, randomBytes } from "node:crypto";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { FILES_MAX, GitAi, MESSAGE_MAX, plainText, type CommitFailureKind, type FailureView, type Run, type ScanVerdict } from "../git_ai.ts";
import { readLaneReview } from "../lane_review.ts";
import type { LaneReviewResult } from "../lane_review_model.ts";
import { readRepoSetup, REPO_SETUP_FILE, setupPlan, WorktreeSetupRuns, type LaneWorktreeRef, type RepoSetupFile, type SetupRun, type WorktreeSetupDeps } from "../worktree_setup.ts";
import { canonical, MAX_REMOTE_INPUT, type RemoteAsk } from "./remote_policy.ts";

/** Routes this module answers (the controller token opens them; routes.ts dispatches after the ownership check). */
export const CHANGES_ROUTES: readonly string[] = ["review", "commit-status", "commit-draft", "commit", "commit-fix"].map((r) => `/api/controller/${r}`);
const GET_ROUTES = new Set(["/api/controller/review", "/api/controller/commit-status"]);

/** One part of a review, in raw bytes (base64 makes it 128 KiB, well inside the add-on's 192 KiB envelope). */
export const REVIEW_PART_BYTES = 96 * 1024;
/** A review longer than this many parts is cut, file by file from the end, and says it was. */
export const REVIEW_MAX_PARTS = 40;
/** How long a snapshot's parts stay readable. A reader past it starts again from part 0. */
const SNAPSHOT_TTL_MS = 5 * 60_000;
/** Hooks a commit (and the staging before it) can run. Any of them present makes a commit a T3 action. */
export const COMMIT_HOOKS = ["pre-commit", "prepare-commit-msg", "commit-msg", "post-commit", "post-index-change", "reference-transaction", "pre-auto-gc"] as const;
export type CommitHook = (typeof COMMIT_HOOKS)[number];
/** Files named in a commit ask (the rest are counted), so the ask stays inside MAX_REMOTE_INPUT. */
const ASK_FILES_MAX = 60;
const GIT_MS = 20_000;
/** A folder that never exists: `core.hooksPath` pointed here runs no hook at all. */
const NO_HOOKS = join(tmpdir(), `lucid-no-hooks-${randomBytes(8).toString("hex")}`);

export const NOT_A_REVIEW_WORKTREE = "Only a remote agent's own review worktree can be committed from another machine; this agent works in a shared folder.";

/** What a commit that waited on approval ended as, or a commit made at once. */
export type RemoteCommitOutcome = { head: string } | { refused: CommitFailureKind | "not-approved"; text: string; failure: FailureView | null };

export interface ChangesReply { status: number; body: Record<string, unknown> }

/** What routes.ts hands over for one request on one of the pairing's own lanes. */
export interface ChangesCall {
  laneId: string;
  /** The lane's folder from the fleet's own record, never from the request. */
  cwd: string;
  /** The lane has its own review worktree (ADR-0502). */
  worktree: boolean;
  /** A turn is running on the lane now. */
  running: boolean;
  /** Start one controller turn with this LUCID-composed text (already scanned here). */
  beginTurn(text: string): { ok: boolean; reason?: string };
  /** One metadata-only `controller_ruling` line; throws when it cannot be written (then nothing happens). */
  audit(ruling: string, fields?: Record<string, unknown>): void;
}

export interface ControllerChangesDeps {
  /** First-party control-plane git (git_ai.realGitAiIo.git). */
  git: Run;
  hookExists(path: string): boolean;
  /** This engine's one-shot model call (dev.ts: the same one /api/git-ai uses). */
  complete(system: string, user: string): Promise<string>;
  /** The fail-closed scanner for git_ai's prompts; a throw is a block. */
  scan(text: string): Promise<ScanVerdict>;
  /** The lane's folder from the fleet's own record. */
  laneCwd(laneId: string): Promise<string | null>;
  /** fleet.parkEngineAsk: park a RemoteAsk the engine raised; null when the lane cannot take one now. */
  parkAsk(laneId: string, a: { kind: string; title: string; input: string; reason: string }): { ask: RemoteAsk; decided: Promise<boolean> } | null;
  /** Worktree setup on this engine (dev.ts: the worktree setup store, the lane env overlay, the agent scanner and
   *  the lane activity). Absent: remote lanes get no setup. */
  setup?: Pick<WorktreeSetupDeps, "store" | "env" | "scan" | "note"> & { readRepo?: (root: string) => RepoSetupFile };
  /** Tests: the review reader and the part size. */
  review?: (cwd: string) => Promise<LaneReviewResult>;
  partBytes?: number;
  now?: () => number;
}

interface Snapshot { id: string; bytes: Buffer; sha256: string; at: number }
interface CommitJob { askId: string; done: Promise<void> }

const json = (status: number, body: Record<string, unknown>): ChangesReply => ({ status, body });
const ok = (data: Record<string, unknown>, status = 200): ChangesReply => json(status, { ok: true, data });
const refuse = (error: string, status = 409): ChangesReply => json(status, { ok: false, error });
const malformed = (): ChangesReply => refuse("malformed request", 400);
const plural = (n: number, one: string): string => `${n} ${one}${n === 1 ? "" : "s"}`;

/** PURE: the review as bytes, at most `max` of them: whole files dropped from the end (and `truncated` set) until
 *  it fits. A refusal is tiny and always fits. */
export function serializeReview(r: LaneReviewResult, max: number): Buffer {
  let bytes = Buffer.from(JSON.stringify(r), "utf8");
  if (!r.ok || bytes.length <= max) return bytes;
  const files = r.review.files.slice();
  while (files.length && bytes.length > max) {
    files.pop();
    bytes = Buffer.from(JSON.stringify({ ok: true, review: { ...r.review, files, truncated: true } }), "utf8");
  }
  return bytes;
}

export class ControllerChanges {
  readonly #d: ControllerChangesDeps;
  readonly #ai: GitAi;
  readonly #snaps = new Map<string, Snapshot>();
  readonly #jobs = new Map<string, CommitJob>();
  readonly #last = new Map<string, RemoteCommitOutcome>();
  /** The call a Fix with AI starts its turn through (GitAi stages synchronously, inside fix()). */
  readonly #calls = new Map<string, ChangesCall>();
  /** A lane whose setup is not over: resolves to a LUCID line for the first prompt, or null. */
  readonly #setup = new Map<string, Promise<string | null>>();
  /** A prompt waiting for its lane's setup, by an identity only that wait holds (a cancel then a new prompt never
   *  lets the old one start). */
  readonly #deferred = new Map<string, object>();
  readonly #runs: WorktreeSetupRuns | null;
  /** The repository list hash a verified decision allowed, for the one start() that reads it. */
  #allowHash: string | null = null;
  /** Folders whose commit a verified decision allowed to run hooks, while that commit runs. */
  readonly #hooksOn = new Set<string>();

  constructor(deps: ControllerChangesDeps) {
    this.#d = deps;
    this.#ai = new GitAi({
      // Every git call runs with hooks off, except a commit a verified decision allowed, which runs the repository's
      // own hooks (host_git `repoHooks`, `<common git dir>/hooks` only). A commit found hook-free stays hook-free even
      // if a hook appears before it runs.
      git: (cwd, args, ms) => args[0] === "commit" && this.#hooksOn.has(cwd)
        ? deps.git(cwd, args, ms, { repoHooks: true })
        : deps.git(cwd, ["-c", `core.hooksPath=${NO_HOOKS}`, ...args], ms),
      gh: async () => ({ code: -1, out: "", err: "", missing: true }),
      complete: deps.complete,
      scan: deps.scan,
      laneCwd: deps.laneCwd,
      hookExists: deps.hookExists,
      stage: (laneId, text) => {
        const call = this.#calls.get(laneId);
        if (!call) return { ok: false, reason: "the agent is gone" };
        const r = call.beginTurn(text);
        return r.ok ? { ok: true, queued: 0 } : { ok: false, reason: r.reason ?? "the agent did not start the turn" };
      },
    });
    this.#runs = deps.setup ? new WorktreeSetupRuns({
      ...deps.setup,
      // A verified decision approves the repository list for this lane's run only: the store is never written.
      store: { get: (root) => { const c = deps.setup!.store.get(root); return this.#allowHash ? { ...c, approvedHash: this.#allowHash } : c; } },
      ...(deps.now ? { now: deps.now } : {}),
    }) : null;
  }

  #now(): number { return (this.#d.now ?? Date.now)(); }

  /** Work on the lane is not over (a deferred first prompt, its setup, a commit waiting or running): `status` and
   *  `result` report it running so the controller keeps watching it. */
  running(laneId: string): boolean {
    return this.#jobs.has(laneId) || this.#deferred.has(laneId) || this.#setup.has(laneId);
  }

  /** A prompt now would be a second turn: one is already deferred, or a commit waits or runs. */
  blocksTurn(laneId: string): boolean {
    return this.#jobs.has(laneId) || this.#deferred.has(laneId);
  }

  /** Start `run` once the lane's setup is over, or now. Only one prompt waits at a time (blocksTurn refuses more). */
  startTurn(laneId: string, run: (note: string | null) => void): void {
    const gate = this.#setup.get(laneId);
    if (!gate) { run(null); return; }
    const mine = {};
    this.#deferred.set(laneId, mine);
    void gate.then((note) => {
      if (this.#deferred.get(laneId) !== mine) return; // canceled, or the lane was closed meanwhile
      this.#deferred.delete(laneId);
      run(note);
    });
  }

  /** A canceled turn: a prompt still waiting for the setup never starts (the setup itself goes on). */
  dropTurn(laneId: string): void {
    this.#deferred.delete(laneId);
  }

  /** The lane is over (closed, dismissed, not restored): its setup stops, nothing it waited for starts. */
  forget(laneId: string): void {
    this.#deferred.delete(laneId);
    this.#setup.delete(laneId);
    this.#snaps.delete(laneId);
    this.#last.delete(laneId);
    this.#runs?.forget(laneId);
  }

  // ── worktree setup ────────────────────────────────────────────────────────────────────────────────────────

  /** Plan the setup of a remote lane's new review worktree (spawn calls this right after the lane started). */
  startSetup(laneId: string, wt: Omit<LaneWorktreeRef, "laneId">, audit: (ruling: string, fields?: Record<string, unknown>) => void): void {
    const s = this.#d.setup;
    if (!s || !this.#runs) return;
    const plan = setupPlan(s.store.get(wt.root), (s.readRepo ?? readRepoSetup)(wt.root));
    const ref: LaneWorktreeRef = { laneId, ...wt };
    if (plan.repo.approval === "invalid") {
      this.#gate(laneId, Promise.resolve(`[LUCID] The repository's ${REPO_SETUP_FILE} cannot be used (${plan.repo.error ?? "malformed"}), so no worktree setup ran.`));
      return;
    }
    if (!plan.blocked) {
      if (!plan.commands.length) return;
      this.#gate(laneId, this.#runSetup(ref, null));
      return;
    }
    // Unapproved or changed on this machine: the remote human decides, seeing every command that would run.
    const settings = s.store.get(wt.root).commands;
    const all = [...settings, ...plan.repo.commands];
    const parked = this.#d.parkAsk(laneId, {
      kind: "execute",
      title: `Run ${plural(all.length, "worktree setup command")} in this agent's new worktree`,
      input: canonical({ commands: all, repositoryFile: REPO_SETUP_FILE, repositoryCommands: plan.repo.commands.length }),
      reason: `the repository's ${REPO_SETUP_FILE} lists commands this machine has not approved; a human decides`,
    });
    if (!parked) {
      this.#gate(laneId, Promise.resolve("[LUCID] The worktree setup needed an approval that could not be asked for, so it did not run."));
      return;
    }
    const hash = plan.repo.hash;
    this.#gate(laneId, parked.decided.then((allow) => {
      if (!allow) return "[LUCID] The worktree setup commands were not approved, so they did not run.";
      audit("setup_approved", { reason: `${plural(all.length, "command")} allowed by a verified decision` });
      return this.#runSetup(ref, hash);
    }));
  }

  #gate(laneId: string, p: Promise<string | null>): void {
    const gate = p.catch(() => "[LUCID] The worktree setup could not run.");
    this.#setup.set(laneId, gate);
    void gate.then(() => { if (this.#setup.get(laneId) === gate) this.#setup.delete(laneId); });
  }

  async #runSetup(ref: LaneWorktreeRef, allowHash: string | null): Promise<string | null> {
    this.#allowHash = allowHash;
    let started: SetupRun | null;
    try { started = this.#runs!.start(ref); } finally { this.#allowHash = null; }
    if (!started) return null;
    await this.#runs!.settled(ref.laneId);
    const r = this.#runs!.get(ref.laneId);
    if (!r || r.state === "ok") return null;
    if (r.state === "blocked") return "[LUCID] The worktree setup did not run.";
    const f = r.failure;
    return `[LUCID] The worktree setup stopped at command ${(f?.index ?? 0) + 1} of ${r.commands.length}${f?.timedOut ? " (timed out)" : f?.gated ? " (blocked by the security gate)" : f?.exitCode != null ? ` (exit code ${f.exitCode})` : ""}. Dependencies or generated files may be missing in this worktree.`;
  }

  // ── the routes ────────────────────────────────────────────────────────────────────────────────────────────

  /** Answer one of CHANGES_ROUTES for one of the pairing's own lanes. `body` is the strict body routes.ts read
   *  (null for a GET). */
  async handle(req: Request, path: string, body: Record<string, string> | null, c: ChangesCall): Promise<ChangesReply> {
    const url = new URL(req.url);
    if (GET_ROUTES.has(path) !== (req.method === "GET")) return malformed();
    if (path === "/api/controller/review") return this.#review(url, c);
    if (req.method === "GET" && [...url.searchParams.keys()].some((k) => k !== "laneId")) return malformed();
    if (!c.worktree) return refuse(NOT_A_REVIEW_WORKTREE);
    switch (path) {
      case "/api/controller/commit-status": return this.#status(c);
      case "/api/controller/commit-draft": return this.#draft(c);
      case "/api/controller/commit": return this.#commit(c, body?.message ?? "");
      case "/api/controller/commit-fix": return this.#fix(c);
      default: return malformed();
    }
  }

  async #review(url: URL, c: ChangesCall): Promise<ChangesReply> {
    const q = url.searchParams;
    if ([...q.keys()].some((k) => k !== "laneId" && k !== "snapshot" && k !== "part")) return malformed();
    const partRaw = q.get("part") ?? "0";
    const snapshot = q.get("snapshot");
    if (!/^\d{1,3}$/.test(partRaw) || (snapshot !== null && !/^[0-9a-f]{32}$/.test(snapshot))) return malformed();
    const part = Number(partRaw);
    const size = this.#d.partBytes ?? REVIEW_PART_BYTES;
    let snap: Snapshot | undefined;
    if (snapshot === null) {
      if (part !== 0) return malformed();
      const r = await (this.#d.review ?? readLaneReview)(c.cwd);
      const bytes = serializeReview(r, size * REVIEW_MAX_PARTS);
      snap = { id: randomBytes(16).toString("hex"), bytes, sha256: createHash("sha256").update(bytes).digest("hex"), at: this.#now() };
      this.#snaps.set(c.laneId, snap);
    } else {
      snap = this.#snaps.get(c.laneId);
      if (!snap || snap.id !== snapshot || this.#now() - snap.at > SNAPSHOT_TTL_MS) return refuse("the review changed since its first part was read; read it again from part 0");
    }
    const parts = Math.max(1, Math.ceil(snap.bytes.length / size));
    if (part >= parts) return malformed();
    const chunk = snap.bytes.subarray(part * size, (part + 1) * size).toString("base64");
    return ok({ snapshot: snap.id, part, parts, size: snap.bytes.length, sha256: snap.sha256, chunk });
  }

  /** Why git cannot be used in the lane's worktree from here, or null. */
  async #repoRefusal(cwd: string): Promise<string | null> {
    const top = await this.#d.git(cwd, ["rev-parse", "--show-toplevel"], GIT_MS);
    if (top.refused) return top.refused; // host_git: a config key that could make git run a program, named
    return top.code !== 0 || !top.out.trim() ? "This agent's folder is not a git repository." : null;
  }

  /** Why the lane's worktree cannot be committed from here, or null once everything in it is staged. */
  async #prepare(cwd: string): Promise<string | null> {
    const refused = await this.#repoRefusal(cwd);
    if (refused) return refused;
    const add = await this.#d.git(cwd, ["-c", `core.hooksPath=${NO_HOOKS}`, "add", "-A"], GIT_MS);
    return add.code === 0 ? null : `git could not stage the agent's changes: ${(add.err.trim().split("\n").pop() ?? "").slice(0, 200) || "unknown error"}`;
  }

  /** The hooks an approved commit here would run: present (and executable where that matters) in
   *  `<common git dir>/hooks`, the only folder it runs hooks from. */
  async #hooks(cwd: string): Promise<CommitHook[]> {
    const r = await this.#d.git(cwd, ["rev-parse", "--path-format=absolute", "--git-common-dir"], GIT_MS);
    const common = r.code === 0 ? r.out.trim() : "";
    return common ? COMMIT_HOOKS.filter((name) => this.#d.hookExists(join(common, "hooks", name))) : [];
  }

  #commitState(laneId: string): Record<string, unknown> {
    return { waiting: this.#jobs.get(laneId)?.askId ?? null, last: this.#last.get(laneId) ?? null };
  }

  /** A read (the GET the hub polls while the agent works): it never stages or writes the index (#885). The files are
   *  what the commit's own `git add -A` would take, from `git status` (untracked included, ignored files not) with
   *  optional locks off, so not even the index's stat cache is rewritten. */
  async #status(c: ChangesCall): Promise<ChangesReply> {
    const refused = await this.#repoRefusal(c.cwd);
    if (refused) return refuse(refused);
    const [s, hooks, changed] = await Promise.all([
      this.#ai.status(c.laneId),
      this.#hooks(c.cwd),
      this.#d.git(c.cwd, ["--no-optional-locks", "-c", `core.hooksPath=${NO_HOOKS}`, "-c", "core.quotepath=false", "status", "--porcelain=v1", "-z", "--untracked-files=all", "--no-renames"], GIT_MS),
    ]);
    if (!s.ok) return refuse(s.error);
    if (changed.refused) return refuse(changed.refused);
    if (changed.code !== 0) return refuse(`git could not read the agent's changes: ${(changed.err.trim().split("\n").pop() ?? "").slice(0, 200) || "unknown error"}`);
    // Each -z entry is "XY <path>" (renames off, so one path each).
    const all = changed.out.split("\0").filter((e) => e.length > 3).map((e) => plainText(e.slice(3)));
    return ok({ ...s.data, files: all.slice(0, FILES_MAX), filesMore: Math.max(0, all.length - FILES_MAX), hooks, commit: this.#commitState(c.laneId) });
  }

  async #draft(c: ChangesCall): Promise<ChangesReply> {
    const prep = await this.#prepare(c.cwd);
    if (prep) return refuse(prep);
    c.audit("commit_draft");
    const r = await this.#ai.draft(c.laneId);
    return r.ok ? ok(r.data) : refuse(r.error);
  }

  async #commit(c: ChangesCall, raw: string): Promise<ChangesReply> {
    const message = raw.replace(/\r\n?/g, "\n").trim();
    if (!message) return refuse("Write a commit message first, or press Draft with AI.");
    if (message.length > MESSAGE_MAX) return refuse(`The commit message is longer than ${MESSAGE_MAX} characters.`);
    if (this.#jobs.has(c.laneId)) return refuse("A commit on this agent is already waiting for approval or running.");
    if (c.running) return refuse("The agent is working. Commit when its turn ends.");
    const prep = await this.#prepare(c.cwd);
    if (prep) return refuse(prep);
    const s = await this.#ai.status(c.laneId);
    if (!s.ok) return refuse(s.error);
    const total = s.data.files.length + s.data.filesMore;
    if (!total) return ok({ refused: "nothing-staged", text: "This agent has not changed anything to commit.", failure: null });
    const hooks = await this.#hooks(c.cwd);
    if (!hooks.length) {
      c.audit("commit", { reason: "no commit hook" });
      return this.#commitNow(c.laneId, message);
    }
    // Hooks are programs from the repository (the agent may have written them or what they run): a T3 action.
    const files = s.data.files.slice(0, ASK_FILES_MAX);
    let input = canonical({ command: "git commit", hooks, message, files, moreFiles: total - files.length, branch: s.data.branch });
    if (input.length > MAX_REMOTE_INPUT) input = canonical({ command: "git commit", hooks, message, files: [], moreFiles: total, branch: s.data.branch });
    const parked = this.#d.parkAsk(c.laneId, {
      kind: "execute",
      title: `git commit on ${s.data.branch || "the review branch"}, running this repository's ${hooks.join(", ")} hook${hooks.length === 1 ? "" : "s"}`,
      input,
      reason: "a commit runs the repository's hooks, programs the tier policy does not see; a human decides",
    });
    if (!parked) return refuse("This agent is waiting on another approval. Answer that first, then commit.");
    c.audit("commit_parked", { reason: `hooks: ${hooks.join(", ")}` });
    const laneId = c.laneId;
    this.#last.delete(laneId);
    const done = parked.decided.then(async (allow) => {
      if (!allow) { this.#last.set(laneId, { refused: "not-approved", text: "The commit was not approved, so nothing was committed.", failure: null }); return; }
      try { c.audit("commit", { reason: "approved by a verified decision" }); } catch {
        this.#last.set(laneId, { refused: "other", text: "The commit was approved but its audit line could not be written, so nothing was committed.", failure: null });
        return;
      }
      this.#hooksOn.add(c.cwd);
      try {
        const r = await this.#commitNow(laneId, message);
        if (r.status !== 200) this.#last.set(laneId, { refused: "other", text: String(r.body.error ?? "The commit did not run."), failure: null });
      } finally { this.#hooksOn.delete(c.cwd); }
    }).catch(() => { this.#last.set(laneId, { refused: "other", text: "The commit did not run.", failure: null }); })
      .finally(() => { if (this.#jobs.get(laneId)?.done === done) this.#jobs.delete(laneId); });
    this.#jobs.set(laneId, { askId: parked.ask.id, done });
    return ok({ waiting: parked.ask.id, digest: parked.ask.digest, hooks }, 202);
  }

  async #commitNow(laneId: string, message: string): Promise<ChangesReply> {
    const r = await this.#ai.commit(laneId, message);
    if (!r.ok) return refuse(r.error);
    const outcome: RemoteCommitOutcome = r.data;
    this.#last.set(laneId, outcome);
    return ok({ ...outcome });
  }

  async #fix(c: ChangesCall): Promise<ChangesReply> {
    if (c.running || this.blocksTurn(c.laneId)) return refuse("The agent is working. Send the fix when its turn ends.");
    this.#calls.set(c.laneId, c);
    try {
      const r = await this.#ai.fix(c.laneId);
      if (!r.ok) return refuse(r.error);
      c.audit("commit_fix");
      return ok({ ...r.data });
    } finally {
      if (this.#calls.get(c.laneId) === c) this.#calls.delete(c.laneId);
    }
  }
}
