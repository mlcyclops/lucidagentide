// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/git_sweep.test.ts - P-OWN.1: sweeping git command detection and the gate decision.

import { describe, expect, test } from "bun:test";
import { gitSweeps, sweepDecision } from "./git_sweep.ts";

const ME = { id: "master", name: "Hub" };
const A = { id: "lane-a", name: "Alpha" };
const B = { id: "lane-b", name: "Bravo" };

const kinds = (cmd: string) => gitSweeps(cmd).map((s) => s.kind);

describe("gitSweeps", () => {
  test("git add -A in a compound command, with the segment text", () => {
    const sweeps = gitSweeps("git add -A && git commit -m x");
    expect(sweeps).toEqual([{ kind: "add-all", text: "git add -A" }]);
  });

  test("add sweeps: dot, --all, -u, --update, :/, clustered flags", () => {
    expect(kinds("git add . ")).toEqual(["add-all"]);
    expect(kinds("git add --all")).toEqual(["add-all"]);
    expect(kinds("git add -u")).toEqual(["add-update"]);
    expect(kinds("git add --update src")).toEqual(["add-update"]);
    expect(kinds("git add :/")).toEqual(["add-all"]);
    expect(kinds("git add -vA")).toEqual(["add-all"]);
  });

  test("git add with explicit paths is not a sweep", () => {
    expect(kinds("git add src/a.ts")).toEqual([]);
    expect(kinds("git add -v src/a.ts src/b.ts")).toEqual([]);
    expect(kinds("git add -- src/a.ts")).toEqual([]);
  });

  test("commit -a in its spellings; plain commit -m is not", () => {
    expect(kinds("git commit -am msg")).toEqual(["commit-all"]);
    expect(kinds("git commit -qa -m x")).toEqual(["commit-all"]);
    expect(kinds("git commit --all -m x")).toEqual(["commit-all"]);
    expect(kinds("git commit -a")).toEqual(["commit-all"]);
    expect(kinds("git commit -m x")).toEqual([]);
    expect(kinds("git commit --amend --author=me -m x")).toEqual([]);
  });

  test("a -C directory rides the sweep so the gate can resolve the checkout it lands in", () => {
    expect(gitSweeps("git -C /repo add --all")).toEqual([{ kind: "add-all", text: "git -C /repo add --all", dir: "/repo" }]);
    expect(gitSweeps("git -Csub commit -am x")[0]!.dir).toBe("sub");
    expect(gitSweeps("git -C a -C b add .")[0]!.dir).toBe("b"); // the last one wins, as in git
    expect(gitSweeps("git add -A")[0]!.dir).toBeUndefined();
  });

  test("global options before the subcommand are skipped", () => {
    expect(kinds("git -C /repo add --all")).toEqual(["add-all"]);
    expect(kinds("git -c user.name=x -C /repo --no-pager commit -am wip")).toEqual(["commit-all"]);
    expect(kinds("git --git-dir=/repo/.git --work-tree /repo add .")).toEqual(["add-all"]);
  });

  test("stash: bare, push, save sweep; pathspec forms and other subcommands do not", () => {
    expect(kinds("git stash")).toEqual(["stash-all"]);
    expect(kinds("git stash push")).toEqual(["stash-all"]);
    expect(kinds("git stash push -m wip")).toEqual(["stash-all"]);
    expect(kinds("git stash -u")).toEqual(["stash-all"]);
    expect(kinds("git stash save 'work in progress'")).toEqual(["stash-all"]);
    expect(kinds("git stash push -- a.ts")).toEqual([]);
    expect(kinds("git stash push a.ts")).toEqual([]);
    expect(kinds("git stash -- a.ts")).toEqual([]);
    expect(kinds("git stash list")).toEqual([]);
    expect(kinds("git stash pop")).toEqual([]);
    expect(kinds("git stash show -p")).toEqual([]);
  });

  test("first token must be git (or a path to git)", () => {
    expect(kinds("echo git add -A")).toEqual([]);
    expect(kinds("/usr/bin/git add -A")).toEqual(["add-all"]);
    expect(kinds('"C:\\Program Files\\Git\\bin\\git.exe" add -A')).toEqual(["add-all"]);
    expect(kinds("'C:\\Program Files\\Git\\bin\\git.exe' add -A")).toEqual(["add-all"]);
    expect(kinds("GIT_AUTHOR_NAME=x git add -A")).toEqual(["add-all"]);
  });

  test("quotes keep separators inside messages from splitting; multiple sweeps are all reported", () => {
    expect(kinds(`git commit -m "fix; git add -A && more" src/a.ts`)).toEqual([]);
    expect(kinds("git add -A; git commit -am 'a && b'")).toEqual(["add-all", "commit-all"]);
    expect(kinds("git status\ngit stash\n")).toEqual(["stash-all"]);
    expect(kinds("(cd sub && git add .)")).toEqual(["add-all"]);
  });

  test("non-git and read-only git commands produce nothing", () => {
    expect(kinds("bun test")).toEqual([]);
    expect(kinds("git status --short | cat")).toEqual([]);
    expect(kinds("git")).toEqual([]);
    expect(kinds("")).toEqual([]);
  });
});

