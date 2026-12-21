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
//   check    the common dir's config may hold only the keys the agent's broker allows (git_broker.refusedConfigKey)
//            plus host git's own (hostRefusedConfigKey): keys the forced `-c` set below overrides (fsmonitor, and
//            hooksPath when no repository hook runs) and inert keys tools write (VS Code, gh, submodule
//            registrations). A filter, diff or merge driver, include, pager, editor, ssh command, credential helper
//            or submodule update command refuses the call with the key named, and so does a config that cannot be
//            read. That config is all the
//            repository config git reads: a worktree's config.worktree counts only under extensions.worktreeConfig,
//            which the allowlist refuses.
//   forced   the broker's own `-c` set (git_broker.forcedConfig: hooks from an empty host-only folder, fsmonitor off,
//            https-only protocols, no submodule recursion, no pager) and its environment (git_broker.brokerEnv: no
//            inherited GIT_*, no prompts, a no-op editor), with LUCID's tokens and every provider key scrubbed out
//            first (child_env.ts, ADR-0804), so a hook or a program git starts never reads a model key. Provider
//            names that cannot be read refuse the call (fail-closed). One exception: `repoHooks`, for the commit
//            panel's Commit, runs hooks from the repository's own folder, `<common dir>/hooks`, named on the command
//            line so no config can point them anywhere else. git_ai.ts refuses that Commit under a managed policy
//            that requires exec isolation (ADR-0783 amendment), so those hooks never run on the host there.
//
// Diff-like callers add `--no-textconv --no-ext-diff`, so a driver the user defined globally never runs on
// agent-written files either.

import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { gitExe } from "../harness/runs/sandbox_exec.ts";
import { liveProviderNames, scrubChildEnv } from "./child_env.ts";
import { brokerEnv, emptyHooksDir, forcedConfig, hold, refusedConfigKey } from "./git_broker.ts";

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
const baseEnv = (providerNames: readonly string[]): Record<string, string> =>
  brokerEnv(scrubChildEnv(process.env, providerNames), { gitDir: null, workTree: null, proxyUrl: null });

/** The provider env names to scrub: the caller's, else Settings > Providers'. A string when they cannot be read. */
function scrubNames(given: Iterable<string> | undefined): string[] | string {
  try { return [...(given ?? liveProviderNames())]; } catch (e) {
    return `LUCID could not read the provider key names to keep them out of git's environment, so it did not run git: ${e instanceof Error ? e.message : String(e)}`;
  }
}

/** The broker's forced `-c` set with `hooksDir` as the hooks folder, plus `safe.directory=*` (the repo_probe rule:
 *  a repository on a share owned by another account is still the user's to read). */
const forced = (hooksDir: string): string[] => ["-c", "safe.directory=*", ...forcedConfig({ hooksDir, proxyUrl: null })];

async function run(argv: readonly string[], env: Record<string, string>, timeoutMs: number, cap: number): Promise<Omit<HostGitResult, "refused">> {
  try {
    const p = Bun.spawn([gitExe(), ...argv], { cwd: tmpdir(), env, stdin: "ignore", stdout: "pipe", stderr: "pipe", windowsHide: true });
    const timer = setTimeout(() => { try { p.kill(); } catch { /* already exited */ } }, timeoutMs);
    const errText = new Response(p.stderr).text(); // drained alongside stdout, so a chatty stderr cannot stall git
    const chunks: Uint8Array[] = [];
    let size = 0, capped = false;
    const reader = p.stdout.getReader();
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      if (size + value.byteLength > cap) {
        chunks.push(value.subarray(0, cap - size));
        capped = true;
        try { p.kill(); } catch { /* already exited */ }
        break;
      }
      chunks.push(value);
      size += value.byteLength;
    }
    const [err, code] = await Promise.all([errText, p.exited]);
    clearTimeout(timer);
    return { ok: capped || code === 0, code, out: Buffer.concat(chunks).toString("utf8"), err: err.trim(), capped };
  } catch (e) {
    return { ok: false, code: -1, out: "", err: e instanceof Error ? e.message : String(e), capped: false };
  }
}

/** Where the repository holding `dir` keeps its files, as git finds them with the forced config (rev-parse runs no
 *  hook, filter or fsmonitor). `err` is git's own answer for a folder outside any repository, or why git did not run
 *  (`providerNames` as in HostGitOptions). */
