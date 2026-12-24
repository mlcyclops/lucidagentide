// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/host_git.ts: the arguments and the environment git is started with,
// read from a stand-in `git` that prints what it was given (unix only):
//   bun native/crates/lucid-workspace/diff/cases_host_git.ts
// Run it in a tree holding the source PORTING.md names. LUCID_DIFF_OUT: the fixture folder to write.

import { chmodSync, mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { desktop, emit, rec } from "./lib.ts";

const root = realpathSync(mkdtempSync(join(tmpdir(), "lucid-diff-hostgit-")));
mkdirSync(join(root, "bin"));
mkdirSync(join(root, "repo", ".git"), { recursive: true });
writeFileSync(join(root, "repo", ".git", "config"), "");
// No saved keys: the engine would move them into the OS key store.
writeFileSync(join(root, "settings.json"), "{}");
const repo = join(root, "repo");
// The command of a case starts with "zz-cmd": then it prints its arguments and environment.
writeFileSync(join(root, "bin", "git"), `#!/bin/sh
for a; do
  if [ "$a" = zz-cmd ]; then printf '%s\\0' "$@"; printf '\\1\\0'; exec /usr/bin/env -0; fi
  if [ "$a" = rev-parse ]; then printf '%s\\n' "${repo}/.git" "${repo}/.git" "${repo}"; exit 0; fi
done
exit 0
`);
chmodSync(join(root, "bin", "git"), 0o755);

const PATH = `${join(root, "bin")}:/usr/bin:/bin`;
process.env.PATH = PATH;
process.env.LUCID_GUI_SETTINGS_FILE = join(root, "settings.json");
// Imported here: the source tree is found at run time, and the two variables above must be set first.
const hg = await import(desktop("host_git"));
const names: string[] = (await import(desktop("child_env"))).liveProviderNames();

let seed = 851;
const next = (n: number) => { seed = (seed * 48271) % 2147483647; return seed % n; };
const pick = <T>(xs: T[]): T => xs[next(xs.length)]!;
const many = <T>(max: number, f: () => T): T[] => Array.from({ length: next(max) }, f);

const envNames = [
  "HOME", "USER", "LANG", "TERM", "XDG_CONFIG_HOME", "SSH_AUTH_SOCK", "SSH_ASKPASS", "DISPLAY",
  "GIT_DIR", "git_dir", "Git_Work_Tree", "GIT_CONFIG_COUNT", "GIT_CONFIG_KEY_0", "GIT_EXEC_PATH", "GIT_SSH", "GIT_SSH_COMMAND", "GIT_SSH_VARIANT", "GIT_ASKPASS", "GIT_SSL_CAINFO",
  "http_proxy", "HTTPS_PROXY", "All_Proxy", "NO_PROXY", "no_proxy", "FTP_PROXY",
  "LUCID_DATA_ROOT", "lucid_token", "OMP_PROFILE", "PI_CONFIG_DIR", "ASKSAGE_X", "XLUCID_A", "PIPE",
  "ELECTRON_RUN_AS_NODE", "electron_no_attach_console", "ELECTRON_X",
  "OPENAI_API_KEY", "ANTHROPIC_API_KEY", "openai_api_key", "MY_TOKEN", "GH_TOKEN", "GITHUB_TOKEN", "gitlab_token", "OAUTH_TOKEN", "AWS_ACCESS_KEY_ID", "AWS_SECRET_ACCESS_KEY", "AWS_SESSION_TOKEN",
  "DB_PASSWORD", "A_SECRET", "A_SECRET_KEY", "A_ACCESS_KEY", "TOKEN", "TOKENS_USED", "SECRET_NAME", "GEMINI_KEY", "ZED_CRED", "zed_cred", "OTHER_NAME", "PROVIDER_ONE", "provider_one",
];
const values = ["", "1", "v", "a b", "/x/y", "ssh", "ssh -i k", "'/opt/my ssh'", "plink.exe", "it's", "caf\u00e9", "a=b", "line\nbreak", "http://p:1", "  "];
const randomEnv = (): Record<string, string> => {
  const env: Record<string, string> = { PATH };
  for (let i = next(14); i > 0; i--) env[pick(envNames)] = pick(values);
  return env;
};
const paths = ["/o/objects", "/o:x;y/objects", "/q\"uote/objects", "/back\\slash/objects", "/sp ace/objects", "", "/\u00fc/objects"];
const words = ["log", "-n", "5", "--", "status", "", "a b", "-c", "core.x=y", "--upload-pack=x", "\u00e9", "HEAD"];
const args = () => ["zz-cmd", ...many(4, () => pick(words))];
const extra = () => Object.fromEntries(many(3, () => [pick(["X_ONE", "GIT_OPTIONAL_LOCKS", "GIT_NO_LAZY_FETCH", "HOME", "LUCID_REPORT_TIPS", "GIT_DIR"]), pick(values)]));

// What sh adds by itself.
const SKIP: Record<string, true> = { PWD: true, OLDPWD: true, SHLVL: true, _: true };
const read = (out: string) => {
  const parts = out.split("\0");
  const at = parts.indexOf("\x01");
  const env = Object.fromEntries(parts.slice(at + 1).filter(Boolean).map((l) => [l.slice(0, l.indexOf("=")), l.slice(l.indexOf("=") + 1)] as const).filter(([k]) => !SKIP[k]));
  return { argv: parts.slice(0, at), env };
};
const under = <T>(x: T): T => JSON.parse(JSON.stringify(x).replaceAll(root, "<ROOT>"));

const real = { ...process.env };
function withEnv<T>(env: Record<string, string>, work: () => Promise<T>): Promise<T> {
  for (const k of Object.keys(process.env)) delete process.env[k];
  Object.assign(process.env, env);
  return work().finally(() => {
    for (const k of Object.keys(process.env)) delete process.env[k];
    Object.assign(process.env, real);
  });
}

const user = [];
for (let i = 0; i < 500; i++) {
  const env = randomEnv(), providerNames = many(3, () => pick(["PROVIDER_ONE", "provider_one", "HOME", "ZED_CRED"]));
  const a = args(), o = { repoHooks: next(3) === 0, lazyFetch: next(3) === 0, env: extra() };
  const r = await withEnv(env, () => hg.hostGit(repo, a, { ...o, providerNames }));
  if (!r.ok) throw new Error(`user ${i}: ${r.err}`);
  const { env: added, ...rest } = o;
  user.push(rec(under({ env, providerNames, args: a, ...rest, extra: added }), under(read(r.out))));
}

const own = [];
for (let i = 0; i < 500; i++) {
  const env = randomEnv(), a = args();
  const o = {
    ...(next(2) ? { network: { ssh: pick(["", "ssh -i user-key", "my-ssh", "'C:\\PuTTY\\plink.exe'"]) } } : {}),
    ...(next(2) ? { objects: pick(paths) } : {}),
    ...(next(2) ? { timeoutMs: pick([1, 999, 1000, 1001, 8000, 25000]) * 4 } : {}),
    env: extra(),
  };
  const gitDir = join(root, "own.git");
  const r = await withEnv(env, () => hg.ownGit(gitDir, a, o));
  if (!r.ok) throw new Error(`own ${i}: ${r.err}`);
  const { env: added, ...rest } = o;
  own.push(rec(under({ env, gitDir, args: a, ...rest, extra: added }), under(read(r.out))));
}

const head = ["", " ", "\t", "ssh", "plink", "PLINK.EXE", "tortoiseplink.exe", "TortoisePlink", "\"C:/P F/ssh.exe\"", "'/usr/bin/ssh'", "\"ssh", "'", "\"\"", "sh", "my-ssh", "a/ssh", "a\\plink.exe", "s\"s\"h", "env"];
const tail = ["", " -i k", " -o BatchMode=no", "  -v ", "\t-p 22", " 'a b'", "x", " ;x", "\n-v"];
const ssh = Array.from({ length: 300 }, () => { const c = pick(["", " "]) + pick(head) + pick(tail) + pick(tail); return rec(c, hg.batchSsh(c)); });

const keys = [
  "core.repositoryformatversion", "core.fsmonitor", "core.hookspath", "core.hooksPath", "Core.HooksPath", "core.pager", "core.sshcommand", "core.editor", "core.worktree", "core.askpass",
  "remote.origin.url", "remote.a.b.gh-resolved", "remote.o.lfsurl", "remote.o.uploadpack", "branch.m.vscode-merge-base", "branch.a.b.github-pr-owner-number", "branch.x.gh-merge-base", "branch..gh-merge-base",
  "submodule.active", "submodule.l.url", "submodule.l.update", "submodule.recurse", "diff.ignoresubmodules", "diff.x.textconv", "diff.external", "filter.x.clean", "alias.st",
  "gitflow.a", "gitflow.", "gitflow", "include.path", "gpg.format", "push.gpgsign", "http.postbuffer", "http.proxy", "extensions.worktreeconfig", "blame.ignorerevsfile", "pack.threads", "a.b\nc",
];
const refused = Array.from({ length: 400 }, () => {
  const k = many(5, () => pick(keys)), repoHooks = next(2) === 0;
  return rec({ keys: k, repoHooks }, hg.hostRefusedConfigKey(k, { repoHooks }));
});

rmSync(root, { recursive: true, force: true });
emit("host_git", { names: [rec(null, names)], user, own, ssh, refused });
