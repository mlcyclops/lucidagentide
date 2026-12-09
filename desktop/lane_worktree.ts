// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/lane_worktree.ts - P-FLEET.WT1: a fleet lane can run in its OWN git worktree of the folder the user
// picked, so two agents work on one repository at the same time without sharing a checkout.
//
// WHY. Lanes that share a checkout coordinate: a write waits while another worker's turn edits that file
// (P-WAIT.1), a sweeping `git add -A` / `commit -a` is refused while another session has uncommitted edits
// (P-OWN.1), and every agent is briefed to check in before touching a peer's files. That is the right default,
// but it serializes work the user wants in parallel. A worktree gives the lane its own files and its own
// branch (`lucid/<name>-<id>`) on the same repository, so none of that coordination applies.
//
// THE RISK, which the user accepts explicitly in the spawn form: the two branches can edit the same lines,
// and merging the lane's branch back is then the user's merge conflict to resolve. Nothing here merges,
// rebases or deletes a branch that holds work. The worktree starts at the checkout's HEAD commit, so
// uncommitted edits in the original folder are NOT in it; the spawn result says so.
//
// FIRST-PARTY control-plane git, like workspace.ts cloneRepo and repo_probe.ts: the engine runs host git
// behind the loopback + token gate, never through the agent's tool gate. But an agent can write the repository
// (and a coordinator's coord_spawn / coord_branches reach these calls), so every call goes through host_git.ts
// (ADR-0785 amendment): a repository whose config the agent's git broker would refuse is refused here with the key
// named, and git runs with the broker's forced config, so no hook, fsmonitor or config-set program runs. A worktree
// add runs no post-checkout hook and no smudge filter; a diffstat runs no clean filter or textconv.

import { randomBytes } from "node:crypto";
import { existsSync, rmdirSync, rmSync } from "node:fs";
import { basename, dirname, join, relative, resolve, sep } from "node:path";
import { isSafeBranchName } from "./git_url.ts";
import { hostGit, hostRepoPaths } from "./host_git.ts";
import { parseNumstat } from "./loop_report.ts"; // P-COORD.1: the desktop's one numstat reader

const GIT_TIMEOUT_MS = 60_000;

export interface WorktreePlan {
  /** Where the worktree is created: a sibling folder of the repo, `<repo>.lucid-worktrees/<slug>`. */
  path: string;
  /** The new branch the lane works on. */
  branch: string;
  /** The lane's cwd: the same subfolder of the worktree that the user picked inside the repo. */
  laneCwd: string;
  /** P-ISSUE.1 (ADR-0784): a caller-named branch that already exists is checked out into the worktree (the work
   *  on a ticket continues) instead of being refused. Never set for the engine's own `lucid/<name>-<id>` names. */
  reuse?: boolean;
}

/** P-ISSUE.1 (ADR-0784): the plan for a caller-named branch. The folder is the branch slugged plus the
 *  uniqueness tag, so two lanes on one ticket never share a folder; the branch is used as given. */
export function branchWorktreePlan(root: string, cwd: string, branch: string, suffix: string): WorktreePlan {
  const base = branch.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 40) || "lane";
  return { ...placed(root, cwd, `${base}-${suffix}`, branch), reuse: true };
}

/** Where the worktree goes and what it is called. Pure: `root` is the repo's top level, `cwd` the folder the
 *  user picked (the root or a folder inside it), `suffix` the uniqueness tag. The slug keeps only
 *  [a-z0-9-] so it is a valid branch name and a valid folder name on every platform. The worktree sits
 *  OUTSIDE the repo, so it never shows up as untracked files in the original checkout. */
export function worktreePlan(root: string, cwd: string, name: string, suffix: string): WorktreePlan {
  const base = name.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 32) || "lane";
  const slug = `${base}-${suffix}`;
  return placed(root, cwd, slug, `lucid/${slug}`);
}

/** ADR-0502: a REMOTE controller lane's review worktree. Same placement as worktreePlan (beside the repo, the
 *  picked subfolder kept), but the branch is `remote/<lane id>`, so the owner finds every remote lane's work by
 *  its lane id. `laneId` is the engine's own `lane-<8 hex>`, already a valid branch and folder name. */
