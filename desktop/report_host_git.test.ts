// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/report_host_git.test.ts - the report collector reads the user's repositories through host_git.ts
// (ADR-0399, ADR-0804): no repository config, hook or helper runs, a repository whose settings host git does not
// read is named in the report, names from the repository never stand where git reads an option, the origin's
// user info never leaves the collector, gh runs on `-R host/owner/repo` from a neutral folder, ssh runs with a
// command LUCID fixes, and a report never writes into the user's repository: it fetches into a copy of LUCID's
// own, so the whole .git folder is byte for byte the same after a report.
//
// Real temp repositories against a local https server (git http-backend behind Bun.serve with a throwaway
// certificate). The collector runs in a child bun whose HOME is a temp folder, so git reads no user config but the
// one written here, and fake `gh` and `ssh` programs on its PATH record how they were started.

import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { chmodSync, closeSync, existsSync, fstatSync, lstatSync, mkdirSync, mkdtempSync, openSync, readdirSync, readFileSync, readlinkSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { renderRepoActivityAnnex, type RepoActivity } from "../harness/brief/repo_activity.ts";
import type { ReportRepo } from "./repo_collect.ts";
import type { SecurityEventInput } from "./audit_export.ts";
import type { Server } from "bun";

const tools = !!Bun.which("git") && !!Bun.which("openssl") && process.platform !== "win32";

let root = "";
let server: Server | null = null;
let base = ""; // https://127.0.0.1:<port>
let gitEnv: Record<string, string> = {};
let childEnv: Record<string, string> = {};

const sh = (cmd: string[], cwd = root): string => {
  const r = Bun.spawnSync(cmd, { cwd, env: gitEnv, stdout: "pipe", stderr: "pipe" });
  if (r.exitCode !== 0) throw new Error(`${cmd.join(" ")}: ${r.stderr.toString()}`);
  return r.stdout.toString();
};
const git = (cwd: string, ...args: string[]): string => sh(["git", ...args], cwd);
let n = 0;
const fresh = (name: string): string => { const d = join(root, `${name}-${++n}`); mkdirSync(d, { recursive: true }); return d; };

// Setup git is synchronous, so it never talks to the server in this process: it clones and pushes by path.
const served = (): string => join(root, "srv", "widget.git");

/** A clone of the served repository, with origin set to `origin` (default: the served https address). */
function cloneServed(origin = `${base}/widget.git`): string {
  const d = join(root, `work-${++n}`);
  git(root, "clone", "-q", served(), d);
  git(d, "remote", "set-url", "origin", origin);
  return d;
}

/** One more commit on the served repository's main, so the next fetch has something to bring. */
function advanceServed(): string {
  const d = join(root, `push-${++n}`);
  git(root, "clone", "-q", served(), d);
  writeFileSync(join(d, `f${n}.txt`), `${n}\n`);
  git(d, "add", "-A");
  git(d, "commit", "-q", "-m", `change ${n}`);
  git(d, "push", "-q", served(), "HEAD:main");
  return git(d, "rev-parse", "HEAD").trim();
}

/** A local repository with one ordinary commit and a second one carrying a signature header. */
function signedRepo(): string {
  const d = fresh("signed");
  git(d, "init", "-q", "-b", "main");
  writeFileSync(join(d, "a.txt"), "a\n");
  git(d, "add", "-A");
  git(d, "commit", "-q", "-m", "one");
  writeFileSync(join(d, "a.txt"), "a\nb\n");
  git(d, "commit", "-q", "-am", "two");
  const [head, ...rest] = git(d, "cat-file", "commit", "HEAD").split("\n\n");
  const body = `${head}\ngpgsig -----BEGIN PGP SIGNATURE-----\n \n AAAA\n -----END PGP SIGNATURE-----\n\n${rest.join("\n\n")}`;
  writeFileSync(join(d, "c.txt.tmp"), body);
  const sha = git(d, "hash-object", "-t", "commit", "-w", join(d, "c.txt.tmp")).trim();
  rmSync(join(d, "c.txt.tmp"));
  git(d, "update-ref", "refs/heads/main", sha);
  return d;
}

/** A script that touches `marker` and exits `code`. */
function markerScript(name: string, marker: string, code = 0): string {
  const p = join(root, "bin-scripts", name);
  mkdirSync(join(root, "bin-scripts"), { recursive: true });
  writeFileSync(p, `#!/bin/sh\ntouch "${marker}"\nexit ${code}\n`);
  chmodSync(p, 0o755);
  return p;
}

beforeAll(async () => {
  if (!tools) return;
  root = mkdtempSync(join(tmpdir(), "report-host-git-"));
  const fakeBin = join(root, "fakebin");
  mkdirSync(fakeBin);
  // gh: `auth status` succeeds; every call appends its folder and arguments; `pr list` prints an empty list.
  writeFileSync(join(fakeBin, "gh"), `#!/bin/sh\nprintf '%s\\t%s\\n' "$PWD" "$*" >> "${join(root, "gh.log")}"\ncase "$1" in pr) echo '[]';; esac\nexit 0\n`);
  // ssh: records its arguments and fails, so no connection is ever made.
  writeFileSync(join(fakeBin, "ssh"), `#!/bin/sh\nprintf '%s\\n' "$*" >> "${join(root, "ssh.log")}"\nexit 255\n`);
  chmodSync(join(fakeBin, "gh"), 0o755);
  chmodSync(join(fakeBin, "ssh"), 0o755);

  const path = `${fakeBin}:${process.env.PATH ?? ""}`;
  gitEnv = { PATH: path, HOME: root, GIT_TERMINAL_PROMPT: "0", GIT_CONFIG_NOSYSTEM: "1" };
  childEnv = { PATH: path, HOME: root, XDG_CONFIG_HOME: join(root, ".config"), LUCID_GUI_SETTINGS_FILE: join(root, "lucid-gui.json"), LUCID_PERSONAL_DIR: join(root, "lucid-data"), TMPDIR: tmpdir() };
  writeFileSync(join(root, "runner.ts"), [
    `import { collectRepoActivity, listReportRepos } from ${JSON.stringify(join(import.meta.dir, "repo_collect.ts"))};`,
    "const req = JSON.parse(process.argv[2]!);",
    "const events: unknown[] = [];",
    "const out = req.list ? { listed: await listReportRepos() }",
    "  : { acts: await collectRepoActivity(req.paths.map((path: string) => ({ path, ...req.o })), { ...req.o, sinceDays: 7 }, (e) => { events.push(e); }), events };",
    "process.stdout.write(`\\nRESULT ${JSON.stringify(out)}\\n`);",
    "process.exit(0);",
  ].join("\n"));

  sh(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout", "key.pem", "-out", "cert.pem", "-days", "1",
    "-subj", "/CN=localhost", "-addext", "subjectAltName=IP:127.0.0.1,DNS:localhost"]);
  // The user's own global settings: trust the test certificate, an identity for commits.
  writeFileSync(join(root, ".gitconfig"), `[http]\n\tsslCAInfo = ${join(root, "cert.pem")}\n[user]\n\tname = Test\n\temail = t@example.com\n[init]\n\tdefaultBranch = main\n`);

  sh(["git", "init", "-q", "--bare", "-b", "main", join(root, "srv", "widget.git")]);
  const seed = fresh("seed");
  git(seed, "init", "-q", "-b", "main");
  writeFileSync(join(seed, "a.txt"), "hello\n");
  git(seed, "add", "-A");
  git(seed, "commit", "-q", "-m", "init");
  git(seed, "push", "-q", join(root, "srv", "widget.git"), "main");

  server = Bun.serve({
    port: 0, hostname: "127.0.0.1", tls: { cert: Bun.file(join(root, "cert.pem")), key: Bun.file(join(root, "key.pem")) },
    async fetch(req) {
      const u = new URL(req.url);
      const env: Record<string, string> = {
        ...gitEnv, GIT_PROJECT_ROOT: join(root, "srv"), GIT_HTTP_EXPORT_ALL: "1", PATH_INFO: u.pathname,
        QUERY_STRING: u.search.slice(1), REQUEST_METHOD: req.method, CONTENT_TYPE: req.headers.get("content-type") ?? "",
        GIT_PROTOCOL: req.headers.get("git-protocol") ?? "",
      };
      if (req.headers.get("content-encoding")) env.HTTP_CONTENT_ENCODING = req.headers.get("content-encoding")!;
      const body = req.method === "POST" ? new Uint8Array(await req.arrayBuffer()) : undefined;
      const p = Bun.spawn(["git", "http-backend"], { env, stdin: body ?? "ignore", stdout: "pipe", stderr: "ignore" });
      const out = new Uint8Array(await new Response(p.stdout).arrayBuffer());
      await p.exited;
      let i = 0;
      while (i + 3 < out.length && !(out[i] === 13 && out[i + 1] === 10 && out[i + 2] === 13 && out[i + 3] === 10)) i++;
      const headers = new Headers();
      let status = 200;
      for (const line of new TextDecoder().decode(out.slice(0, i)).split("\r\n")) {
        const at = line.indexOf(":");
        if (at < 0) continue;
        const k = line.slice(0, at).trim();
        const v = line.slice(at + 1).trim();
        if (k.toLowerCase() === "status") status = parseInt(v, 10);
        else headers.set(k, v);
      }
      return new Response(out.slice(i + 4), { status, headers });
    },
  });
  base = `https://127.0.0.1:${server.port}`;
});

