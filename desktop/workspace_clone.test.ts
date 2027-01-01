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

describe.skipIf(process.platform === "win32" || !Bun.which("git"))("a clone", () => {
  let root = "";
  let env: Record<string, string> = {};

  const git = (...args: string[]): void => {
    const p = Bun.spawnSync([env.REAL_GIT!, "-c", "user.name=T", "-c", "user.email=t@example.invalid", "-c", "init.defaultBranch=main", ...args], { cwd: root, env });
    if (p.exitCode !== 0) throw new Error(p.stderr.toString());
  };
  const clone = async (urls: string[], parent: string, wrap = ""): Promise<Result[]> => {
    const p = Bun.spawn([process.execPath, "-e", CHILD], {
      cwd: root, stdout: "pipe", stderr: "inherit",
      env: { ...env, WRAP: wrap, MODULE: join(import.meta.dir, "workspace.ts"), CALLS: JSON.stringify(urls.map((u) => [u, parent])) },
    });
    const out = await new Response(p.stdout).text();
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
    git("-C", join(parent, "tools"), "remote", "remove", "origin");
    const none = await one(alice, parent);
    expect(none.ok).toBe(false);
    expect(none.error).toContain("no origin");
  });

  test.each([
    ["me:made-up-pass", "made-up-pass"],
    ["ghp_madeup1234", "ghp_madeup1234"],
    ["org-name", null],
  ])("keeps the login %s of an address from git and its config", async (login, token) => {
    rmSync(env.LOG!, { force: true });
    const parent = join(root, `login-${token}`);
    expect((await one(`https://${login}@git.invalid/alice/tools.git`, parent)).ok).toBe(true);
    expect(readFileSync(join(parent, "tools", ".git", "config"), "utf8")).toContain(`url = ${alice}\n`);
    const ran = readFileSync(env.LOG!, "utf8");
    const header = token ? `Authorization: Basic ${Buffer.from(`x-access-token:${token}`).toString("base64")}` : null;
    if (header) expect(ran).toContain(header);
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