export function remoteWorktreePlan(root: string, cwd: string, laneId: string): WorktreePlan {
  return placed(root, cwd, `remote-${laneId}`, `remote/${laneId}`);
}

function placed(root: string, cwd: string, slug: string, branch: string): WorktreePlan {
  const path = join(dirname(root), `${basename(root)}.lucid-worktrees`, slug);
  const sub = relative(root, cwd);
  const inside = sub && !sub.startsWith("..") && !sub.startsWith(sep);
  return { path, branch, laneCwd: inside ? join(path, sub) : path };
}

/** One host git call through host_git.ts. A refusal (the repository's config, see the header) is in `refused` and in
 *  `err`, so every message built from `err` names the key. `writesConfig`: the call rewrites .git/config (`branch -d`). */
async function git(dir: string, args: string[], o: { writesConfig?: boolean } = {}): Promise<{ ok: boolean; out: string; err: string; refused: string | null }> {
  const r = await hostGit(dir, args, { timeoutMs: GIT_TIMEOUT_MS, ...o });
  return { ok: r.ok, out: r.out.trim(), err: r.err, refused: r.refused };
}

export type WorktreeResult =
  /** `createdBranch` (P-ISSUE.1): false when an existing branch was checked out, so undoing a refused spawn
   *  removes the folder but never deletes that branch. */
  | ({ ok: true; root: string; createdBranch: boolean } & WorktreePlan)
  /** P-PUSH.PAR1 (ADR-pending): `no-repo` = the folder is not a repo with a commit (no worktree is possible
   *  here at all), as opposed to git failing on a real repo. The composer's Push now steers instead. */
  | { ok: false; reason: string; code?: "no-repo" };

/** Create the lane's worktree on a new branch from the checkout's HEAD. Every refusal names why, in words
 *  the spawn form shows verbatim. `branch` (P-ISSUE.1, ADR-0784) names the branch instead of
 *  `lucid/<name>-<id>`; when it already exists it is checked out rather than created. */
export async function createLaneWorktree(cwd: string, name: string, branch?: string): Promise<WorktreeResult> {
  if (branch !== undefined && !isSafeBranchName(branch)) return { ok: false, reason: `"${String(branch).slice(0, 120)}" is not a branch name LUCID can use: letters, digits, ".", "_", "-" and "/" only, with no ".." and no part that starts with a dot.` };
  const root = await repoRoot(cwd);
  if (!root) return { ok: false, code: "no-repo", reason: `"${cwd}" is not inside a git repository, so it cannot have its own worktree. Spawn it without the worktree option, or pick a folder inside a repo.` };
  const suffix = randomBytes(3).toString("hex");
  return addWorktree(root, branch !== undefined ? branchWorktreePlan(root, cwd, branch, suffix) : worktreePlan(root, cwd, name, suffix));
}

/** ADR-0502: the review worktree of a remote controller lane, on `remote/<lane id>`. Null when `workspace` is
 *  not inside a git repository (the lane then runs in the workspace itself, as before ADR-0502). */
export async function createRemoteLaneWorktree(workspace: string, laneId: string): Promise<WorktreeResult | null> {
  const root = await repoRoot(workspace);
  return root ? addWorktree(root, remoteWorktreePlan(root, workspace, laneId)) : null;
}

/** The repository top level holding `cwd`, or null when it is not inside one. Only paths are read here (host_git's
 *  rev-parse runs nothing); the config check comes with the first call that works on the repository. */
async function repoRoot(cwd: string): Promise<string | null> {
  const found = await hostRepoPaths(cwd);
  return "err" in found ? null : found.top;
}

