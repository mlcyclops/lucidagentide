// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/repo_collect.ts
//
// P-REPORT.9 (ADR-0162): the desktop-side collector behind the Reports panel's multi-repo option. It
// resolves the candidate repos (current workspace + recents + report-only tracked repos), lets the user
// add new ones (local path or clone URL), and - for the repos the user ticks - FETCHES each remote into a copy
// LUCID keeps (report_copy.ts: nothing in the user's repository changes), enumerates recent commits across
// branches, and (opt-in, GitHub only, when `gh` is authed) lists pull requests via the GitHub CLI.
//
// This is a FIRST-PARTY control-plane action, exactly like desktop/workspace.ts cloneRepo: server-side
// git/gh behind the loopback + token gate (dev.ts), NOT routed through the agent tool
// security gate. Git on the user's repository goes through host_git.ts (P-REPORT.12, ADR-0851): a repository
// whose settings it does not read is named in the report, and so is every part git gave no answer for. It hands raw output to the PURE harness/brief/repo_activity.ts parser/renderer.

import { existsSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { load, save } from "./settings_store.ts";
import { cloneRepo, currentWorkspace, isGitRepo, wsName } from "./workspace.ts";
import { buildRepoActivity, parseRemoteUrl, plainReason, remoteAddress, type PrStatus, type RemoteRef, type RepoActivity, type RepoGap, type RepoRaw } from "../harness/brief/repo_activity.ts";
import { emitSecurityEvent, type SecurityEventInput } from "./audit_export.ts";
import { requireProgram } from "./exe_path.ts";
import { hostGit, ownGit, type HostGitResult } from "./host_git.ts";
import { copyName, emptyRepo, fetchCopy, pruneCopies, userSettings, withCopy } from "./report_copy.ts";
import { aliasRule, branchTips, readRepoOrigin, type GitConfigEntry, type RepoOrigin } from "./repo_fs.ts";

export interface ReportRepo { path: string; name: string; isGit: boolean; remoteUrl: string; host: string; isGitHub: boolean; lastActive: number }
/** `sinceDays` (P-REPORTS.FIT1, ADR-0701): the report period; commits, the diff totals and merged PRs all
 *  cover the last `sinceDays` days (it was the last N commits, a few hours on a busy day). */
export interface CollectOptions { fetch: boolean; prs: boolean; sinceDays: number }
/** The report periods the Reports panel offers; anything else reads as the default, 7. */
export const REPORT_PERIODS = [7, 14, 30] as const;
export function reportPeriod(raw: unknown): number {
  const n = Number(raw);
  return (REPORT_PERIODS as readonly number[]).includes(n) ? n : 7;
}
const MAX_COMMITS_PER_BRANCH = 500; // counts stay true on a busy branch; the annex prints only the newest few
/** YYYY-MM-DD of the day `days` before `now` (UTC), the start of the period. */
export function periodStart(days: number, now = Date.now()): string {
  return new Date(now - days * 86_400_000).toISOString().slice(0, 10);
}
export interface RepoSelection { path: string; fetch?: boolean; prs?: boolean }

const MAX_BRANCHES = 8; // per repo, most-recently-committed first (keeps a busy monorepo bounded)
const FETCH_TIMEOUT_MS = 25_000; // network op - generous but bounded, per repo
const GIT_TIMEOUT_MS = 8_000; // local read ops

/** The report's git on the user's repository (async: Generate reads several repos while the server keeps answering).
 *  Only the repository whose top folder is `repo`. */
const userGit = (repo: string, args: string[], stdin?: string): Promise<HostGitResult> =>
  hostGit(repo, args, { timeoutMs: GIT_TIMEOUT_MS, top: true, stdin, env: { GIT_OPTIONAL_LOCKS: "0" } });

/** Why git gave no usable answer, in one line, or null when it did. An address in it is `shown`, the origin's. */
function whyNot(r: HostGitResult, shown = ""): string | null {
  if (r.ok && !r.capped) return null;
  if (r.refusedKey) return `its git settings name ${r.refusedKey}`;
  if (r.capped) return "the answer was too long";
  return plainReason(r.err, shown);
}

// ── report-target repos (union of workspace ∪ recents ∪ the report-only list) ────────────────────────
/** The de-duplicated, still-existing set of repos the user can include in a report. `reportRepos` are
 *  tracked for reporting WITHOUT being opened as the active workspace (so listing one never restarts omp). */
export function reportRepoPaths(): string[] {
  const s = load();
  const all = [currentWorkspace(), ...(s.recentWorkspaces ?? []), ...(s.reportRepos ?? [])];
  const seen = new Set<string>();
  const out: string[] = [];
  for (const p of all) {
    const k = p.replace(/[\\/]+$/, "");
    if (!k || seen.has(k) || !existsSync(p)) continue;
    seen.add(k);
    out.push(p);
  }
  return out;
}

export async function listReportRepos(): Promise<ReportRepo[]> {
  return Promise.all(reportRepoPaths().map(async (path) => {
    const git = isGitRepo(path);
    const origin = git ? await readRepoOrigin(path) : null;
    const url = remoteAddress(origin?.url ?? "").shown;
    const lastActive = origin ? await lastCommitEpoch(path, origin) : 0;
    const ref = parseRemoteUrl(url);
    return { path, name: wsName(path), isGit: git, remoteUrl: url, host: ref.host, isGitHub: ref.isGitHub, lastActive };
  }));
}

/** Unix time (secs) of the repo's most recent commit on any branch; 0 if unknown. Feeds the "Recent" sort. The picker
 *  asks for a dozen repos at once, so the branch tips come from the ref files and one git call per repo dates them,
 *  reading the commits through an empty repository of LUCID's: the repo's own config is never read. The two storage
 *  formats that cannot be read that way go through host git. */
async function lastCommitEpoch(repo: string, origin: RepoOrigin): Promise<number> {
  if (origin.reftable || origin.sha256) return Math.max(0, ...(await readBranches((args, stdin) => userGit(repo, args, stdin), ["refs/heads", "refs/remotes"])).refs.map((r) => r.date));
  const tips = await branchTips(origin.common);
  if (!tips.length) return 0;
  let empty: string;
  try { empty = emptyRepo(); } catch { return 0; } // no folder to make it in
  const newest = await ownGit(empty, ["rev-list", "--no-walk=sorted", "--ignore-missing", "--timestamp", "--max-count=1", "--stdin"],
    { objects: join(origin.common, "objects"), stdin: `${tips.join("\n")}\n`, timeoutMs: GIT_TIMEOUT_MS });
  return Number.parseInt(newest.out, 10) || 0;
}

// ── gh auth availability (cached 60s; a spawn per poll would be wasteful) ─────────────────────────────
// ASYNC so the request handler never blocks the Bun.serve event loop on the gh spawn (a blocking
// spawnSync here starved /api/report/repos behind the boot-time poll storm and the picker hung).
let ghCache: { at: number; ok: boolean } | null = null;
export async function ghAvailable(): Promise<boolean> {
  const now = Date.now();
  if (ghCache && now - ghCache.at < 60_000) return ghCache.ok;
  let ok = false;
  try {
    const p = Bun.spawn([requireProgram("gh"), "auth", "status"], { stdout: "ignore", stderr: "ignore" });
    const timer = setTimeout(() => { try { p.kill(); } catch { /* already exited */ } }, 6_000);
    ok = (await p.exited) === 0;
    clearTimeout(timer);
  } catch { ok = false; }
  ghCache = { at: now, ok };
  return ok;
}

// ── add a report-target repo (local path, or clone a URL) - persisted, workspace UNCHANGED ────────────
export async function addReportRepo(input: { path?: string; url?: string }): Promise<{ ok: boolean; error?: string }> {
  const url = String(input.url ?? "").trim();
  const path = String(input.path ?? "").trim();
  let target = "";
  if (url) {
    const r = await cloneRepo(url); // reuses ~/.omp/lucid-workspaces + git clone (already a first-party op)
    if (!r.ok || !r.path) return { ok: false, error: r.error || "clone failed" };
    target = r.path;
  } else if (path) {
    if (!existsSync(path)) return { ok: false, error: "That path does not exist." };
    if (!isGitRepo(path)) return { ok: false, error: "That folder is not a git repository." };
    target = path;
  } else {
    return { ok: false, error: "Enter a local repo path or a clone URL." };
  }
  const s = load();
  const norm = target.replace(/[\\/]+$/, "");
  s.reportRepos = [target, ...(s.reportRepos ?? []).filter((p) => p.replace(/[\\/]+$/, "") !== norm)].slice(0, 20);
  save(s);
  return { ok: true };
}

// ── the read-only collection itself ──────────────────────────────────────────────────────────────────
interface BranchRef { name: string; remote: boolean; date: number; id: string }
type GitRead = (args: string[], stdin?: string) => Promise<HostGitResult>;
interface Branches {
  /** Local branches by their name, the origin's as `origin/<name>`. */
  refs: BranchRef[];
  /** The newest commit of every branch, other remotes' too, that git has. */
  tips: string[];
  /** The branches whose newest commit git does not have. */
  lost: BranchRef[];
  why?: { what: string; text: string };
}
/** The branches under `where`. Names first and dates second, so a branch whose commit is missing costs only itself. */
async function readBranches(git: GitRead, where: string[]): Promise<Branches> {
  const listed = await git(["for-each-ref", "--format=%(objectname) %(refname)", ...where]);
  const why = whyNot(listed);
  if (why) return { refs: [], tips: [], lost: [], why: { what: "the branches", text: why } };
  const rows = [...listed.out.matchAll(/^([0-9a-f]{40,64}) refs\/(heads|remotes)\/(.+)$/gm)];
  if (!rows.length) return { refs: [], tips: [], lost: [] };
  const dated = await git(["rev-list", "--no-walk=unsorted", "--ignore-missing", "--timestamp", "--stdin"], rows.map((r) => `${r[1]}\n`).join(""));
  const undated = whyNot(dated);
  const dates = new Map((undated ? "" : dated.out).split("\n").map((l) => l.split(" ")).map(([at, id]) => [id ?? "", Number(at)]));
  const all = rows
    // the origin's HEAD is a second name of its default branch, not a branch
    .filter(([, , kind, name]) => kind === "heads" || (name!.startsWith("origin/") && name !== "origin/HEAD"))
    .map(([, id, kind, name]): BranchRef => ({ name: name!, remote: kind === "remotes", date: dates.get(id!) ?? 0, id: id! }));
  if (undated) return { refs: all, tips: [], lost: [], why: { what: "the dates of the branches", text: undated } };
  return { refs: all.filter((r) => dates.has(r.id)), tips: rows.map((r) => r[1]!).filter((id) => dates.has(id)), lost: all.filter((r) => !dates.has(r.id)) };
}

/** What the report says about branches it could not read. */
function branchGaps(b: Branches, of = ""): RepoGap[] {
  const gaps: RepoGap[] = b.why ? [{ what: "branches", text: `${b.why.what}${of}: ${b.why.text}` }] : [];
  for (const r of b.lost.slice(0, MAX_BRANCHES)) gaps.push({ what: "branches", text: `the branch ${r.name}: its newest commit is missing` });
  if (b.lost.length > MAX_BRANCHES) gaps.push({ what: "branches", text: `${b.lost.length - MAX_BRANCHES} more branches: their newest commits are missing` });
  return gaps;
}

/** The branches the report lists: newest first, at most MAX_BRANCHES, an origin branch left out when the local branch
 *  of that name is the same commit or newer. */
function pickBranches(refs: BranchRef[]): BranchRef[] {
  const local = new Map(refs.filter((r) => !r.remote).map((r) => [r.name, r]));
  return refs
    .filter((r) => { const l = r.remote ? local.get(r.name.slice("origin/".length)) : undefined; return !l || (l.id !== r.id && l.date <= r.date); })
    .sort((a, b) => b.date - a.date).slice(0, MAX_BRANCHES);
}

/** The period's log of each branch, by its commit id (a branch name never stands where git reads an option). */
async function branchLogs(git: GitRead, branches: BranchRef[], since: string, gaps: RepoGap[]): Promise<RepoRaw["branchLogs"]> {
  const logs = await Promise.all(branches.map(async ({ name, remote, id }) => {
    const r = await git(["log", `--since=${since}`, "-n", String(MAX_COMMITS_PER_BRANCH), "--no-show-signature", "--pretty=format:%h%x1f%an%x1f%ad%x1f%s", "--date=short", id, "--"]);
    const why = whyNot(r);
    if (why) gaps.push({ what: "log", text: `the log of ${name}: ${why}` });
    return { branch: name, remote, log: why ? "" : r.out };
  }));
  return logs.filter((l) => l.log.trim());
}

/** The diff of the period on the checked-out branch: from its last commit before `since` (or, when the whole
 *  history is newer, the empty tree) to HEAD. `why`: git gave no answer, so the totals are unknown. */
export async function windowDiff(repo: string, since: string): Promise<{ numstat: string; nameStatus: string; why?: string }> {
  const none = { numstat: "", nameStatus: "" };
  const head = await userGit(repo, ["rev-parse", "--verify", "-q", "HEAD"]);
  if (head.code === 1 && !head.err) return none; // no commit yet
  const before = head.ok ? await userGit(repo, ["rev-list", "-1", `--before=${since}`, "HEAD", "--"]) : head;
  const bad = whyNot(before);
  if (bad) return { ...none, why: bad };
  const emptyTree = head.out.trim().length === 64 ? "6ef19b41225c5369f1c104d45d8d85efa9b057b53b14b4b9b939dd74decc5321" : "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
  const base = before.out.trim() || emptyTree;
  const [ns, nst] = await Promise.all(["--numstat", "--name-status"].map((how) => userGit(repo, ["diff", "--no-ext-diff", "--no-textconv", how, base, "HEAD", "--"])));
  const why = whyNot(ns!) ?? whyNot(nst!);
  return why ? { ...none, why } : { numstat: ns!.out, nameStatus: nst!.out };
}

/** Run `gh` in `cwd` non-blocking (async), timeout-bounded. gh is named by its absolute PATH location
 *  (P-SEC.SPAWNPATH1, ADR-0833), never bare, so a folder anything may have written to cannot supply it. */
export async function ghOut(cwd: string, args: string[]): Promise<{ ok: boolean; out: string }> {
  try {
    const p = Bun.spawn([requireProgram("gh"), ...args], { cwd, stdout: "pipe", stderr: "ignore" });
    const timer = setTimeout(() => { try { p.kill(); } catch { /* already exited */ } }, FETCH_TIMEOUT_MS);
    const [out, code] = await Promise.all([new Response(p.stdout).text(), p.exited]);
    clearTimeout(timer);
    return { ok: code === 0, out };
  } catch { return { ok: false, out: "" }; }
}

/** The list in a `gh ... --json` answer, or null when gh failed or its answer is not a list. */
function ghList(r: { ok: boolean; out: string }): unknown[] | null {
  if (!r.ok) return null;
  try { const v: unknown = JSON.parse(r.out); return Array.isArray(v) ? v : null; } catch { return null; }
}

async function collectPrs(ref: RemoteRef, wantPrs: boolean, since: string): Promise<{ prJson?: string; prStatus: PrStatus }> {
  if (!wantPrs) return { prStatus: "skipped-off" };
  // gh is told which repository it is about, from the parsed origin, and runs in a folder that is no repository.
  const plain = /^[A-Za-z0-9_.-]+$/;
  if (!ref.isGitHub || !plain.test(ref.owner) || !plain.test(ref.repo)) return { prStatus: "skipped-nonhub" };
  if (!(await ghAvailable())) return { prStatus: "skipped-unauthed" };
  const host = /^(ssh|www)\.github\.com$/.test(ref.host) ? "github.com" : ref.host; // ssh over port 443 has its own name
  const list = ["pr", "list", "-R", `${host}/${ref.owner}/${ref.repo}`, "--json", "number,title,author,state,url,updatedAt,mergedAt"];
  // Open PRs + every PR merged in the period (P-REPORTS.FIT1: it was the newest 10, whatever their date).
  const [open, merged] = (await Promise.all([
    ghOut(tmpdir(), [...list, "--state", "open", "--limit", "30"]),
    ghOut(tmpdir(), [...list, "--state", "merged", "--search", `merged:>=${since}`, "--limit", "100"]),
  ])).map(ghList);
  if (!open || !merged) return { prStatus: "error" };
  return { prJson: JSON.stringify([...open, ...merged]), prStatus: "ok" };
}

// ── P-REPORT.10 (ADR-0164): audit every first-party network reach-out ─────────────────────────────────
// The report collector reaches out to the network on the user's behalf (git fetch of a remote; gh PR
// list) as a FIRST-PARTY control-plane action - deliberately NOT routed through the agent tool security
// gate (see the file header). That left those reach-outs invisible to the audit trail. Each ACTUAL
// reach-out now emits a canonical desktop SecurityEvent (audit_export.ts / ADR-0069) into the same
// OCSF/SIEM stream as gate decisions: category "egress", decision "allow" (a permitted first-party op),
// severity "info". Metadata ONLY - the reason carries the remote HOST (credential-free; parseRemoteUrl
// strips any user:token@ userinfo), never the raw URL. Reuses the existing SecurityEvent seam, so it adds
// NO contracts.ts EventName values (invariant #8), matching the P-SANDBOX.1 precedent.
//
// PURE + total: given what the collector already knows after a reach-out (was a fetch attempted, did it
// succeed, and the PR-list outcome), it returns the 0-2 events to emit. A SKIPPED PR list (non-GitHub /
// unauthed / off) performed NO reach-out, so it emits nothing - the audit reflects reality.
export interface ReachoutOutcome { fetched: boolean; fetchOk: boolean; prStatus: PrStatus }
export function reachoutAuditEvents(ref: RemoteRef, o: ReachoutOutcome): SecurityEventInput[] {
  const events: SecurityEventInput[] = [];
  if (o.fetched) {
    const target = ref.host || "(local/unparsed remote)";
    events.push({ category: "egress", type: "report_fetch", decision: "allow", severity: "info", tool: "git", reason: `report: git fetch ${target} (${o.fetchOk ? "ok" : "failed"})` });
  }
  // A gh PR list only reaches out when it actually ran: "ok" = succeeded, "error" = ran-but-failed. The
  // skipped-* statuses never spawned gh (no egress), so they emit nothing.
  if (o.prStatus === "ok" || o.prStatus === "error") {
    events.push({ category: "egress", type: "report_pr_list", decision: "allow", severity: "info", tool: "gh", reason: `report: gh pr list ${ref.host || "github.com"} (${o.prStatus === "ok" ? "ok" : "failed"})` });
  }
  return events;
}

/** PURE: is the login that the insteadOf text `base` adds to `address` for a host `base` does not name in full? Also when
 *  `base` ends inside the login, before any host. */
export function loginForOtherHost(base: string, address: string): boolean {
  const authority = (u: string): string => /^https:\/\/([^/?#\\]*)/i.exec(u.trim())?.[1] ?? "";
  const host = (a: string): string => a.slice(a.lastIndexOf("@") + 1).toLowerCase().replace(/:(443)?$/, "");
  const named = authority(base), whole = authority(address), at = whole.lastIndexOf("@");
  return !!named && at >= 0 && (at >= named.length || host(whole) !== host(named));
}

/** The origin with the user's insteadOf applied, as remoteAddress reads it. A login the insteadOf adds is for the host
 *  it names, so the address is not fetched (`otherHost`) when the origin's own text makes it another one. */
function originAddress(rawUrl: string, user: GitConfigEntry[]): { shown: string; address: string | null; otherHost: boolean } {
  const rule = aliasRule(rawUrl, user, "insteadof");
  const at = remoteAddress(rule ? rule.base + rawUrl.slice(rule.len) : rawUrl);
  const otherHost = !!rule && !!at.address && loginForOtherHost(rule.base, at.address);
  return { shown: at.shown, address: otherHost ? null : at.address, otherHost };
}

/** One repository's activity. `audit` hears of each network reach-out it made. */
async function collectOne(s: RepoSelection, opts: CollectOptions, since: string, audit: (ref: RemoteRef, o: ReachoutOutcome) => void): Promise<RepoActivity> {
  const repo = s.path;
  const base = { label: wsName(repo), path: repo, remoteUrl: "", fetchOk: false, branchLogs: [], numstat: "", nameStatus: "", prStatus: "skipped-off" as PrStatus };
  const notRead = (why: string): RepoActivity => buildRepoActivity({ ...base, notRead: why });
  if (!existsSync(repo) || !isGitRepo(repo)) return notRead("not a git repository");
  // 1) the user's own branches. The first call also decides whether host git reads this repository at all.
  const mine: GitRead = (args, stdin) => userGit(repo, args, stdin);
  const [own, origin, settings] = await Promise.all([readBranches(mine, ["refs/heads", "refs/remotes"]), readRepoOrigin(repo), userSettings(repo, GIT_TIMEOUT_MS)]);
  if (own.why && !own.refs.length) return notRead(own.why.text);
  if (!origin) return notRead("its git settings could not be read");
  const user = settings ?? [];
  const { shown, address, otherHost } = originAddress(origin.rawUrl, user);
  const ref = parseRemoteUrl(shown);
  const gaps: RepoGap[] = [];
  const diff = windowDiff(repo, since);

  // 2) the origin's branches: fetched into LUCID's copy (opt-in), else as the user last fetched them
  let fetchOk = true, fetchReason: string | undefined;
  let logs: RepoRaw["branchLogs"] | null = null;
  const wanted = s.fetch ?? opts.fetch;
  // The fetch runs with the user's own proxy, address and transfer settings, or not at all.
  const fetched = wanted && !!address && !!settings;
  if (fetched) {
    logs = await withCopy(copyName(repo, origin.sha256), async (dir) => {
      const f = await fetchCopy(dir, origin, address, user, own.tips, FETCH_TIMEOUT_MS);
      fetchOk = f.ok;
      if (!f.ok) { fetchReason = whyNot(f, shown) ?? "git fetch failed"; return null; }
      const objects = origin.partial ? undefined : join(origin.common, "objects");
      const theirs: GitRead = (args, stdin) => ownGit(dir, args, { objects, stdin, timeoutMs: GIT_TIMEOUT_MS });
      const remote = await readBranches(theirs, ["refs/remotes/origin"]);
      gaps.push(...branchGaps({ ...own, lost: own.lost.filter((r) => !r.remote) }), ...branchGaps(remote, " of origin"));
      const picked = pickBranches([...own.refs.filter((r) => !r.remote), ...remote.refs]);
      const [a, b] = await Promise.all([branchLogs(mine, picked.filter((r) => !r.remote), since, gaps), branchLogs(theirs, picked.filter((r) => r.remote), since, gaps)]);
      return picked.flatMap((r) => [...a, ...b].filter((l) => l.branch === r.name && l.remote === r.remote));
    }).catch((e: unknown) => { fetchOk = false; fetchReason = `LUCID could not keep its copy: ${String((e as Error)?.message ?? e).slice(0, 120)}`; return null; });
  } else if (!origin.rawUrl) {
    fetchOk = false; fetchReason = "no remote configured";
  } else if (wanted && !settings) {
    fetchOk = false; fetchReason = "not fetched: git gave no answer about your own git settings";
  } else if (!address && wanted) {
    fetchOk = false;
    fetchReason = otherHost ? "the login your insteadOf setting adds is not for this host" : "only https and ssh addresses are fetched, without % in the login or host";
  }
  if (!logs) {
    gaps.push(...branchGaps(own));
    logs = await branchLogs(mine, pickBranches(own.refs), since, gaps);
  }

  // 3) the line totals, 4) pull requests (opt-in, GitHub + gh-authed)
  const { numstat, nameStatus, why } = await diff;
  if (why) gaps.push({ what: "diff", text: `the line totals: ${why}` });
  const { prJson, prStatus } = await collectPrs(ref, s.prs ?? opts.prs, since);
  audit(ref, { fetched, fetchOk, prStatus });
  return buildRepoActivity({ ...base, remoteUrl: shown, fetchOk, fetchReason, branchLogs: logs, numstat, nameStatus, prJson, prStatus, gaps });
}

/** Collect (read-only) activity for each selected repo. Fail-soft per repo: a fetch failure still yields
 *  local history (flagged); a repo git does not read contributes an entry that says why, never an empty one.
 *  `emit` (default the real SecurityEvent dispatcher) audits each network reach-out; injectable for tests. */
export async function collectRepoActivity(sel: RepoSelection[], opts: CollectOptions, emit: (e: SecurityEventInput) => void = emitSecurityEvent): Promise<RepoActivity[]> {
  const since = periodStart(reportPeriod(opts.sinceDays));
  pruneCopies(new Set([...reportRepoPaths(), ...sel.map((s) => s.path)].flatMap((p) => [copyName(p, false), copyName(p, true)])));
  const out: RepoActivity[] = [];
  // P-REPORT.10 (ADR-0164): audit the actual network reach-outs each repo triggered (fetch / gh PR list).
  for (const s of sel) out.push(await collectOne(s, opts, since, (ref, o) => { for (const ev of reachoutAuditEvents(ref, o)) emit(ev); }));
  return out;
}
