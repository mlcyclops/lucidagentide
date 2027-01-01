// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// A clone leaves the user's files, another repository and a login in the address alone. Each case runs cloneRepo in
// a bun of its own, with a git wrapper first on PATH; https://git.invalid/ is read from a folder of the test, so
// nothing needs a network. Every login is made up.

import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";

/** $WRAP says what a clone meets on the way: nothing, `cut` (killed in the middle), `intrude` (the user writes into
 *  the folder meanwhile), `deny` (git names the address it was given) or `slow`. The environment of every clone is logged. */
const WRAPPER = `#!/bin/sh
if [ "$1" = clone ]; then
  env >> "$LOG"
  case "$WRAP" in
    cut) mkdir -p "$3/.git"; : > "$3/.git/HEAD"; kill -9 $$ ;;
    intrude) mkdir -p "$(dirname "$3")/tools"; echo mine > "$(dirname "$3")/tools/mine.txt" ;;
    deny) echo "fatal: could not read Password for '$2'" >&2; exit 128 ;;
    checkout) printf "warning: Clone succeeded, but checkout failed.\\nYou can inspect what was checked out with 'git status'\\nand retry with 'git restore --source=HEAD :/'\\n" >&2; exit 128 ;;
    slow) sleep 0.5 ;;
  esac
fi
exec "$REAL_GIT" "$@"
`;

const CHILD = `
const { cloneRepo } = await import(process.env.MODULE);
const calls = JSON.parse(process.env.CALLS);
console.log(JSON.stringify(await Promise.all(calls.map(([url, parent]) => cloneRepo(url, undefined, parent)))));
`;

interface Result { ok: boolean; path?: string; error?: string }
const basic = (pair: string): string => `Authorization: Basic ${Buffer.from(pair).toString("base64")}`;

