// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/report_copy.test.ts - P-REPORT.12 (ADR-0851): the report's own copy of a remote (report_copy.ts), and what
// a report says when git gave no answer. The copy downloads only what the user's repository lacks, is made again when
// its objects are gone, follows a shallow clone, and goes with its repository or after 30 days. A branch list, one
// branch's log, the diff and gh's answer that could not be read are named in the report, never shown as nothing.
//
// Real temp repositories against a local https server (git http-backend), as in report_host_git.test.ts; the collector
// runs in a child bun with a temp HOME, data folder and PATH.

import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, test } from "bun:test";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, symlinkSync, utimesSync, writeFileSync } from "node:fs";
import { devNull, tmpdir } from "node:os";
import { join } from "node:path";
import type { Server } from "bun";
import { renderEngineeringBrief, buildEngineeringUpdate, buildPodcastScript, renderScript } from "../harness/brief/engineering_update.ts";
import { foldActivity, parseRemoteUrl, remoteAddress, renderRepoActivityAnnex, type RepoActivity } from "../harness/brief/repo_activity.ts";
import { loginForOtherHost, type ReportRepo } from "./repo_collect.ts";

const tools = !!Bun.which("git") && !!Bun.which("openssl") && process.platform !== "win32";
let root = "", base = "", env: Record<string, string> = {}, n = 0;
let server: Server | null = null, other: Server | null = null;
const asked: string[] = []; // what reached the second server

const git = (cwd: string, ...args: string[]): string => {
  const r = Bun.spawnSync(["git", ...args], { cwd, env, stdout: "pipe", stderr: "pipe" });
  if (r.exitCode !== 0) throw new Error(`git ${args.join(" ")}: ${r.stderr.toString()}`);
  return r.stdout.toString().trim();
};
const served = (): string => join(root, "srv", "w.git");
const copies = (): string => join(root, "data", "report-copies");
const commit = (dir: string, name: string, text: string): string => {
  writeFileSync(join(dir, name), text);
  git(dir, "add", "-A");
  git(dir, "commit", "-q", "-m", `add ${name}`);
  return git(dir, "rev-parse", "HEAD");
};
function cloneServed(...o: string[]): string {
  const d = join(root, `work-${++n}`);
  git(root, "clone", "-q", ...o, `file://${served()}`, d);
  git(d, "remote", "set-url", "origin", `${base}/w.git`);
  return d;
}
function advance(branch = "main"): string {
  const d = join(root, `push-${++n}`);
  git(root, "clone", "-q", served(), d);
  const id = commit(d, `n${n}.txt`, `${n}\n`);
  git(d, "push", "-q", "-f", served(), `HEAD:${branch}`);
  return id;
}
/** The loose file of an object, for a repository whose objects are loose. */
const loose = (dir: string, id: string): string => join(dir, ".git", "objects", id.slice(0, 2), id.slice(2));
function localRepo(): string {
  const d = join(root, `local-${++n}`);
  mkdirSync(d);
  git(d, "init", "-q", "-b", "main");
  commit(d, "a.txt", "a\n");
  return d;
}

interface Out { acts: RepoActivity[]; listed: ReportRepo[] }
async function child(req: unknown, more: Record<string, string> = {}): Promise<Out> {
  const p = Bun.spawn([process.execPath, join(root, "runner.ts"), JSON.stringify(req)], { cwd: root, env: { ...env, ...more }, stdout: "pipe", stderr: "pipe" });
  const [out, err] = await Promise.all([new Response(p.stdout).text(), new Response(p.stderr).text(), p.exited]);
  const line = out.split("\n").find((l) => l.startsWith("RESULT "));
  if (!line) throw new Error(err.slice(-2000));
  return JSON.parse(line.slice(7)) as Out;
}
const collect = async (paths: string[], o = { fetch: true, prs: false }, more: Record<string, string> = {}): Promise<RepoActivity[]> => (await child({ paths, o }, more)).acts;
const list = async (repos: string[]): Promise<ReportRepo[]> => { settings(repos); return (await child({})).listed; };
const settings = (repos: string[]): void => writeFileSync(join(root, "gui.json"), JSON.stringify({ workspace: repos[0], recentWorkspaces: [], reportRepos: repos }));
const subjects = (a: RepoActivity, branch: string): string[] => a.branches.find((b) => b.branch === branch)?.commits.map((c) => c.subject) ?? [];
/** Run `work` with `text` added to the user's own global git settings. */
async function withGlobal(text: string, work: () => Promise<void>): Promise<void> {
  const cfg = join(root, ".gitconfig");
  const before = readFileSync(cfg, "utf8");
  writeFileSync(cfg, `${before}${text}`);
  try { await work(); } finally { writeFileSync(cfg, before); }
}
/** A program on the child's PATH. */
function program(name: string, body: string): string {
  const p = join(root, "bin", name);
  writeFileSync(p, `#!/bin/sh\n${body}\n`);
  chmodSync(p, 0o755);
  return p;
}
const originOf = (dir: string, url: string): string => { git(dir, "remote", "set-url", "origin", url); return dir; };
const copyDirs = (): string[] => (existsSync(copies()) ? readdirSync(copies()) : []).filter((d) => d !== "empty.git");

