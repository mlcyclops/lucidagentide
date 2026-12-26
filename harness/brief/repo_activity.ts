// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/brief/repo_activity.ts
//
// P-REPORT.9 (ADR-0162): a CROSS-REPO ACTIVITY annex for the engineering report. The report used to see
// only one repo's local default branch; this module renders recent commits ACROSS branches plus open /
// recently-merged pull requests for EACH selected repo, after the desktop side fetched them read-only.
//
// PURE: the caller (desktop/repo_collect.ts) runs git + gh and passes the raw output in; this module only
// parses + renders. No I/O, no Date, no spawning - so it is unit-tested with canned fixtures (the
// change_graph.ts pattern).
//
// SECURITY (CLAUDE.md invariant #5): commit subjects, PR titles, and author names are EXTERNALLY authored,
// untrusted text. `clean()` escapes HTML, links and images, strips code-fence/inline-code breakout, collapses
// newlines, and length-caps every such field before it enters the markdown; `cleanCode()` does it for a code span. The annex is shown to the user (and may flow
// to TTS / NotebookLM / the KG) as DATA, never as instructions - it carries a provenance line saying so.

import { parseGitChanges } from "./change_graph.ts";
import type { ActivityLine, EngineeringUpdate, UpdateItem } from "./engineering_update.ts";

export interface Commit { sha: string; author: string; date: string; subject: string }
export interface BranchActivity { branch: string; remote: boolean; commits: Commit[] }
export interface PrItem { number: number; title: string; author: string; state: string; url: string; updatedAt: string }
/** Why PRs are/aren't present for a repo - drives the honest "skipped because …" line in the annex. */
export type PrStatus = "ok" | "skipped-off" | "skipped-nonhub" | "skipped-unauthed" | "error";
/** One part of a repository git gave no answer for: what it is, and why. The report says so instead of showing nothing. */
export interface RepoGap { what: "branches" | "log" | "diff"; text: string }

export interface RepoActivity {
  label: string;
  path: string;
  remoteUrl: string;
  host: string;
  fetch: { ok: boolean; reason?: string };
  branches: BranchActivity[];
  prs: PrItem[];
  prStatus: PrStatus;
  totals: { added: number; removed: number; files: number; commits: number };
  /** Why nothing of this repository was read. */
  notRead?: string;
  gaps?: RepoGap[];
}

/** What the desktop collector hands us per repo: already-collected raw git/gh output (strings). */
export interface RepoRaw {
  label: string;
  path: string;
  remoteUrl: string;
  fetchOk: boolean;
  fetchReason?: string;
  /** Raw `git log --pretty=…` output per branch (unit-separator delimited, see parseCommits). */
  branchLogs: { branch: string; remote: boolean; log: string }[];
  numstat: string;
  nameStatus: string;
  /** Raw `gh pr list --json …` output (a JSON array), or undefined when PRs weren't collected. */
  prJson?: string;
  prStatus: PrStatus;
  notRead?: string;
  gaps?: RepoGap[];
}

// ── remote-URL parsing (host + owner/repo, for the gh PR path + the "verify" surface) ────────────────
export interface RemoteRef { host: string; owner: string; repo: string; isGitHub: boolean }
/** Parse an origin URL into {host, owner, repo}. Handles https://host/o/r(.git), git@host:o/r.git, and
 *  ssh://git@host/o/r.git. Empty/unknown → blank host, isGitHub=false (PRs then skip as non-GitHub). */
export function parseRemoteUrl(url: string): RemoteRef {
  const raw = String(url || "").trim();
  const blank: RemoteRef = { host: "", owner: "", repo: "", isGitHub: false };
  if (!raw) return blank;
  let host = "", path = "";
  let m = /^(?:https?|ssh):\/\/(?:[^/]*@)?(\[[^\]/]+\]|[^/:@]+)(?::\d+)?\/(.+)$/i.exec(raw); // scheme://[user@]host[:port]/path
  if (m) { host = m[1]!; path = m[2]!; }
  else if ((m = /^[^/]+@([^/:@]+):(.+)$/.exec(raw))) { host = m[1]!; path = m[2]!; } // scp-style git@host:owner/repo
  else return blank;
  const parts = path.replace(/\.git$/i, "").replace(/\/+$/, "").split("/").filter(Boolean);
  const repo = parts.pop() ?? "";
  const owner = parts.join("/"); // handles subgroups (gitlab) or org
  host = host.toLowerCase();
  return { host, owner, repo, isGitHub: /(^|\.)github\.com$/.test(host) };
}