describe.skipIf(process.platform === "win32" || !Bun.which("git"))("a clone", () => {
  let root = "";
  let env: Record<string, string> = {};
  let said = "";

  const git = (...args: string[]): void => {
    const p = Bun.spawnSync([env.REAL_GIT!, "-c", "user.name=T", "-c", "user.email=t@example.invalid", "-c", "init.defaultBranch=main", ...args], { cwd: root, env });
    if (p.exitCode !== 0) throw new Error(p.stderr.toString());
  };
  const clone = async (urls: string[], parent: string, wrap = ""): Promise<Result[]> => {
    const p = Bun.spawn([process.execPath, "-e", CHILD], {
      cwd: root, stdout: "pipe", stderr: "pipe",
      env: { ...env, WRAP: wrap, MODULE: join(import.meta.dir, "workspace.ts"), CALLS: JSON.stringify(urls.map((u) => [u, parent])) },
    });
    const [out, err] = await Promise.all([new Response(p.stdout).text(), new Response(p.stderr).text()]);
    said = err;
    expect(await p.exited).toBe(0);
    return JSON.parse(out) as Result[]; // what the child printed
  };
  const one = async (url: string, parent: string, wrap = ""): Promise<Result> => (await clone([url], parent, wrap))[0]!;

  beforeAll(() => {
    root = mkdtempSync(join(tmpdir(), "clone-"));
    const bin = join(root, "bin");
    mkdirSync(bin);
    writeFileSync(join(bin, "git"), WRAPPER);
    chmodSync(join(bin, "git"), 0o755);
    env = {
      PATH: `${bin}${delimiter}${process.env.PATH}`, REAL_GIT: Bun.which("git")!, HOME: root, LOG: join(root, "env.log"),
      GIT_CONFIG_NOSYSTEM: "1", GIT_CONFIG_GLOBAL: "/dev/null", LC_ALL: "C",
      GIT_CONFIG_COUNT: "1", GIT_CONFIG_KEY_0: `url.file://${join(root, "origin")}/.insteadOf`, GIT_CONFIG_VALUE_0: "https://git.invalid/",
    };
    git("init", "-q", "source");
    writeFileSync(join(root, "source", "a.txt"), "a\n");
    git("-C", "source", "add", ".");
    git("-C", "source", "commit", "-qm", "one");
    for (const name of ["alice/tools", "bob/tools"]) git("clone", "-q", "--bare", "source", `origin/${name}.git`);
  });
  afterAll(() => rmSync(root, { recursive: true, force: true }));

  const alice = "https://git.invalid/alice/tools.git";

  test("that did not make the folder deletes nothing in it", async () => {
    const parent = join(root, "meanwhile");
    const r = await one(alice, parent, "intrude");
    expect(r.ok).toBe(false);
    expect(readFileSync(join(parent, "tools", "mine.txt"), "utf8")).toBe("mine\n");
    expect(readdirSync(parent)).toEqual(["tools"]);
  });

  test("cut off in the middle is not taken for a finished one", async () => {
    const parent = join(root, "cut");
    expect((await one(alice, parent, "cut")).ok).toBe(false);
    expect(readdirSync(parent)).toEqual([]);
    expect((await one(alice, parent)).ok).toBe(true);
    expect(existsSync(join(parent, "tools", "a.txt"))).toBe(true);
  });

  test("takes an empty folder, and the folder it makes has the usual mode", async () => {
    const parent = join(root, "empty");
    mkdirSync(join(parent, "tools"), { recursive: true });
    mkdirSync(join(root, "usual"));
    expect((await one(alice, parent)).ok).toBe(true);
    expect(statSync(join(parent, "tools")).mode).toBe(statSync(join(root, "usual")).mode);
    expect(readdirSync(parent)).toEqual(["tools"]);
  });

  test("uses a folder again only for the same repository", async () => {
    const parent = join(root, "same");
    expect((await one(alice, parent)).ok).toBe(true);
    for (const same of [alice, "https://git.invalid/Alice/tools", "git@git.invalid:alice/tools.git", "https://me:made-up-pass@git.invalid/alice/tools"]) {
      expect(await one(same, parent)).toEqual({ ok: true, path: join(parent, "tools") });
    }
    const other = await one("https://me:made-up-pass@git.invalid/bob/tools.git", parent);
    expect(other.ok).toBe(false);
    expect(other.error).toContain(alice);
    expect(other.error).toContain("https://git.invalid/bob/tools.git");
    expect(other.error).not.toContain("made-up");
    git("-C", join(parent, "tools"), "config", "--unset", "lucid.clonedFrom");
    git("-C", join(parent, "tools"), "remote", "remove", "origin");
    const none = await one(alice, parent);
    expect(none.ok).toBe(false);
    expect(none.error).toContain("no origin");
  });

  test("uses a folder again for the address it was cloned from, whatever origin says now", async () => {
    const parent = join(root, "followed");
    expect((await one("https://me:made-up-pass@git.invalid/alice/tools.git?x=made-up", parent)).ok).toBe(false);
    expect((await one("https://me:made-up-pass@git.invalid/alice/tools.git", parent)).ok).toBe(true);
    const config = join(parent, "tools", ".git", "config");
    expect(readFileSync(config, "utf8")).toContain(`clonedFrom = ${alice}\n`);
    expect(readFileSync(config, "utf8")).not.toContain("made-up");
    // As after a move git followed: origin records the new address.
    git("-C", join(parent, "tools"), "remote", "set-url", "origin", "https://git.invalid/bob/tools.git");
    expect(await one(alice, parent)).toEqual({ ok: true, path: join(parent, "tools") });
    expect((await one("https://git.invalid/carol/tools.git", parent)).ok).toBe(false);
  });

  test("uses the only remote of a folder that has no origin", async () => {
    const parent = join(root, "renamed");
    expect((await one(alice, parent)).ok).toBe(true);
    git("-C", join(parent, "tools"), "config", "--unset", "lucid.clonedFrom");
    git("-C", join(parent, "tools"), "remote", "rename", "origin", "up.stream");
    expect(await one(alice, parent)).toEqual({ ok: true, path: join(parent, "tools") });
    git("-C", join(parent, "tools"), "remote", "add", "second", alice);
    expect((await one(alice, parent)).error).toContain("no origin");
  });

  test("does not take the clone of a server on another port", async () => {
    const parent = join(root, "port");
    expect((await one(alice, parent)).ok).toBe(true);
    const other = await one("https://git.invalid:8443/alice/tools.git", parent);
    expect(other.ok).toBe(false);
    expect(other.error).toContain("not of https://git.invalid:8443/alice/tools.git");
    expect(await one("https://git.invalid:443/alice/tools.git", parent)).toEqual({ ok: true, path: join(parent, "tools") });
  });

  test("gives the new folder the mode of the empty one it replaces", async () => {
    const parent = join(root, "private");
    mkdirSync(join(parent, "tools"), { recursive: true });
    chmodSync(join(parent, "tools"), 0o700);
    expect((await one(alice, parent)).ok).toBe(true);
    expect(statSync(join(parent, "tools")).mode & 0o777).toBe(0o700);
  });

  test("that cannot check out does not point at a folder that is gone", async () => {
    const r = await one(alice, join(root, "checkout"), "checkout");
    expect(r.ok).toBe(false);
    expect(r.error).toContain("checkout failed");
    expect(r.error).not.toContain("git restore");
    expect(r.error).not.toContain("git status");
  });

  test("names what a killed clone left beside the folder, once, and leaves it", async () => {
    const parent = join(root, "leftover");
    const left = [".tools.clone-0123456789ab", ".tools.clone-ba9876543210"];
    for (const name of [...left, ".other.clone-0123456789ab", ".tools.clone-notes"]) mkdirSync(join(parent, name), { recursive: true });
    expect((await one(alice, parent)).ok).toBe(true);
    const lines = said.split("\n").filter((l) => l.includes(".clone-"));
    expect(lines).toEqual([`clone: folders of an unfinished clone, not deleted, in ${parent}: ${left.join(", ")}`]);
    for (const name of left) expect(existsSync(join(parent, name))).toBe(true);
  });

  test.each([
    ["me:made-up-pass", "me:made-up-pass"],
    ["deploy-1:made%40up", "deploy-1:made@up"],
    ["ghp_madeup1234", "x-access-token:ghp_madeup1234"],
    ["glpat-madeup1234:", "x-access-token:glpat-madeup1234"],
    ["org-name", null],
  ])("sends the login %s of an address as given and keeps it from git's config", async (login, pair) => {
    rmSync(env.LOG!, { force: true });
    const parent = join(root, `login-${login}`);
    expect((await one(`https://${login}@git.invalid/alice/tools.git`, parent)).ok).toBe(true);
    expect(readFileSync(join(parent, "tools", ".git", "config"), "utf8")).toContain(`url = ${alice}\n`);
    const ran = readFileSync(env.LOG!, "utf8");
    if (pair) expect(ran).toContain(basic(pair));
    else expect(ran).not.toContain("Authorization");
  });

  test("keeps a token in the address out of an error", async () => {
    const r = await one("https://ghp_madeup1234@git.invalid/alice/tools.git", join(root, "error"), "deny");
    expect(r.ok).toBe(false);
    expect(r.error).not.toContain("madeup");
  });

  test("of one folder twice at once finds it whole both times", async () => {
    const parent = join(root, "twice");
    const both = await clone([alice, alice], parent, "slow");
    expect(both.map((r) => r.ok)).toEqual([true, true]);
    expect(existsSync(join(parent, "tools", "a.txt"))).toBe(true);
  });
});
