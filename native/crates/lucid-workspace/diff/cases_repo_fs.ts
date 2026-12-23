// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/repo_fs.ts: bun native/crates/lucid-workspace/diff/cases_repo_fs.ts
// Temp roots are written as "<ROOT>".

import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { desktop, emit, rec } from "./lib.ts";

const rf = await import(desktop("repo_fs"));

const configs: string[] = [
  "", "\uFEFF[a]\nk=v", "[a]\r\n\tk = v\r\n", "[a]\nk = a\rb\n", "[Remote \"My \\\"Fork\\\" \\\\x\"]\n URL = a\n[Branch.Feature]\n Remote = b\n[branch \"\"]\n remote = c\n",
  "[core] editor = vim # t\n[x]\n a =  one  two\t # c\n b = \"keep # this ; too\"  ; gone\n c = tab\\there \\\"q\\\" back\\\\slash\n d = first \\\n    second\n flag\n e = \" lead\"\n f =\n g = a\\nb\\bc",
  "[a]\n\tk = v\n[broken\n\tz = 1\n", "[a]\n k = \"open\n z = 1\n", "[a]\n k = bad\\q\n z=1", "[a]\n ok=1\n 1bad = 2\n", "k = nosection\n", "[]\nk=v", "[a \"x]\nk=v", "[a x\"]\nk=v", "[ \"x\"]\nk=v", "[a  \t\"s\"]\nk=v", "[a \"s\\]\"]\nk=v", "[a_b]\nk=v", "[a.B.C]\nk=v", "[a]\nk v\n", "[a]\n k\t\t=\tv\n",
  "[a]\nk=v\\", "[a]\n k = \u00e9 \u{1F600} # x\n[r \"\u00fc\\\u00e9\"]\n k = 1", "[a]\n k = \\\u00e9\n", "[a]\n k=1 [b]\n j=2", "[a][b]k=1", "  # c\n ; d\n[a]k=1;x\nj=\"#\"#",
  "[remote \"Up\"]\n url = u\n pushurl = p\n fetch = f\n[branch \"Main\"]\n remote = Up\n pushRemote = Up\n merge = refs/heads/main\n rebase = true\n[remote]\n pushDefault = Up\n[push]\n default = current\n autoSetupRemote\n[include]\n path = other\n[remote \"a.b\"]\n url\n[url \"x\"]\n insteadof = y\n[remote.Legacy]\n url=z\n[push \"s\"]\n default=q\n",
];

const urlRules = "[url \"git@github.com:\"]\n pushInsteadOf = https://github.com/\n[url \"git@github.com:acme-push/\"]\n pushInsteadOf = https://github.com/acme/\n[url \"https://mirror.example.com/\"]\n insteadOf = https://github.com/\n[url \"https://gh.example/\"]\n insteadOf = gh:\n[url \"tie-first/\"]\n insteadOf = tie:\n[url \"tie-second/\"]\n insteadOf = tie:\n";
const remotes = [
  "[remote \"o\"]\n url = https://github.com/acme/x.git\n pushurl = gh:acme/x.git\n pushurl = second\n",
  "[remote \"o\"]\n url = https://github.com/acme/x.git\n", "[remote \"o\"]\n url = https://github.com/zed/y.git\n", "[remote \"o\"]\n url = gh:acme/x.git\n", "[remote \"o\"]\n url = https://gitlab.com/a/b.git\n", "[remote \"o\"]\n url = tie:r\n",
  "[remote \"o\"]\n url =\n url = second\n", "[remote \"o\"]\n pushurl =\n url = u\n", "[remote \"o\"]\n url\n", "[remote \"o\"]\n url = plain\n url = https://github.com/acme/z\n", "[remote \"O\"]\n url = u\n", "",
];
const pushUrls = [...remotes.map((r) => urlRules + r), "[url \"base/\"]\n insteadof =\n[remote \"o\"]\n url = u\n", "[url \"base/\"]\n pushinsteadof\n[remote \"o\"]\n url = u\n"];

