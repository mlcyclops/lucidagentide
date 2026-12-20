// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/worktree_routes.ts - P-WTSETUP.1 (ADR-0787): Settings, Repository over HTTP. dev.ts chains this beside the
// vault and session transfer routes:
//   const wt = await handleWorktreeRoutes(req, p, { uiToken: TOKEN, ... }); if (wt) return wt;
//
//   GET  /api/worktrees                       -> { repos: [{ root, name, base, error?, setup, worktrees }] }
//   GET  /api/worktrees/setup/log?laneId=     -> the lane's setup run with its log
//   POST /api/worktrees/setup/save    { root, commands, timeoutSec }
//   POST /api/worktrees/setup/approve { root, hash }   the hash of the list the user was SHOWN
//   POST /api/worktrees/setup/revoke  { root }
//   POST /api/worktrees/setup/retry   { laneId }
//   POST /api/worktrees/setup/start-anyway { laneId }   the lane's staged prompts stop waiting for its setup
//   POST /api/worktrees/remove        { root, path, force? }   ends any agent running in it first
//   POST /api/worktrees/prune         { root }
//
// UI token only, header only: none of these paths is in dev.ts AGENT_ROUTES or QUERY_TOKEN_ROUTES, and this module
// re-checks the header token itself. Above all, an agent can never approve the commands a repository asks to run.
// Every `root` a request names is resolved again here through git (repoMainRoot); a request never picks a path
// git does not confirm. A refusal the user should read is `{ ok: true, data: { ok: false, error } }`.

import { basename } from "node:path";
import { listLaneWorktrees, pruneLaneWorktrees, removeLaneWorktreeAt, repoMainRoot, type LaneWorktreeRow } from "./lane_worktree.ts";
import { tokenValid } from "./origin_guard.ts";
import {
  cleanCommands, clampTimeoutSec, readRepoSetup, repoKey, setupPlan, REPO_SETUP_FILE,
  type LaneSetupSummary, type RepoApproval, type SetupRun, type WorktreeSetupRuns, type WorktreeSetupStore,
} from "./worktree_setup.ts";

export const WORKTREE_ROUTES: readonly string[] = [
  "/api/worktrees", "/api/worktrees/setup/log", "/api/worktrees/setup/save", "/api/worktrees/setup/approve",
  "/api/worktrees/setup/revoke", "/api/worktrees/setup/retry", "/api/worktrees/setup/start-anyway", "/api/worktrees/remove", "/api/worktrees/prune",
];
/** At most this many repositories are listed (the current workspace first). */
const MAX_REPOS = 12;
const MAX_BODY = 256 * 1024;

/** A running lane as the list needs it. */
export interface LaneRef { id: string; name: string; cwd: string; running: boolean }

export interface WorktreeRouteCtx {
  /** The engine's UI token (dev.ts TOKEN). */
  uiToken: string;
  runs: WorktreeSetupRuns;
  store: WorktreeSetupStore;
  /** Folders whose repositories are listed: the current workspace, then the recent ones. */
  workspaces: () => string[];
  /** The fleet lanes this engine runs now (dev.ts fleet.sessionsView()). */
  lanes: () => readonly LaneRef[];
  /** End a lane before its worktree is removed (dev.ts: fleet.remove(id, true) and its controller record). */
  endLane: (laneId: string) => Promise<void>;
  /** Lift the server's idle timeout for a slow request (a Force remove retries a held folder). */
  holdOpen?: (req: Request) => void;
  now?: () => number;
}

export interface WorktreeRowView extends LaneWorktreeRow {
  lane: { id: string; name: string; running: boolean } | null;
  setup: (LaneSetupSummary & { failure: string | null; blocked: string | null; current: string | null }) | null;
}

export interface RepoView {
  root: string;
  name: string;
  base: string | null;
  error?: string;
  setup: {
    commands: string[];
    timeoutSec: number;
    file: string;
    repo: { approval: RepoApproval; commands: string[]; hash: string | null; error?: string; approvedAt: number | null };
  };
  worktrees: WorktreeRowView[];
}

const reply = (body: unknown, status = 200): Response =>
  new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json; charset=utf-8", "cache-control": "no-store" } });
const refuse = (error: string): Response => reply({ ok: true, data: { ok: false, error } });

async function jsonBody(req: Request): Promise<Record<string, unknown> | null> {
  const text = await req.text().catch(() => "");
  if (!text || text.length > MAX_BODY) return null;
  try {
    const raw: unknown = JSON.parse(text);
    return raw && typeof raw === "object" && !Array.isArray(raw) ? (raw as Record<string, unknown>) : null;
  } catch {
    return null;
  }
}