beforeAll(() => {
  if (!tools) return;
  root = mkdtempSync(join(tmpdir(), "report-copy-"));
  mkdirSync(join(root, "bin"));
  env = {
    PATH: `${join(root, "bin")}:${process.env.PATH ?? ""}`, HOME: root, XDG_CONFIG_HOME: join(root, ".config"), GIT_CONFIG_NOSYSTEM: "1", TMPDIR: tmpdir(),
    LUCID_GUI_SETTINGS_FILE: join(root, "gui.json"), LUCID_PERSONAL_DIR: join(root, "data"),
  };
  const ssl = Bun.spawnSync(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout", "key.pem", "-out", "cert.pem", "-days", "1",
    "-subj", "/CN=localhost", "-addext", "subjectAltName=IP:127.0.0.1"], { cwd: root, stdout: "ignore", stderr: "ignore" });
  if (!ssl.success) throw new Error("openssl made no certificate");
  writeFileSync(join(root, ".gitconfig"), `[http]\n\tsslCAInfo = ${join(root, "cert.pem")}\n[user]\n\tname = Test\n\temail = t@example.com\n[init]\n\tdefaultBranch = main\n`);
  writeFileSync(join(root, "bin", "gh"), `#!/bin/sh\ncase "$1" in pr) echo 'not a list';; esac\nexit 0\n`);
  chmodSync(join(root, "bin", "gh"), 0o755);
  writeFileSync(join(root, "runner.ts"), [
    `import { collectRepoActivity, listReportRepos } from ${JSON.stringify(join(import.meta.dir, "repo_collect.ts"))};`,
    "const req = JSON.parse(process.argv[2]!);",
    "const out = req.paths ? { acts: await collectRepoActivity(req.paths.map((path: string) => ({ path })), { ...req.o, sinceDays: 7 }, () => {}) } : { listed: await listReportRepos() };",
    "process.stdout.write(`\\nRESULT ${JSON.stringify(out)}\\n`);",
    "process.exit(0);",
  ].join("\n"));
  git(root, "init", "-q", "--bare", served());
  const seed = localRepo();
  // Random bytes do not compress, so a transfer that sent them again would be large.
  writeFileSync(join(seed, "big.bin"), crypto.getRandomValues(new Uint8Array(60_000)));
  commit(seed, "b.txt", "b\n");
  commit(seed, "c.txt", "c\n");
  git(seed, "push", "-q", served(), "main");
  server = Bun.serve({
    port: 0, hostname: "127.0.0.1", tls: { cert: Bun.file(join(root, "cert.pem")), key: Bun.file(join(root, "key.pem")) },
    async fetch(req) {
      const u = new URL(req.url);
      if (u.pathname.startsWith("/moved/")) return new Response(null, { status: 302, headers: { location: `https://127.0.0.1:${other!.port}${u.pathname.slice(6)}${u.search}` } });
      if (u.pathname.startsWith("/gone/")) return new Response("no", { status: 404 });
      if (u.pathname.startsWith("/auth/")) {
        if (req.headers.get("authorization") !== `Basic ${btoa("u:pw-1")}`) return new Response("no", { status: 401, headers: { "www-authenticate": 'Basic realm="x"' } });
        u.pathname = u.pathname.slice(5);
      }
      const p = Bun.spawn(["git", "http-backend"], {
        env: {
          ...env, GIT_PROJECT_ROOT: join(root, "srv"), GIT_HTTP_EXPORT_ALL: "1", PATH_INFO: u.pathname, QUERY_STRING: u.search.slice(1), REQUEST_METHOD: req.method,
          CONTENT_TYPE: req.headers.get("content-type") ?? "", GIT_PROTOCOL: req.headers.get("git-protocol") ?? "", HTTP_CONTENT_ENCODING: req.headers.get("content-encoding") ?? "",
        },
        stdin: req.method === "POST" ? new Uint8Array(await req.arrayBuffer()) : "ignore", stdout: "pipe", stderr: "ignore",
      });
      const out = Buffer.from(await new Response(p.stdout).arrayBuffer());
      const end = out.indexOf("\r\n\r\n");
      const headers = new Headers(out.subarray(0, end).toString().split("\r\n").map((l): [string, string] => [l.slice(0, l.indexOf(":")), l.slice(l.indexOf(":") + 1).trim()]));
      const status = Number.parseInt(headers.get("status") ?? "200", 10);
      headers.delete("status");
      return new Response(out.subarray(end + 4), { status, headers });
    },
  });
  base = `https://127.0.0.1:${server.port}`;
  other = Bun.serve({ port: 0, hostname: "127.0.0.1", tls: { cert: Bun.file(join(root, "cert.pem")), key: Bun.file(join(root, "key.pem")) }, fetch: (req) => { asked.push(req.url); return new Response("no", { status: 404 }); } });
});
afterAll(() => { server?.stop(true); other?.stop(true); if (root) rmSync(root, { recursive: true, force: true }); });