// The command is read as written and again as bash reads it, and what either finds counts. So a command may carry a
// second, narrower entry from the first reading; what the gate needs is the sweep of the whole tree.
const whole = (cmd: string) => gitSweeps(cmd).filter((s) => !s.paths).map((s) => s.kind);

describe("gitSweeps: the shell syntax around a git call", () => {
  test("a redirection and its target are not paths", () => {
    for (const cmd of [
      "git add -A 2>&1", "git add -A 2>&1 | tail -3", "git add -A >/dev/null 2>&1 && git commit -m x", "git add -A 2>/dev/null",
      "git add -A > /tmp/out", "git add -A>>log", "git add -A &> log", "git add -A >| log", "git add -A < /dev/null", "git add -A <<< x",
      "git add 2>&1 -A", "git add 2>|o -A", "git add &>o -A", "git add -A {fd}>o", "git add -A 2> >(cat)", ">o git add -A",
    ]) expect(whole(cmd)).toEqual(["add-all"]);
    expect(whole("git add -u 2>&1")).toEqual(["add-update"]);
    expect(whole("git stash 2>&1")).toEqual(["stash-all"]);
    expect(gitSweeps("git add -u src/a.ts 2>err.log").map((s) => s.paths)).toContainEqual(["src/a.ts"]);
    expect(gitSweeps("git add -u '>' \\<x").map((s) => s.paths)).toEqual([[">", "<x"]]); // quoted or escaped: a file's name
  });

  test("a comment hides nothing after it", () => {
    for (const cmd of ["git add -A # note", "# don't\ngit add -A", 'ls # a "quote\ngit add -A', "echo x;# it's\ngit add -A", "echo a \\\n# it's\ngit add -A", "echo \\\\ # it's\ngit add -A", "`# it's\n` git add -A"]) {
      expect(whole(cmd)).toEqual(["add-all"]);
    }
    expect(whole("git stash # note")).toEqual(["stash-all"]);
    expect(gitSweeps("git status # git add -A")).toEqual([]);
  });

  test("a here-document's quotes hide nothing after it", () => {
    for (const cmd of [
      "cat > n.md <<'E'\nit's\nE\ngit add -A", "cat <<-\tEND > n.md\n\ta \"quote\n\tEND\ngit add -A", "python3 - <<\\E\nprint('\nE\ngit add -A",
      "cat <<A <<B\n'\nA\n\"\nB\ngit add -A", "cat <<! >n\nit's\n!\ngit add -A", "cat <<123 >n\nit's\n123\ngit add -A", "cat <<E\"O\"F >n\nit's\nEOF\ngit add -A",
      `git commit -m "$(cat <<'EOF'\nsay "hi\nEOF\n)" && git add -A`,
    ]) expect(whole(cmd)).toEqual(["add-all"]);
    for (const shell of ["bash <<'E'", "sh -e <<E", "cat <<E | bash", "ssh host /bin/zsh <<E"]) expect(whole(`${shell}\ngit add -A 2>&1\nE`)).toEqual(["add-all"]);
    expect(whole("echo $((1<<2))\ngit add -A")).toEqual(["add-all"]);
  });

  // Each of these runs a sweep in bash and was reported before the second reading existed.
  test("what the command as written sweeps still counts", () => {
    for (const cmd of [
      "cat > c.sh <<'E'\ngit add -A\nE\nbash c.sh", "cat > c.sh <<'E'\ngit add -A\nE\nchmod +x c.sh && ./c.sh", "cat > c.sh <<'E'\ngit add -A\nE\nsource c.sh",
      "cat > c.sh <<'E'\ngit add -A\nE\n. ./c.sh", "cat <<E |\ngit add -A\nE\nbash", ". /dev/stdin <<E\ngit add -A\nE", "while read -r l; do $l; done <<E\ngit add -A\nE",
      "constructor -x; git add -A", "toString -x\ngit add -A", "l='a # b'; l=${l%% #*}; git add -A", "echo ${l/ #/}; git add -A",
      "echo \\>& git add -A", "x=1; echo $((x<<y))\ngit add -A\ny", "cat <<E\n$(echo \"(\"; git add -A)\nE",
    ]) expect(whole(cmd)).toContain("add-all");
  });

  test("what a substitution runs counts, in double quotes too", () => {
    for (const cmd of ["out=\"$(git add -A 2>&1)\"", "echo \"`git add -A`\"", "git commit -m \"$(echo \"don't\")\" && git add -A", "git commit -m $'don\\'t' && git add -A", "diff <(git add -A) x"]) {
      expect(whole(cmd)).toEqual(["add-all"]);
    }
  });

  test("a path the shell has yet to expand counts as the whole tree, under -A or -u only", () => {
    for (const cmd of [
      "git add -A $PWD", 'git add -A "$PWD"', "git add -A ${PWD}", "git add -A $FILES", "git add -A ~/w", "git add -A {src,a.ts}",
      "git add -A src $(echo x)", "git -C $(pwd) add -A",
    ]) expect(whole(cmd)).toContain("add-all");
    // `$'src'` is plain `src` to bash.
    expect(gitSweeps("git add -A $'src'").map((s) => s.paths)).toContainEqual(["src"]);
    // What is no path stays out of the rule: each of these stages `src` alone.
    for (const cmd of ["git add -A src > $LOG", "git add -A src > ~/o", 'git add -A src <<< "$A"', "git add -u src/m.ts # costs $5"]) {
      expect(whole(cmd)).toEqual([]);
    }
    expect(whole("git add -u $(git diff --name-only)")).toContain("add-update");
    expect(gitSweeps('for f in a b; do git add "$f"; done')).toEqual([]);
    expect(gitSweeps("git add $(git ls-files -m)")).toEqual([]);
    expect(gitSweeps("git add -u a~1.ts")[0]!.paths).toEqual(["a~1.ts"]);
  });

  test("a line continuation joins the lines", () => {
    expect(whole("git add \\\n  -A \\\n  && git commit -m x")).toEqual(["add-all"]);
  });

  test("compound commands, more wrappers and `shell -c` run what follows", () => {
    for (const cmd of [
      "{ git add -A; }", "if true; then git add -A; fi", "while false; do git add -A; done", "! git add -A", "timeout 60 git add -A",
      "timeout -k 5 -s KILL 1m git add -A", "sudo git add -A", "sudo -u dev git add -A", "stdbuf -oL git add -A", "setsid -w git add -A",
      "flock -w 5 l git add -A", "coproc git add -A", "function f { git add -A; }; f", "exec -a g git add -A",
      "bash -c 'git add -A'", "sh -ec \"cd x && git add -A\"", "bash -o pipefail -c 'git add -A'", "bash -euo pipefail -c 'git add -A'",
      "bash -c -e 'git add -A'", "bash -lc 'git add -A 2>&1'", "bash -c \"bash -c 'git add -A'\"",
    ]) expect(whole(cmd)).toEqual(["add-all"]);
    expect(kinds("bash -c 'git status'")).toEqual([]);
    expect(kinds("bash build.sh -c 'git add -A'")).toEqual([]); // the script's own -c, not the shell's
  });

  test("text in a here-document is refused for no more than before the second reading", () => {
    for (const line of ["$ git add -A", "if ok; then git add -A; fi", "ship() { git add -A; }", "timeout 60 git commit -am wip", "bash -c 'git add -A'", "exec -a x git add -A"]) {
      expect(gitSweeps(`cat > notes <<'E'\n${line}\nE`)).toEqual([]);
    }
    expect(kinds("constructor git add -A")).toEqual(["add-all"]); // as before: an object's own name is skipped
  });

  test("the smaller rules of the second reading each hold", () => {
    // A quote in a comment leaves only that reading to find what follows.
    for (const cmd of [
      "# it's\necho `ls # x`; git add -A", // a backtick ends the comment inside it
      "# it's\necho $((x<<y))\ngit add -A\ny", // arithmetic: `<<` opens no here-document
      "echo ${x:->}\n# it's\ngit add -A", // no redirection inside `${}`
      "cat <<E\nit's $(git add -A)\nE", // bash runs this in an unquoted here-document
      "cat <<E\nit's `git add -A`\nE",
    ]) expect(whole(cmd)).toEqual(["add-all"]);
  });

  test("calls that differ in their folder alone are both kept", () => {
    expect(gitSweeps("git -C $'sub' add -A").map((s) => s.dir)).toEqual(["$sub", "sub"]);
  });

  test("a command nested past the stack is still read as written", () => {
    expect(whole(`git add -A; echo ${'"$('.repeat(200_000)}`)).toEqual(["add-all"]);
  });

  test("one call read twice counts once, and calls written twice stay two", () => {
    expect(kinds("git add -A; git add -A")).toEqual(["add-all", "add-all"]);
    expect(gitSweeps("git add -A # x").map((s) => s.paths)).toEqual([["#", "x"], undefined]); // as written, then as bash reads it
  });

  test("a long run of here-documents that never end is read in reasonable time", () => {
    const started = performance.now();
    expect(kinds(`${Array.from({ length: 40_000 }, (_, i) => `cat <<E${i}`).join("\n")}\ngit add -A`)).toEqual(["add-all"]);
    expect(performance.now() - started).toBeLessThan(2_000);
  });
});

