// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/host_git.ts - LUCID's OWN host git on a repository an agent can write (ADR-0399 boundary; ADR-0782 and
// ADR-0783 amendments; ADR-0804).
//
// The agent's git goes through git_broker.ts. LUCID itself also runs git as the user on repositories agents write:
// a lane's own worktree is made and undone (lane_worktree.ts), the commit panel drafts and commits (git_ai.ts), and
// Review changes diffs a lane (lane_review.ts). An agent can write that repository's .git/config, .git/hooks and
// .git/info/attributes, so a plain `git worktree add` there would run its post-checkout hook, a hooksPath it set or
// a smudge filter it defined, as the user and outside the AppContainer. Every such call goes through hostGit:
//
//   find     `git rev-parse` names the git dir, the common dir and the work tree. It runs with the forced config
//            below, so it runs nothing. A folder outside any repository gets git's own answer (`refused` null).
//   pin      GIT_DIR, GIT_COMMON_DIR and GIT_WORK_TREE name what was found, so a rewritten `.git` or `commondir`
//            file, or a new `.git` in a subfolder, is never followed. On Windows the common dir and the git dir are
//            held against rename and the config against any write (git_broker.hold) for the whole call, so the
//            config that is checked is the config git reads. Not for a repoHooks call: it runs the repository's
//            own hooks, which can do anything a config could, so the hold would only block their `git config`.
//            The work tree must be the folder whose own `.git` leads there, whatever core.worktree says.
//   check    the common dir's config, and the git dir's config.worktree when there is one, may hold only the keys the
//            agent's broker allows (git_broker.refusedConfigKey) plus host git's own (hostRefusedConfigKey): keys the
//            forced `-c` set below overrides (fsmonitor, and hooksPath when no repository hook runs) and keys that
//            start nothing (git-flow, VS Code, gh, submodule registrations). A filter, diff or merge driver, include,
//            pager, ssh command, credential helper, alias, signature format or submodule update command refuses the
//            call with the key named, and so does a config that cannot be read. Those two files are all the repository
//            config git reads.
//   forced   the broker's own `-c` set (git_broker.forcedConfig: no hooks folder, fsmonitor off,
//            https-only protocols, no submodule recursion, no pager) and its environment (git_broker.brokerEnv: no
//            inherited GIT_*, no prompts, a no-op editor), with LUCID's tokens and every provider key scrubbed out
//            first (child_env.ts, ADR-0804), so a hook or a program git starts never reads a model key. Provider
//            names that cannot be read refuse the call (fail-closed). One exception: `repoHooks`, for the commit
//            panel's Commit, runs hooks from the repository's own folder, `<common dir>/hooks`, named on the command
//            line so no config can point them anywhere else. git_ai.ts refuses that Commit under a managed policy
//            that requires exec isolation (ADR-0783 amendment), so those hooks never run on the host there.
//   offline  an object a partial clone lacks is not downloaded (GIT_NO_LAZY_FETCH), except for `lazyFetch`: checking
//            out a lane's new worktree needs its files.
//   end      a call that runs out of time ends git and its process group, and nothing waits for their output.
//
// A repository of LUCID's own (the report's copy of a remote, report_copy.ts) is read and fetched with ownGit: the same
// forced config and environment on a git dir whose config LUCID wrote, so no other repository's config is read. Its
// fetch (`network`) reads no global or system config either: LUCID writes the user's settings for it into the copy.
//
// Diff-like callers add `--no-textconv --no-ext-diff`, so a driver the user defined globally never runs on
// agent-written files either.