describe("the copy of a remote", () => {
  test.skipIf(!tools)("holds only what the user's repository lacks, in a private folder", async () => {
    const work = cloneServed();
    advance();
    rmSync(copies(), { recursive: true, force: true });
    settings([work]);
    const [a] = await collect([work]);
    expect(a!.fetch).toEqual({ ok: true });
    expect(subjects(a!, "origin/main")[0]).toBe(`add n${n}.txt`);
    const [dir] = copyDirs();
    const copy = join(copies(), dir!);
    expect(statSync(copy).mode & 0o777).toBe(0o700);
    // one commit, one tree, one file, and at most the older tree the new one is a delta of
    expect(git(copy, "count-objects", "-v")).toMatch(/^count: 0\n[\s\S]*in-pack: [34]\n/);
  }, 30_000);

  test.skipIf(!tools)("is made again when the user's repository dropped an object it relied on", async () => {
    advance("side");
    const work = cloneServed();
    settings([work]);
    expect((await collect([work]))[0]!.fetch.ok).toBe(true);
    // The branch leaves both sides' refs, and the user's gc drops its commit.
    git(work, "update-ref", "-d", "refs/remotes/origin/side");
    git(work, "reflog", "expire", "--expire=now", "--all");
    git(work, "gc", "-q", "--prune=now");
    advance();
    const [a] = await collect([work]);
    expect(a!.fetch).toEqual({ ok: true });
    expect(a!.gaps).toBeUndefined();
    expect(subjects(a!, "origin/main")[0]).toBe(`add n${n}.txt`);
    expect(subjects(a!, "origin/side").length).toBeGreaterThan(0);
  }, 30_000);

  test.skipIf(!tools)("reads a shallow clone's history to where the clone ends", async () => {
    const work = cloneServed("--depth=1", "--branch=main");
    advance();
    settings([work]);
    const [a] = await collect([work]);
    expect(a!.fetch).toEqual({ ok: true });
    expect(a!.gaps).toBeUndefined();
    expect(subjects(a!, "origin/main").length).toBe(2);
  }, 30_000);

  test.skipIf(!tools)("is kept in the app's data folder when there is one, the picker's empty repository too", async () => {
    const app = join(root, "app"), work = cloneServed();
    rmSync(join(root, "data"), { recursive: true, force: true });
    settings([work]);
    expect((await collect([work], undefined, { LUCID_DATA_ROOT: app }))[0]!.fetch).toEqual({ ok: true });
    expect((await child({}, { LUCID_DATA_ROOT: app })).listed[0]!.lastActive).toBeGreaterThan(0);
    // The copy is named by a hash, which sorts before or after "empty.git" depending on its first digit.
    const kept = readdirSync(join(app, "report-copies"));
    expect(kept).toContain("empty.git");
    expect(kept.filter((n) => n !== "empty.git")).toEqual([expect.stringMatching(/^[0-9a-f]{64}\.git$/)]);
    expect(existsSync(join(root, "data"))).toBe(false);
  }, 30_000);

  test.skipIf(!tools)("is not made through a link, and one that is a link goes without its target", async () => {
    const work = cloneServed(), outside = join(root, "outside-copy");
    settings([work]);
    rmSync(copies(), { recursive: true, force: true });
    await collect([work]);
    const copy = join(copies(), copyDirs()[0]!);
    rmSync(copy, { recursive: true });
    mkdirSync(outside);
    writeFileSync(join(outside, "config"), "mine\n");
    symlinkSync(outside, copy);
    expect((await collect([work]))[0]!.fetch).toEqual({ ok: true });
    expect(readdirSync(outside)).toEqual(["config"]);
    rmSync(copies(), { recursive: true });
    symlinkSync(outside, copies());
    const [a] = await collect([work]);
    expect(a!.fetch).toEqual({ ok: false, reason: "LUCID could not keep its copy: report-copies is a link, not a folder" });
    expect(subjects(a!, "main").length).toBeGreaterThan(0);
    expect((await list([work]))[0]!.path).toBe(work);
    expect(readdirSync(outside)).toEqual(["config"]);
    rmSync(copies());
  }, 30_000);

  test.skipIf(!tools)("goes with its repository's entry and after 30 days without use", async () => {
    rmSync(copies(), { recursive: true, force: true });
    const [one, two] = [cloneServed(), cloneServed()];
    settings([one, two]);
    await collect([one]);
    const [first] = copyDirs();
    await collect([two]);
    expect(copyDirs().length).toBe(2);
    const old = new Date(Date.now() - 31 * 86_400_000);
    utimesSync(join(copies(), first!, "config"), old, old);
    await collect([two]);
    expect(copyDirs().length).toBe(1);
    expect(copyDirs()).not.toContain(first!);
    settings([one]); // two is no longer listed
    await collect([one], { fetch: false, prs: false });
    expect(copyDirs()).toEqual([]);
  }, 30_000);
});

describe("what git gave no answer for is said", () => {
  test.skipIf(!tools)("one branch's log: the branch and the reason are named, the others are still listed", async () => {
    const d = localRepo();
    const first = git(d, "rev-parse", "HEAD");
    git(d, "checkout", "-q", "-b", "topic");
    commit(d, "t.txt", "t\n");
    git(d, "checkout", "-q", "--orphan", "other");
    commit(d, "o.txt", "o\n");
    rmSync(loose(d, first)); // topic's parent; main itself is gone too
    git(d, "update-ref", "-d", "refs/heads/main");
    const [a] = await collect([d], { fetch: false, prs: false });
    expect(a!.gaps?.map((g) => g.what)).toEqual(["log"]);
    const md = renderRepoActivityAnnex([a!]);
    expect(md).toContain("_Could not read the log of topic: ");
    expect(md).toContain("add o.txt");
    const u = foldActivity(buildEngineeringUpdate({ label: "x" }), [a!], 7);
    expect(renderEngineeringBrief(u)).toContain("Could not read the log of topic: ");
  }, 30_000);

  test.skipIf(!tools)("the only branch: it is named, and the repository is not reported as empty", async () => {
    const d = localRepo();
    rmSync(loose(d, git(d, "rev-parse", "HEAD")));
    const [a] = await collect([d], { fetch: false, prs: false });
    const md = renderRepoActivityAnnex([a!]);
    expect(md).toContain("_Could not read the branch main: ");
    expect(md).not.toContain("No recent commits");
  }, 30_000);

  test.skipIf(!tools)("the diff: no line totals are claimed", async () => {
    const d = localRepo();
    const tree = git(d, "rev-parse", "HEAD^{tree}");
    rmSync(loose(d, tree));
    const [a] = await collect([d], { fetch: false, prs: false });
    expect(a!.gaps?.map((g) => g.what)).toEqual(["diff"]);
    const md = renderRepoActivityAnnex([a!]);
    expect(md).toContain("_Could not read the line totals: ");
    expect(md).not.toContain("+0 / -0");
    expect(md).toContain("add a.txt");
  }, 30_000);

  test.skipIf(!tools)("gh's answer: one that is not a list is an error, never an empty list", async () => {
    const d = localRepo();
    git(d, "remote", "add", "origin", "git@github.com:acme/widgets.git");
    const [a] = await collect([d], { fetch: false, prs: true });
    expect(a!.prStatus).toBe("error");
    expect(renderRepoActivityAnnex([a!])).not.toContain("No open or recently-merged");
  }, 30_000);

  test.skipIf(!tools)("a repository with no commit yet is empty, with nothing unread", async () => {
    const d = join(root, `unborn-${++n}`);
    mkdirSync(d);
    git(d, "init", "-q");
    const [a] = await collect([d], { fetch: false, prs: false });
    expect([a!.notRead, a!.gaps]).toEqual([undefined, undefined]);
  }, 30_000);

  test.skipIf(!tools)("the brief and its script name a repository whose settings are not read", async () => {
    const d = localRepo();
    git(d, "config", "core.pager", "cat");
    const [a] = await collect([d], { fetch: false, prs: false });
    const u = foldActivity(buildEngineeringUpdate({ label: "x" }), [a!], 7);
    const brief = renderEngineeringBrief(u, "manager");
    expect(brief).toContain("not read: its git settings name core.pager");
    expect(brief).not.toContain("no commits or pull requests");
    const script = renderScript(buildPodcastScript(u));
    expect(script).toContain("LUCID could not read it");
    expect(script).not.toContain("Quiet cycle");
  }, 30_000);
});