/** The key that matches a lane's cwd to the worktree it runs in. */
const folderKey = (p: string): string => repoKey(p).replace(/\\/g, "/");

/** The lane running in `path` (its cwd is the worktree or a folder inside it). */
function laneIn(path: string, lanes: readonly LaneRef[]): { id: string; name: string; running: boolean } | null {
  const k = folderKey(path);
  const hit = lanes.find((l) => { const c = folderKey(l.cwd); return c === k || c.startsWith(`${k}/`); });
  return hit ? { id: hit.id, name: hit.name, running: hit.running } : null;
}

function setupView(run: SetupRun | undefined, summary: LaneSetupSummary | undefined): WorktreeRowView["setup"] {
  if (!run || !summary) return null;
  // P-PERSIST.1: a run read back after a restart has no command text.
  const failure = run.failure ? (run.failure.command ? `${run.failure.command}: ${run.failure.reason}` : run.failure.reason) : null;
  return { ...summary, failure, blocked: run.blocked, current: run.current };
}

/** The repositories to list: every workspace's, every configured one's and every running lane's main checkout. */
async function knownRepos(ctx: WorktreeRouteCtx): Promise<string[]> {
  const candidates = [...ctx.workspaces(), ...ctx.store.roots(), ...ctx.lanes().map((l) => l.cwd)].filter(Boolean);
  const seen = new Set<string>();
  const out: string[] = [];
  for (const root of await Promise.all(candidates.map((c) => repoMainRoot(c).catch(() => null)))) {
    if (!root || seen.has(repoKey(root))) continue;
    seen.add(repoKey(root));
    out.push(root);
    if (out.length >= MAX_REPOS) break;
  }
  return out;
}

async function repoView(root: string, ctx: WorktreeRouteCtx): Promise<RepoView> {
  const cfg = ctx.store.get(root);
  const plan = setupPlan(cfg, readRepoSetup(root));
  const list = await listLaneWorktrees(root);
  const lanes = ctx.lanes();
  return {
    root,
    name: basename(root),
    base: list.ok ? list.base : null,
    ...(list.ok ? {} : { error: `git could not list the worktrees: ${list.reason}` }),
    setup: {
      commands: cfg.commands, timeoutSec: cfg.timeoutSec, file: REPO_SETUP_FILE,
      repo: { ...plan.repo, approvedAt: plan.repo.approval === "approved" ? cfg.approvedAt : null },
    },
    worktrees: (list.ok ? list.worktrees : []).map((w) => {
      const lane = laneIn(w.path, lanes);
      const runLane = lane?.id ?? ctx.runs.all().find((r) => folderKey(r.path) === folderKey(w.path))?.laneId;
      return { ...w, lane, setup: runLane ? setupView(ctx.runs.get(runLane), ctx.runs.summary(runLane)) : null };
    }),
  };
}

/** A request's `root`, confirmed by git as a repository's main checkout. */
async function confirmedRoot(raw: unknown): Promise<string | null> {
  return typeof raw === "string" && raw.trim() ? repoMainRoot(raw.trim()).catch(() => null) : null;
}