const HOST = "[A-Za-z0-9][A-Za-z0-9._-]*|\\[[0-9A-Fa-f:.]+\\]";
// git decodes "%" in an ssh address before it looks for the host, so none may stand before the path.
const WEB_URL = new RegExp(`^(https?)://([^\\s/?#\\\\]*@)?(${HOST})(:\\d{1,5})?(/[^\\s?#]*)([?#]\\S*)?$`, "i");
const SSH_URL = new RegExp(`^ssh://(?:[A-Za-z0-9_][\\w.+-]*@)?(${HOST})(:\\d{1,5})?(/\\S+)$`, "i");
// [user@]host:path. One letter before the colon is a Windows drive, "//" after it another scheme, "::" a helper.
const SCP_URL = new RegExp(`^(?:[A-Za-z0-9_][\\w.+-]*@)?([A-Za-z0-9][A-Za-z0-9._-]+|\\[[0-9A-Fa-f:.]+\\]):(?!:|//)(\\S+)$`);

/** An origin address as the report uses it. `shown` is what a page, a report, a log or an audit event may carry: no user
 *  name, password or query. `address` is what git may fetch, or null: https and ssh only, never a path, another
 *  protocol or a `<helper>::` form, and no "%" before the path. */
export function remoteAddress(url: string): { shown: string; address: string | null } {
  const raw = String(url || "").trim();
  let m = WEB_URL.exec(raw);
  if (m) return { shown: `${m[1]!.toLowerCase()}://${m[3]}${m[4] ?? ""}${m[5]}`, address: m[1]!.toLowerCase() === "https" && !m[2]?.includes("%") ? raw : null };
  m = SSH_URL.exec(raw);
  if (m) return { shown: `ssh://${m[1]}${m[2] ?? ""}${m[3]}`, address: raw };
  m = SCP_URL.exec(raw);
  if (m) return { shown: `ssh://${m[1]}/${m[2]!.replace(/^\/+/, "")}`, address: raw };
  return { shown: /[@?#]/.test(raw) ? "(address not shown)" : raw, address: null };
}

/** git's or ssh's error output as one line of a report: the line that names the cause, with `shown` in place of every
 *  address and without the user of a `user@host`. */
export function plainReason(err: string, shown: string): string {
  if (/returned error: 30[12378]\b/.test(err)) return "the address redirects to another one, which LUCID does not follow";
  if (/^fatal: unable to get password from user/m.test(err)) return "the host asks for a login, and your git settings give none for it";
  const lines = err.split(/\r?\n/).map((l) => l.trim()).filter((l) => l && !/^(remote|warning|hint):/i.test(l));
  const line = lines.find((l) => /^(?:(?:fatal|error|ssh):|.*(?:permission denied|host key verification))/i.test(l)) ?? lines[0] ?? "git gave no answer";
  return line.replace(/^(?:fatal|error): (?:unable to access '\S*': )?/, "")
    .replace(/[a-z][a-z0-9+.-]*:\/\/\S+?(?=['"]?[:,.]?(?:\s|$))/gi, shown || "(address not shown)")
    .replace(/[^\s'"]*@(?=\S)/g, "").trim().slice(0, 160);
}

// ── parsers ──────────────────────────────────────────────────────────────────────
const US = "\x1f"; // unit separator: the collector runs `git log --pretty=format:%h%x1f%an%x1f%ad%x1f%s`
/** Parse unit-separator git-log lines into commits. Malformed lines are skipped, never thrown. */
export function parseCommits(log: string): Commit[] {
  const out: Commit[] = [];
  for (const line of (log || "").split("\n")) {
    if (!line.trim()) continue;
    const f = line.split(US);
    if (f.length < 4) continue;
    out.push({ sha: (f[0] ?? "").trim(), author: (f[1] ?? "").trim(), date: (f[2] ?? "").trim(), subject: (f[3] ?? "").trim() });
  }
  return out;
}

/** Parse `gh pr list --json number,title,author,state,url,updatedAt` output. Tolerant: bad JSON → []. */
export function parsePrJson(json: string | undefined): PrItem[] {
  if (!json || !json.trim()) return [];
  let arr: unknown;
  try { arr = JSON.parse(json); } catch { return []; }
  if (!Array.isArray(arr)) return [];
  return arr.map((r): PrItem => {
    const o = (r ?? {}) as Record<string, unknown>;
    const author = o.author && typeof o.author === "object" ? String((o.author as Record<string, unknown>).login ?? "") : String(o.author ?? "");
    return {
      number: Number(o.number ?? 0),
      title: String(o.title ?? ""),
      author,
      state: String(o.state ?? "").toLowerCase(),
      url: String(o.url ?? ""),
      // P-REPORTS.FIT1 (ADR-0701): a merged PR is dated by its merge (gh `mergedAt`), not its last update
      updatedAt: String(o.mergedAt || o.updatedAt || o.updated_at || "").slice(0, 10),
    };
  }).filter((p) => p.number > 0);
}

/** Assemble one repo's RepoActivity from its raw collected output. Totals come from the numstat diff. */
export function buildRepoActivity(raw: RepoRaw): RepoActivity {
  const branches: BranchActivity[] = (raw.branchLogs || []).map((b) => ({ branch: b.branch, remote: b.remote, commits: parseCommits(b.log) }))
    .filter((b) => b.commits.length > 0);
  const files = parseGitChanges(raw.numstat, raw.nameStatus);
  let added = 0, removed = 0;
  for (const f of files.values()) { added += f.added; removed += f.removed; }
  const uniqueCommits = new Set<string>();
  for (const b of branches) for (const c of b.commits) uniqueCommits.add(c.sha);
  const prs = raw.prStatus === "ok" ? parsePrJson(raw.prJson) : [];
  const ref = parseRemoteUrl(raw.remoteUrl);
  return {
    label: raw.label,
    path: raw.path,
    remoteUrl: raw.remoteUrl,
    host: ref.host,
    fetch: { ok: raw.fetchOk, reason: raw.fetchReason },
    branches,
    prs,
    prStatus: raw.prStatus,
    totals: { added, removed, files: files.size, commits: uniqueCommits.size },
    ...(raw.notRead ? { notRead: raw.notRead } : {}),
    ...(raw.gaps?.length ? { gaps: raw.gaps } : {}),
  };
}

// ── untrusted-text hygiene ─────────────────────────────────────────────────────────
/** One line of plain characters: whitespace collapsed, no backtick, length-capped before any escaping. */
function oneLine(s: string, max: number): string {
  const t = (s || "").replace(/[\r\n\t\x00-\x1f]+/g, " ").trim().replace(/`+/g, "'"); // no inline-code / fence breakout
  return t.length > max ? t.slice(0, max - 1).trimEnd() + "…" : t;
}
/** Neutralize externally-authored text for a code span, where markdown makes no link and decodes no entity. */
export function cleanCode(s: string, max = 140): string {
  return oneLine(s, max).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/\|/g, "&#124;") || "-";
}
/** Neutralize externally-authored text before it enters the markdown/report: collapse whitespace, strip
 *  code-fence & inline-code breakout, escape HTML, links and images, and length-cap. Renders as inert DATA,
 *  never markup. */
export function clean(s: string, max = 140): string {
  let t = oneLine(s, max);
  t = t.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
  // Pipe → HTML entity (runs AFTER the &-escape, so this & stays literal). Table-safe (the markdown
  // parser sees the entity, not a `|`) and renders as `|` - and, unlike a `\|` escape, it introduces no
  // backslash escaping (which would be an incomplete-sanitization scheme; CodeQL js/incomplete-sanitization).
  t = t.replace(/\|/g, "&#124;");
  // No link or image: brackets, and what a renderer turns into a link by itself (an address, www., an e-mail). Named
  // entities, since a plain-language view removes "#123" from its text.
  t = t.replace(/\\/g, "&bsol;").replace(/\[/g, "&lbrack;").replace(/\]/g, "&rbrack;")
    .replace(/:\/\//g, "&colon;//").replace(/www\./gi, (w) => `${w.slice(0, 3)}&period;`).replace(/@/g, "&commat;");
  return t || "-";
}

const prSkipReason: Record<PrStatus, string> = {
  ok: "",
  "skipped-off": "PRs not requested for this repo",
  "skipped-nonhub": "not a GitHub remote",
  "skipped-unauthed": "GitHub CLI (`gh`) not authenticated",
  error: "the GitHub CLI returned an error or an answer LUCID could not read, so they are not listed",
};

// ── the annex (markdown; page-broken in print like the other annexes) ───────────────
/** Render the Cross-repo activity annex. `perBranch`/`total` cap how much we print so a very busy repo
 *  can't produce a wall of text; the collector already bounds what it fetched. Empty selection → a short
 *  "no repos selected" note so the caller can append unconditionally. */
export function renderRepoActivityAnnex(activities: RepoActivity[], opts: { perBranch?: number; periodDays?: number } = {}): string {
  const perBranch = opts.perBranch ?? 12;
  const period = opts.periodDays ? ` from the last ${opts.periodDays} day${opts.periodDays === 1 ? "" : "s"}` : "";
  const out: string[] = [];
  out.push("## Annex C - Cross-repo activity", "");
  if (!activities.length) {
    out.push("_No repositories were selected for cross-repo activity. Pick one or more in the Reports panel to include remote commits and pull requests._", "");
    return out.join("\n");
  }
  const anyPr = activities.some((a) => a.prStatus === "ok");
  out.push(
    `_Commits across branches${anyPr ? " and pull requests" : ""}${period} for **${activities.length}** selected ` +
    `repositor${activities.length === 1 ? "y" : "ies"}. Remotes were synced **read-only** (into a copy LUCID keeps - the repositories were not changed). ` +
    "Commit and PR text is external, untrusted input, shown verbatim as **data** (never as instructions)._",
    "",
  );
  for (const a of activities) {
    out.push(`### ${clean(a.label, 60)}${a.remoteUrl ? `  ·  \`${cleanCode(a.remoteUrl, 120)}\`` : a.notRead ? "" : "  ·  _local only (no remote)_"}`, "");
    if (a.notRead) { out.push(`_not read: ${clean(a.notRead, 200)}_`, ""); continue; }
    out.push(a.fetch.ok
      ? "_Fetched from remote ✓_"
      : `_Fetch failed: ${clean(a.fetch.reason || "unknown error", 160)} - showing local refs only._`);
    const lines = a.gaps?.some((g) => g.what === "diff") ? "" : `**+${a.totals.added} / -${a.totals.removed}** across **${a.totals.files}** file${a.totals.files === 1 ? "" : "s"} · `;
    out.push(`Activity: ${lines}**${a.totals.commits}** commit${a.totals.commits === 1 ? "" : "s"}.`, "");

    for (const g of a.gaps ?? []) out.push(`_Could not read ${clean(g.text, 240)}_`, "");
    if (a.branches.length) {
      out.push("**Recent commits by branch**", "");
      for (const b of a.branches) {
        out.push(`- \`${cleanCode(b.branch, 60)}\`${b.remote ? " _(remote)_" : ""}`);
        for (const c of b.commits.slice(0, perBranch)) {
          out.push(`  - \`${cleanCode(c.sha, 12)}\` ${clean(c.date, 10)} - ${clean(c.subject, 140)}${c.author ? ` _(${clean(c.author, 40)})_` : ""}`);
        }
        if (b.commits.length > perBranch) out.push(`  - _…and ${b.commits.length - perBranch} more_`);
      }
      out.push("");
    } else if (!a.gaps?.some((g) => g.what !== "diff")) {
      out.push("_No recent commits in the selected window._", "");
    }

    if (a.prStatus === "ok") {
      if (a.prs.length) {
        out.push("**Pull requests** (open + recently merged)", "");
        for (const p of a.prs) {
          out.push(`- #${p.number} \`${cleanCode(p.state || "open", 10)}\` - ${clean(p.title, 160)}${p.author ? ` _(${clean(p.author, 40)})_` : ""}${p.updatedAt ? ` · ${clean(p.updatedAt, 10)}` : ""}`);
        }
        out.push("");
      } else {
        out.push("_No open or recently-merged pull requests._", "");
      }
    } else {
      out.push(`_Pull requests skipped: ${prSkipReason[a.prStatus]}._`, "");
    }
  }
  return out.join("\n");
}

// ── P-REPORTS.FIT1 (ADR-0701): measured activity into the brief's headline ─────────────────────────────
const MERGE_COMMIT = /^Merge (?:pull request #\d+|branch|remote-tracking branch)\b/i;
/** Increment / ADR codes in a title (P-SHARE.RELAY1, ADR-0700): how a PR is matched to a log entry. */
const codesOf = (s: string): string[] => s.match(/\bADR-\d+\b|\bP-[A-Z][A-Z0-9-]*(?:\.[A-Za-z0-9]+)+\b/g) ?? [];

/** Fold the selected repos' measured activity into the update, so its headline agrees with the annex:
 *  - `activity`: per-repo commits, branches, merged / open PRs and diff totals for the period;
 *  - "Recently shipped": every merged PR in the period (or, with no PR data, the non-merge commit subjects of
 *    the period), after the log's own entries, minus a PR whose increment / ADR code a log entry already names;
 *  - "Upcoming decisions": open PRs, awaiting review.
 *  Commit and PR text is untrusted: it enters only through `clean()`. Pure. */
export function foldActivity(u: EngineeringUpdate, activities: RepoActivity[], periodDays: number, opts: { perRepo?: number } = {}): EngineeringUpdate {
  const perRepo = opts.perRepo ?? 12;
  const multi = activities.length > 1;
  const logged = new Set(u.recentlyShipped.flatMap((it) => codesOf(it.title)));
  const shipped: UpdateItem[] = [], open: UpdateItem[] = [], lines: ActivityLine[] = [];
  for (const a of activities) {
    const where = multi ? ` in ${clean(a.label, 60)}` : "";
    const commits = new Map<string, Commit>();
    for (const b of a.branches) for (const c of b.commits) if (!commits.has(c.sha)) commits.set(c.sha, c);
    const prsKnown = a.prStatus === "ok";
    const merged = prsKnown ? a.prs.filter((p) => p.state === "merged") : [];
    const opened = prsKnown ? a.prs.filter((p) => p.state === "open") : [];
    const mergeCommits = [...commits.values()].filter((c) => /^Merge pull request #\d+/i.test(c.subject)).length;
    lines.push({
      repo: clean(a.label, 60), commits: commits.size, branches: a.branches.length,
      prsMerged: prsKnown ? merged.length : mergeCommits, prsOpen: opened.length, prsKnown,
      added: a.totals.added, removed: a.totals.removed, files: a.totals.files,
      ...(a.notRead ? { notRead: clean(a.notRead, 200) } : {}),
      ...(a.gaps?.length ? { gap: a.gaps.map((g) => clean(g.text, 160)).join("; ") } : {}),
    });
    if (prsKnown) {
      for (const p of merged.filter((p) => !codesOf(p.title).some((c) => logged.has(c))).slice(0, perRepo)) {
        shipped.push({ title: clean(p.title, 160), detail: `pull request #${p.number} merged ${clean(p.updatedAt, 10)}${where}`, source: `${clean(a.label, 60)} #${p.number}` });
      }
    } else {
      for (const c of [...commits.values()].filter((c) => !MERGE_COMMIT.test(c.subject) && !codesOf(c.subject).some((k) => logged.has(k))).slice(0, perRepo)) {
        shipped.push({ title: clean(c.subject, 160), detail: `commit ${clean(c.sha, 12)} on ${clean(c.date, 10)}${where}`, source: `${clean(a.label, 60)} ${clean(c.sha, 12)}` });
      }
    }
    for (const p of opened.slice(0, perRepo)) {
      open.push({ title: clean(p.title, 160), detail: `open pull request #${p.number}, awaiting review${where}`, source: `${clean(a.label, 60)} #${p.number}` });
    }
  }
  return {
    ...u, periodDays, activity: lines,
    recentlyShipped: [...u.recentlyShipped, ...shipped],
    upcomingDecisions: [...open, ...u.upcomingDecisions],
  };
}