describe("the picker", () => {
  test.skipIf(!tools)("dates loose, packed, remote-only, worktree and refused repositories as git does", async () => {
    const plain = localRepo();
    const packed = localRepo();
    git(packed, "pack-refs", "--all");
    const remoteOnly = cloneServed();
    git(remoteOnly, "checkout", "-q", "--detach");
    git(remoteOnly, "branch", "-q", "-D", "main");
    const tree = join(root, `tree-${++n}`);
    git(plain, "worktree", "add", "-q", "-b", "wt", tree);
    commit(tree, "w.txt", "w\n");
    const refused = localRepo();
    git(refused, "config", "core.pager", "cat");
    const sha256 = join(root, `sha256-${++n}`);
    mkdirSync(sha256);
    git(sha256, "init", "-q", "--object-format=sha256");
    commit(sha256, "s.txt", "s\n");
    const repos = [plain, packed, remoteOnly, tree, refused, sha256];
    const listed = await list(repos);
    for (const r of repos) {
      const want = Number(git(r, "for-each-ref", "--sort=-committerdate", "--count=1", "--format=%(committerdate:unix)", "refs/heads", "refs/remotes"));
      expect([r, listed.find((l) => l.path === r)?.lastActive]).toEqual([r, want]);
    }
  }, 30_000);

  test.skipIf(!tools)("applies the user's own insteadOf to the origin, not the repository's", async () => {
    const d = localRepo();
    git(d, "remote", "add", "origin", "work:acme/widgets.git");
    git(d, "config", "url.https://example.org/.insteadOf", "work:");
    const cfg = join(root, ".gitconfig");
    const before = readFileSync(cfg, "utf8");
    writeFileSync(cfg, `${before}[url "https://github.com/"]\n\tinsteadOf = work:\n`);
    try { expect((await list([d]))[0]!.remoteUrl).toBe("https://github.com/acme/widgets.git"); } finally { writeFileSync(cfg, before); }
  }, 30_000);
});

describe("remoteAddress", () => {
  test.each([
    ["https://u:p@example.com:8443/a/b.git", "https://example.com:8443/a/b.git"],
    ["https://example.com/a%20b/c.git", "https://example.com/a%20b/c.git"],
    ["ssh://git@[::1]:22/a.git", "ssh://[::1]:22/a.git"],
    ["https://u:p@x@example.com/a/b.git", "https://example.com/a/b.git"],
    ["https://example.com/a/b.git?token=tok-1", "https://example.com/a/b.git"],
    ["ssh://git@example.com:2222/a/b.git", "ssh://example.com:2222/a/b.git"],
    ["git@example.com:a/b.git", "ssh://example.com/a/b.git"],
    ["example.com:a/b.git", "ssh://example.com/a/b.git"],
  ])("%s may be fetched and is shown without user info", (url, shown) => {
    expect(remoteAddress(url)).toEqual({ shown, address: url });
  });
  test.each([
    ["http://u:tok-1@example.com/a.git", "http://example.com/a.git"],
    ["https://u:p%40x@example.com/a.git", "https://example.com/a.git"],
    ["ssh://example.org%2F@example.com/a.git", "(address not shown)"], ["ssh://u;x@example.com/a.git", "(address not shown)"], ["ssh://u:p@example.com/a.git", "(address not shown)"],
    ["probe::https://u:tok-1@example.com/a.git", "(address not shown)"],
    ["probe::x", "probe::x"], ["ext::sh", "ext::sh"], ["file:///srv/a.git", "file:///srv/a.git"], ["/srv/a.git", "/srv/a.git"], ["../a.git", "../a.git"],
    ["C:\\src\\a.git", "C:\\src\\a.git"], ["C:/src/a.git", "C:/src/a.git"], ["git://example.com/a.git", "git://example.com/a.git"],
    ["-x@example.com:a.git", "(address not shown)"], ["ssh://-x/a.git", "ssh://-x/a.git"], ["--upload-pack=x", "--upload-pack=x"], ["https://example.com/a b", "https://example.com/a b"], ["", ""],
  ])("%s is never fetched", (url, shown) => {
    expect(remoteAddress(url)).toEqual({ shown, address: null });
  });
});

test("an IPv6 host is read from its address", () => {
  expect(parseRemoteUrl("ssh://[::1]:22/acme/widgets.git")).toEqual({ host: "[::1]", owner: "acme", repo: "widgets", isGitHub: false });
});