afterAll(() => {
  server?.stop(true);
  if (root) rmSync(root, { recursive: true, force: true });
});

interface RunnerOut { acts: RepoActivity[]; events: SecurityEventInput[]; listed: ReportRepo[] }
/** Run the collector in a child bun with the temp HOME and PATH (async, so this process's server answers it). */
async function inChild(req: unknown): Promise<RunnerOut> {
  const p = Bun.spawn([process.execPath, join(root, "runner.ts"), JSON.stringify(req)], { cwd: root, env: childEnv, stdout: "pipe", stderr: "pipe" });
  const [out, err] = await Promise.all([new Response(p.stdout).text(), new Response(p.stderr).text(), p.exited]);
  const line = out.split("\n").find((l) => l.startsWith("RESULT "));
  if (!line) throw new Error(`runner printed no result: ${err.slice(-2000)}`);
  return JSON.parse(line.slice("RESULT ".length)) as RunnerOut;
}
const collect = (paths: string[], o: { fetch: boolean; prs: boolean }): Promise<RunnerOut> => inChild({ paths, o });

describe("report fetch over https", () => {
  test.skipIf(!tools)("a fetch emits one report_fetch that says ok; no fetch emits nothing", async () => {
    const work = cloneServed();
    advanceServed();
    const on = await collect([work], { fetch: true, prs: false });
    expect(on.acts[0]!.fetch.ok).toBe(true);
    const fetches = on.events.filter((e) => e.type === "report_fetch");
    expect(fetches.length).toBe(1);
    expect(fetches[0]!.decision).toBe("allow");
    expect(fetches[0]!.reason).toContain("ok");
    expect(on.events.find((e) => e.type === "report_pr_list")).toBeUndefined();
    const off = await collect([work], { fetch: false, prs: false });
    expect(off.events.length).toBe(0);
  }, 30_000);

  test.skipIf(!tools)("runs no repository hook", async () => {
    const work = cloneServed();
    const marker = join(root, `hook-ran-${n}`);
    const hook = join(work, ".git", "hooks", "reference-transaction");
    writeFileSync(hook, `#!/bin/sh\ntouch "${marker}"\n`);
    chmodSync(hook, 0o755);
    advanceServed();
    const { acts } = await collect([work], { fetch: true, prs: false });
    expect(acts[0]!.fetch.ok).toBe(true);
    expect(existsSync(marker)).toBe(false);
  }, 30_000);

  test.skipIf(!tools)("reads the fetched branches whatever fetch refspec the repository sets, and writes none of them", async () => {
    const work = cloneServed();
    git(work, "config", "--replace-all", "remote.origin.fetch", "+refs/heads/*:refs/heads/x/*");
    advanceServed();
    const { acts } = await collect([work], { fetch: true, prs: false });
    expect(acts[0]!.fetch.ok).toBe(true);
    expect(git(work, "for-each-ref", "--format=%(refname)", "refs/heads/x").trim()).toBe("");
    const remote = acts[0]!.branches.find((b) => b.branch === "origin/main");
    expect(remote?.commits[0]?.subject).toBe(`change ${n}`);
  }, 30_000);

  test.skipIf(!tools)("leaves the whole .git folder byte for byte as it was, local branches and tags included", async () => {
    const work = cloneServed();
    git(work, "branch", "feature");
    git(work, "tag", "v1");
    git(work, "checkout", "-q", "--detach");
    git(work, "config", "--replace-all", "remote.origin.fetch", "+refs/heads/*:refs/heads/*");
    git(work, "config", "fetch.writeCommitGraph", "true");
    git(work, "config", "gc.auto", "1");
    symlinkSync(join(root, "outside"), join(work, ".git", "info", "outside-link"));
    git(work, "pack-refs", "--all");
    advanceServed();
    const snap = (dir: string): string[] => readdirSync(dir, { recursive: true, withFileTypes: true }).map((e) => {
      const p = join(e.parentPath, e.name);
      const rel = p.slice(dir.length + 1);
      if (e.isSymbolicLink()) return `${rel} link ${readlinkSync(p)}`;
      if (e.isDirectory()) return `${rel} dir ${lstatSync(p).mode.toString(8)}`;
      const fd = openSync(p, "r");
      try { return `${rel} file ${fstatSync(fd).mode.toString(8)} ${Bun.hash(readFileSync(fd)).toString(16)}`; } finally { closeSync(fd); }
    }).sort();
    const refs = git(work, "for-each-ref", "--format=%(refname) %(objectname)");
    const before = snap(join(work, ".git"));
    const { acts } = await collect([work], { fetch: true, prs: false });
    expect(git(work, "for-each-ref", "--format=%(refname) %(objectname)")).toBe(refs);
    expect(snap(join(work, ".git"))).toEqual(before);
    expect(acts[0]!.fetch.ok).toBe(true);
    expect(acts[0]!.branches.find((b) => b.branch === "origin/main")?.commits[0]?.subject).toBe(`change ${n}`);
  }, 30_000);
});

