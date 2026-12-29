// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/repo_identity.ts: bun native/crates/lucid-workspace/diff/cases_repo_identity.ts

import { desktop, emit, rec } from "./lib.ts";

const ri = await import(desktop("repo_identity"));
const z = (entries: [string, string][]) => entries.map(([k, v]) => `${k}\n${v}\0`).join("");

const configs: string[] = [
  "",
  "\0\0",
  z([["remote.origin.url", "https://github.com/me/fork.git"], ["remote.upstream.url", "u"], ["branch.Feat/X.remote", "upstream"], ["branch.Feat/X.merge", "refs/heads/main"]]),
  z([["Remote.A.B.URL", "one"], ["remote.A.B.url", "two"], ["remote.A.B.pushurl", "p1"], ["remote.A.B.pushurl", "p2"], ["remote.pushDefault", "A.B"], ["push.default", "Tracking"], ["branch.x.merge", "refs/heads/y"], ["branch.x.merge", "refs/heads/z"], ["branch.x.remote", "A.B"]]),
  z([["remote..url", "n"], ["remote.url", "n"], ["x", "y"], ["core.a.b", "c"], ["branch.b.remote", ""], ["remote.pushdefault", ""], ["push.default", ""], ["remote.fetch.fetch", "f"]]),
  "remote.o.url\nline1\nline2\0remote.o.pushurl\0",
  z([["remote.gh.url", "git@github.com:a/b.git"], ["branch.main.pushremote", "gone"]]),
  z([["remote.origin.url", "x"], ["branch.main.remote", "."]]),
  z([["remote.origin.url", "x"], ["branch.main.remote", "origin"], ["branch.main.merge", "refs/heads/"], ["push.default", "upstream"]]),
  z([["remote.origin.url", "x"], ["remote.b.url", "y"], ["branch.main.remote", "b"], ["branch.main.merge", "other"], ["push.default", "upstream"], ["remote.pushdefault", "origin"]]),
];
const plain = (c: any) => ({ remotes: [...c.remotes].sort(([a]: any, [b]: any) => (a < b ? -1 : 1)), branches: [...c.branches].sort(([a]: any, [b]: any) => (a < b ? -1 : 1)), pushDefault: c.pushDefault ?? null, pushMode: c.pushMode ?? null });

const urls = [
  "https://x-access-token:ghp_secret@github.com/emertins/JanelleSEO.git", "git@github.com-work:org/app.git", "ssh://git@ssh.github.com:443/o/r", "https://gitlab.com/g/s/p.git", "git@altssh.gitlab.com:g/p", "https://gitlab.corp.example/g/p", "https://github.corp.example/o/r.git",
  "git@bitbucket.org:o/r.git", "https://dev.azure.com/org/proj/_git/repo", "git@ssh.dev.azure.com:v3/o/p/r", "https://o.visualstudio.com/p/_git/r", "https://example.org/solo", "D:\\mirrors\\app.git", "../bare.git", "/srv/git/x.GIT/", "C:\\", "", ".git", "plainfolder", "a\\b/c\\\\", "git@myhost:repo.git", "\u{1F600}/ünï.git", "file:///srv/r.git",
];
const pushes = urls.map((u) => ri.pushFrom("origin", "main", u));
const views = [
  { root: "C:/r", name: "r", branch: "main", head: "abc", worktree: false, remotes: 0, push: null },
  { root: "C:/r", name: "r", branch: "", head: "abc", worktree: true, remotes: 2, push: null },
  { root: "/a|b", name: "a|b", branch: "", head: "", worktree: false, remotes: 1, push: ri.pushFrom("mirror", "", "D:\\mirrors\\app.git") },
  ...pushes.map((push) => ({ root: "/r", name: "r", branch: "feat|x", head: "abc", worktree: false, remotes: 1, push })),
];
const contexts = views.map((v, i) => ({ cwd: i % 3 === 0 ? "" : i % 3 === 1 ? v.root : "/elsewhere", repo: i % 5 === 4 ? null : v, source: i % 2 ? "activity" : "folder", others: i % 4 === 0 ? [] : views.slice(0, i % 4) }));