describe("a reason", () => {
  test.skipIf(!tools)("names a setting without its middle part, which can be an address", async () => {
    const d = localRepo();
    git(d, "config", "url.https://u:tok-31@example.com/.insteadOf", "https://example.com/");
    const [a] = await collect([d]);
    expect(a!.notRead).toBe("its git settings name url.<...>.insteadof");
    expect(JSON.stringify(a)).not.toContain("tok-31");
  }, 30_000);

  test.skipIf(!tools)("carries the shown address, never the query or user info of the real one", async () => {
    const d = originOf(cloneServed(), `https://u:tok-32@127.0.0.1:${server!.port}/gone/r.git?key='tok-33`);
    const [a] = await collect([d]);
    expect(a!.fetch.ok).toBe(false);
    expect(a!.fetch.reason).toContain(`${base}/gone/r.git`);
    expect(JSON.stringify(a)).not.toMatch(/tok-3[23]/);
  }, 30_000);

  test.skipIf(!tools)("is what ssh said, not its closing advice", async () => {
    const d = originOf(cloneServed(), "git@example.com:acme/w.git");
    program("ssh", 'echo "git@example.com: Permission denied (publickey)." >&2; exit 255');
    const [a] = await collect([d]);
    expect(a!.fetch.reason).toBe("example.com: Permission denied (publickey).");
  }, 30_000);

  test.skipIf(!tools)("says that an address redirects, and the other address is not asked", async () => {
    const d = originOf(cloneServed(), `${base}/moved/w.git`);
    asked.length = 0;
    const [a] = await collect([d]);
    expect(a!.fetch).toEqual({ ok: false, reason: "the address redirects to another one, which LUCID does not follow" });
    expect(asked).toEqual([]);
  }, 30_000);
});

describe("files that are not regular files", () => {
  const pipe = (p: string): void => { rmSync(p, { force: true }); if (!Bun.spawnSync(["mkfifo", p]).success) throw new Error("mkfifo"); };
  test.skipIf(!tools)("a pipe in one repository keeps neither the picker nor its other entries", async () => {
    const [plain, config, packed] = [localRepo(), localRepo(), localRepo()];
    pipe(join(config, ".git", "config"));
    pipe(join(packed, ".git", "packed-refs"));
    const listed = await list([plain, config, packed]);
    expect(listed.map((l) => l.lastActive > 0)).toEqual([true, false, true]);
  }, 20_000);
  test.skipIf(!tools)("a pipe named shallow does not keep the engine from answering", async () => {
    const d = join(root, `unborn-${++n}`);
    git(root, "init", "-q", d);
    git(d, "remote", "add", "origin", `${base}/w.git`);
    pipe(join(d, ".git", "shallow"));
    const code = `let n = 0; setInterval(() => n++, 50); const m = await import(process.env.TICK_MODULE);
      const t = performance.now(); let gap = 0, last = t; setInterval(() => { const now = performance.now(); gap = Math.max(gap, now - last); last = now; }, 20);
      await m.collectRepoActivity([{ path: process.env.TICK_REPO }], { fetch: true, prs: false, sinceDays: 7 }, () => {}); console.log("GAP", Math.round(gap)); process.exit(0);`;
    writeFileSync(join(root, "tick.ts"), code);
    const p = Bun.spawn([process.execPath, join(root, "tick.ts")], { cwd: root, env: { ...env, TICK_MODULE: join(import.meta.dir, "repo_collect.ts"), TICK_REPO: d }, stdout: "pipe", stderr: "ignore", timeout: 50_000 });
    const gap = Number(/GAP (\d+)/.exec(await new Response(p.stdout).text())?.[1]);
    expect(gap).toBeLessThan(3000);
  }, 60_000);
});

