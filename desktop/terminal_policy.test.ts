// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-TERM.1 (ADR-0800): the built-in terminal's policy. The managed off switch, the folders a terminal may open in
// (workspace and agent folders, symlinks resolved), the environment scrub, the shell choice and command resolution.

import { afterAll, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { ManagedConfig } from "./managed_config.ts";
import { defaultShell, folderAllowed, resolveCommand, terminalEnv, terminalFolders, terminalPolicy } from "./terminal_policy.ts";

const dirs: string[] = [];
afterAll(() => { for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true }); });
const temp = (tag: string) => { const d = mkdtempSync(join(tmpdir(), `lucid-term-${tag}-`)); dirs.push(d); return d; };

describe("managed switch", () => {
  test("on without a managed config and under a non-regulated one that does not mention the terminal", () => {
    expect(terminalPolicy(null).allowed).toBe(true);
    expect(terminalPolicy({ orgName: "Acme", externalAgents: { allow: false }, security: { egress: { lock: true } } }).allowed).toBe(true);
    expect(terminalPolicy({ terminal: { allow: true } }).allowed).toBe(true);
  });
  test("a regulated posture keeps it off unless terminal.allow is literally true", () => {
    const postures: ManagedConfig[] = [{ asksageOnly: true }, { models: { asksageOnly: true } }, { security: { crypto: { requireFips: true } } }, { security: { exec: { requireIsolation: true } } }];
    for (const p of postures) {
      const v = terminalPolicy({ orgName: "Acme", ...p });
      expect(v).toMatchObject({ allowed: false, managed: true, org: "Acme" });
      expect(v.reason.length).toBeGreaterThan(0);
      expect(terminalPolicy({ ...p, terminal: { allow: true } }).allowed).toBe(true);
      expect(terminalPolicy({ ...p, terminal: { allow: false } }).allowed).toBe(false);
    }
  });
  test("terminal.allow false turns it off, managed, naming the org", () => {
    const v = terminalPolicy({ orgName: "Acme", terminal: { allow: false } });
    expect(v).toMatchObject({ allowed: false, managed: true, org: "Acme" });
    expect(v.reason.length).toBeGreaterThan(0);
    expect(terminalPolicy({ terminal: { allow: false } })).toMatchObject({ allowed: false, managed: true });
  });
});

describe("folders", () => {
  const root = temp("folders");
  const ws = join(root, "repo");
  const wt = join(root, "repo.lucid-worktrees", "fix-login");
  const outside = join(root, "elsewhere");
  const sibling = join(root, "repo-evil");
  for (const d of [join(ws, "src"), wt, outside, sibling]) mkdirSync(d, { recursive: true });
  symlinkSync(outside, join(ws, "escape"), "junction");
  const lanes = [{ id: "l1", name: "Fix login", cwd: wt }, { id: "l2", name: "Main helper", cwd: ws }];
  const roots = terminalFolders(ws, lanes);

  test("the workspace first, then each agent's folder once", () => {
    expect(roots.map((r) => [r.kind, r.label, r.laneId ?? ""])).toEqual([["workspace", "repo", ""], ["agent", "Fix login", "l1"]]);
    expect(terminalFolders("", lanes).map((r) => r.kind)).toEqual(["agent", "agent"]);
  });

  test("the roots and folders inside them are allowed", () => {
    expect(folderAllowed(ws, roots)).toBe(true);
    expect(folderAllowed(join(ws, "src"), roots)).toBe(true);
    expect(folderAllowed(wt, roots)).toBe(true);
  });

  test("anything else is refused: outside, a sibling sharing the prefix, a link out, relative, missing", () => {
    expect(folderAllowed(outside, roots)).toBe(false);
    expect(folderAllowed(sibling, roots)).toBe(false);
    expect(folderAllowed(join(ws, "escape"), roots)).toBe(false);
    expect(folderAllowed("repo/src", roots)).toBe(false);
    expect(folderAllowed(join(ws, "no-such-folder"), roots)).toBe(false);
    expect(folderAllowed(join(ws, ".."), roots)).toBe(false);
    expect(folderAllowed(ws, [])).toBe(false);
  });

  test("a stopped agent's folder stops being allowed", () => {
    expect(folderAllowed(wt, terminalFolders(ws, []))).toBe(false);
  });
});

