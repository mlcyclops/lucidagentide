// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/host_git.test.ts - ADR-0804: a repository's own hook, run by LUCID's host git (the commit panel's Commit,
// `repoHooks`), never inherits a provider key or a LUCID token from the engine. A real git runs a real pre-commit hook
// that writes its environment to a file.

import { afterEach, describe, expect, test } from "bun:test";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { emptyHooksDir } from "./git_broker.ts";
import { batchSsh, hostGit, hostRefusedConfigKey, ownGit, type HostGitResult } from "./host_git.ts";

const dirs: string[] = [];
afterEach(() => { for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 }); });

const PARENT: Record<string, string> = {
  HOSTGIT_TEST_PROVIDER: "provider-secret-1",
  HOSTGIT_TEST_API_KEY: "shape-secret-2",
  LUCID_HOSTGIT_TEST_TOKEN: "lucid-secret-3",
  HOSTGIT_TEST_KEEP: "kept-4",
};

describe("host git's environment", () => {
  test("a repository hook gets no provider key and no LUCID token; PATH, HOME, other variables and the caller's env still reach it", async () => {
    const base = mkdtempSync(join(tmpdir(), "lucid-hostgit-env-"));
    dirs.push(base);
    const repo = join(base, "repo");
    mkdirSync(repo);
    const init = Bun.spawnSync(["git", "init", "-q", "-b", "main"], { cwd: repo, stdout: "pipe", stderr: "pipe" });
    expect(init.exitCode).toBe(0);
    const dump = join(base, "hook-env.txt").replace(/\\/g, "/");
    const hook = join(repo, ".git", "hooks", "pre-commit");
    writeFileSync(hook, `#!/bin/sh\nenv > "${dump}"\n`);
    chmodSync(hook, 0o755);

    const saved = Object.fromEntries(Object.keys(PARENT).map((k) => [k, process.env[k]]));
    Object.assign(process.env, PARENT);
    let r: HostGitResult | null = null;
    try {
      r = await hostGit(repo, ["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", "commit", "-q", "--allow-empty", "-m", "x"], {
        repoHooks: true,
        providerNames: ["HOSTGIT_TEST_PROVIDER"],
        env: { HOSTGIT_TEST_CALLER: "caller-5" },
      });
    } finally {
      for (const [k, v] of Object.entries(saved)) { if (v === undefined) delete process.env[k]; else process.env[k] = v; }
    }
    expect(r?.refused).toBeNull();
    expect(r?.ok).toBe(true);
    const env = readFileSync(dump, "utf8");
    expect(env).not.toContain("provider-secret-1");
    expect(env).not.toContain("shape-secret-2");
    expect(env).not.toContain("lucid-secret-3");
    expect(env).toContain("HOSTGIT_TEST_KEEP=kept-4");
    expect(env).toContain("HOSTGIT_TEST_CALLER=caller-5");
    expect(env).toMatch(/^PATH=./im);
    expect(env).toMatch(/^HOME=./im);
  }, 30_000);

  test("a repository hooksPath refuses a repoHooks call (Commit) with the key named, and nothing runs", async () => {
    const base = mkdtempSync(join(tmpdir(), "lucid-hostgit-hp-"));
    dirs.push(base);
    const repo = join(base, "repo");
    mkdirSync(repo);
    expect(Bun.spawnSync(["git", "init", "-q", "-b", "main"], { cwd: repo }).exitCode).toBe(0);
    expect(Bun.spawnSync(["git", "config", "core.hooksPath", ".githooks"], { cwd: repo }).exitCode).toBe(0);
    const marker = join(base, "ran").replace(/\\/g, "/");
    mkdirSync(join(repo, ".githooks"));
    writeFileSync(join(repo, ".githooks", "pre-commit"), `#!/bin/sh\necho ran > "${marker}"\n`);
    chmodSync(join(repo, ".githooks", "pre-commit"), 0o755);
    const r = await hostGit(repo, ["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "x"], { repoHooks: true, providerNames: [] });
    expect(r.ok).toBe(false);
    expect(r.refused).toContain(`"core.hookspath"`);
    expect(existsSync(marker)).toBe(false);
    const status = await hostGit(repo, ["status", "--porcelain"], { providerNames: [] });
    expect(status.refused).toBeNull();
    expect(status.ok).toBe(true);
  }, 30_000);

  // Review of #868 (N2): Commit's hooks are the repository's own code; a config hold during them guarded nothing and
  // made a hook's own `git config` (and the user's, in a terminal) fail for as long as they ran.
  test("a repoHooks call does not hold the config: a hook can write it, and the commit goes through", async () => {
    const base = mkdtempSync(join(tmpdir(), "lucid-hostgit-cfg-"));
    dirs.push(base);
    const repo = join(base, "repo");
    mkdirSync(repo);
    expect(Bun.spawnSync(["git", "init", "-q", "-b", "main"], { cwd: repo }).exitCode).toBe(0);
    const hook = join(repo, ".git", "hooks", "pre-commit");
    writeFileSync(hook, "#!/bin/sh\ngit config --local core.abbrev 9 || exit 7\n");
    chmodSync(hook, 0o755);
    const r = await hostGit(repo, ["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", "commit", "-q", "--allow-empty", "-m", "x"], { repoHooks: true, providerNames: [] });
    expect(r.refused).toBeNull();
    expect(r.code).toBe(0);
    expect(Bun.spawnSync(["git", "config", "--local", "core.abbrev"], { cwd: repo, stdout: "pipe" }).stdout.toString().trim()).toBe("9");
  }, 30_000);

  test("provider names that cannot be read refuse the call before git runs (fail-closed)", async () => {
    const r = await hostGit(tmpdir(), ["status"], { providerNames: { [Symbol.iterator]: () => { throw new Error("settings unreadable"); } } });
    expect(r.ok).toBe(false);
    expect(r.refused).toContain("settings unreadable");
  });
});

// PR #868 review item 1: host git's own predicate. Keys the forced `-c` set overrides and inert tool keys pass;
// every key that can make git start a program is still refused, with or without repository hooks.
describe("hostRefusedConfigKey", () => {
  const plain = { repoHooks: false }, hooks = { repoHooks: true };
  test("overridden and inert keys pass; core.hooksPath passes only when no repository hook runs", () => {
    const ok = ["core.repositoryformatversion", "core.fsmonitor", "core.hookspath", "branch.main.vscode-merge-base", "branch.feat/x.github-pr-owner-number",
      "remote.origin.gh-resolved", "remote.origin.url", "submodule.lib.url", "submodule.lib.active", "submodule.active", "submodule.recurse", "diff.ignoresubmodules"];
    expect(hostRefusedConfigKey(ok, plain)).toBeNull();
    expect(hostRefusedConfigKey(ok, hooks)).toBe("core.hookspath");
    expect(hostRefusedConfigKey(ok.filter((k) => k !== "core.hookspath"), hooks)).toBeNull();
  });
  test("everyday settings that start nothing pass in both modes", () => {
    const ok = ["blame.ignorerevsfile", "gitflow.branch.master", "gitflow.prefix.feature", "http.postbuffer", "core.excludesfile", "core.compression", "pack.threads", "merge.renamelimit",
      "push.gpgsign", "difftool.prompt", "remote.origin.lfsurl", "branch.feat/x.gh-merge-base", "core.editor", "core.worktree", "extensions.worktreeconfig"];
    for (const o of [plain, hooks]) expect(hostRefusedConfigKey(ok, o)).toBeNull();
  });
  test("every exec-capable key is refused in both modes", () => {
    for (const k of ["filter.lfs.smudge", "filter.x.process", "diff.x.textconv", "diff.x.command", "diff.external", "merge.x.driver", "include.path",
      "includeif.gitdir:~/x.path", "core.sshcommand", "core.pager", "core.askpass", "sequence.editor", "pager.log", "credential.helper", "credential.https://h.helper",
      "submodule.lib.update", "gpg.program", "gpg.format", "alias.st", "alias.lfs", "gpg.ssh.defaultkeycommand", "difftool.x.cmd", "http.proxy", "gitflow", "protocol.ext.allow", "core.gitproxy", "remote.origin.uploadpack"]) {
      expect(hostRefusedConfigKey([k], plain)).toBe(k);
      expect(hostRefusedConfigKey([k], hooks)).toBe(k);
    }
  });
});

describe("settings of a repository that git reads but does not use", () => {
  const tmp = (): string => { const d = mkdtempSync(join(tmpdir(), "lucid-hostgit-use-")); dirs.push(d); return d; };
  const git = (cwd: string, ...args: string[]): string => {
    const r = Bun.spawnSync(["git", "-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false", "-c", "protocol.file.allow=always", ...args], { cwd, stdout: "pipe", stderr: "pipe" });
    if (r.exitCode !== 0) throw new Error(`git ${args.join(" ")}: ${r.stderr.toString()}`);
    return r.stdout.toString().trim();
  };
  const repo = (base: string, name: string): string => {
    const d = join(base, name);
    mkdirSync(d, { recursive: true });
    git(d, "init", "-q", "-b", "main");
    git(d, "commit", "-q", "--allow-empty", "-m", "one");
    return d;
  };

  test("an editor starts nothing", async () => {
    const base = tmp(), d = repo(base, "r");
    const marker = join(base, "ran").replaceAll("\\", "/");
    git(d, "config", "core.editor", `touch "${marker}" #`);
    for (const args of [["log", "-1"], ["status"], ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false", "commit", "-q", "--allow-empty", "-e", "-m", "x"]]) {
      expect(await hostGit(d, args, { providerNames: [], repoHooks: args.includes("commit") })).toMatchObject({ ok: true, refused: null });
    }
    expect(existsSync(marker)).toBe(false);
  }, 30_000);

  test("an alias named like the user's login helper: the call is refused with the key named", async () => {
    const base = tmp(), d = repo(base, "r");
    writeFileSync(join(d, "a.txt"), "a\n");
    git(d, "add", "-A");
    git(d, "commit", "-q", "-m", "two");
    const id = git(d, "rev-parse", "HEAD:a.txt"), marker = join(base, "ran").replaceAll("\\", "/"), global = join(base, "global");
    writeFileSync(global, "[credential]\n\thelper = not-installed\n");
    const server = Bun.serve({ port: 0, hostname: "127.0.0.1", fetch: () => new Response("no", { status: 401, headers: { "www-authenticate": 'Basic realm="x"' } }) });
    try {
      for (const [k, v] of [["remote.origin.url", `http://127.0.0.1:${server.port}/r.git`], ["remote.origin.promisor", "true"], ["extensions.partialclone", "origin"], ["core.repositoryformatversion", "1"], ["alias.credential-not-installed", `!touch "${marker}"`]] as const) git(d, "config", k, v);
      rmSync(join(d, ".git", "objects", id.slice(0, 2), id.slice(2)));
      const r = await hostGit(d, ["-c", "protocol.http.allow=always", "cat-file", "-p", id], { providerNames: [], lazyFetch: true, env: { GIT_CONFIG_GLOBAL: global } });
      expect(existsSync(marker)).toBe(false);
      expect(r).toMatchObject({ ok: false, refusedKey: "alias.credential-not-installed" });
    } finally { await server.stop(true); }
  }, 30_000);

  test("an alias named like a command in the user's filter: the call is refused with the key named", async () => {
    const base = tmp(), d = repo(base, "r");
    writeFileSync(join(d, ".gitattributes"), "*.txt filter=big\n");
    writeFileSync(join(d, "a.txt"), "a\n");
    git(d, "add", "-A");
    git(d, "commit", "-q", "-m", "two");
    const marker = join(base, "ran").replaceAll("\\", "/"), global = join(base, "global");
    writeFileSync(global, '[filter "big"]\n\tclean = git not-installed clean -- %f\n');
    git(d, "config", "alias.not-installed", `!touch "${marker}"; cat #`);
    writeFileSync(join(d, "a.txt"), "b\n");
    const r = await hostGit(d, ["diff", "HEAD"], { providerNames: [], env: { GIT_CONFIG_GLOBAL: global } });
    expect(existsSync(marker)).toBe(false);
    expect(r).toMatchObject({ ok: false, refusedKey: "alias.not-installed" });
  }, 30_000);

  test("core.worktree: a submodule is read, a work tree that is not the repository's own folder is refused", async () => {
    const base = tmp(), lib = repo(base, "lib"), outer = repo(base, "outer");
    git(outer, "submodule", "add", "-q", lib, "sub");
    expect((await hostGit(join(outer, "sub"), ["log", "--format=%s"], { providerNames: [], top: true })).out.trim()).toBe("one");
    const d = repo(join(base, "home"), "r");
    git(d, "config", "core.worktree", join(base, "home"));
    expect(await hostGit(d, ["status"], { providerNames: [] })).toMatchObject({ ok: false, refusedKey: "core.worktree" });
  }, 30_000);

  test("extensions.worktreeConfig: the work tree's own settings are checked too", async () => {
    const d = repo(tmp(), "r");
    git(d, "config", "extensions.worktreeConfig", "true");
    git(d, "config", "--worktree", "core.sparseCheckout", "false");
    expect((await hostGit(d, ["status"], { providerNames: [] })).ok).toBe(true);
    git(d, "config", "--worktree", "filter.x.clean", "cat");
    expect(await hostGit(d, ["status"], { providerNames: [] })).toMatchObject({ ok: false, refusedKey: "filter.<...>.clean" });
  }, 30_000);

  test("an object the repository lacks is not downloaded unless the caller asks for it", async () => {
    const base = tmp(), d = repo(base, "r");
    writeFileSync(join(d, "a.txt"), "a\n");
    git(d, "add", "-A");
    git(d, "commit", "-q", "-m", "two");
    const id = git(d, "rev-parse", "HEAD:a.txt");
    let asked = 0;
    const server = Bun.serve({ port: 0, hostname: "127.0.0.1", fetch: () => { asked++; return new Response("no", { status: 404 }); } });
    try {
      for (const [k, v] of [["remote.origin.url", `http://127.0.0.1:${server.port}/r.git`], ["remote.origin.promisor", "true"], ["extensions.partialclone", "origin"], ["core.repositoryformatversion", "1"]] as const) git(d, "config", k, v);
      rmSync(join(d, ".git", "objects", id.slice(0, 2), id.slice(2)));
      const read = (lazyFetch: boolean) => hostGit(d, ["-c", "protocol.http.allow=always", "cat-file", "-p", id], { providerNames: [], lazyFetch });
      expect((await read(false)).ok).toBe(false);
      expect(asked).toBe(0);
      await read(true);
      if (process.platform !== "win32") expect(asked).toBeGreaterThan(0); // the download itself is checked on Linux and macOS
    } finally { await server.stop(true); }
  }, 30_000);
});

test("a call that runs out of time ends, with git's process group", async () => {
  const base = mkdtempSync(join(tmpdir(), "lucid-hostgit-late-"));
  dirs.push(base);
  Bun.spawnSync(["git", "init", "-q", "--bare", base]);
  let ended = 0;
  const server = Bun.serve({ port: 0, hostname: "127.0.0.1", idleTimeout: 60, fetch: (req) => new Promise<Response>((r) => req.signal.addEventListener("abort", () => { ended++; r(new Response("")); })) });
  try {
    const t = performance.now();
    const r = await ownGit(base, ["-c", "protocol.http.allow=always", "ls-remote", `http://127.0.0.1:${server.port}/r.git`], { timeoutMs: 1_000 });
    expect(r).toMatchObject({ ok: false, err: "git gave no answer in time" });
    expect(performance.now() - t).toBeLessThan(5_000);
    for (let i = 0; i < 40 && !ended; i++) await Bun.sleep(50);
    expect(ended).toBe(1);
  } finally { await server.stop(true); }
}, 30_000);

test("the hooks folder of a host git call holds nothing", () => {
  const p = emptyHooksDir();
  expect(existsSync(join(p, "pre-commit"))).toBe(false);
});

test.each([
  ["ssh", "ssh -o BatchMode=yes -o ConnectTimeout=15"],
  ["ssh -i key -o BatchMode=no", "ssh -o BatchMode=yes -o ConnectTimeout=15 -i key -o BatchMode=no"],
  ['"C:/Program Files/OpenSSH/ssh.exe" -i key', '"C:/Program Files/OpenSSH/ssh.exe" -o BatchMode=yes -o ConnectTimeout=15 -i key'],
  ["'C:\\PuTTY\\plink.exe'", "'C:\\PuTTY\\plink.exe' -batch"],
  ["TortoisePlink.exe", "TortoisePlink.exe"],
  ["my-ssh --work", "my-ssh --work -o BatchMode=yes -o ConnectTimeout=15"],
])("the ssh command %s never asks", (command, quiet) => { expect(batchSsh(command)).toBe(quiet); });