describe("the user's own settings reach the fetch", () => {
  const HELPER = `[credential]\n\thelper = "!f() { echo username=u; echo password=pw-1; }; f"\n`;
  const inc = (text: string): string => { const p = join(root, `inc-${++n}`); writeFileSync(p, text); return p; };
  /** A clone whose origin asks for a login. */
  const guarded = (): string => originOf(cloneServed(), `${base}/auth/w.git`);

  test.skipIf(!tools)("a login helper for this folder, for this address, and one that reads a token variable", async () => {
    const d = guarded();
    await withGlobal(`[includeIf "gitdir:${d}/"]\n\tpath = ${inc(HELPER)}\n`, async () => expect((await collect([d]))[0]!.fetch).toEqual({ ok: true }));
    await withGlobal(`[includeIf "hasconfig:remote.*.url:${base}/**"]\n\tpath = ${inc(HELPER)}\n`, async () => expect((await collect([d]))[0]!.fetch).toEqual({ ok: true }));
    await withGlobal(`[credential]\n\thelper = "!f() { echo username=u; echo password=$GH_TOKEN; }; f"\n`, async () => expect((await collect([d], undefined, { GH_TOKEN: "pw-1" }))[0]!.fetch).toEqual({ ok: true }));
    // none of them set: no login
    expect((await collect([d]))[0]!.fetch).toEqual({ ok: false, reason: "the host asks for a login, and your git settings give none for it" });
  }, 60_000);

  test.skipIf(!tools)("no answer about them: nothing is fetched, and the report says so", async () => {
    const d = cloneServed();
    const tip = advance().slice(0, 7);
    const real = Bun.which("git")!;
    program("git", `case "$*" in *--show-scope*) exit 1;; esac\nexec "${real}" "$@"`);
    try {
      const [a] = await collect([d]);
      expect(a!.fetch).toEqual({ ok: false, reason: "not fetched: git gave no answer about your own git settings" });
      expect(JSON.stringify(a)).not.toContain(tip);
      expect(copyDirs()).toEqual([]);
    } finally { rmSync(join(root, "bin", "git")); }
  }, 30_000);

  test.skipIf(!tools)("a header for one address, sent once and not kept in the copy", async () => {
    const d = guarded();
    const secret = btoa("u:pw-1");
    await withGlobal(`[http "${base}/"]\n\textraHeader = Authorization: Basic ${secret}\n`, async () => expect((await collect([d]))[0]!.fetch).toEqual({ ok: true }));
    for (const c of copyDirs()) expect(readFileSync(join(copies(), c, "config"), "utf8")).not.toContain(secret);
  }, 30_000);

  test.skipIf(!tools)("an address of theirs for this folder is the one shown and fetched", async () => {
    const d = originOf(cloneServed(), "work:w.git");
    await withGlobal(`[includeIf "gitdir:${d}/"]\n\tpath = ${inc(`[url "https://u:tok-34@127.0.0.1:${server!.port}/"]\n\tinsteadOf = work:\n[url "https://example.org/"]\n\tinsteadOf = https://u:tok-34@\n`)}\n`, async () => {
      const [a] = await collect([d]);
      expect([a!.fetch.ok, a!.remoteUrl]).toEqual([true, `${base}/w.git`]);
      expect(JSON.stringify(a)).not.toContain("tok-34");
    });
  }, 30_000);

  test.skipIf(!tools)("their ssh command, which never asks", async () => {
    const d = originOf(cloneServed(), "git@example.com:acme/w.git");
    const log = join(root, "ssh.log");
    program("ssh", `printf '%s\\n' "$*" >> "${log}"; exit 255`);
    const ran = async (more: Record<string, string> = {}): Promise<string> => { rmSync(log, { force: true }); await collect([d], undefined, more); return readFileSync(log, "utf8"); };
    await withGlobal(`[includeIf "gitdir:${d}/"]\n\tpath = ${inc("[core]\n\tsshCommand = ssh -i work-key\n")}\n`, async () => expect(await ran()).toMatch(/^-o BatchMode=yes .*-i work-key .*example\.com/));
    expect(await ran({ GIT_SSH_COMMAND: "ssh -i env-key" })).toMatch(/^-o BatchMode=yes .*-i env-key .*example\.com/);
    expect(await ran()).not.toContain("-i ");
  }, 30_000);

  test.skipIf(!tools)("a login helper is told not to ask", async () => {
    const log = join(root, "helper.log");
    await withGlobal(`[credential]\n\tinteractive = true\n\thelper = "!f() { echo \\"$GCM_INTERACTIVE $(git config credential.interactive)\\" > '${log}'; }; f"\n`, async () => { await collect([guarded()]); });
    expect(readFileSync(log, "utf8").trim()).toBe("never false");
  }, 30_000);

  test.skipIf(!tools)("their object checks, and the exceptions they made", async () => {
    const bad = join(root, "srv", "bad.git");
    git(root, "clone", "-q", "--bare", served(), bad);
    const text = git(bad, "cat-file", "commit", "main").replace(/^author .*$/m, "author Test<t@example.com> 1700000000 +0000");
    writeFileSync(join(root, "bad-commit"), `${text}\n`);
    git(bad, "update-ref", "refs/heads/main", git(bad, "hash-object", "-t", "commit", "-w", "--literally", join(root, "bad-commit")));
    const d = originOf(cloneServed(), `${base}/bad.git`);
    for (const key of ["transfer", "fetch"]) {
      await withGlobal(`[${key}]\n\tfsckObjects = true\n`, async () => expect((await collect([d]))[0]!.fetch.ok).toBe(false));
    }
    await withGlobal("[transfer]\n\tfsckObjects = true\n[fetch \"fsck\"]\n\tmissingSpaceBeforeEmail = ignore\n", async () => expect((await collect([d]))[0]!.fetch).toEqual({ ok: true }));
  }, 60_000);

  test.skipIf(!tools)("an insteadOf that adds a login is used for its own host only", async () => {
    const at = `127.0.0.1:${server!.port}`, alias = (host: string): string => `[url "https://u:pw-1@${host}"]\n\tinsteadOf = https://${host}\n`;
    const d = guarded();
    await withGlobal(alias(at), async () => expect((await collect([d]))[0]!.fetch).toEqual({ ok: true }));
    const half = `[url "https://u:pw-1"]\n\tinsteadOf = https://me\n`;
    for (const text of [alias("127.0.0"), alias("127.0.0.1"), alias(""), half]) {
      originOf(d, text === half ? `https://me@${at}/auth/w.git` : `${base}/auth/w.git`);
      await withGlobal(text, async () => {
        const [a] = await collect([d]);
        expect(a!.fetch).toEqual({ ok: false, reason: "the login your insteadOf setting adds is not for this host" });
        expect(a!.remoteUrl).toBe(`${base}/auth/w.git`);
        expect(JSON.stringify(a)).not.toContain("pw-1");
      });
    }
  }, 60_000);

  test.skipIf(!tools)("no window asks for a login", async () => {
    const mark = join(root, "asked");
    const ask = program("ask", `touch "${mark}"; echo x`);
    await withGlobal(`[core]\n\taskPass = ${ask}\n`, async () => { await collect([guarded()], undefined, { SSH_ASKPASS: ask, DISPLAY: ":9" }); });
    expect(existsSync(mark)).toBe(false);
  }, 30_000);
});