/** git prints forward slashes on Windows; normalize so path math matches the folders LUCID was given. */
const nativePath = (p: string): string => (process.platform === "win32" ? p.replace(/\//g, "\\") : p);

/** P-WTSETUP.1 (ADR-0787): the MAIN checkout of the repository holding `cwd`, even when `cwd` is one of its
 *  worktrees (a lane's cwd): the parent of git's common dir. Null when `cwd` is not inside a repository. A repository
 *  whose config is refused still has a main checkout, so the Worktrees list can show it with the refusal. */
export async function repoMainRoot(cwd: string): Promise<string | null> {
  const found = await hostRepoPaths(cwd);
  if ("err" in found) return null;
  // the main checkout owns `<main>/.git`; in a bare-style layout the top level is the best answer
  return /[\\/]\.git$/.test(found.commonDir) ? dirname(found.commonDir) : found.top;
}

async function addWorktree(root: string, plan: WorktreePlan): Promise<WorktreeResult> {
  const head = await git(root, ["rev-parse", "--verify", "--quiet", "HEAD"]);
  if (head.refused) return { ok: false, reason: head.refused };
  if (!head.ok) return { ok: false, code: "no-repo", reason: `the repository at "${root}" has no commits yet, so there is nothing to start a worktree from. Commit once, then spawn again.` };
  const exists = plan.reuse === true && (await git(root, ["rev-parse", "--verify", "--quiet", `refs/heads/${plan.branch}`])).ok;
  const add = await git(root, exists ? ["worktree", "add", plan.path, plan.branch] : ["worktree", "add", "-b", plan.branch, plan.path, "HEAD"]);
  if (!add.ok) return { ok: false, reason: `git could not create the worktree: ${add.err.split(/\r?\n/).pop() || "unknown error"}` };
  return { ok: true, root, ...plan, createdBranch: !exists };
}

/** ADR-0502: the identity of the snapshot commit a closing lane leaves. The engine made it, so it carries the
 *  engine's name; the user's own identity never claims an agent's work, and no signing prompt can stall it. */
const SNAPSHOT_IDENTITY = ["-c", "user.name=LUCID remote lane", "-c", "user.email=remote-lane@lucid.invalid", "-c", "commit.gpgsign=false"];

/** ADR-0502: end a lane's worktree and KEEP its branch. Uncommitted work in the worktree (tracked changes and
 *  new files; ignored files are not work) is first committed onto the branch as one snapshot commit, so
 *  removing the folder loses nothing; only then is the worktree removed. A snapshot git refuses leaves the
 *  worktree where it is (and says why): the folder is the only copy of that work. `commit` is the snapshot's
 *  sha, or null when the worktree was clean (or already gone). */
export async function closeLaneWorktree(wt: { root: string; path: string; branch: string }, message: string): Promise<{ ok: true; commit: string | null } | { ok: false; reason: string }> {
  let commit: string | null = null;
  if (existsSync(wt.path)) {
    const status = await git(wt.path, ["status", "--porcelain"]);
    if (!status.ok) return { ok: false, reason: `git could not read the worktree: ${status.err.split(/\r?\n/).pop() || "unknown error"}` };
    if (status.out) {
      const add = await git(wt.path, ["add", "-A"]);
      const made = add.ok ? await git(wt.path, [...SNAPSHOT_IDENTITY, "commit", "--no-verify", "-q", "-m", message]) : add;
      if (!made.ok) return { ok: false, reason: `git could not commit the agent's work to ${wt.branch}, so its worktree stays at ${wt.path}: ${made.err.split(/\r?\n/).pop() || "unknown error"}` };
      commit = (await git(wt.path, ["rev-parse", "HEAD"])).out || null;
    }
    await git(wt.root, ["worktree", "remove", "--force", wt.path]);
    // The lane's child may still hold the folder as its cwd on Windows while git runs (see removeLaneWorktree).
    try { rmSync(wt.path, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 }); } catch { /* still held: an empty folder, harmless */ }
    try { rmdirSync(dirname(wt.path)); } catch { /* other worktrees live there */ }
  }
  await git(wt.root, ["worktree", "prune"]);
  return { ok: true, commit };
}

/** Undo a worktree whose lane never started (the spawn was refused after git made it). Only ever called on
 *  a worktree created in the same request, which has no work in it yet; best-effort. */
export async function removeLaneWorktree(wt: { root: string; path: string; branch: string; createdBranch?: boolean }): Promise<void> {
  await git(wt.root, ["worktree", "remove", "--force", wt.path]);
  // P-ISSUE.1: an existing branch that was only checked out holds earlier work; it is never deleted here.
  if (wt.createdBranch !== false) await git(wt.root, ["branch", "-D", wt.branch], { writesConfig: true });
  // On Windows the refused lane's child can still hold the folder as its cwd while git runs, so git drops the
  // files and the registration but leaves the empty directory. Retry the delete past that handle, then drop
  // the `.lucid-worktrees` parent if this was its last worktree (rmdir refuses a non-empty one).
  try { rmSync(wt.path, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 }); } catch { /* still held: an empty folder, harmless */ }
  try { rmdirSync(dirname(wt.path)); } catch { /* other worktrees live there */ }
}