describe("origin address forms", () => {
  test.skipIf(!tools)("a helper address (<helper>::) is never fetched", async () => {
    const work = cloneServed();
    const marker = join(root, `helper-ran-${n}`);
    const helper = join(root, "fakebin", "git-remote-probe");
    writeFileSync(helper, `#!/bin/sh\ntouch "${marker}"\nexit 1\n`);
    chmodSync(helper, 0o755);
    git(work, "remote", "set-url", "origin", "probe::https://example.com/r.git");
    const { acts } = await collect([work], { fetch: true, prs: false });
    expect(existsSync(marker)).toBe(false);
    expect(acts[0]!.fetch.ok).toBe(false);
  }, 30_000);
});

describe("a branch that cannot be read", () => {
  test.skipIf(!tools)("is reported as not read, with its name, never as having no commits", async () => {
    const work = fresh("broken");
    git(work, "init", "-q", "-b", "main");
    git(work, "commit", "-q", "--allow-empty", "-m", "first");
    git(work, "checkout", "-q", "-b", "side");
    git(work, "commit", "-q", "--allow-empty", "-m", "on side");
    const tip = git(work, "rev-parse", "HEAD").trim();
    git(work, "checkout", "-q", "main");
    rmSync(join(work, ".git", "objects", tip.slice(0, 2), tip.slice(2)));
    const { acts } = await collect([work], { fetch: false, prs: false });
    const annex = renderRepoActivityAnnex(acts).toLowerCase();
    expect(annex).toContain("could not read");
    expect(annex).toContain("side");
  }, 30_000);
});