describe("the engine's start", () => {
  test.skipIf(!tools)("leaves only the format in each copy's config, at once or when a fetch can no longer be using it", async () => {
    rmSync(copies(), { recursive: true, force: true });
    const repos = [cloneServed(), cloneServed(), cloneServed()];
    settings(repos);
    await collect(repos);
    const configs = copyDirs().map((c) => join(copies(), c, "config"));
    expect(configs.length).toBe(3);
    const clean = readFileSync(configs[0]!, "utf8"), old = new Date(Date.now() - 3_600_000);
    for (const c of configs.slice(0, 2)) writeFileSync(c, `${clean}[remote "origin"]\n\turl = https://u:tok-36@example.com/a.git\n`);
    writeFileSync(`${configs[0]!}.1.aaaaaaaa.tmp`, "tok-36");
    for (const f of [configs[0]!, `${configs[0]!}.1.aaaaaaaa.tmp`, configs[2]!]) utimesSync(f, old, old);
    // The child dates the second config itself, so a slow start does not age it, and waits until it is clean.
    writeFileSync(join(root, "start.ts"), `import { readFileSync, utimesSync } from "node:fs";
      import { cleanCopies } from ${JSON.stringify(join(import.meta.dir, "report_copy.ts"))};
      const [a, b] = ${JSON.stringify(configs)}, dirty = (f: string) => readFileSync(f, "utf8").includes("tok-36"), now = new Date();
      utimesSync(b, now, now);
      cleanCopies(1_500);
      console.log(JSON.stringify({ first: dirty(a), young: dirty(b) }));
      for (const end = Date.now() + 15_000; dirty(b) && Date.now() < end;) await Bun.sleep(50);`);
    const p = Bun.spawnSync([process.execPath, join(root, "start.ts")], { cwd: root, env, stdout: "pipe", stderr: "pipe" });
    expect([p.stderr.toString(), p.stdout.toString().trim()]).toEqual(["", '{"first":false,"young":true}']);
    expect(configs.map((c) => readFileSync(c, "utf8"))).toEqual([clean, clean, clean]);
    expect(existsSync(`${configs[0]!}.1.aaaaaaaa.tmp`)).toBe(false);
    // A copy that needed nothing keeps the date of its last use.
    expect(Math.round(statSync(configs[2]!).mtimeMs / 1000)).toBe(Math.round(old.getTime() / 1000));
  }, 60_000);

  test.skipIf(!tools)("a fetch nobody waits for any more ends by itself: git has a low speed limit past the report's own", async () => {
    const d = originOf(cloneServed(), "git@example.com:acme/w.git"), log = join(root, "speed.log");
    program("ssh", `echo "$GIT_HTTP_LOW_SPEED_LIMIT $GIT_HTTP_LOW_SPEED_TIME" > "${log}"; exit 255`);
    await collect([d]);
    expect(readFileSync(log, "utf8").trim()).toBe("1000 30");
  }, 30_000);
});