const A = "3f786850e387550fdab836ed7e6dc881de23001b";
const B = "89e6c98d92887913cadf06b2adb97f26cde4849b";
const ORIGIN = "[remote \"origin\"]\n url = https://github.com/acme/widgets.git\n";
type Tree = { name: string; files: Record<string, string>; at?: string; global?: string };
const head = (ref: string) => `ref: ${ref}\n`;
const trees: Tree[] = [
  { name: "loose", files: { ".git/HEAD": head("refs/heads/main"), ".git/refs/heads/main": `${A}\n`, ".git/config": `${ORIGIN}[branch "main"]\n remote = origin\n` } },
  { name: "packed", files: { ".git/HEAD": head("refs/heads/dev"), ".git/packed-refs": `# pack\r\n${A} refs/tags/v1\r\n^${B}\r\n${B} refs/heads/dev \r\n` } },
  { name: "packed_bad_sha", files: { ".git/HEAD": head("refs/heads/dev"), ".git/packed-refs": `zz refs/heads/dev\n${B} refs/heads/dev\n` } },
  { name: "loose_junk", files: { ".git/HEAD": head("refs/heads/m"), ".git/refs/heads/m": "junk\n", ".git/packed-refs": `${B} refs/heads/m\n` } },
  { name: "sha256", files: { ".git/HEAD": `${A}${A.slice(0, 24)}\n` } },
  { name: "upper_sha", files: { ".git/HEAD": `${A.toUpperCase()}\n` } },
  { name: "tag_head", files: { ".git/HEAD": head("refs/tags/v1") } },
  { name: "remote_head", files: { ".git/HEAD": head("refs/remotes/o/m") } },
  { name: "odd_ref", files: { ".git/HEAD": head("refs/stash") } },
  { name: "not_refs", files: { ".git/HEAD": head("ORIG_HEAD"), ".git/ORIG_HEAD": `${A}\n` } },
  { name: "symref", files: { ".git/HEAD": head("refs/heads/a"), ".git/refs/heads/a": head("refs/heads/b"), ".git/refs/heads/b": `${B}\n` } },
  { name: "per_worktree", files: { ".git": "gitdir: real\n", "real/HEAD": head("refs/bisect/x"), "real/commondir": "../common\n", "real/refs/bisect/x": `${A}\n`, "common/refs/bisect/x": `${B}\n` } },
  { name: "bare_gitdir_line", files: { ".git": "gitdir:\n" } },
  { name: "not_gitdir", files: { ".git": "hello\n" } },
  { name: "gitdir_second_line", files: { ".git": "x\ngitdir: real\n", "real/HEAD": head("refs/heads/m") } },
  { name: "worktree_config_values", files: { ".git/HEAD": head("refs/heads/m"), ".git/config": `${ORIGIN}[remote "f"]\n url = https://github.com/me/w\n[extensions]\n worktreeConfig = false\n worktreeConfig = ON\n`, ".git/config.worktree": "[branch \"m\"]\n pushRemote = f\n" } },
  { name: "worktree_config_bare", files: { ".git/HEAD": head("refs/heads/m"), ".git/config": `${ORIGIN}[remote "f"]\n url = u/f.git\n[extensions]\n worktreeConfig\n`, ".git/config.worktree": "[remote]\n pushDefault = f\n" } },
  { name: "global_then_local", global: "[push]\n default = upstream\n[remote]\n pushDefault = nowhere\n", files: { ".git/HEAD": head("refs/heads/m"), ".git/config": `${ORIGIN}[branch "m"]\n remote = origin\n merge = refs/heads/trunk\n[remote]\n pushDefault = origin\n` } },
  { name: "local_path_remote", files: { ".git/HEAD": head("refs/heads/m"), ".git/config": "[remote \"origin\"]\n url = ../bare.git\n" } },
  { name: "nested", at: "sub", files: { "sub/.git/HEAD": head("refs/heads/m"), "sub/x": "" } },
  { name: "no_head", files: { ".git/config": ORIGIN } },
  { name: "no_git", files: { "a/b": "" } },
];

const views = [];
for (const t of trees) {
  const top = mkdtempSync(join(tmpdir(), "lwdiff-"));
  const root = t.at ? join(top, t.at) : top;
  for (const [rel, body] of Object.entries(t.files)) {
    mkdirSync(dirname(join(top, rel)), { recursive: true });
    writeFileSync(join(top, rel), body);
  }
  const globals: string[] = [];
  if (t.global !== undefined) {
    writeFileSync(join(top, "global"), t.global);
    globals.push(join(top, "global"));
  }
  const view = await rf.readRepoView(root, { globalConfigs: globals });
  if (view) view.root = "<ROOT>";
  if (view && !t.at) view.name = "<NAME>";
  views.push(rec({ files: t.files, at: t.at ?? "", global: t.global ?? null }, view));
  rmSync(top, { recursive: true, force: true });
}

emit("repo_fs", {
  parse_git_config: configs.map((c) => rec(c, { entries: rf.parseGitConfig(c), z: rf.pushConfigZ(rf.parseGitConfig(c)) })),
  push_url_of: pushUrls.map((c) => rec(c, rf.pushUrlOf(rf.parseGitConfig(c), "o"))),
  read_repo_view: views,
});
