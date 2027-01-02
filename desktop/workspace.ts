// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/workspace.ts
//
// The workspace = the folder the agent actually works in (the cwd the omp ACP
// process + session run under). Defaults to the LucidAgentIDE repo. Local folders
// are selected directly; remote GitHub/GitLab repos are cloned under
// ~/.omp/lucid-workspaces/<name> and then opened. Current + recent are persisted
// in the GUI settings store.

import { createHash, randomBytes } from "node:crypto";
import { chmodSync, existsSync, lstatSync, mkdirSync, readdirSync, realpathSync, renameSync, rmdirSync, rmSync, statSync } from "node:fs";
import { homedir } from "node:os";
import { basename, dirname, join } from "node:path";
import { groupLock } from "./common_lock.ts";
import { load, save } from "./settings_store.ts";
import { gitLabelHostEnvName, gitSavedHostEnvName, gitTokenEnvName, parseGitRemote } from "./git_url.ts";
import { gitExe } from "../harness/runs/sandbox_exec.ts";
import { tokenHost } from "./renderer/clone_token_host.ts";

const REPO = join(import.meta.dir, "..");

/** A STABLE, version-independent default workspace (ADR-0111). Chat sessions are matched by the cwd
 *  recorded INSIDE each session file (sessions.ts: `norm(scwd) === norm(currentWorkspace())`), so the
 *  default cwd must never change across app versions — otherwise every prior chat is orphaned on upgrade
 *  (the exact "I lose my chat history when I update" bug).
 *  - Dev-from-source: the checkout is a real git repo and a good default, so keep REPO.
 *  - Packaged app: `import.meta.dir` points into the versioned install dir (resources/repo, no .git),
 *    which changes every release. Fall back to a fixed `~/.omp/lucid-workspaces/default` instead. */
export function defaultWorkspace(): string {
  if (existsSync(join(REPO, ".git"))) return REPO; // dev-from-source: the repo itself
  const dir = join(homedir(), ".omp", "lucid-workspaces", "default");
  try { mkdirSync(dir, { recursive: true }); } catch { /* best-effort */ }
  return existsSync(dir) ? dir : REPO; // only fall back to the install dir if we truly can't create it
}

export function currentWorkspace(): string {
  const w = load().workspace;
  return w && existsSync(w) ? w : defaultWorkspace();
}
export function isGitRepo(p: string): boolean { return existsSync(join(p, ".git")); }
export function wsName(p: string): string { return basename(p.replace(/[\\/]+$/, "")) || p; }

export function recent(): { path: string; name: string; isGit: boolean }[] {
  const cur = currentWorkspace();
  return (load().recentWorkspaces ?? []).filter((p) => existsSync(p) && p !== cur).map((p) => ({ path: p, name: wsName(p), isGit: isGitRepo(p) }));
}
export interface WorkspaceInfo { current: string; name: string; isGit: boolean; recent: { path: string; name: string; isGit: boolean }[] }
export function workspaceInfo(): WorkspaceInfo {
  const cur = currentWorkspace();
  return { current: cur, name: wsName(cur), isGit: isGitRepo(cur), recent: recent() };
}

function isFolder(path: string): boolean {
  try { return statSync(path).isDirectory(); } catch { return false; }
}

export function setWorkspace(path: string): WorkspaceInfo {
  if (isFolder(path)) {
    const s = load();
    s.workspace = path;
    s.recentWorkspaces = [path, ...(s.recentWorkspaces ?? []).filter((p) => p !== path)].slice(0, 10);
    save(s);
  }
  return workspaceInfo();
}

/** Drop one folder from the recents list. Never touches the current workspace (so no backend respawn is
 *  needed - the active cwd is unchanged). Idempotent: removing an absent path is a no-op. */
export function removeRecentWorkspace(path: string): WorkspaceInfo {
  const s = load();
  const prev = s.recentWorkspaces ?? [];
  const next = prev.filter((p) => p !== path);
  if (next.length !== prev.length) { s.recentWorkspaces = next; save(s); }
  return workspaceInfo();
}

/** The on-disk folder name for a clone. Windows silently DROPS trailing dots/spaces from folder names, so
 *  a repo like `l.e.a.p.s..git` (→ raw name `l.e.a.p.s.`) would be created as `l.e.a.p.s`, desyncing the
 *  `.git` reuse check below and stranding failed clones. We strip leading/trailing dots+spaces so the name
 *  we compute is the name the OS actually creates. Exported for tests. */