describe("environment", () => {
  const src = {
    PATH: "/usr/bin", HOME: "/home/u", MY_TOOL_HOME: "/opt/tool", GH_TOKEN: "users-own-gh",
    LUCID_TOKEN: "t", LUCID_PREVIEW_SHOT_URL: "http://127.0.0.1:1/api/preview/shot?t=secret", lucid_lower: "x",
    OMP_SESSION: "s", PI_AGENT_DIR: "d", ASKSAGE_BASE_URL: "u",
    ANTHROPIC_API_KEY: "sk-ant", openai_api_key: "sk-oa", SOME_VENDOR_API_KEY: "k", MY_PROVIDER_TOKEN: "saved",
    ELECTRON_RUN_AS_NODE: "1", UNDEF: undefined,
  };
  const env = terminalEnv(src, ["MY_PROVIDER_TOKEN", "AZURE_OPENAI_ENDPOINT"], "linux");

  test("drops every LUCID, OMP and PI token, ASKSAGE settings, provider keys in any case, and ELECTRON_RUN_AS_NODE", () => {
    for (const k of ["LUCID_TOKEN", "LUCID_PREVIEW_SHOT_URL", "lucid_lower", "OMP_SESSION", "PI_AGENT_DIR", "ASKSAGE_BASE_URL", "ANTHROPIC_API_KEY", "openai_api_key", "SOME_VENDOR_API_KEY", "MY_PROVIDER_TOKEN", "ELECTRON_RUN_AS_NODE", "UNDEF"]) {
      expect(k in env).toBe(false);
    }
    expect(Object.values(env).some((v) => v.includes("secret") || v.startsWith("sk-"))).toBe(false);
  });

  test("keeps the user's own environment and identifies the terminal", () => {
    expect(env).toMatchObject({ PATH: "/usr/bin", HOME: "/home/u", MY_TOOL_HOME: "/opt/tool", GH_TOKEN: "users-own-gh", TERM: "xterm-256color", COLORTERM: "truecolor", TERM_PROGRAM: "Lucid" });
    expect(env.LANG).toBe("en_US.UTF-8");
    expect(terminalEnv({ LANG: "de_DE.UTF-8" }, [], "linux").LANG).toBe("de_DE.UTF-8");
    expect("LANG" in terminalEnv({}, [], "win32")).toBe(false);
  });
});