describe("gitSweeps: wrappers and scoped adds", () => {
  test("env, command, nohup and nice in front of git do not hide a sweep", () => {
    expect(kinds("env GIT_OPTIONAL_LOCKS=0 git add -A")).toEqual(["add-all"]);
    expect(kinds("env -u HOME -i git add .")).toEqual(["add-all"]);
    expect(kinds("command git commit -am save")).toEqual(["commit-all"]);
    expect(kinds("A=1 env B=2 command git stash")).toEqual(["stash-all"]);
    expect(kinds("nohup nice -n 5 git add --all")).toEqual(["add-all"]);
  });

  test("a lookup runs nothing; a wrapper form the parser cannot follow is treated as a sweep", () => {
    expect(kinds("command -v git")).toEqual([]);
    expect(kinds(`env -S "git add -A"`)).toEqual(["add-all"]);
    expect(kinds(`env -S "echo hi"`)).toEqual([]);
  });

  test("-A and -u with plain paths carry them as the sweep's scope; wide pathspecs do not", () => {
    expect(gitSweeps("git add -u -- src/mine.ts")).toEqual([{ kind: "add-update", text: "git add -u -- src/mine.ts", paths: ["src/mine.ts"] }]);
    expect(gitSweeps("git add -A docs src/x.ts")[0]!.paths).toEqual(["docs", "src/x.ts"]);
    expect(gitSweeps("git add -u .")[0]!.paths).toBeUndefined();
    expect(kinds("git add 'src/*.ts'")).toEqual(["add-all"]); // a glob's reach is not bounded by a path check
  });
});