describe("the engine's start and what is not a copy of LUCID's", () => {
  const FORMAT = "[core]\n\trepositoryformatversion = 0\n\tbare = true\n\tlogallrefupdates = false\n";
  const old = new Date(Date.now() - 3_600_000);
  let top = "", data = "", app = "";
  beforeEach(() => { top = mkdtempSync(join(tmpdir(), "report-start-")); data = join(top, "data"); app = join(top, "app"); });
  afterEach(() => rmSync(top, { recursive: true, force: true }));
  const name = (c: string): string => `${c.repeat(64)}.git`;
  const dirWith = (dir: string, config: string, date = old): string => {
    mkdirSync(dir, { recursive: true });
    for (const f of ["config", "config.old.tmp"]) { writeFileSync(join(dir, f), config); utimesSync(join(dir, f), date, date); }
    return dir;
  };
  const link = (target: string, path: string): void => symlinkSync(target, path, process.platform === "win32" ? "junction" : "dir");
  /** What the engine's start does, in a process of its own that is ended after 10 s. */
  const start = (more: Record<string, string> = {}): string => {
    writeFileSync(join(top, "start.ts"), `const m = await import(${JSON.stringify(join(import.meta.dir, "report_copy.ts"))}); m.cleanCopies(); await m.removeOldCopies?.(); console.log("started"); process.exit(0);`);
    const { LUCID_DATA_ROOT: _, ...inherited } = process.env;
    const p = Bun.spawnSync([process.execPath, join(top, "start.ts")], { cwd: top, env: { ...inherited, HOME: top, USERPROFILE: top, LUCID_PERSONAL_DIR: data, ...more } as Record<string, string>, stdout: "pipe", stderr: "pipe", timeout: 10_000 });
    return p.stdout.toString().trim() + p.stderr.toString();
  };

  test("a copy that is a link: the folder it leads to is left as it is", () => {
    const outside = dirWith(join(top, "outside"), "mine\n");
    const other = dirWith(join(data, "report-copies", name("b")), `${FORMAT}[x]\n\ty = z\n`);
    link(outside, join(data, "report-copies", name("a")));
    expect(start()).toBe("started");
    expect(readdirSync(outside).map((f) => readFileSync(join(outside, f), "utf8"))).toEqual(["mine\n", "mine\n"]);
    expect([readFileSync(join(other, "config"), "utf8"), readdirSync(other)]).toEqual([FORMAT, ["config"]]);
  });
  test("report-copies that is a link: the folders behind it are left as they are", () => {
    const outside = dirWith(join(top, "outside", name("a")), "mine\n");
    mkdirSync(data);
    link(join(top, "outside"), join(data, "report-copies"));
    expect(start()).toBe("started");
    expect(start({ LUCID_DATA_ROOT: app })).toBe("started");
    expect(readdirSync(outside).map((f) => readFileSync(join(outside, f), "utf8"))).toEqual(["mine\n", "mine\n"]);
  });
  test.skipIf(process.platform === "win32")("a config that is a pipe or a link does not keep the engine from starting", () => { // Windows has no mkfifo
    const [a, b] = [name("a"), name("b")].map((n) => join(data, "report-copies", n)) as [string, string];
    for (const d of [a, b]) mkdirSync(d, { recursive: true });
    for (const f of ["config", "config.1.tmp"]) expect(Bun.spawnSync(["mkfifo", join(a, f)]).success).toBe(true);
    writeFileSync(join(top, "mine"), "mine\n");
    symlinkSync(join(top, "mine"), join(b, "config"));
    expect(start()).toBe("started");
    expect(readFileSync(join(top, "mine"), "utf8")).toBe("mine\n");
  }, 20_000);
  test("a config dated after now is cleaned", () => {
    const d = dirWith(join(data, "report-copies", name("a")), `${FORMAT}[x]\n\ty = z\n`, new Date(Date.now() + 86_400_000));
    expect(start()).toBe("started");
    expect(readFileSync(join(d, "config"), "utf8")).toBe(FORMAT);
  });
  test("copies outside the app's data folder are removed, without following a link; other files stay", () => {
    const was = join(data, "report-copies"), outside = dirWith(join(top, "outside"), "mine\n");
    for (const n of [name("a"), "empty.git", "notes"]) dirWith(join(was, n), FORMAT);
    link(outside, join(was, name("b")));
    link(outside, join(was, name("a"), "objects"));
    const kept = dirWith(join(app, "report-copies", name("c")), FORMAT);
    expect(start({ LUCID_DATA_ROOT: app })).toBe("started");
    expect(readdirSync(was)).toEqual(["notes"]);
    expect(readdirSync(outside).length).toBe(2);
    expect(existsSync(join(kept, "config"))).toBe(true);
    rmSync(join(was, "notes"), { recursive: true });
    expect(start({ LUCID_DATA_ROOT: app })).toBe("started");
    expect(existsSync(was)).toBe(false);
  });
  test("one data folder for both: its copies stay", () => {
    const d = dirWith(join(data, "report-copies", name("a")), FORMAT);
    expect(start({ LUCID_DATA_ROOT: data })).toBe("started");
    expect(readFileSync(join(d, "config"), "utf8")).toBe(FORMAT);
  });
  test("host git's hooks folder on Windows is in the app's data folder, else in the temporary folder, and empty", () => {
    const hooks = (more: Record<string, string>): string[] => {
      writeFileSync(join(top, "hooks.ts"), `const m = await import(${JSON.stringify(join(import.meta.dir, "git_broker.ts"))}); const { readdirSync, writeFileSync } = await import("node:fs");
        const a = m.emptyHooksDir("win32"), same = m.emptyHooksDir("win32") === a; writeFileSync(a + "/pre-commit", ""); const b = m.emptyHooksDir("win32");
        console.log(JSON.stringify([a, String(same), b, String(readdirSync(b).length)]));`);
      const { LUCID_DATA_ROOT: _, ...inherited } = process.env;
      const temp = join(top, "temp");
      mkdirSync(temp, { recursive: true });
      const p = Bun.spawnSync([process.execPath, join(top, "hooks.ts")], { cwd: top, env: { ...inherited, LUCID_PERSONAL_DIR: data, TMPDIR: temp, TEMP: temp, TMP: temp, ...more } as Record<string, string>, stdout: "pipe", stderr: "pipe" });
      return JSON.parse(p.stdout.toString() || JSON.stringify([p.stderr.toString()])) as string[];
    };
    for (const [parent, more] of [[app, { LUCID_DATA_ROOT: app }], [join(top, "temp"), {}]] as const) {
      const [a, same, b, inside] = hooks(more);
      expect([a!.startsWith(join(parent, "git-no-hooks")), same, b!.startsWith(join(parent, "git-no-hooks")), b !== a, inside]).toEqual([true, "true", true, true, "0"]);
    }
    expect(existsSync(data)).toBe(false);
  });
  test.skipIf(process.platform === "win32")("elsewhere it is the null device", async () => {
    expect((await import("./git_broker.ts")).emptyHooksDir()).toBe(devNull);
  });
});

test.each([
  ["https://u:p@example.com", "https://u:p@example.com:443/r", false], // 443 is the port of https
  ["https://u:p@example.com:443/", "https://u:p@example.com/r", false],
  ["https://u:p@[::1]:8443/", "https://u:p@[::1]:8443/r", false],
  ["https://u:p@Example.com/", "https://u:p@example.com/r", false],
  ["https://example.com/", "https://example.com/r@1", false],
  ["https://", "https://me@example.com/r", false],
  ["https://u:p@example.com", "https://u:p@example.com:8443/r", true],
  ["https://u:p@example", "https://u:p@example.org/r", true],
  ["https://u:p", "https://u:p@example.org/r", true],
  ["https://u:8443", "https://u:8443@example.org/r", true],
  ["https://p", "https://p@example.org/r", true],
  ["https://u:p@example.com", "https://u:p@example.com@example.org/r", true],
])("an insteadOf to %s that gives %s: its login is for another host: %p", (part, address, other) => { expect(loginForOtherHost(part, address)).toBe(other); });

describe("small cases", () => {
  test.skipIf(!tools)("a copy with many packs is made again", async () => {
    rmSync(copies(), { recursive: true, force: true });
    const d = cloneServed();
    settings([d]);
    advance();
    await collect([d]);
    const packs = join(copies(), copyDirs()[0]!, "objects", "pack");
    for (let i = 0; i < 60; i++) writeFileSync(join(packs, `x${i}.pack`), "");
    advance();
    expect((await collect([d]))[0]!.fetch).toEqual({ ok: true });
    expect(readdirSync(packs).length).toBeLessThan(10);
  }, 30_000);
  test.skipIf(!tools)("a file named HEAD does not hide the line totals", async () => {
    const d = localRepo();
    commit(d, "HEAD", "x\n");
    const [a] = await collect([d], { fetch: false, prs: false });
    expect([a!.gaps, a!.totals.files]).toEqual([undefined, 2]);
  }, 30_000);
});