/** Dispatch the worktree routes. Null for any other path. */
export async function handleWorktreeRoutes(req: Request, p: string, ctx: WorktreeRouteCtx): Promise<Response | null> {
  if (!WORKTREE_ROUTES.includes(p)) return null;
  if (!tokenValid(req.headers.get("x-lucid-token"), ctx.uiToken)) return reply({ ok: false, error: "forbidden" }, 403);

  if (p === "/api/worktrees") {
    if (req.method !== "GET") return reply({ ok: false, error: "method not allowed" }, 405);
    const repos = await Promise.all((await knownRepos(ctx)).map((r) => repoView(r, ctx)));
    return reply({ ok: true, data: { repos } });
  }
  if (p === "/api/worktrees/setup/log") {
    if (req.method !== "GET") return reply({ ok: false, error: "method not allowed" }, 405);
    const run = ctx.runs.get(new URL(req.url).searchParams.get("laneId") ?? "");
    return run ? reply({ ok: true, data: { ok: true, run } }) : refuse("this agent has no worktree setup");
  }

  if (req.method !== "POST") return reply({ ok: false, error: "method not allowed" }, 405);
  const b = await jsonBody(req);
  if (!b) return reply({ ok: false, error: "a JSON body is required" }, 400);

  if (p === "/api/worktrees/setup/retry") {
    const r = ctx.runs.retry(String(b.laneId ?? ""));
    return r.ok ? reply({ ok: true, data: { ok: true, summary: r.run ? ctx.runs.summary(r.run.laneId) ?? null : null } }) : refuse(r.reason);
  }
  if (p === "/api/worktrees/setup/start-anyway") {
    const laneId = String(b.laneId ?? "");
    const r = ctx.runs.startAnyway(laneId);
    return r.ok ? reply({ ok: true, data: { ok: true, summary: ctx.runs.summary(laneId) ?? null } }) : refuse(r.reason);
  }

  const root = await confirmedRoot(b.root);
  if (!root) return refuse("that folder is not inside a git repository");

  if (p === "/api/worktrees/setup/save") {
    const c = cleanCommands(b.commands);
    if (!c.ok) return refuse(c.error);
    ctx.store.save(root, c.commands, clampTimeoutSec(b.timeoutSec));
    return reply({ ok: true, data: { ok: true, repo: await repoView(root, ctx) } });
  }
  if (p === "/api/worktrees/setup/approve") {
    // The user approves the list they were SHOWN: the hash must still be the file's hash right now, so a list
    // that changed between the paint and the click is never approved unseen.
    const file = readRepoSetup(root);
    if (!file.present) return refuse(`the repository has no ${REPO_SETUP_FILE} any more. Refresh the list.`);
    if (!file.ok) return refuse(`the repository's ${REPO_SETUP_FILE} cannot be used: ${file.error}`);
    if (typeof b.hash !== "string" || b.hash !== file.hash) return refuse("the repository's command list changed since it was shown. Review the new list, then approve it.");
    ctx.store.approve(root, file.hash, (ctx.now ?? Date.now)());
    return reply({ ok: true, data: { ok: true, repo: await repoView(root, ctx) } });
  }
  if (p === "/api/worktrees/setup/revoke") {
    ctx.store.revoke(root);
    return reply({ ok: true, data: { ok: true, repo: await repoView(root, ctx) } });
  }
  if (p === "/api/worktrees/prune") {
    const r = await pruneLaneWorktrees(root);
    return r.ok ? reply({ ok: true, data: { ok: true, pruned: r.pruned, repo: await repoView(root, ctx) } }) : refuse(`git could not prune: ${r.reason}`);
  }
  if (p === "/api/worktrees/remove") {
    ctx.holdOpen?.(req);
    const path = typeof b.path === "string" ? b.path : "";
    if (!path) return refuse("no worktree named");
    // The folder must be one of this repository's LUCID worktrees (git lists it under <root>.lucid-worktrees)
    // BEFORE anything is stopped: a request naming the main checkout, a drive root or any other folder ends no
    // agent and cancels no setup (#885).
    const listed = await listLaneWorktrees(root);
    if (!listed.ok) return refuse(`git could not list the worktrees: ${listed.reason}`);
    const row = listed.worktrees.find((w) => folderKey(w.path) === folderKey(path));
    if (!row) return refuse("that folder is not a LUCID worktree of this repository any more. Refresh the list.");
    // A plain Remove that git is going to refuse (uncommitted changes, a lock) is refused here, before the agent
    // working in the folder is stopped for nothing; the refusal offers Force remove.
    if (b.force !== true && !row.stale) {
      const why = [row.dirty ? `it has ${row.dirty} uncommitted change${row.dirty === 1 ? "" : "s"}` : "", row.locked !== null ? "it is locked" : ""].filter(Boolean).join(" and ");
      if (why) return reply({ ok: true, data: { ok: false, error: `git refuses to remove it: ${why}. Force remove discards the changes and removes it anyway.`, canForce: true, repo: await repoView(root, ctx) } });
    }
    // The agent working in the folder ends first, and a setup still running there is stopped, so neither keeps
    // files open while git removes it.
    const lane = laneIn(row.path, ctx.lanes());
    if (lane) await ctx.endLane(lane.id);
    const runLane = lane?.id ?? ctx.runs.all().find((r) => folderKey(r.path) === folderKey(row.path))?.laneId;
    if (runLane) await ctx.runs.cancel(runLane);
    const r = await removeLaneWorktreeAt(root, row.path, b.force === true);
    if (!r.ok) return reply({ ok: true, data: { ok: false, error: r.reason, canForce: r.canForce, repo: await repoView(root, ctx) } });
    if (runLane) ctx.runs.forget(runLane);
    return reply({ ok: true, data: { ok: true, branch: r.branch, branchDeleted: r.branchDeleted, note: r.note, endedLane: lane?.name ?? null, repo: await repoView(root, ctx) } });
  }
  return null;
}