import { existsSync, realpathSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { gitExe } from "../harness/runs/sandbox_exec.ts";
import { liveProviderNames, scrubChildEnv } from "./child_env.ts";
import { system32Exe } from "./exe_path.ts";
import { brokerEnv, emptyHooksDir, forcedConfig, hold, keyLabel, refusedConfigKey } from "./git_broker.ts";
import { gitDirOf, keyOf } from "./repo_fs.ts";

export interface HostGitResult {
  /** Exit 0, or output cut at `cap` (the caller reads what it got). */
  ok: boolean;
  code: number;
  out: string;
  err: string;
  capped: boolean;
  /** Why LUCID did not run git on this repository (a refused or unreadable config, a folder it could not hold), or
   *  null. When set, `err` says the same. */
  refused: string | null;
  /** The config key a refusal is about, when it is about one, as keyLabel writes it. */
  refusedKey?: string;
}

export interface HostGitOptions {
  timeoutMs?: number;
  /** Stdout bytes kept; past it git is stopped and the result is ok and `capped`. */
  cap?: number;
  /** Run hooks from the repository's own hooks folder (`<common dir>/hooks`) instead of none. */
  repoHooks?: boolean;
  /** The call rewrites the repository config (`branch -d` drops the branch's section), so the config is checked but
   *  not held open: git must replace it. Such a call runs nothing from config (no hook, filter or pager). */
  writesConfig?: boolean;
  /** `dir` must be the top folder of the repository: a folder whose own `.git` is empty or broken is then outside any
   *  repository, never part of one around it. */
  top?: boolean;
  /** Let git download an object the repository lacks from its remote (a partial clone). */
  lazyFetch?: boolean;
  stdin?: string;
  /** Extra environment, kept as given (never scrubbed). GIT_DIR, GIT_COMMON_DIR and GIT_WORK_TREE are always the
   *  ones found. */
  env?: Record<string, string>;
  /** The provider env names scrubbed from the engine's environment (default: child_env.liveProviderNames). */
  providerNames?: Iterable<string>;
}

export interface HostRepoPaths { gitDir: string; commonDir: string; top: string }

const TIMEOUT_MS = 60_000;
const OUT_CAP = 64 * 1024 * 1024;

/** The engine's environment minus LUCID's tokens and every provider key (child_env.scrubChildEnv), minus every GIT_*
 *  and proxy variable, plus the broker's (read at each call). */
const baseEnv = (providerNames: readonly string[], keep: readonly string[] = []): Record<string, string> =>
  ({ ...brokerEnv(scrubChildEnv(process.env, providerNames, keep), { gitDir: null, workTree: null, proxyUrl: null }), GIT_NO_LAZY_FETCH: "1" });

/** The provider env names to scrub: the caller's, else Settings > Providers'. A string when they cannot be read. */
function scrubNames(given: Iterable<string> | undefined): string[] | string {
  try { return [...(given ?? liveProviderNames())]; } catch (e) {
    return `LUCID could not read the provider key names to keep them out of git's environment, so it did not run git: ${e instanceof Error ? e.message : String(e)}`;
  }
}

/** The broker's forced `-c` set with `hooksDir` as the hooks folder, plus `safe.directory=*` (the repo_probe rule:
 *  a repository on a share owned by another account is still the user's to read). */
const forced = (hooksDir: string): string[] => ["-c", "safe.directory=*", ...forcedConfig({ hooksDir, proxyUrl: null })];

const LATE = "git gave no answer in time";

/** End git: its process group, or its process tree on Windows. */
function endAll(p: Bun.Subprocess): void {
  if (process.platform === "win32") {
    try { Bun.spawn([system32Exe("taskkill.exe"), "/PID", String(p.pid), "/T", "/F"], { stdin: "ignore", stdout: "ignore", stderr: "ignore", windowsHide: true }); } catch { /* git alone, below */ }
    setTimeout(() => p.kill(), 1_000);
    return;
  }
  const signal = (s: NodeJS.Signals): void => { try { process.kill(-p.pid, s); } catch { /* all of them ended */ } };
  signal("SIGTERM"); // lets git remove its lock files
  setTimeout(() => signal("SIGKILL"), 1_000);
}

async function run(argv: readonly string[], env: Record<string, string>, timeoutMs: number, cap: number, stdin?: string): Promise<Omit<HostGitResult, "refused">> {
  try {
    // Its own process group, so endAll reaches a transport helper too.
    const p = Bun.spawn([gitExe(), ...argv], { cwd: tmpdir(), env, stdin: stdin === undefined ? "ignore" : Buffer.from(stdin), stdout: "pipe", stderr: "pipe", windowsHide: true, detached: process.platform !== "win32" });
    const out = p.stdout.getReader(), errors = p.stderr.getReader(); // drained side by side, so a chatty stderr cannot stall git
    let capped = false, late = false;
    // Nothing waits for a pipe a process git started still holds.
    const stop = (): void => {
      if (p.exitCode === null && p.signalCode === null) endAll(p);
      for (const r of [out, errors]) r.cancel().catch(() => {});
    };
    const timer = setTimeout(() => { late = p.exitCode === null; stop(); }, timeoutMs);
    const read = async (r: typeof out, max: number, full: () => void): Promise<string> => {
      const chunks: Uint8Array[] = [];
      let size = 0;
      for (;;) {
        const { done, value } = await r.read();
        if (done) break;
        if (size + value.byteLength > max) { chunks.push(value.subarray(0, max - size)); full(); break; }
        chunks.push(value);
        size += value.byteLength;
      }
      return Buffer.concat(chunks).toString("utf8");
    };
    const [text, err] = await Promise.all([read(out, cap, () => { capped = true; stop(); }), read(errors, OUT_CAP, stop)]);
    const code = await p.exited;
    clearTimeout(timer);
    return { ok: !late && (capped || code === 0), code, out: text, err: late ? LATE : err.trim(), capped };
  } catch (e) {
    return { ok: false, code: -1, out: "", err: e instanceof Error ? e.message : String(e), capped: false };
  }
}

/** Where the repository holding `dir` keeps its files, as git finds them with the forced config (rev-parse runs no
 *  hook, filter or fsmonitor). `err` is git's own answer for a folder outside any repository, or why git did not run
 *  (`providerNames` as in HostGitOptions). */
export async function hostRepoPaths(dir: string, o: { providerNames?: Iterable<string>; timeoutMs?: number } = {}): Promise<HostRepoPaths | { err: string }> {
  const names = scrubNames(o.providerNames);
  if (typeof names === "string") return { err: names };
  const r = await run([...forced(emptyHooksDir()), "-C", dir, "rev-parse", "--path-format=absolute", "--git-dir", "--git-common-dir", "--show-toplevel"], baseEnv(names), o.timeoutMs ?? TIMEOUT_MS, 64 * 1024);
  const [gitDir, commonDir, top] = r.out.split(/\r?\n/).map((s) => s.trim());
  if (r.code !== 0 || !gitDir || !commonDir || !top) return { err: r.err || "not a git repository" };
  return { gitDir: resolve(gitDir), commonDir: resolve(commonDir), top: resolve(top) };
}

/** Keys host git may read beyond the broker's allowlist. Each is either overridden by the forced `-c` set or the
 *  environment on every call (both beat every config file, so the repository's value is never used) or never read by
 *  git to run anything. Exec-capable keys (filter.*, diff.*.textconv, diff.*.command,
 *  diff.external, merge.*.driver, include*, core.sshCommand, core.pager, credential.*, gpg.program,
 *  submodule.*.update) match none of these and stay refused, and so do alias.* and gpg.format, which can
 *  decide what git starts. */
const HOST_ALLOW: readonly RegExp[] = [
  // Forced on every call by forcedConfig (fsmonitor off, no submodule recursion, no auto setup, no detached gc).
  /^core\.fsmonitor$/i, /^submodule\.recurse$/i, /^diff\.ignoresubmodules$/i, /^fetch\.recursesubmodules$/i,
  /^push\.recursesubmodules$/i, /^branch\.autosetupmerge$/i, /^gc\.autodetach$/i, /^maintenance\.autodetach$/i,
  // Inert keys tools write: VS Code's merge base, the GitHub PR extension's PR link, gh's resolved remote.
  /^branch\..+\.(vscode-merge-base|github-pr-owner-number)$/i, /^remote\..+\.gh-resolved$/i,
  // An initialized submodule's registration, and the pathspec `git clone --recurse-submodules` writes
  // (`submodule.active=.`). With submodule.recurse forced off git never recurses into one, and LUCID's status and
  // diff pass --ignore-submodules=dirty; `update` (which may name a command) is not listed.
  /^submodule\..+\.(url|active|branch|shallow)$/i, /^submodule\.active$/i,
  /^core\.editor$/i, // unused: brokerEnv sets GIT_EDITOR
  /^core\.worktree$/i, // pinned: GIT_WORK_TREE, on the folder whose own .git this is (hostGit)
  /^extensions\.worktreeconfig$/i, // checked: config.worktree has the same rules (hostGit)
  /^blame\.ignorerevsfile$/i, /^core\.excludesfile$/i, // lists: commit ids, file patterns
  /^core\.compression$/i, /^pack\.threads$/i, /^merge\.renamelimit$/i, /^http\.postbuffer$/i, // numbers
  /^push\.gpgsign$/i, /^difftool\.prompt$/i, // switches
  /^gitflow\../i, /^remote\..+\.lfsurl$/i, /^branch\..+\.gh-merge-base$/i, // foreign: git-flow, git-lfs and gh read them
];

/** PURE: the first repository config key host git must not read, or null. The broker's allowlist plus HOST_ALLOW;
 *  `core.hooksPath` too when the call runs no repository hook (`repoHooks` false), since the forced
 *  `core.hooksPath=<empty folder>` overrides it. With `repoHooks` the repository asked for hooks somewhere LUCID
 *  would not run them from, so the call is refused with that key named rather than running a different hook set. */
export function hostRefusedConfigKey(keys: readonly string[], o: { repoHooks: boolean }): string | null {
  return keys.find((k) => refusedConfigKey([k]) !== null && !HOST_ALLOW.some((re) => re.test(k)) && (o.repoHooks || !/^core\.hookspath$/i.test(k))) ?? null;
}

/** Null when every key in the config file is one host git may read; else why git does not run there. `fixed`: the config
 *  may not turn on a second file, since there is none that could be held. */
async function configRefusal(config: string, providerNames: readonly string[], repoHooks: boolean, timeoutMs: number, fixed: boolean): Promise<{ why: string; key?: string } | null> {
  const r = await run(["config", "--file", config, "--list", "--name-only", "-z"], baseEnv(providerNames), timeoutMs, 1024 * 1024);
  if (!r.ok || r.capped) return { why: `LUCID could not read ${config} to check it, so it does not run git on this repository: ${r.err.split(/\r?\n/).pop() || "unknown error"}` };
  const keys = r.out.split("\0").filter(Boolean);
  const bad = hostRefusedConfigKey(keys, { repoHooks }) ?? (fixed ? keys.find((k) => /^extensions\.worktreeconfig$/i.test(k)) : undefined);
  return bad
    ? { key: keyLabel(bad), why: `This repository's config (${config}) sets "${keyLabel(bad)}", which could make git run a program as you, so LUCID does not run git on it. Remove that setting or use your own git tool.` }
    : null;
}

function sameFolder(a: string, b: string): boolean {
  if (keyOf(resolve(a)) === keyOf(resolve(b))) return true;
  try { return realpathSync.native(a) === realpathSync.native(b); } catch { return false; }
}

export interface OwnGitOptions {
  timeoutMs?: number;
  stdin?: string;
  /** Another repository's `objects` folder, read for the objects this one does not have. */
  objects?: string;
  /** Network calls only: ssh is allowed beside https, with `ssh` (the user's own core.sshCommand, "" for none). ssh and
   *  the user's login helper are told not to ask, so an unknown host or a locked key fails. The user's proxy, ssh and
   *  git host token variables apply. No redirect is followed. An https transfer that stalls ends by itself soon
   *  after `timeoutMs`. */
  network?: { ssh: string };
  env?: Record<string, string>;
}

/** The variables git host logins are read from (gh, glab, tea, the AWS CodeCommit helper): kept for a network call, where
 *  only git and the user's own login helper see them. */
const HOST_TOKENS = ["GH_TOKEN", "GITHUB_TOKEN", "GH_ENTERPRISE_TOKEN", "GITHUB_ENTERPRISE_TOKEN", "GITLAB_TOKEN", "GITLAB_ACCESS_TOKEN", "OAUTH_TOKEN", "GITEA_TOKEN",
  "AWS_ACCESS_KEY_ID", "AWS_SECRET_ACCESS_KEY", "AWS_SESSION_TOKEN"];

const ASK_NOTHING = "-o BatchMode=yes -o ConnectTimeout=15";
/** PURE: an ssh command that is told not to ask. The options of `ssh` and PuTTY's plink stand right after the program,
 *  so they count before any later one; another command gets ssh's at its end. git itself tells TortoisePlink not to ask. */
export function batchSsh(command: string): string {
  const first = /^\s*(?:"[^"]*"|'[^']*'|\S+)/.exec(command)?.[0] ?? "";
  const after = (options: string): string => `${first} ${options}${command.slice(first.length)}`;
  switch (first.replace(/["'\s]/g, "").split(/[\\/]/).pop()!.replace(/\.exe$/i, "").toLowerCase()) {
    case "ssh": return after(ASK_NOTHING);
    case "plink": return after("-batch");
    case "tortoiseplink": return command;
    default: return `${command} ${ASK_NOTHING}`;
  }
}

/** Run `git <args>` on `gitDir`, a bare repository LUCID made and only LUCID writes (report_copy.ts). Never throws. */
export async function ownGit(gitDir: string, args: readonly string[], o: OwnGitOptions = {}): Promise<HostGitResult> {
  const names = scrubNames(undefined);
  if (typeof names === "string") return { ok: false, code: 128, out: "", err: names, capped: false, refused: names };
  const env: Record<string, string> = { ...baseEnv(names, o.network ? HOST_TOKENS : []), ...o.env, GIT_DIR: gitDir };
  // Quoted, so a ":" or ";" in the path does not end it.
  if (o.objects) env.GIT_ALTERNATE_OBJECT_DIRECTORIES = `"${o.objects.replaceAll("\\", process.platform === "win32" ? "/" : "\\\\").replaceAll('"', '\\"')}"`;
  const net = o.network ? ["-c", "protocol.ssh.allow=always", "-c", "http.followRedirects=false", "-c", "credential.interactive=false"] : [];
  if (o.network) {
    for (const [k, v] of Object.entries(process.env)) if (v !== undefined && /^((https?|all|no)_proxy|GIT_SSH_VARIANT)$/i.test(k)) env[k] = v;
    const program = process.env.GIT_SSH ? `'${process.env.GIT_SSH.replaceAll("'", "'\\''")}'` : "ssh";
    delete env.SSH_ASKPASS;
    Object.assign(env, { GIT_SSH_COMMAND: batchSsh(process.env.GIT_SSH_COMMAND || o.network.ssh || program), SSH_ASKPASS_REQUIRE: "never", GCM_INTERACTIVE: "never", GIT_CONFIG_GLOBAL: "/dev/null", GIT_CONFIG_NOSYSTEM: "1",
      GIT_HTTP_LOW_SPEED_LIMIT: "1000", GIT_HTTP_LOW_SPEED_TIME: String(Math.ceil((o.timeoutMs ?? TIMEOUT_MS) / 1000) + 5) });
  }
  return { ...(await run([...forced(emptyHooksDir()), ...net, ...args], env, o.timeoutMs ?? TIMEOUT_MS, OUT_CAP, o.stdin)), refused: null };
}

/** Run `git -C dir <args>` as the user under the rules in the header. Never throws. */
export async function hostGit(dir: string, args: readonly string[], o: HostGitOptions = {}): Promise<HostGitResult> {
  const refuse = (why: string, key?: string): HostGitResult => ({ ok: false, code: 128, out: "", err: why, capped: false, refused: why, ...(key ? { refusedKey: key } : {}) });
  const names = scrubNames(o.providerNames);
  if (typeof names === "string") return refuse(names);
  const found = await hostRepoPaths(dir, { providerNames: names, timeoutMs: o.timeoutMs });
  if ("err" in found) return { ok: false, code: 128, out: "", err: found.err, capped: false, refused: null };
  if (o.top && !sameFolder(found.top, dir)) return { ok: false, code: 128, out: "", err: "not a git repository", capped: false, refused: null };
  // core.worktree can name any folder as the work tree; only the one whose own `.git` leads here is used.
  const own = await gitDirOf(found.top);
  if (!own || !sameFolder(own, found.gitDir)) return refuse(`The git settings of this repository (core.worktree) name ${found.top} as its folder, which is not where the repository is, so LUCID does not run git on it.`, "core.worktree");
  const config = join(found.commonDir, "config"), treeConfig = join(found.gitDir, "config.worktree");
  const configs = existsSync(treeConfig) ? [config, treeConfig] : [config];
  const held: { close(): void }[] = [];
  try {
    if (process.platform === "win32") {
      const pins: [string, { dir?: boolean }][] = [[found.commonDir, { dir: true }]];
      if (found.gitDir.toLowerCase() !== found.commonDir.toLowerCase()) pins.push([found.gitDir, { dir: true }]);
      // A repoHooks call (Commit) runs the repository's own hooks, agent-writable code the user chose to run, so a
      // config hold would guard nothing there; it would only make a hook's own `git config`, or the user's in a
      // terminal, fail for as long as the hooks run (review of #868, N2). The config is still checked.
      if (!o.writesConfig && !o.repoHooks) pins.push(...configs.map((c): [string, { dir?: boolean }] => [c, {}]));
      for (const [path, how] of pins) {
        const h = hold(path, how);
        if (!h) return refuse(`LUCID could not hold ${path} while git runs (another program has it open or it is gone), so it did not run git. Try again.`);
        held.push(h);
      }
    }
    const fixed = held.length > 0 && configs.length === 1 && !o.writesConfig && !o.repoHooks;
    for (const c of configs) {
      const bad = await configRefusal(c, names, !!o.repoHooks, o.timeoutMs ?? TIMEOUT_MS, fixed);
      if (bad) return refuse(bad.why, bad.key);
    }
    const env = { ...baseEnv(names), ...(o.lazyFetch ? { GIT_NO_LAZY_FETCH: "0" } : {}), ...o.env, GIT_DIR: found.gitDir, GIT_COMMON_DIR: found.commonDir, GIT_WORK_TREE: found.top };
    const hooksDir = o.repoHooks ? join(found.commonDir, "hooks") : emptyHooksDir();
    return { ...(await run([...forced(hooksDir), "-C", dir, ...args], env, o.timeoutMs ?? TIMEOUT_MS, o.cap ?? OUT_CAP, o.stdin)), refused: null };
  } finally {
    for (const h of held) h.close();
  }
}