export async function hostRepoPaths(dir: string, o: { providerNames?: Iterable<string> } = {}): Promise<HostRepoPaths | { err: string }> {
  const names = scrubNames(o.providerNames);
  if (typeof names === "string") return { err: names };
  const r = await run([...forced(emptyHooksDir()), "-C", dir, "rev-parse", "--path-format=absolute", "--git-dir", "--git-common-dir", "--show-toplevel"], baseEnv(names), TIMEOUT_MS, 64 * 1024);
  const [gitDir, commonDir, top] = r.out.split(/\r?\n/).map((s) => s.trim());
  if (r.code !== 0 || !gitDir || !commonDir || !top) return { err: r.err || "not a git repository" };
  return { gitDir: resolve(gitDir), commonDir: resolve(commonDir), top: resolve(top) };
}

/** Keys host git may read beyond the broker's allowlist. Each is either overridden by the forced `-c` set on every
 *  call (command-line config beats every config file, so the repository's value is never used) or written by a
 *  common tool and never read by git to run anything. Exec-capable keys (filter.*, diff.*.textconv, diff.*.command,
 *  diff.external, merge.*.driver, include*, core.sshCommand, core.pager, core.editor, credential.*,
 *  submodule.*.update, alias.*) match none of these and stay refused. */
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
];

/** PURE: the first repository config key host git must not read, or null. The broker's allowlist plus HOST_ALLOW;
 *  `core.hooksPath` too when the call runs no repository hook (`repoHooks` false), since the forced
 *  `core.hooksPath=<empty folder>` overrides it. With `repoHooks` the repository asked for hooks somewhere LUCID
 *  would not run them from, so the call is refused with that key named rather than running a different hook set. */
export function hostRefusedConfigKey(keys: readonly string[], o: { repoHooks: boolean }): string | null {
  return keys.find((k) => refusedConfigKey([k]) !== null && !HOST_ALLOW.some((re) => re.test(k)) && (o.repoHooks || !/^core\.hookspath$/i.test(k))) ?? null;
}

/** Null when every key in the repository config is one host git may read; else why git does not run there. */
async function configRefusal(config: string, providerNames: readonly string[], repoHooks: boolean): Promise<string | null> {
  const r = await run(["config", "--file", config, "--list", "--name-only", "-z"], baseEnv(providerNames), TIMEOUT_MS, 1024 * 1024);
  if (r.code !== 0) return `LUCID could not read ${config} to check it, so it does not run git on this repository: ${r.err.split(/\r?\n/).pop() || "unknown error"}`;
  const bad = hostRefusedConfigKey(r.out.split("\0").filter(Boolean), { repoHooks });
  return bad
    ? `This repository's config (${config}) sets "${bad}", which could make git run a program as you, so LUCID does not run git on it. Remove that setting (git config --unset ${bad}) or use your own git tool.`
    : null;
}

/** Run `git -C dir <args>` as the user under the rules in the header. Never throws. */
export async function hostGit(dir: string, args: readonly string[], o: HostGitOptions = {}): Promise<HostGitResult> {
  const refuse = (why: string): HostGitResult => ({ ok: false, code: 128, out: "", err: why, capped: false, refused: why });
  const names = scrubNames(o.providerNames);
  if (typeof names === "string") return refuse(names);
  const found = await hostRepoPaths(dir, { providerNames: names });
  if ("err" in found) return { ok: false, code: 128, out: "", err: found.err, capped: false, refused: null };
  const config = join(found.commonDir, "config");
  const held: { close(): void }[] = [];
  try {
    if (process.platform === "win32") {
      const pins: [string, { dir?: boolean }][] = [[found.commonDir, { dir: true }]];
      if (found.gitDir.toLowerCase() !== found.commonDir.toLowerCase()) pins.push([found.gitDir, { dir: true }]);
      // A repoHooks call (Commit) runs the repository's own hooks, agent-writable code the user chose to run, so a
      // config hold would guard nothing there; it would only make a hook's own `git config`, or the user's in a
      // terminal, fail for as long as the hooks run (review of #868, N2). The config is still checked.
      if (!o.writesConfig && !o.repoHooks) pins.push([config, {}]);
      for (const [path, how] of pins) {
        const h = hold(path, how);
        if (!h) return refuse(`LUCID could not hold ${path} while git runs (another program has it open or it is gone), so it did not run git. Try again.`);
        held.push(h);
      }
    }
    const bad = await configRefusal(config, names, !!o.repoHooks);
    if (bad) return refuse(bad);
    const env = { ...baseEnv(names), ...o.env, GIT_DIR: found.gitDir, GIT_COMMON_DIR: found.commonDir, GIT_WORK_TREE: found.top };
    const hooksDir = o.repoHooks ? join(found.commonDir, "hooks") : emptyHooksDir();
    return { ...(await run([...forced(hooksDir), "-C", dir, ...args], env, o.timeoutMs ?? TIMEOUT_MS, o.cap ?? OUT_CAP)), refused: null };
  } finally {
    for (const h of held) h.close();
  }
}