// ------------------------------------------------------------------------------------------------------------
// P-WTSETUP.1 (ADR-0787): the Worktrees list in Settings, Repository. Every `<repo>.lucid-worktrees/*` worktree
// git knows, with its branch, how far it is ahead of and behind the main checkout's branch, and how many files
// are changed in it; Remove (git's own safe remove), Force remove (unlock, double-force remove, delete the
// folder, prune) for the worktree git cannot remove, and Prune for registrations whose folder is gone. A
// branch is deleted only when it has no commit the main checkout's branch lacks (`git branch -d`, never -D):
// commits are work, and removing a worktree never loses one.

const lastLine = (s: string): string => s.split(/\r?\n/).filter(Boolean).pop() || "unknown error";

/** One record of `git worktree list --porcelain`. `locked` is the lock reason ("" when locked without one). */
export interface PorcelainWorktree { path: string; head: string | null; branch: string | null; locked: string | null; prunable: boolean; bare: boolean }

/** PURE: parse `git worktree list --porcelain` (records separated by a blank line). */
export function parseWorktreePorcelain(text: string): PorcelainWorktree[] {
  const out: PorcelainWorktree[] = [];
  for (const block of text.split(/\r?\n\s*\r?\n/)) {
    const lines = block.split(/\r?\n/).filter(Boolean);
    const first = lines[0];
    if (!first?.startsWith("worktree ")) continue;
    const rec: PorcelainWorktree = { path: nativePath(first.slice("worktree ".length)), head: null, branch: null, locked: null, prunable: false, bare: false };
    for (const l of lines.slice(1)) {
      if (l.startsWith("HEAD ")) rec.head = l.slice(5);
      else if (l.startsWith("branch ")) rec.branch = l.slice(7).replace(/^refs\/heads\//, "");
      else if (l === "locked" || l.startsWith("locked ")) rec.locked = l.slice(7);
      else if (l === "prunable" || l.startsWith("prunable ")) rec.prunable = true;
      else if (l === "bare") rec.bare = true;
    }
    out.push(rec);
  }
  return out;
}

/** The folder every LUCID lane worktree of the repository at `root` lives in (worktreePlan's placement). */
export const laneWorktreesDir = (root: string): string => join(dirname(root), `${basename(root)}.lucid-worktrees`);

/** One folder, one key: resolved, no trailing separator, case-folded on Windows. */
function pathKey(p: string): string {
  const r = resolve(p).replace(/[\\/]+$/, "");
  return process.platform === "win32" ? r.toLowerCase() : r;
}

/** PURE: is `path` a direct child of `<root>.lucid-worktrees` (a folder worktreePlan places), never anything else. */
export function isLaneWorktreePath(root: string, path: string): boolean {
  return pathKey(dirname(resolve(path))) === pathKey(laneWorktreesDir(root));
}

export interface LaneWorktreeRow {
  path: string;
  branch: string | null;
  head: string | null;
  /** Commits on the branch that the main checkout's branch lacks, and the reverse; null when not comparable. */
  ahead: number | null;
  behind: number | null;
  /** Changed or new files in the worktree (git status), null when it cannot be read. */
  dirty: number | null;
  /** The lock reason ("" when locked without one), or null. */
  locked: string | null;
  /** git still lists it but its folder is gone. */
  stale: boolean;
}

export type LaneWorktreeList =
  | { ok: true; root: string; base: string | null; worktrees: LaneWorktreeRow[] }
  | { ok: false; reason: string };

/** The main checkout's branch (`refs/heads/x` for the comparison, `x` to show), or its commit when detached. */
async function baseRef(root: string): Promise<{ ref: string; name: string } | null> {
  const sym = await git(root, ["symbolic-ref", "--quiet", "HEAD"]);
  if (sym.ok && sym.out) return { ref: sym.out, name: sym.out.replace(/^refs\/heads\//, "") };
  const head = await git(root, ["rev-parse", "--verify", "--quiet", "HEAD"]);
  return head.ok && head.out ? { ref: head.out, name: head.out.slice(0, 10) } : null;
}

/** Every LUCID lane worktree of the repository whose main checkout is `root`. */
export async function listLaneWorktrees(root: string): Promise<LaneWorktreeList> {
  const list = await git(root, ["worktree", "list", "--porcelain"]);
  if (!list.ok) return { ok: false, reason: lastLine(list.err) };
  const base = await baseRef(root);
  const worktrees = await Promise.all(parseWorktreePorcelain(list.out).filter((w) => !w.bare && isLaneWorktreePath(root, w.path)).map(async (w): Promise<LaneWorktreeRow> => {
    const stale = w.prunable || !existsSync(w.path);
    const [counts, status] = await Promise.all([
      base && w.branch ? git(root, ["rev-list", "--left-right", "--count", `${base.ref}...refs/heads/${w.branch}`]) : null,
      stale ? null : git(w.path, ["status", "--porcelain"]),
    ]);
    const m = counts?.ok ? /^(\d+)\s+(\d+)$/.exec(counts.out) : null;
    return {
      path: w.path, branch: w.branch, head: w.head,
      behind: m ? Number(m[1]) : null, ahead: m ? Number(m[2]) : null,
      dirty: status?.ok ? status.out.split(/\r?\n/).filter(Boolean).length : null,
      locked: w.locked, stale,
    };
  }));
  return { ok: true, root, base: base?.name ?? null, worktrees };
}

export type RemoveWorktreeResult =
  | { ok: true; branch: string | null; branchDeleted: boolean; note: string | null }
  | { ok: false; reason: string; canForce: boolean };

/** After the folder is gone: delete the branch only when it has no commit the main checkout's branch lacks. */
async function settleBranch(root: string, wt: LaneWorktreeRow, base: string | null): Promise<{ branch: string | null; branchDeleted: boolean; note: string | null }> {
  if (!wt.branch) return { branch: null, branchDeleted: false, note: null };
  if (wt.ahead === null) return { branch: wt.branch, branchDeleted: false, note: `the branch ${wt.branch} is kept: it could not be compared with the main checkout.` };
  if (wt.ahead > 0) return { branch: wt.branch, branchDeleted: false, note: `the branch ${wt.branch} is kept: ${wt.ahead} commit${wt.ahead === 1 ? " is" : "s are"} not on ${base ?? "the main checkout's branch"}.` };
  const d = await git(root, ["branch", "-d", wt.branch], { writesConfig: true });
  return d.ok ? { branch: wt.branch, branchDeleted: true, note: null } : { branch: wt.branch, branchDeleted: false, note: `the branch ${wt.branch} is kept: ${lastLine(d.err)}` };
}

/** Remove one lane worktree of `root`. Without `force`, git's own `worktree remove` decides: it refuses a worktree
 *  with changed files or a lock, and the refusal offers Force remove. With `force` (the stuck-delete recovery):
 *  unlock, `worktree remove --force --force`, delete whatever folder is left (retrying past a handle a process
 *  is letting go of), then prune the registration. A stale entry (folder already gone) is unlocked and pruned. */
export async function removeLaneWorktreeAt(root: string, path: string, force: boolean): Promise<RemoveWorktreeResult> {
  const list = await listLaneWorktrees(root);
  if (!list.ok) return { ok: false, reason: `git could not list the worktrees: ${list.reason}`, canForce: false };
  const wt = list.worktrees.find((w) => pathKey(w.path) === pathKey(path));
  if (!wt) return { ok: false, reason: "that folder is not a LUCID worktree of this repository any more. Refresh the list.", canForce: false };
  if (wt.stale || force) {
    await git(root, ["worktree", "unlock", wt.path]); // not locked: git says so, nothing to do
    if (!wt.stale) await git(root, ["worktree", "remove", "--force", "--force", wt.path]); // the folder check below decides
    if (existsSync(wt.path)) { try { rmSync(wt.path, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 }); } catch { /* reported below */ } }
    if (existsSync(wt.path)) return { ok: false, reason: `the folder ${wt.path} could not be deleted: a program still has files open in it (an editor, a terminal or a build). Close it, then Force remove again.`, canForce: true };
    await git(root, ["worktree", "prune"]);
  } else {
    const r = await git(root, ["worktree", "remove", wt.path]);
    if (!r.ok) return { ok: false, reason: `git would not remove it: ${lastLine(r.err)}`, canForce: true };
  }
  try { rmdirSync(dirname(wt.path)); } catch { /* other worktrees live there */ }
  return { ok: true, ...(await settleBranch(root, wt, list.base)) };
}

/** `git worktree prune`: drop the registrations whose folder is gone. Returns what git reported removing. */
export async function pruneLaneWorktrees(root: string): Promise<{ ok: true; pruned: string[] } | { ok: false; reason: string }> {
  const r = await git(root, ["worktree", "prune", "--verbose"]);
  if (!r.ok) return { ok: false, reason: lastLine(r.err) };
  return { ok: true, pruned: `${r.out}\n${r.err}`.split(/\r?\n/).filter((l) => /^Removing /i.test(l)).map((l) => l.replace(/^Removing\s+/i, "")) };
}

/** P-COORD.1 (ADR-0785): the commit a worktree's HEAD points at, or null when git cannot say. A coordinator's
 *  worker records it right after its worktree is made: that commit is the base its branch is measured from. */
export async function worktreeHead(path: string): Promise<string | null> {
  const head = await git(path, ["rev-parse", "--verify", "--quiet", "HEAD"]);
  return head.ok && /^[0-9a-f]{40,64}$/.test(head.out) ? head.out : null;
}

/** P-COORD.1: what a worker's branch holds against `base`, counted the way a reviewer merging it would. */
export interface WorktreeDiffstat {
  /** Whether the worktree folder is still there (a closed one is measured from its branch alone). */
  exists: boolean;
  /** Commits on the branch since `base`. */
  commitsAhead: number;
  /** Tracked files changed since `base`, committed or not (numstat; binary files count as files only). */
  files: number;
  insertions: number;
  deletions: number;
  /** New files not yet added to git (ignored files are not work). */
  untracked: number;
}

/** P-COORD.1: the branch's diffstat against `base`. A live worktree counts its working tree too, since a worker
 *  that has not committed yet still has work; a removed one is measured branch against base. Read-only: nothing
 *  here commits, merges or touches the branch. */
export async function worktreeDiffstat(wt: { root: string; path: string; branch: string }, base: string): Promise<{ ok: true; stat: WorktreeDiffstat } | { ok: false; reason: string }> {
  const exists = existsSync(wt.path);
  const dir = exists ? wt.path : wt.root;
  const tip = exists ? "HEAD" : wt.branch;
  const [ahead, numstat, others] = await Promise.all([
    git(dir, ["rev-list", "--count", `${base}..${tip}`]),
    git(dir, ["diff", "--numstat", "--no-textconv", "--no-ext-diff", base, ...(exists ? [] : [tip])]),
    exists ? git(dir, ["ls-files", "--others", "--exclude-standard"]) : Promise.resolve({ ok: true, out: "", err: "" }),
  ]);
  const failed = [ahead, numstat, others].find((r) => !r.ok);
  if (failed) return { ok: false, reason: `git could not measure ${wt.branch}: ${failed.err.split(/\r?\n/).pop() || "unknown error"}` };
  const loc = parseNumstat(numstat.out);
  return {
    ok: true,
    stat: { exists, commitsAhead: Number(ahead.out) || 0, files: loc.files, insertions: loc.added, deletions: loc.removed, untracked: others.out ? others.out.split(/\r?\n/).filter(Boolean).length : 0 },
  };
}