describe("a folder whose .git is empty", () => {
  test.skipIf(!tools)("is not answered for by the repository around it", async () => {
    const outer = fresh("outer");
    git(outer, "init", "-q", "-b", "main");
    git(outer, "commit", "-q", "--allow-empty", "-m", "outer commit");
    const inner = join(outer, "inner");
    mkdirSync(join(inner, ".git"), { recursive: true });
    const { acts } = await collect([inner], { fetch: false, prs: false });
    expect(acts[0]!.branches.flatMap((b) => b.commits.map((c) => c.subject))).not.toContain("outer commit");
  }, 30_000);
});

describe("origin user info", () => {
  test.skipIf(!tools)("never reaches the activity, the report, an audit event or the picker", async () => {
    const work = cloneServed(`https://u:tok-123@127.0.0.1:${server?.port}/widget.git`);
    advanceServed();
    const { acts, events } = await collect([work], { fetch: true, prs: false });
    expect(acts[0]!.fetch.ok).toBe(true);
    expect(acts[0]!.host).toBe("127.0.0.1");
    expect(JSON.stringify(acts)).not.toContain("tok-123");
    expect(renderRepoActivityAnnex(acts)).not.toContain("tok-123");
    expect(JSON.stringify(events)).not.toContain("tok-123");

    writeFileSync(childEnv.LUCID_GUI_SETTINGS_FILE!, JSON.stringify({ workspace: work, recentWorkspaces: [], reportRepos: [work] }));
    const listed = (await inChild({ list: true })).listed.find((r) => r.path === work);
    expect(listed).toBeDefined();
    expect(listed!.host).toBe("127.0.0.1");
    expect(JSON.stringify(listed)).not.toContain("tok-123");
    expect(listed!.remoteUrl).not.toContain("@");
  }, 30_000);
});