describe("sweepDecision", () => {
  const sweeps = gitSweeps("git add -A");

  test("no sweeps: allowed even with foreign dirty files", () => {
    expect(sweepDecision({ sweeps: [], me: ME, dirty: [{ path: "a.ts", owner: A }] })).toEqual({ block: false });
  });

  test("sweeps over only my files and unowned files: allowed", () => {
    const r = sweepDecision({ sweeps, me: ME, dirty: [{ path: "mine.ts", owner: ME }, { path: "README.md", owner: null }] });
    expect(r).toEqual({ block: false });
  });

  test("sweeps over foreign files: blocked with owners, files, unowned warning and explicit git add", () => {
    const r = sweepDecision({
      sweeps,
      me: ME,
      dirty: [
        { path: "src/z.ts", owner: A },
        { path: "src/a.ts", owner: A },
        { path: "docs/b.md", owner: B },
        { path: "src/mine two.ts", owner: ME },
        { path: "src/mine.ts", owner: ME },
        { path: "README.md", owner: null },
      ],
    });
    expect(r.block).toBe(true);
    const reason = r.reason ?? "";
    expect(reason.startsWith("Refused: `git add -A`")).toBe(true);
    expect(reason).toContain(`- "Alpha" (lane-a): src/a.ts, src/z.ts`);
    expect(reason).toContain(`- "Bravo" (lane-b): docs/b.md`);
    expect(reason.indexOf("Alpha")).toBeLessThan(reason.indexOf("Bravo"));
    expect(reason).toContain("Warning: unowned dirty files");
    expect(reason).toContain("README.md");
    expect(reason.endsWith(`Stage explicit paths you own instead: git add "src/mine two.ts" src/mine.ts`)).toBe(true);
    expect(reason).not.toMatch(/[\u2013\u2014]/);
  });

  test("blocked with no owned edits of my own", () => {
    const r = sweepDecision({ sweeps, me: ME, dirty: [{ path: "a.ts", owner: A }] });
    expect(r.block).toBe(true);
    expect(r.reason?.endsWith("Stage explicit paths you own instead: you have no recorded edits in this checkout")).toBe(true);
    expect(r.reason).not.toContain("Warning");
  });

  test("caps: 8 files per owner, 8 unowned, 12 of mine", () => {
    const dirty = [
      ...Array.from({ length: 10 }, (_, i) => ({ path: `a/${i}.ts`, owner: A })),
      ...Array.from({ length: 11 }, (_, i) => ({ path: `u/${String(i).padStart(2, "0")}.ts`, owner: null })),
      ...Array.from({ length: 14 }, (_, i) => ({ path: `m/${String(i).padStart(2, "0")}.ts`, owner: ME })),
    ];
    const reason = sweepDecision({ sweeps, me: ME, dirty }).reason ?? "";
    expect(reason).toContain("a/7.ts (+2 more)");
    expect(reason).toContain("u/07.ts (+3 more)");
    expect(reason).toContain("m/11.ts");
    expect(reason).not.toContain("m/12.ts");
  });
});
