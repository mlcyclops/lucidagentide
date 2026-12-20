// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// #885: a first-party spawn never names a program a folder could supply. A copy planted in the working folder (or in
// a relative PATH entry) is never chosen; a Windows system tool is named by its System32 path.

import { afterAll, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { programPath, system32Exe } from "./exe_path.ts";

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

  test("system tools by their System32 path; a relative or missing SystemRoot falls back to C:\\Windows", () => {
    expect(system32Exe("taskkill.exe", { SystemRoot: "D:\\Win" })).toBe("D:\\Win\\System32\\taskkill.exe");
    expect(system32Exe("taskkill.exe", { SystemRoot: "Win" })).toBe("C:\\Windows\\System32\\taskkill.exe");
    expect(system32Exe("cmd.exe", {})).toBe("C:\\Windows\\System32\\cmd.exe");
  });
});
