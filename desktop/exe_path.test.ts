// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// #885, P-SEC.SPAWNPATH1 (ADR-0833): a first-party spawn never names a program a folder could supply. A copy planted
// in the working folder (or in a relative PATH entry) is never chosen; a Windows system tool is named by its System32
// path; nothing found is an error, never the bare name.

import { afterAll, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { absoluteProgram, findOnPath, isFullyQualified, powershellExe, programPath, requireProgram, system32Exe, systemShell, systemTool } from "./exe_path.ts";

const root = mkdtempSync(join(tmpdir(), "lucid-exe-path-"));
afterAll(() => rmSync(root, { recursive: true, force: true }));
const WIN = process.platform === "win32";
const exe = (name: string) => (WIN ? `${name}.exe` : name);

describe("programPath", () => {
  test("a copy in the working folder or a relative PATH entry is never chosen; an absolute PATH entry is", () => {
    const work = join(root, "agent-worktree");
    const tools = join(root, "tools");
    for (const d of [work, tools]) { mkdirSync(d, { recursive: true }); writeFileSync(join(d, exe("gh")), "x", { mode: 0o755 }); }
    const prev = process.cwd();
    process.chdir(work);
    try {
      const sep = WIN ? ";" : ":";
      const isExec = () => true;
      expect(programPath("gh", { PATH: `.${sep}agent-worktree`, PATHEXT: ".EXE" }, process.platform, isExec)).toBeNull();
      expect(programPath("gh", { PATH: "" }, process.platform, isExec)).toBeNull();
      expect(programPath("gh", { PATH: `.${sep}${tools}`, PATHEXT: ".EXE" }, process.platform, (p) => p.toLowerCase().startsWith(tools.toLowerCase()))?.toLowerCase()).toBe(join(tools, exe("gh")).toLowerCase());
    } finally { process.chdir(prev); }
  });

  test("the lookup's platform decides the rules: win32 joins with \\ and honors PATHEXT, posix skips relative entries", () => {
    const seen: string[] = [];
    expect(findOnPath("gh", { platform: "win32", path: "bin;\"C:\\tools\"", pathExt: ".EXE;.CMD" }, (p) => { seen.push(p); return p === "C:\\tools\\gh.cmd"; })).toBe("C:\\tools\\gh.cmd");
    expect(seen).toEqual(["C:\\tools\\gh.exe", "C:\\tools\\gh.cmd"]); // the relative "bin" was never probed
    expect(findOnPath("gh", { platform: "linux", path: "::./bin:/usr/bin" }, (p) => p === "/usr/bin/gh")).toBe("/usr/bin/gh");
    expect(findOnPath("gh", { platform: "linux", path: "::./bin" }, () => true)).toBeNull(); // empty and relative entries = cwd
  });

  test("win32: a drive-less rooted (\\tools) or drive-relative (C:tools) entry is the working folder's drive, so skipped", () => {
    const seen: string[] = [];
    expect(findOnPath("gh", { platform: "win32", path: "\\tools;C:tools;/tools;\\\\srv\\share\\bin;D:/bin", pathExt: ".EXE" }, (p) => { seen.push(p); return false; })).toBeNull();
    expect(seen).toEqual(["\\\\srv\\share\\bin\\gh.exe", "D:\\bin\\gh.exe"]);
    expect(isFullyQualified("\\tools", "win32")).toBe(false);
    expect(isFullyQualified("C:tools", "win32")).toBe(false);
    expect(isFullyQualified("C:\\tools", "win32")).toBe(true);
    expect(isFullyQualified("\\\\srv\\share", "win32")).toBe(true);
    expect(isFullyQualified("tools", "linux")).toBe(false);
  });

  test("a name that already has a PATHEXT extension is matched as given; a name with a folder is never a PATH lookup", () => {
    expect(findOnPath("blender.exe", { platform: "win32", path: "C:\\B", pathExt: ".EXE;.CMD" }, (p) => p === "C:\\B\\blender.exe")).toBe("C:\\B\\blender.exe");
    expect(absoluteProgram("blender.exe", { PATH: "C:\\B", PATHEXT: ".EXE" }, "win32", (p) => p === "C:\\B\\blender.exe")).toBe("C:\\B\\blender.exe");
    expect(findOnPath("app.js", { platform: "win32", path: "C:\\B", pathExt: ".EXE" }, (p) => p === "C:\\B\\app.js.exe")).toBe("C:\\B\\app.js.exe"); // .js is not runnable
    expect(findOnPath("bin\\gh", { platform: "win32", path: "C:\\B", pathExt: ".EXE" }, () => true)).toBeNull();
    expect(findOnPath("./gh", { platform: "linux", path: "/usr/bin" }, () => true)).toBeNull();
  });
});

describe("system tools", () => {
  test("by their System32 path; a relative or missing SystemRoot falls back to C:\\Windows", () => {
    expect(system32Exe("taskkill.exe", { SystemRoot: "D:\\Win" })).toBe("D:\\Win\\System32\\taskkill.exe");
    expect(system32Exe("taskkill.exe", { SystemRoot: "Win" })).toBe("C:\\Windows\\System32\\taskkill.exe");
    expect(system32Exe("cmd.exe", {})).toBe("C:\\Windows\\System32\\cmd.exe");
    expect(system32Exe("reg.exe", { SYSTEMROOT: "E:\\W" })).toBe("E:\\W\\System32\\reg.exe"); // env names are case-insensitive
    expect(powershellExe({ SystemRoot: "C:\\Windows" })).toBe("C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe");
    expect(powershellExe({ SystemRoot: "." })).toBe("C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe");
    expect(systemTool("tar", { SystemRoot: "C:\\Windows" }, "win32")).toBe("C:\\Windows\\System32\\tar.exe");
  });

  test("the command interpreter: an absolute ComSpec naming cmd.exe, else System32, else nothing", () => {
    expect(systemShell("D:\\x\\cmd.exe", "C:\\Windows")).toBe("D:\\x\\cmd.exe");
    expect(systemShell("cmd.exe", "C:\\Windows")).toBe("C:\\Windows\\System32\\cmd.exe"); // a bare ComSpec is ignored
    expect(systemShell("C:\\evil\\pwn.exe", "C:\\Windows")).toBe("C:\\Windows\\System32\\cmd.exe");
    expect(systemShell(undefined, "Windows")).toBeNull();
  });

  test.skipIf(!WIN)("on this Windows host each one exists where we name it", () => {
    for (const p of [system32Exe("cmd.exe"), system32Exe("taskkill.exe"), system32Exe("reg.exe"), powershellExe()]) {
      expect(Bun.file(p).size).toBeGreaterThan(0);
    }
  });
});

describe("fail-closed", () => {
  test("nothing on PATH is an error naming the program, never the bare name back", () => {
    expect(() => requireProgram("gh", { PATH: "" }, "linux")).toThrow(/gh is not installed/);
    expect(() => requireProgram("gh", { PATH: ".;bin" }, "win32", () => true)).toThrow(/gh is not installed/);
    expect(() => systemTool("tar", { PATH: "" }, "linux")).toThrow(/tar is not installed/);
    expect(() => absoluteProgram("nvidia-smi", { PATH: "" }, "linux")).toThrow(/nvidia-smi is not installed/);
  });

  test("an argv[0] already absolute is kept; a bare one is resolved", () => {
    expect(absoluteProgram("/opt/blender/blender", { PATH: "" }, "linux")).toBe("/opt/blender/blender");
    expect(absoluteProgram("C:\\B\\blender.exe", { PATH: "" }, "win32")).toBe("C:\\B\\blender.exe");
    expect(absoluteProgram("blender", { PATH: "/opt/b" }, "linux", (p) => p === "/opt/b/blender")).toBe("/opt/b/blender");
    // Not fully qualified, so never kept as given: a drive-less root and a relative path with a folder throw.
    expect(() => absoluteProgram("\\B\\blender.exe", { PATH: "" }, "win32", () => true)).toThrow(/is not installed/);
    expect(() => absoluteProgram("bin/blender", { PATH: "/opt/b" }, "linux", () => true)).toThrow(/is not installed/);
  });
});