describe("a repository whose settings host git does not read", () => {
  test.skipIf(!tools)("is named in the report, runs nothing, and the others are still covered", async () => {
    const refused = signedRepo();
    const marker = join(root, "gpg-ran");
    git(refused, "config", "log.showSignature", "true");
    git(refused, "config", "gpg.program", markerScript("gpg", marker, 1));
    const plain = signedRepo();
    const { acts } = await collect([refused, plain], { fetch: false, prs: false });
    expect(existsSync(marker)).toBe(false);
    expect(renderRepoActivityAnnex(acts).toLowerCase()).toContain("not read: its git settings name log.showsignature");
    expect(acts[1]!.branches.flatMap((b) => b.commits.map((c) => c.subject)).sort()).toEqual(["one", "two"]);
  }, 30_000);
});

describe("names from the repository", () => {
  test.skipIf(!tools)("a branch called --output=x is read as a branch, never as an option", async () => {
    const work = fresh("optref");
    git(work, "init", "-q", "-b", "main");
    writeFileSync(join(work, "a.txt"), "a\n");
    git(work, "add", "-A");
    git(work, "commit", "-q", "-m", "first");
    git(work, "update-ref", "refs/heads/--output=x", "HEAD");
    const { acts } = await collect([work], { fetch: false, prs: false });
    for (const d of [work, root, process.cwd()]) expect(existsSync(join(d, "x"))).toBe(false);
    const branch = acts[0]!.branches.find((b) => b.branch.endsWith("--output=x"));
    expect(branch?.commits.map((c) => c.subject)).toEqual(["first"]);
  }, 30_000);
});

describe("gh for pull requests", () => {
  test.skipIf(!tools)("runs in a neutral folder on -R host/owner/repo from the parsed origin", async () => {
    const work = fresh("ghrepo");
    git(work, "init", "-q", "-b", "main");
    git(work, "commit", "-q", "--allow-empty", "-m", "one");
    git(work, "remote", "add", "origin", "https://u:tok-9@github.com/acme/widgets.git");
    rmSync(join(root, "gh.log"), { force: true });
    const { acts } = await collect([work], { fetch: false, prs: true });
    expect(acts[0]!.prStatus).toBe("ok");
    const prCalls = readFileSync(join(root, "gh.log"), "utf8").split("\n").filter((l) => l.includes("\tpr "));
    expect(prCalls.length).toBeGreaterThan(0);
    for (const line of prCalls) {
      const [cwd, args] = line.split("\t") as [string, string];
      expect(cwd.startsWith(work)).toBe(false);
      expect(` ${args} `).toContain(" -R github.com/acme/widgets ");
      expect(args).not.toContain("tok-9");
    }
  }, 30_000);
});

describe("fetch over ssh", () => {
  test.skipIf(!tools)("uses ssh in batch mode on the origin's host", async () => {
    const work = cloneServed("ssh://git@127.0.0.1:2222/acme/widget.git");
    rmSync(join(root, "ssh.log"), { force: true });
    const { acts } = await collect([work], { fetch: true, prs: false });
    expect(acts[0]!.fetch.ok).toBe(false); // the fake ssh connects nowhere
    const calls = existsSync(join(root, "ssh.log")) ? readFileSync(join(root, "ssh.log"), "utf8").trim().split("\n") : [];
    expect(calls.length).toBeGreaterThan(0);
    for (const c of calls) {
      expect(c).toContain("BatchMode=yes");
      expect(c).toContain("127.0.0.1");
    }
  }, 30_000);
});