const paths = [
  "", "  ", "\"a\"", "'b", "c'", "\"", "\"\"a\"\"", "\uFEFF x \u0085", "C:\\a\\b.ts:12", "//FastNas/Data/x/y.md:raw", "C:", "C:1", "ab:1", "a:1", "\u{1F600}:1", "local://PLAN.md", "file:///C:/a/b.txt", "FILE://LocalHost/srv/a%20b.txt", "file://host/share", "file:///%2Fx", "file://", "x://y", "ab://c", "a+.-://z", "1ab://c",
  "src/a.ts:50-90", "a.ts:1,5+3", "a.ts:raw", "a.ts:RAW:5-9", "a.ts:conflicts", "a.ts:img", "a.ts:images", "a.ts:5x", "a.ts:5:anything:else", "a.ts:", "a.ts:-5", "a.ts:raw\nx", "x\nab:5", "ab:5:\n", "ab\n:5", "a:5:raw", "ab:x:7", "src/**/*.ts", "*.ts", "src/x?.ts", "a[0].ts", "a/{b,c}", "a\\b\\*.ts", "/", "\\\\", "dir/", "dir\\\\//", "/*", "a/b:12/*", "http:/x", "ssh://h/r", "plain path with space",
];
const commands = [
  "", "cd /srv/app && make", "  CD '/a b';ls", "pushd \"x y\"\nls", "Set-Location C:\\x; dir", "cd /a;ls", "cd /a", "cd \"\" && x", "cd a b && c", "echo cd /tmp", "cd\u00a0/n&&x", "cd /a\u0085&& x", "cdx /a && y", "pu\u017fhd /a && y",
  "git -c safe.directory=* -C 'D:\\x y' log", "git -C /r status", "x; git -c a=b -c c=d -C \"/q q\" log", "agit -C /r", "git  -C\t/t", "git -C", "git status -C /no", "git -c -C /y", "é git -C /u", "égit -C /v", "cd /first && git -C /second log",
];
const calls: unknown[] = [
  null, "s", 5, [], {}, { kind: "edit" }, { kind: "toString", rawInput: { path: "x" } }, { kind: 5 },
  { kind: "edit", locations: [{ path: "C:\\r\\a.ts" }, { path: "C:\\r\\a.ts:5" }, { path: 3 }, null, "s", { line: 1 }] },
  { kind: "read", rawInput: { path: "src/a.ts:10-40" } }, { kind: "search", rawInput: { path: "src/**/*.ts; test/**/*.ts", paths: ["a", 5, "b"], files: "no" } },
  { kind: "delete", rawInput: null, input: { file: "f", file_path: "g", filePath: "h", oldPath: "i", newPath: "j", target: "k", dir: "l", directory: "m" } },
  { kind: "move", rawInput: "x", input: { path: "a" } }, { kind: "move", rawInput: 0, input: { path: "a" } }, { kind: "move", rawInput: [], input: { path: "a" } },
  { kind: "execute", rawInput: { command: 'cd "D:\\src\\app" && git status', cwd: "E:\\w" } }, { kind: "execute", rawInput: { code: "cd /c && x" } }, { kind: "execute", rawInput: { command: 5, code: "cd /d;x", cwd: 1 } }, { kind: "execute", rawInput: { path: "xd://ast_edit", content: "{}" } },
  { kind: "read", rawInput: { command: "cd /no && x", cwd: "/no" } },
];

emit("repo_identity", {
  parse_git_config_z: configs.map((c) => rec(c, plain(ri.parseGitConfigZ(c)))),
  push_target: configs.flatMap((c) => ["", "main", "Feat/X", "x", "other"].map((b) => rec({ config: c, branch: b }, ri.pushTarget(ri.parseGitConfigZ(c), b)))),
  push_from: urls.map((u, i) => rec(u, pushes[i])),
  web_url_for: ["github.com", "ssh.github.com", "github.com-work", "github.computer", "sshgithub.com", "gitlab.com", "altssh.gitlab.com-x", "dev.azure.com", "x.visualstudio.com", "", "h"].flatMap((host) => ["github", "gitlab", "bitbucket", "azure", "other"].flatMap((provider) => [["o", "r"], ["", "r"], ["o", ""]].map(([owner, repo]) => rec({ host, provider, owner, repo }, ri.webUrlFor(host, provider, owner, repo))))),
  labels: contexts.map((ctx, i) => rec({ view: views[i], ctx }, { label: ri.pushLabel(views[i]), chip: ri.repoChip(views[i]), hosted: ri.hostedRepo(ctx) !== null, tooltip: ri.repoTooltip(views[i], ctx) })),
  clean_tool_path: paths.map((p) => rec(p, ri.cleanToolPath(p))),
  command_dir: commands.map((c) => rec(c, ri.commandDir(c))),
  tool_call_touches: calls.map((c) => rec(c, ri.toolCallTouches(c))),
});