export function repoNameFromUrl(url: string): string {
  const m = url.replace(/\.git$/i, "").match(/[\\/:]([^\\/:]+)$/);
  const safe = (m?.[1] ?? "repo").replace(/[^A-Za-z0-9._-]/g, "");
  return safe.replace(/^[.\s]+|[.\s]+$/g, "") || "repo";
}

/** A git-host token from the environment, chosen by the URL's host, or null when none applies. Only https
 *  hosts get header injection — ssh/git@ URLs authenticate with keys, not tokens. This is the reliable,
 *  HEADLESS path the agent's shell got "for free" from Git Credential Manager; the Settings clone runs git
 *  with piped stdio and no tty, so a private repo would fail there unless GCM already had a cached credential.
 *
 *  P-FLEET.L2 adds the HOST-SCOPED vault token (`LUCID_GIT_PAT_<HOST_SLUG>`, injected by main.ts from the
 *  OS-encrypted vault) as the FIRST choice. It wins because it is the most specific thing we know: the user
 *  saved that token for that host. It is also the only token an unrecognized host ever gets - a self-hosted
 *  GitLab or Azure DevOps Server works, and a random https host can never be handed the generic PAT, which
 *  would be a credential leak dressed up as a convenience. Exported for tests. */
export function hostTokenForUrl(url: string, env: Record<string, string | undefined> = process.env): string | null {
  if (!/^https:\/\//i.test(url)) return null;
  const remote = parseGitRemote(url);
  const host = remote?.host ?? "";
  if (!host) return null;
  const pick = (...names: string[]): string | null => {
    for (const n of names) { const v = env[n]; if (typeof v === "string" && v.trim()) return v.trim(); }
    return null;
  };
  const scoped = savedTokenFor(url, host, env);
  if (scoped) return scoped;
  // LUCID_GIT_PAT is the vault-backed host-agnostic personal access token (ADR-0216) main injects at spawn -
  // the fallback after any explicit CI-style env var. Ordered last so a workflow's own GITHUB_TOKEN still wins.
  // P-FLEET.L21 (ADR-0846): the general token goes only to the public hosts by their exact name. A host that
  // merely contains "github" or "gitlab" (a self-hosted server) needs its own host-scoped token. CI tokens go
  // to their provider's public host on its default port, or to the host the CI itself names.
  const at = tokenHost(url);
  const named = (...vars: string[]): boolean => vars.some((v) => { const h = namedHost(env[v]); return !!h && h === at; });
  const general = generalTokenHost(url) ? ["LUCID_GIT_PAT"] : [];
  // GITHUB_SERVER_URL naming a server sends GitHub CI tokens to that server only, whatever GH_HOST says.
  const ghServer = namedHost(env.GITHUB_SERVER_URL);
  const ghCi = ghServer ? at === ghServer : at === "github.com" || named("GH_HOST");
  if (ghCi) return pick("GITHUB_TOKEN", "GH_TOKEN", "LUCID_GITHUB_TOKEN", ...general);
  if (at === "gitlab.com" || named("CI_SERVER_URL")) return pick("GITLAB_TOKEN", "LUCID_GITLAB_TOKEN", ...general);
  // Azure DevOps PATs ride the same HTTP Basic header (any username, PAT as the password). SYSTEM_ACCESSTOKEN
  // is what a Pipelines run exports; AZURE_DEVOPS_EXT_PAT is what `az devops` reads.
  if (at === "dev.azure.com" || (!!at && /^[a-z0-9-]+\.visualstudio\.com$/.test(at)) || named("SYSTEM_COLLECTIONURI")) return pick("AZURE_DEVOPS_EXT_PAT", "AZURE_DEVOPS_PAT", "SYSTEM_ACCESSTOKEN", "LUCID_AZURE_DEVOPS_TOKEN", ...general);
  return general.length ? pick(...general) : null;
}

/** P-FLEET.L21 (ADR-0846): the token saved under this host's vault name, when it was saved for this address.
 *  A token stored with its host (and port) is compared exactly; an older one is used only where its label or
 *  its vault name gives this host. */
function savedTokenFor(url: string, host: string, env: Record<string, string | undefined>): string | null {
  const token = (env[gitTokenEnvName(host)] ?? "").trim();
  if (!token) return null;
  const saved = (env[gitSavedHostEnvName(host)] ?? "").trim().toLowerCase();
  if (saved) return saved === tokenHost(url) ? token : null;
  const labelled = (env[gitLabelHostEnvName(host)] ?? "").trim().toLowerCase();
  if (labelled) return labelled === host ? token : null;
  // Otherwise the clone asks for a token for this host, and saving it stores the host.
  return /[-_]/.test(host) ? null : token;
}

/** The line a failed clone adds when a token is saved under this address's vault name but not for this
 *  address: it asks for a token for this host. "" otherwise. */
export function savedTokenNote(url: string, env: Record<string, string | undefined> = process.env): string {
  const host = parseGitRemote(url)?.host ?? "";
  if (!host || !/^https:\/\//i.test(url) || !(env[gitTokenEnvName(host)] ?? "").trim() || savedTokenFor(url, host, env)) return "";
  const other = (env[gitSavedHostEnvName(host)] || env[gitLabelHostEnvName(host)] || "").trim().toLowerCase();
  return other
    ? `The token saved under this host's name is for ${other}, so it was not used. Save a token for ${host} again.`
    : `The token saved under this host's name was saved without its host, so it was not used. Save a token for ${host} again.`;
}

/** The host[:port] a CI variable names (a bare host or a URL), lower case, or "". */
function namedHost(v: string | undefined): string {
  const s = (v ?? "").trim();
  if (!s) return "";
  try { return new URL(/^https?:\/\//i.test(s) ? s : `https://${s}`).host.toLowerCase(); } catch { return ""; }
}

/** P-FLEET.L21: true for the public hosts the general token (LUCID_GIT_PAT, the Settings token) is for. */
export function generalTokenHost(url: string): boolean {
  const h = tokenHost(url);
  return h === "github.com" || h === "gitlab.com" || h === "dev.azure.com" || (!!h && /^[a-z0-9-]+\.visualstudio\.com$/.test(h));
}

/** P-FLEET.L21 (ADR-0846): a token typed in a form is used only for the https host it was typed for (`patHost`,
 *  host and port, lower case). Another host is refused, naming both. A request that does not name the host
 *  does not use the typed token and says why in `note`. Exported for tests. */
export function typedCloneToken(url: string, pat?: string, patHost?: string): { token: string | null; refuse?: string; note?: string } {
  const token = typeof pat === "string" ? pat.trim() : "";
  const host = tokenHost(url);
  if (!token || !host) return { token: null };
  if (!patHost) return { token: null, note: "The typed token was not used: the request did not say which host it was typed for." };
  const typedFor = patHost.trim().toLowerCase();
  if (typedFor !== host) return { token: null, refuse: `The token was typed for ${typedFor}, so it is not sent to ${host}. Type it again for ${host}.` };
  return { token };
}

/** A user and password as a clone address held them. */
export interface Login { user: string; password: string }
/** What a clone authenticates with: a token (typed, saved or from the environment), or the login of the address. */
export type CloneAuth = string | Login;

/** The user name a token goes with: every host accepts it beside one. */
const TOKEN_USER = "x-access-token";

/** True for a user name that is itself a token, which an address carries without a password. */
function isTokenName(user: string): boolean {
  return /^(?:gh[pousr]_|github_pat_|glpat-)/.test(user) || user.length >= 40;
}

/** An http(s) address without its user and password, which git never sees, and the login they held. A user name
 *  alone counts only when it is a token: Azure and Bitbucket put a plain user name in their clone address. Such a
 *  token is sent like any other, as the password: GitHub and GitLab both document it so, and GitLab refuses a token
 *  given as the user name. Other
 *  addresses come back as they are: ssh needs its user. */
export function addressLogin(url: string): { url: string; login: Login | null } {
  const m = /^(https?:\/\/)([^/?#]*)@([^/?#@]*)([/?#].*)?$/i.exec(url);
  // With a backslash or white space the host could read differently; the address is refused as it stands.
  if (!m || /[\\\s\x00-\x1f\x7f]/.test(url)) return { url, login: null };
  const decode = (s: string): string => { try { return decodeURIComponent(s); } catch { return s; } };
  const [, scheme, given = "", host, rest = ""] = m;
  const colon = given.indexOf(":");
  const user = decode(colon < 0 ? given : given.slice(0, colon));
  const password = colon < 0 ? "" : decode(given.slice(colon + 1));
  const login = password ? { user, password } : isTokenName(user) ? { user: TOKEN_USER, password: user } : null;
  return { url: `${scheme}${host}${rest}`, login };
}

/** The Basic credential. */
function basicOf(auth: CloneAuth): string {
  return Buffer.from(typeof auth === "string" ? `${TOKEN_USER}:${auth}` : `${auth.user}:${auth.password}`).toString("base64");
}
/** The parts of `auth` that no message may show. */
function secretsOf(auth: CloneAuth): string[] {
  if (typeof auth === "string") return [auth];
  return [auth.password, isTokenName(auth.user) ? auth.user : ""].filter(Boolean);
}

/** An address as a message shows it: without a password, a query or, over http(s), a user. */
function shownAddress(url: string): string {
  const bare = /^https?:/i.test(url) ? url.replace(/^(https?:\/\/).*@/i, "$1") : url.replace(/^([a-z][a-z0-9+.-]*:\/\/[^:@/]*):[^/]*@/i, "$1@");
  return bare.replace(/[?#].*$/, "");
}

/** True when both addresses name one repository: host, owner and name, whatever the case, `.git` and scheme.
 *  Between http(s) addresses the port counts too: another port is another server. An address the parser cannot
 *  read is compared as written. */
function sameRepository(origin: string, asked: string): boolean {
  const place = (url: string): string => (/^https?:\/\//i.test(url) ? namedHost(url) : "");
  if (place(origin) && place(asked) && place(origin) !== place(asked)) return false;
  const name = (url: string): string | null => { const r = parseGitRemote(url); return r ? `${r.host}/${r.owner}/${r.repo}`.toLowerCase() : null; };
  const a = name(origin), b = name(asked);
  return a && b ? a === b : addressLogin(origin).url === asked;
}

/** What to authenticate a clone with. An explicit override - a freshly-entered PAT passed inline from the
 *  UI so it works THIS session without waiting for the next-launch env injection - is the freshest signal and
 *  wins; otherwise fall back to the environment/vault-injected host token. Only https URLs get a token (ssh/
 *  git@ authenticate with keys), so an override on a non-https URL is ignored. Exported for tests. */
export function resolveCloneToken(url: string, override?: CloneAuth | null, env: Record<string, string | undefined> = process.env): CloneAuth | null {
  const ov = typeof override === "string" ? override.trim() : override;
  if (ov && /^https:\/\//i.test(url)) return ov;
  return hostTokenForUrl(url, env);
}

/** scheme://host[:port] of an http(s) address (default port dropped), lower case, or "" for anything else. */
function originOf(url: string): string {
  try { const u = new URL(url); return /^https?:$/.test(u.protocol) ? u.origin.toLowerCase() : ""; } catch { return ""; }
}

/** The `git clone` command. When a token or login applies, the auth header (HTTP Basic) reaches
 *  git through GIT_CONFIG_COUNT / GIT_CONFIG_KEY_n / GIT_CONFIG_VALUE_n in its environment, never its argv
 *  (which other local users can read) and never the cloned repo's config. P-FLEET.L21 (ADR-0846): the header is
 *  scoped to the address's own origin and redirects are off; a renamed repo on the same host is followed by
 *  `followSameOrigin` instead. Entries already in `base` keep their numbers. Exported for tests. */
export function cloneCommand(url: string, dest: string, auth: CloneAuth | null, base: Record<string, string | undefined> = process.env): { argv: string[]; env: Record<string, string> } {
  const argv = ["clone", url, dest];
  if (!auth) return { argv, env: {} };
  const basic = basicOf(auth);
  const n = Math.max(0, parseInt(base.GIT_CONFIG_COUNT ?? "0", 10) || 0);
  return {
    argv,
    env: {
      GIT_CONFIG_COUNT: String(n + 4),
      [`GIT_CONFIG_KEY_${n}`]: `http.${originOf(url)}/.extraHeader`,
      [`GIT_CONFIG_VALUE_${n}`]: `Authorization: Basic ${basic}`,
      // followRedirects=false set in general, for the origin and for the full clone address.
      [`GIT_CONFIG_KEY_${n + 1}`]: "http.followRedirects",
      [`GIT_CONFIG_VALUE_${n + 1}`]: "false",
      [`GIT_CONFIG_KEY_${n + 2}`]: `http.${originOf(url)}/.followRedirects`,
      [`GIT_CONFIG_VALUE_${n + 2}`]: "false",
      [`GIT_CONFIG_KEY_${n + 3}`]: `http.${url}.followRedirects`,
      [`GIT_CONFIG_VALUE_${n + 3}`]: "false",
    },
  };
}

/** P-FLEET.L21: true when git stopped at a redirect, judged by git's own message, never by a number elsewhere. */
export function gitSawRedirect(stderr: string): boolean {
  return /The requested URL returned error: 30[1278]\b|unable to update url base from redirection/i.test(stderr);
}

/** Every spelling of a token or login that can show up in a URL, a header or a message. */
function authForms(auth: CloneAuth): string[] {
  // The header first: the encoding of a secret alone can be the end of it.
  return [
    basicOf(auth),
    ...secretsOf(auth).flatMap((s) => [s, encodeURIComponent(s), Buffer.from(s).toString("hex"), Buffer.from(s).toString("base64")]),
  ];
}
function holdsAuth(text: string, auth: CloneAuth): boolean {
  // A host name holds only some of a token's characters, so a long run of them counts too.
  const t = text.toLowerCase();
  const pieces = secretsOf(auth).flatMap((s) => s.toLowerCase().split(/[^a-z0-9_-]+/)).filter((p) => p.length >= 6);
  return [...authForms(auth), ...pieces].some((f) => t.includes(f.toLowerCase()));
}

/** How a message names where an address points: its origin, or its scheme when it has no host. */
function placeOf(u: URL): string {
  return /^https?:$/.test(u.protocol) ? u.origin : `a ${u.protocol} address`;
}

/** P-FLEET.L21: the final address of a repo the server redirects (a rename), asked with the token only on the
 *  address's own origin: at most 4 redirects and the final answer. Returns the new clone address, or an error
 *  naming the other place unless that name holds the token. A final address holding the token is refused. */
export async function followSameOrigin(url: string, auth: CloneAuth): Promise<{ url?: string; error?: string }> {
  const origin = originOf(url);
  const header = `Basic ${basicOf(auth)}`;
  const cannot = { error: "The server moved this repository to an address git cannot clone." };
  let at = `${url.replace(/\/+$/, "")}/info/refs?service=git-upload-pack`;
  for (let step = 0; step < 5; step++) {
    let res: Response;
    try {
      res = await fetch(at, { redirect: "manual", headers: { Authorization: header }, signal: AbortSignal.timeout(10_000) });
    } catch (e) {
      return { error: redact(`Could not reach ${origin} to follow the move: ${e instanceof Error ? e.message : String(e)}. If the repository moved, paste its new address directly.`, auth) };
    }
    const loc = res.headers.get("location");
    if (res.status < 300 || res.status >= 400 || !loc) {
      if (step === 0) return {}; // not a redirect after all: git's own error stands
      const final = at.replace(/\/info\/refs(?:\?.*)?$/, "");
      return final === at || holdsAuth(final, auth) ? cannot : { url: final };
    }
    let next: URL;
    try { next = new URL(loc, at); } catch { return cannot; }
    if (originOf(next.toString()) !== origin) {
      const place = placeOf(next);
      return { error: holdsAuth(place, auth)
        ? "The server sends this repository to another host than the one the token is for."
        : `The server sends this repository to ${place}, another place than the one the token is for. Clone that address directly if you trust it.` };
    }
    at = next.toString();
  }
  return { error: "The server redirected this repository too many times." };
}

/** Never let a token or login, in any spelling a URL or header gives it, survive into a surfaced/logged error string. */
function redact(text: string, auth: CloneAuth | null): string {
  if (!auth) return text;
  let out = text;
  for (const f of authForms(auth)) out = out.replace(new RegExp(f.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), "gi"), "***");
  return out;
}

/** Turn raw git stderr into a short, actionable message. Auth failures on a private repo are the common case
 *  and look nothing like a bad URL, so we name the real fix (configure a token / sign in). An SSH remote has
 *  a DIFFERENT fix (a key, not a token), so it gets its own line - telling someone to set GITHUB_TOKEN for a
 *  `git@` URL sends them to fix something git will never read. */
export function cloneErrorHint(stderr: string, hadToken: boolean, ssh = false): string {
  // git's advice for a failed checkout names a folder that is removed with the failed clone.
  const s = stderr.replace(/^You can inspect what was checked out.*\r?\n(?:and retry.*\r?\n?)?/m, "").trim();
  const auth = /authentication failed|could not read (?:username|password)|terminal prompts disabled|invalid username or password|403|permission denied|repository not found|fatal: could not read/i.test(s);
  const keyTrouble = ssh && /host key verification failed|permission denied \(publickey|no such identity|could not resolve hostname|passphrase|batch mode/i.test(s);
  if (keyTrouble || (ssh && auth)) {
    return `SSH authentication failed. This remote needs an ssh key this machine can use without a prompt. Add the key to your agent (ssh-add), or paste the https:// URL instead and use a personal access token. ${s}`.slice(0, 400);
  }
  if (auth) {
    return hadToken
      ? `Authentication failed. The configured git token was rejected (check it has access to this private repo; sending it needs git 2.31 or newer). ${s}`.slice(0, 400)
      : `Authentication failed. This looks like a private repo. Paste a personal access token in the form (GitHub: repo · GitLab: read_repository · Azure DevOps: Code read), or clone via the agent (which uses your saved git credentials). ${s}`.slice(0, 400);
  }
  return s.slice(0, 400) || "git clone failed";
}

/** What a clone returns: the cloned folder, or a message for the user. */
export interface CloneResult { ok: boolean; path?: string; error?: string }

/** Where a clone lands when the caller names no parent: the shared workspaces root. */
export const CLONE_ROOT = (): string => join(homedir(), ".omp", "lucid-workspaces");

/** Clone a remote (GitHub / GitLab / Azure DevOps / …) and return its path. Runs git headlessly (piped
 *  stdio, no prompts), injecting a host token when available so PRIVATE repos work without an interactive
 *  credential prompt — closing the gap where the agent could clone a private repo but the Settings button
 *  couldn't. git clones beside the destination and the
 *  result is moved there only when git succeeded, so nothing half made is left in it.
 *
 *  `parentDir` (P-FLEET.L2) is the folder the user picked in the OS dialog; the repo lands inside it as
 *  `<parentDir>/<repo>`. Absent, it lands under CLONE_ROOT() as before. An already-cloned destination of the same
 *  repository is REUSED, which is what makes "spawn a lane on this repo" idempotent.
 *
 *  P-FLEET.L21 (ADR-0846): `tokenOverride` is a token typed in a form and `patHost` the host it was typed for;
 *  it is used only on that host, refused before anything runs on another, and unused (with a note on failure)
 *  when the request does not name the host. */
export async function cloneRepo(url: string, tokenOverride?: string, parentDir?: string, patHost?: string): Promise<CloneResult> {
  const address = addressLogin(String(url || "").trim());
  const typed = typedCloneToken(address.url, tokenOverride, patHost);
  if (typed.refuse) return { ok: false, error: typed.refuse };
  // A token typed in the form wins over the login of the address.
  const r = await cloneWithToken(address.url, typed.token ?? address.login ?? undefined, parentDir);
  return !r.ok && typed.note ? { ...r, error: `${typed.note} ${r.error ?? ""}`.trim() } : r;
}

/** Clone with a token the ENGINE chose for this address (a host-bound sign-in, the general token on its public
 *  host), or with the environment's host token when `token` is absent. Typed tokens go through cloneRepo. */
export async function cloneWithToken(url: string, tokenOverride?: CloneAuth, parentDir?: string): Promise<CloneResult> {
  const address = addressLogin(String(url || "").trim());
  url = address.url;
  tokenOverride = address.login ?? tokenOverride;
  if (!/^(https?:\/\/|git@|ssh:\/\/)/.test(url)) return { ok: false, error: /^-/.test(url) ? "A repository address or host cannot start with \"-\"." : "Enter an https:// or git@ repo URL." };
  // P-FLEET.L21 (ADR-0846): one host decision for every token. An http(s) address, where a token can be sent, is
  // refused before anything runs unless the parser reads it as one plain remote; an ssh address or host that
  // starts with "-" is refused too (git and ssh would read it as an option).
  if (/^https?:\/\//i.test(url) && !parseGitRemote(url)) return { ok: false, error: "This is not a plain repository address. Paste it as the host's Clone button shows it." };
  if (/^(?:ssh:\/\/)?(?:[^@/:]*@)?-/i.test(url)) return { ok: false, error: "A repository address or host cannot start with \"-\"." };
  const parent = (parentDir ?? "").trim() || CLONE_ROOT();
  const dest = join(parent, repoNameFromUrl(url));
  try { mkdirSync(dirname(dest), { recursive: true }); } catch { /* ignore */ }
  // Held to the end: another clone into this folder, of this engine or the Rust one, waits and then finds it whole.
  const lock = await groupLock(join(homedir(), ".omp"), cloneLockName(dest), CLONE_WAIT_MS);
  if (!lock) return { ok: false, error: "Another clone into this folder is still running. Try again when it has finished." };
  try {
    noteLeftovers(dest);
    if (existsSync(join(dest, ".git"))) return await reuseClone(dest, url);
    // What holds something and is no repository may be the user's: a clone never removes it.
    if (!isFree(dest)) return taken(dest);
    const r = await spawnClone(url, dest, resolveCloneToken(url, tokenOverride), false);
    const note = r.ok || tokenOverride ? "" : savedTokenNote(url);
    return note ? { ...r, error: `${note} ${r.error ?? ""}`.trim() } : r;
  } finally { lock.release(); }
}

/** True when a clone can land here: nothing, or an empty folder (a link is not one). */
function isFree(path: string): boolean {
  try { return lstatSync(path).isDirectory() && readdirSync(path).length === 0; }
  catch (e) { return (e as NodeJS.ErrnoException).code === "ENOENT"; }
}

function taken(dest: string): CloneResult {
  return { ok: false, error: `This folder already exists and is not a git repository, so a clone does not replace it: ${dest}. Move or delete it, then clone again.` };
}

/** A killed clone leaves its folder behind. It is named in the log and left for the user to delete. */
function noteLeftovers(dest: string): void {
  const prefix = `.${basename(dest)}.clone-`;
  let left: string[] = [];
  try { left = readdirSync(dirname(dest)).filter((n) => n.startsWith(prefix) && /^[0-9a-f]{12}$/.test(n.slice(prefix.length))).sort(); }
  catch { /* no folder, nothing left in it */ }
  if (left.length) console.warn(`clone: folders of an unfinished clone, not deleted, in ${dirname(dest)}: ${left.join(", ")}`);
}

/** A repository already in `dest` is used again only when it is the repository asked for: by its origin (or its
 *  only remote, which git may name otherwise), or by the address recorded when it was cloned, which still
 *  matches after git followed a move. */
async function reuseClone(dest: string, url: string): Promise<CloneResult> {
  const proc = Bun.spawn([gitExe(), "--git-dir", join(dest, ".git"), "config", "--local", "--get-regexp", "^(remote\\..*\\.url|lucid\\.clonedfrom)$"], { stdout: "pipe", stderr: "ignore", env: process.env });
  const out = await new Response(proc.stdout).text();
  const set = new Map<string, string>();
  if ((await proc.exited) === 0) {
    for (const line of out.split("\n")) {
      const at = line.indexOf(" ");
      if (at > 0) set.set(line.slice(0, at), line.slice(at + 1).trim());
    }
  }
  const clonedFrom = set.get("lucid.clonedfrom");
  set.delete("lucid.clonedfrom");
  const origin = set.get("remote.origin.url") ?? (set.size === 1 ? [...set.values()][0] : undefined);
  if ([origin, clonedFrom].some((had) => had && sameRepository(had, url))) return { ok: true, path: dest };
  const holds = origin
    ? `This folder already holds a clone of ${shownAddress(origin)}, not of ${shownAddress(url)}`
    : `This folder already holds a git repository with no origin, so it is not taken as a clone of ${shownAddress(url)}`;
  return { ok: false, error: `${holds}: ${dest}. Move or delete it, then clone again.` };
}

/** The permission bits of the empty folder a clone replaces, if there is one. */
function heldMode(path: string): number | undefined {
  try { const s = lstatSync(path); return s.isDirectory() ? s.mode & 0o7777 : undefined; } catch { return undefined; }
}

/** Puts a finished clone in place. Only an empty folder is removed for it. Windows can refuse for a moment
 *  (a virus scanner has a file open), so it is tried a few times. */
async function moveInto(from: string, dest: string): Promise<CloneResult> {
  const mode = heldMode(dest);
  for (let attempt = 1; ; attempt++) {
    try {
      if (existsSync(dest)) rmdirSync(dest);
      renameSync(from, dest);
      if (mode !== undefined) chmodSync(dest, mode);
      return { ok: true, path: dest };
    } catch (e) {
      if (!isFree(dest)) return taken(dest);
      if (attempt >= 5) return { ok: false, error: `The clone could not be moved into ${dest}: ${e instanceof Error ? e.message : String(e)}` };
      await Bun.sleep(100 * attempt);
    }
  }
}

/** How long a clone into a folder waits for another one into it. */
const CLONE_WAIT_MS = 600_000;

/** The lock of one clone into `dest`; the Rust engine builds the same name (lucid-engine `workspaces/clone.rs`). */
function cloneLockName(dest: string): string {
  let parent = dirname(dest);
  try { parent = realpathSync(parent); } catch { /* the name as given */ }
  return `clone-${createHash("sha256").update(join(parent, basename(dest)).toLowerCase()).digest("hex").slice(0, 16)}`;
}

async function spawnClone(url: string, dest: string, auth: CloneAuth | null, moved: boolean, asked = url): Promise<CloneResult> {
  const ssh = !/^https?:\/\//i.test(url);
  // GIT_TERMINAL_PROMPT=0: never hang waiting on a username/password we can't answer (piped, no tty). GCM
  // still resolves cached credentials, so this preserves the agent's working path while adding token auth.
  // GIT_SSH_COMMAND BatchMode=yes does the same job for an ssh remote: an encrypted key or an unknown host
  // key FAILS with a message instead of blocking forever on a passphrase prompt nobody can see.
  // git works in a folder of this call, beside `dest`: a clone cut short is never taken for a finished one,
  // and `dest` is not touched until git has succeeded. mkdir, not mkdtemp, keeps the usual folder mode.
  const work = join(dirname(dest), `.${basename(dest)}.clone-${randomBytes(6).toString("hex")}`);
  try {
    mkdirSync(work);
    // A private folder stays private while git fills its replacement; git needs the owner's rights.
    const mode = heldMode(dest);
    if (mode !== undefined) chmodSync(work, mode | 0o700);
  } catch (e) { return { ok: false, error: `The folder for this clone cannot be made: ${e instanceof Error ? e.message : String(e)}` }; }
  try {
    const cmd = cloneCommand(url, work, auth);
    const proc = Bun.spawn([gitExe(), ...cmd.argv], {
      stdout: "pipe", stderr: "pipe",
      env: {
        ...process.env,
        ...cmd.env,
        GIT_TERMINAL_PROMPT: "0",
        ...(ssh && !process.env.GIT_SSH_COMMAND ? { GIT_SSH_COMMAND: "ssh -o BatchMode=yes" } : {}),
      },
    });
    const code = await proc.exited;
    if (code !== 0) {
      const stderr = redact((await new Response(proc.stderr).text()).replaceAll(work, dest), auth);
      // P-FLEET.L21: with a token attached git does not follow redirects. A renamed repo on the same host is
      // asked for its final address once and cloned there; a move to another host fails naming that host.
      if (auth && !moved && gitSawRedirect(stderr)) {
        // An address without ".git" that the server sends to its ".git" form: git itself tries that first, with
        // the same header and settings (a private certificate authority included).
        if (!/\.git\/?$/i.test(url)) {
          const dotGit = `${url.replace(/\/+$/, "")}.git`;
          const again = await spawnClone(dotGit, dest, auth, true, asked);
          if (again.ok) return again;
        }
        const f = await followSameOrigin(url, auth);
        if (f.url) return spawnClone(f.url, dest, auth, true, asked);
        if (f.error) return { ok: false, error: redact(f.error, auth) };
      }
      return { ok: false, error: cloneErrorHint(stderr, auth != null, ssh) };
    }
    // For reuseClone. Without it the folder is still reused by its origin, so a failure here is not one of the clone.
    await Bun.spawn([gitExe(), "--git-dir", join(work, ".git"), "config", "--local", "lucid.clonedFrom", shownAddress(asked)], { stdout: "ignore", stderr: "ignore", env: process.env }).exited;
    return await moveInto(work, dest);
  } finally {
    // Gone already when it was moved into place.
    try { rmSync(work, { recursive: true, force: true }); } catch { /* best-effort */ }
  }
}