describe("shell and commands", () => {
  // PATH lookups join with the host's separator, so the fake file system and the assertions compare paths with
  // every separator as "/"; the same test then runs on a Windows and a POSIX machine.
  const slash = (p: string | undefined) => p?.replace(/[\\/]+/g, "/");
  const files = new Set(["/bin/zsh", "/bin/bash", "/bin/sh", "/usr/local/bin/fish", "C:/Windows/System32/WindowsPowerShell/v1.0/powershell.exe", "C:/Windows/System32/cmd.exe", "C:/Tools/pwsh.exe", "C:/Tools/fmt.cmd", "/usr/bin/git"]);
  const exists = (p: string) => files.has(slash(p)!);
  const isExec = exists;

  test("POSIX: $SHELL when absolute and present (login on macOS), else a standard shell", () => {
    expect(defaultShell({ SHELL: "/usr/local/bin/fish" }, "linux", exists, isExec)).toEqual({ program: "/usr/local/bin/fish", args: [], label: "fish" });
    expect(defaultShell({ SHELL: "/usr/local/bin/fish" }, "darwin", exists, isExec)?.args).toEqual(["-l"]);
    expect(defaultShell({ SHELL: "fish" }, "linux", exists, isExec)?.program).toBe("/bin/bash");
    expect(defaultShell({ SHELL: "/nope/sh" }, "darwin", exists, isExec)?.program).toBe("/bin/zsh");
    expect(defaultShell({}, "linux", () => false, () => false)).toBeNull();
  });

  test("Windows: pwsh on PATH, else Windows PowerShell, else cmd.exe, always by absolute path", () => {
    const base = { SystemRoot: "C:\\Windows", ComSpec: "C:\\Windows\\System32\\cmd.exe" };
    expect(slash(defaultShell({ ...base, Path: "C:\\Tools;.\\bin" }, "win32", exists, isExec)?.program)).toBe("C:/Tools/pwsh.exe");
    expect(slash(defaultShell({ ...base, Path: "C:\\Empty" }, "win32", exists, isExec)?.program)).toBe("C:/Windows/System32/WindowsPowerShell/v1.0/powershell.exe");
    const noPs = (p: string) => exists(p) && !p.endsWith("powershell.exe");
    expect(slash(defaultShell({ ...base, Path: "" }, "win32", noPs, isExec)?.program)).toBe("C:/Windows/System32/cmd.exe");
    // A relative PATH entry (the terminal's own folder) never supplies the shell.
    const plantedPwsh = (p: string) => slash(p)!.endsWith("/pwsh.exe") || isExec(p);
    expect(slash(defaultShell({ ...base, Path: ".;bin" }, "win32", exists, plantedPwsh)?.program)).toBe("C:/Windows/System32/WindowsPowerShell/v1.0/powershell.exe");
  });

  test("a command resolves to an absolute path or a PATH entry, never a relative or shell-shaped name", () => {
    expect(resolveCommand("git", ["status"], { PATH: "/usr/bin" }, "linux", isExec)).toMatchObject({ args: ["status"], label: "git" });
    expect(slash(resolveCommand("git", [], { PATH: "/usr/bin" }, "linux", isExec)?.program)).toBe("/usr/bin/git");
    expect(resolveCommand("/usr/bin/git", [], {}, "linux", isExec)?.program).toBe("/usr/bin/git");
    expect(resolveCommand("./git", [], { PATH: "/usr/bin" }, "linux", isExec)).toBeNull();
    expect(resolveCommand("git; rm -rf /", [], { PATH: "/usr/bin" }, "linux", isExec)).toBeNull();
    expect(resolveCommand("git", ["a\nb"], { PATH: "/usr/bin" }, "linux", isExec)).toBeNull();
    expect(resolveCommand("missing", [], { PATH: "/usr/bin" }, "linux", isExec)).toBeNull();
  });

  test("Windows .cmd shims run through cmd.exe /d /c by absolute path", () => {
    const env = { Path: "C:\\Tools", PATHEXT: ".EXE;.CMD", ComSpec: "C:\\Windows\\System32\\cmd.exe" };
    const plan = resolveCommand("fmt", ["--check"], env, "win32", isExec);
    expect(plan?.program).toBe("C:\\Windows\\System32\\cmd.exe");
    expect(plan?.args.map((a) => slash(a))).toEqual(["/d", "/c", "C:/Tools/fmt.cmd", "--check"]);
    expect(plan?.label).toBe("fmt.cmd");
  });

  test("#885: a .cmd or .bat argument holding cmd.exe syntax is refused; the same argument to an .exe is passed as is", () => {
    const env = { Path: "C:\\Tools", PATHEXT: ".EXE;.CMD", ComSpec: "C:\\Windows\\System32\\cmd.exe" };
    for (const arg of ["x&calc", "a|b", "a^b", "%PATH%", "!x!", "a<b", "a>b", "\"&calc&\"", "--out=a>>b"]) {
      expect(resolveCommand("fmt", [arg], env, "win32", isExec)).toBeNull();
      expect(resolveCommand("C:\\Tools\\fmt.cmd", ["--ok", arg], env, "win32", isExec)).toBeNull();
    }
    expect(resolveCommand("fmt", ["--check", "src/a b.ts", "-x=1"], env, "win32", isExec)?.args.slice(3)).toEqual(["--check", "src/a b.ts", "-x=1"]);
    expect(resolveCommand("pwsh", ["-c", "a&b|c"], env, "win32", isExec)?.args).toEqual(["-c", "a&b|c"]);
    expect(resolveCommand("git", ["log", "--format=%H|%s"], { PATH: "/usr/bin" }, "linux", isExec)?.args).toEqual(["log", "--format=%H|%s"]);
  });
});
