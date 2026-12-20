// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/issue_routes.ts - P-ISSUE.1 (ADR-0784): the engine side of the Issues panel. dev.ts chains it after the
// other module routes:
//   const ir = await handleIssueRoutes(req, p, issueDeps); if (ir) return ir;
//
//   GET  /api/issues?source=github|linear&state=open|closed|all&mine=1&team=<id>  -> IssueListReply
//   POST /api/issues/prepare      { source, kind, id }               -> { key, mapKey, name, branch, cwd, prompt }
//   POST /api/issues/link         { mapKey, laneId, name, branch }   -> { linked: true }
//   POST /api/issues/linear/key   { key }                            -> { viewer }
//   POST /api/issues/linear/forget {}                                -> { forgotten: boolean }
//
// UI token only, header only (none of these paths is in AGENT_ROUTES or QUERY_TOKEN_ROUTES, and the header is
// re-checked here). GitHub is read through the user's own GitHub CLI sign-in (`gh`), for the repo the workspace's
// `origin` remote names (git_url.ts). Linear is read with a personal API key the user pastes once; it lives in the
// engine's OS vault (vault_store.ts, ref `linear:apikey`), never in settings, and never leaves the engine: no reply,
// log line or event carries it. Every outbound request is one egress SecurityEvent, host only.
//
// Unconfigured is a STATE, not an error: no `gh`, `gh` signed out, a workspace without a GitHub remote, and no
// Linear key each answer `status` plus a plain message the panel shows in place of the list.
//
// Start lane is two calls so the lane's first turn streams into its Fleet card like any other: `prepare` re-reads
// the ticket from the tracker (never trusting text the renderer holds), scans it (fail-closed) and returns the
// lane name, branch and fenced prompt; the renderer spawns through /api/fleet/spawn with the worktree option and
// that branch, then `link` records which lane works on which issue (issue-lanes.json under the data root).

import { mkdirSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { writeAtomic } from "./atomic_file.ts";
import { emitSecurityEvent, type SecurityEventInput } from "./audit_export.ts";
import { isSafeBranchName, parseGitRemote } from "./git_url.ts";
import { hostGit } from "./host_git.ts";
import {
  buildIssuePrompt, GH_LIST_FIELDS, GH_VIEW_FIELDS, ISSUE_STATES, issueBranch, issueLaneName, LINEAR_ENDPOINT, LINEAR_VIEWER_QUERY,
  linearIssueQuery, linearIssuesQuery, parseGhList, parseGhView, parseLinearIssue, parseLinearIssues, parseLinearViewer,
  type IssueDetail, type IssueItem, type IssueKind, type IssueListReply, type IssueScan, type IssueSourceStatus, type IssueStartPlan, type IssueStateFilter,
} from "./issue_tracker.ts";
import { tokenValid } from "./origin_guard.ts";
import { featureAllowed, type FeatureVerdict, type RegulatedFeature } from "./regulated_policy.ts";
import { vaultDelete, vaultGet, vaultPut } from "./vault_store.ts";
import { programPath } from "./exe_path.ts";

export const ISSUE_ROUTES: readonly string[] = ["/api/issues", "/api/issues/prepare", "/api/issues/link", "/api/issues/linear/key", "/api/issues/linear/forget"];
export const LINEAR_KEY_REF = "linear:apikey";
const MAX_BODY = 16 * 1024;
const GH_TIMEOUT_MS = 20_000;
const LINEAR_TIMEOUT_MS = 15_000;
const MAX_LINKS = 500;

export interface GhResult { missing: boolean; code: number; out: string; err: string }
export type GhRunner = (args: string[]) => Promise<GhResult>;

export interface IssueRouteDeps {
  /** The engine's UI token (dev.ts TOKEN). */
  uiToken: string;
  /** The folder the main session works in; its `origin` names the GitHub repo and lanes start from it. */
  workspace: () => string;
  /** Where issue-lanes.json lives (the engine data root). */
  dataRoot: string;
  /** The fail-closed ticket scan (dev.ts: scanAndDecide over the agent scanner). */
  scan: IssueScan;
  /** The fleet's lanes right now, so a remembered lane reads as live or gone. */
  lanes: () => Promise<{ id: string }[]>;
  /** Seams for tests; the defaults are the real gh, git, fetch, vault and audit log. */
  gh?: GhRunner;
  originUrl?: (cwd: string) => Promise<string>;
  fetchImpl?: typeof fetch;
  vault?: { get(): string | undefined; put(key: string): void; del(): boolean };
  emit?: (e: SecurityEventInput) => void;
  /** The regulated feature gate (default featureAllowed, which logs each refusal): "github" before any gh call,
   *  "linear" before any Linear request. */
  policy?: (feature: RegulatedFeature, tool: string, target?: { host: string | null }) => FeatureVerdict;
}

/** The gate's refusal as the panel's text for that source, or null when the source may be reached. */
function gateRefusal(d: IssueRouteDeps, feature: "github" | "linear", tool: string, host: string): string | null {
  const v = (d.policy ?? featureAllowed)(feature, tool, { host });
  return v.allowed ? null : `${feature === "github" ? "GitHub" : "Linear"} is turned off here: ${v.reason}`;
}
const LINEAR_HOST = "api.linear.app";

// ── edges ──────────────────────────────────────────────────────────────────────────────────────────────

/** The user's own GitHub CLI. `missing` when there is no `gh` to run (Bun.spawn throws for an unknown program). */
const runGh: GhRunner = async (args) => {
  let started = false;
  try {
    // stdin ignored and no TTY: gh never prompts. Same spawn as repo_probe.ts ghRepos (PATH resolves `gh`).
    // #885: gh by its absolute PATH location, never a bare name a folder could supply.
    const gh = programPath("gh");
    if (!gh) return { missing: true, code: -1, out: "", err: "" };
    const p = Bun.spawn([gh, ...args], { cwd: tmpdir(), stdin: "ignore", stdout: "pipe", stderr: "pipe", windowsHide: true });
    started = true;
    const timer = setTimeout(() => { try { p.kill(); } catch { /* already exited */ } }, GH_TIMEOUT_MS);
    const [out, err, code] = await Promise.all([new Response(p.stdout).text(), new Response(p.stderr).text(), p.exited]);
    clearTimeout(timer);
    return { missing: false, code, out, err };
  } catch (e) {
    return started ? { missing: false, code: -1, out: "", err: e instanceof Error ? e.message : String(e) } : { missing: true, code: -1, out: "", err: "" };
  }
};

/** The workspace's `origin` URL, or "". The workspace is agent-writable, so the read goes through host_git.ts: a
 *  repository whose config the agent's git broker would refuse has no origin here. */
async function gitOrigin(cwd: string): Promise<string> {
  const r = await hostGit(cwd, ["remote", "get-url", "origin"], { timeoutMs: 8_000 });
  return r.code === 0 ? r.out.trim() : "";
}

const realVault = {
  get: () => vaultGet(LINEAR_KEY_REF),
  put: (key: string) => { vaultPut({ ref: LINEAR_KEY_REF, value: key, kind: "apikey", label: "Linear API key", source: "typed" }); },
  del: () => vaultDelete(LINEAR_KEY_REF),
};

/** The last meaningful line of a tool's stderr, clamped: enough to say why, never a wall of text. */
function lastLine(s: string): string {
  return s.split(/\r?\n/).map((l) => l.trim()).filter(Boolean).pop()?.slice(0, 200) ?? "";
}

// ── issue-to-lane links ────────────────────────────────────────────────────────────────────────────────

export interface IssueLaneLink { laneId: string; name: string; branch: string; at: number }
const MAP_KEY_RE = /^(github:[a-z0-9._/-]{1,200}:(issue|pr):\d{1,9}|linear:[A-Za-z0-9-]{1,80})$/;
const LANE_ID_RE = /^[A-Za-z0-9_-]{1,80}$/;

/** issue-lanes.json: `{ v: 1, links: { [mapKey]: IssueLaneLink } }`. A missing or unreadable file is no links. */
export function readIssueLinks(dataRoot: string): Record<string, IssueLaneLink> {
  try {
    const raw: unknown = JSON.parse(readFileSync(join(dataRoot, "issue-lanes.json"), "utf8"));
    const links = raw && typeof raw === "object" && "links" in raw ? raw.links : null;
    if (!links || typeof links !== "object") return {};
    const out: Record<string, IssueLaneLink> = {};
    for (const [k, v] of Object.entries(links)) {
      const l = v && typeof v === "object" ? (v as Record<string, unknown>) : null;
      if (!l || !MAP_KEY_RE.test(k) || typeof l.laneId !== "string" || !LANE_ID_RE.test(l.laneId) || !isSafeBranchName(l.branch)) continue;
      out[k] = { laneId: l.laneId, name: typeof l.name === "string" ? l.name.slice(0, 80) : "", branch: l.branch, at: typeof l.at === "number" ? l.at : 0 };
    }
    return out;
  } catch { return {}; }
}

/** Remember that `mapKey` is worked on by a lane. The newest MAX_LINKS links are kept. */
export function writeIssueLink(dataRoot: string, mapKey: string, link: IssueLaneLink): void {
  const all = { ...readIssueLinks(dataRoot), [mapKey]: link };
  const kept = Object.entries(all).sort((a, b) => b[1].at - a[1].at).slice(0, MAX_LINKS);
  mkdirSync(dataRoot, { recursive: true });
  writeAtomic(join(dataRoot, "issue-lanes.json"), JSON.stringify({ v: 1, links: Object.fromEntries(kept) }, null, 2));
}

// ── GitHub ─────────────────────────────────────────────────────────────────────────────────────────────

const GH_INSTALL = "The GitHub CLI (gh) is not installed, so GitHub issues cannot be listed. Install it from cli.github.com, run gh auth login, then press Refresh.";
type GhRepo = { ok: true; slug: string; label: string; host: string } | { ok: false; status: IssueSourceStatus; message: string };

/** The workspace's GitHub repo and a signed-in gh, or the configuration state that stops the listing. */
async function githubRepo(d: IssueRouteDeps): Promise<GhRepo> {
  const remote = parseGitRemote(await (d.originUrl ?? gitOrigin)(d.workspace()));
  if (!remote || remote.provider !== "github" || !remote.owner) {
    return { ok: false, status: "no-repo", message: "This workspace has no GitHub origin remote, so there are no GitHub issues to list. Open a folder cloned from GitHub to see its issues and pull requests." };
  }
  const label = `${remote.owner}/${remote.repo}`;
  // Every gh call below follows this answer, so a refusal starts no gh process. gh's API host for github.com is
  // api.github.com; an enterprise remote is reached at its own host.
  const blocked = gateRefusal(d, "github", "issues.gh", remote.host === "github.com" ? "api.github.com" : remote.host);
  if (blocked) return { ok: false, status: "blocked", message: blocked };
  const auth = await (d.gh ?? runGh)(["auth", "status", "--hostname", remote.host]);
  if (auth.missing) return { ok: false, status: "no-gh", message: GH_INSTALL };
  if (auth.code !== 0) return { ok: false, status: "no-auth", message: `The GitHub CLI is not signed in to ${remote.host}. Run gh auth login in a terminal, then press Refresh.` };
  return { ok: true, slug: remote.host === "github.com" ? label : `${remote.host}/${label}`, label, host: remote.host };
}

async function listGithub(d: IssueRouteDeps, state: IssueStateFilter, mine: boolean): Promise<IssueListReply> {
  const repo = await githubRepo(d);
  if (!repo.ok) return { source: "github", status: repo.status, message: repo.message, items: [] };
  const gh = d.gh ?? runGh;
  const run = (kind: IssueKind) => gh([kind, "list", "--repo", repo.slug, "--state", state, "--limit", "50", "--json", GH_LIST_FIELDS[kind], ...(mine ? ["--assignee", "@me"] : [])]);
  const [issues, prs] = await Promise.all([run("issue"), run("pr")]);
  (d.emit ?? emitSecurityEvent)({ category: "egress", type: "issue_list", decision: "allow", severity: "info", tool: "gh", reason: `Issues panel: gh issue list and gh pr list ${repo.host} (${issues.code === 0 && prs.code === 0 ? "ok" : "failed"})` });
  const failed = [issues, prs].find((r) => r.missing || r.code !== 0);
  if (failed) return { source: "github", status: failed.missing ? "no-gh" : "error", repo: repo.label, message: failed.missing ? GH_INSTALL : `The GitHub CLI could not list ${repo.label}: ${lastLine(failed.err) || "no reason given"}.`, items: [] };
  const parse = (r: GhResult, kind: IssueKind): IssueItem[] => { try { return parseGhList(JSON.parse(r.out), kind, repo.label); } catch { return []; } };
  const items = [...parse(issues, "issue"), ...parse(prs, "pr")].sort((a, b) => b.updatedAt - a.updatedAt);
  return { source: "github", status: "ready", repo: repo.label, items };
}

async function githubDetail(d: IssueRouteDeps, kind: IssueKind, id: string): Promise<{ ok: true; issue: IssueDetail } | { ok: false; error: string }> {
  const repo = await githubRepo(d);
  if (!repo.ok) return { ok: false, error: repo.message };
  const r = await (d.gh ?? runGh)([kind, "view", id, "--repo", repo.slug, "--json", GH_VIEW_FIELDS[kind]]);
  (d.emit ?? emitSecurityEvent)({ category: "egress", type: "issue_read", decision: "allow", severity: "info", tool: "gh", reason: `Issues panel: gh ${kind} view ${repo.host} (${r.code === 0 ? "ok" : "failed"})` });
  if (r.missing) return { ok: false, error: GH_INSTALL };
  if (r.code !== 0) return { ok: false, error: `The GitHub CLI could not read ${kind === "pr" ? "pull request" : "issue"} #${id}: ${lastLine(r.err) || "no reason given"}.` };
  let parsed: IssueDetail | null = null;
  try { parsed = parseGhView(JSON.parse(r.out), kind, repo.label); } catch { parsed = null; }
  return parsed ? { ok: true, issue: parsed } : { ok: false, error: `The GitHub CLI's answer for #${id} could not be read.` };
}

// ── Linear ─────────────────────────────────────────────────────────────────────────────────────────────

const NO_KEY = "Linear is not connected. Paste a personal API key from Linear (Settings, Security & access) to list your Linear issues. The key is kept in the OS-encrypted LUCID vault, never in settings.";

/** One GraphQL request with the key. The key travels only in this request's Authorization header. */
async function linear(d: IssueRouteDeps, key: string, body: { query: string; variables?: Record<string, unknown> }, what: string): Promise<{ ok: true; json: unknown } | { ok: false; error: string }> {
  let answered = false;
  try {
    const res = await (d.fetchImpl ?? fetch)(LINEAR_ENDPOINT, {
      method: "POST", headers: { Authorization: key, "Content-Type": "application/json" }, body: JSON.stringify(body), signal: AbortSignal.timeout(LINEAR_TIMEOUT_MS),
      // #885: never follow a redirect: the request carries the key, and a redirect could hand it to another host.
      redirect: "error",
    });
    const json: unknown = await res.json().catch(() => null);
    answered = res.ok;
    if (json === null) return { ok: false, error: res.status === 401 || res.status === 403 ? "Linear did not accept the API key. Create a new personal API key in Linear and save it again." : `Linear answered HTTP ${res.status}.` };
    return { ok: true, json };
  } catch {
    return { ok: false, error: "Linear could not be reached. Check the network connection, then press Refresh." };
  } finally {
    (d.emit ?? emitSecurityEvent)({ category: "egress", type: "issue_list", decision: "allow", severity: "info", tool: "linear-api", reason: `Issues panel: ${what} api.linear.app (${answered ? "ok" : "failed"})` });
  }
}

async function listLinear(d: IssueRouteDeps, state: IssueStateFilter, mine: boolean, team: string): Promise<IssueListReply> {
  const blocked = gateRefusal(d, "linear", "issues.linear", LINEAR_HOST);
  if (blocked) return { source: "linear", status: "blocked", message: blocked, items: [] };
  const key = (d.vault ?? realVault).get();
  if (!key) return { source: "linear", status: "no-key", message: NO_KEY, items: [] };
  const [who, list] = await Promise.all([
    linear(d, key, { query: LINEAR_VIEWER_QUERY }, "viewer"),
    linear(d, key, linearIssuesQuery({ state, mine, ...(team ? { team } : {}) }), "issues"),
  ]);
  const viewer = who.ok ? parseLinearViewer(who.json) : who;
  const items = list.ok ? parseLinearIssues(list.json) : list;
  if (!viewer.ok) return { source: "linear", status: "error", message: viewer.error, items: [] };
  if (!items.ok) return { source: "linear", status: "error", message: items.error, viewer: viewer.viewer.name, teams: viewer.viewer.teams, items: [] };
  return { source: "linear", status: "ready", viewer: viewer.viewer.name, teams: viewer.viewer.teams, items: items.items };
}

// ── routes ─────────────────────────────────────────────────────────────────────────────────────────────

const reply = (status: number, body: unknown): Response =>
  new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json; charset=utf-8", "cache-control": "no-store" } });
const ok = (data: unknown): Response => reply(200, { ok: true, data });
const fail = (status: number, error: string): Response => reply(status, { ok: false, error });

async function jsonBody(req: Request): Promise<Record<string, unknown> | null> {
  const text = await req.text().catch(() => "");
  if (text.length > MAX_BODY) return null;
  try {
    const raw: unknown = JSON.parse(text || "{}");
    return raw && typeof raw === "object" && !Array.isArray(raw) ? (raw as Record<string, unknown>) : null;
  } catch { return null; }
}

/** Attach each row's remembered lane, live when the fleet still has it. */
async function withLanes(d: IssueRouteDeps, r: IssueListReply): Promise<IssueListReply> {
  if (!r.items.length) return r;
  const links = readIssueLinks(d.dataRoot);
  const live = new Set((await d.lanes().catch(() => [])).map((l) => l.id));
  return { ...r, items: r.items.map((it) => { const l = links[it.mapKey]; return l ? { ...it, lane: { id: l.laneId, name: l.name, branch: l.branch, live: live.has(l.laneId) } } : it; }) };
}

/** Dispatch the Issues panel routes. Null for any other path. */
export async function handleIssueRoutes(req: Request, p: string, d: IssueRouteDeps): Promise<Response | null> {
  if (!ISSUE_ROUTES.includes(p)) return null;
  if (!tokenValid(req.headers.get("x-lucid-token"), d.uiToken)) return fail(403, "forbidden");
  if (p === "/api/issues") {
    if (req.method !== "GET") return fail(405, "method not allowed");
    const q = new URL(req.url).searchParams;
    const state = (ISSUE_STATES as readonly string[]).includes(q.get("state") ?? "") ? q.get("state") as IssueStateFilter : "open";
    const mine = q.get("mine") === "1";
    if (q.get("source") === "linear") return ok(await withLanes(d, await listLinear(d, state, mine, /^[A-Za-z0-9-]{1,64}$/.test(q.get("team") ?? "") ? q.get("team")! : "")));
    return ok(await withLanes(d, await listGithub(d, state, mine)));
  }
  if (req.method !== "POST") return fail(405, "method not allowed");
  const b = await jsonBody(req);
  if (!b) return fail(400, "a JSON body is required");

  if (p === "/api/issues/prepare") {
    const id = typeof b.id === "string" ? b.id : "";
    let got: { ok: true; issue: IssueDetail } | { ok: false; error: string };
    if (b.source === "github" && (b.kind === "issue" || b.kind === "pr") && /^\d{1,9}$/.test(id)) got = await githubDetail(d, b.kind, id);
    else if (b.source === "linear" && /^[A-Za-z0-9-]{1,80}$/.test(id)) {
      const blocked = gateRefusal(d, "linear", "issues.linear", LINEAR_HOST);
      if (blocked) return fail(403, blocked);
      const key = (d.vault ?? realVault).get();
      if (!key) return fail(409, NO_KEY);
      const r = await linear(d, key, linearIssueQuery(id), "issue");
      got = r.ok ? parseLinearIssue(r.json) : r;
    } else return fail(400, "not an issue this panel can start");
    if (!got.ok) return fail(502, got.error);
    const branch = issueBranch(got.issue);
    const built = await buildIssuePrompt(got.issue, branch, d.scan);
    if (!built.ok) {
      // S5 (#885): a ticket the scanner stops (or could not scan) is a security decision, so it is audited like
      // every other scanner block; the reason names the ticket, never its text.
      (d.emit ?? emitSecurityEvent)({ category: "scanner", type: "scanner_block", decision: "block", severity: "high", tool: "issues", reason: `${got.issue.key}: ${built.error}`.slice(0, 200) });
      return fail(422, built.error);
    }
    const plan: IssueStartPlan = { key: got.issue.key, mapKey: got.issue.mapKey, name: issueLaneName(got.issue), branch, cwd: d.workspace(), prompt: built.prompt };
    return ok(plan);
  }
  if (p === "/api/issues/link") {
    const mapKey = typeof b.mapKey === "string" ? b.mapKey : "";
    const laneId = typeof b.laneId === "string" ? b.laneId : "";
    if (!MAP_KEY_RE.test(mapKey) || !LANE_ID_RE.test(laneId) || !isSafeBranchName(b.branch)) return fail(400, "not an issue-to-lane link");
    try { writeIssueLink(d.dataRoot, mapKey, { laneId, name: typeof b.name === "string" ? b.name.slice(0, 80) : "", branch: b.branch, at: Date.now() }); }
    catch { return fail(500, "The engine could not save which lane works on this issue."); }
    return ok({ linked: true });
  }
  if (p === "/api/issues/linear/key") {
    const key = typeof b.key === "string" ? b.key.trim() : "";
    if (!/^[A-Za-z0-9_-]{20,200}$/.test(key)) return fail(400, "That does not look like a Linear API key. Copy the whole personal API key from Linear and paste it again.");
    const blocked = gateRefusal(d, "linear", "issues.linear", LINEAR_HOST);
    if (blocked) return fail(403, blocked);
    const r = await linear(d, key, { query: LINEAR_VIEWER_QUERY }, "viewer");
    const viewer = r.ok ? parseLinearViewer(r.json) : r;
    if (!viewer.ok) return fail(400, viewer.error);
    try { (d.vault ?? realVault).put(key); }
    catch (e) { return fail(500, `The OS vault did not keep the key, so it was not saved: ${e instanceof Error ? e.message : String(e)}`); }
    return ok({ viewer: viewer.viewer.name });
  }
  // /api/issues/linear/forget
  try { return ok({ forgotten: (d.vault ?? realVault).del() }); }
  catch (e) { return fail(500, `The OS vault could not remove the key: ${e instanceof Error ? e.message : String(e)}`); }
}
