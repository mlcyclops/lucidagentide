// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/crash_dumps_installer.test.ts - P-CRASHDUMP.1 (ADR-0748): the NSIS installer writes the WER LocalDumps
// values by hand, so pin them to werLocalDumps() (a drift to DumpType 2 would write full dumps with every secret),
// and pin the Windows dump folder to the non-roaming profile for both writers.

import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { crashDumpDirFor, reportedCrashDumpDir, werLocalDumps } from "./crash_dumps.ts";

const nsh = readFileSync(join(import.meta.dir, "build", "installer.nsh"), "utf8");

describe("installer.nsh WER LocalDumps", () => {
  const { values } = werLocalDumps("X.exe", "%LOCALAPPDATA%\\${LUCID_DATA_DIR_NAME}");
  for (const v of values) {
    test(`${v.name} matches werLocalDumps()`, () => {
      const line = v.type === "REG_DWORD"
        ? `WriteRegDWORD HKLM "\${LUCID_WER_KEY}" "${v.name}" ${v.data}`
        : `WriteRegExpandStr HKLM "\${LUCID_WER_KEY}" "${v.name}" "${v.data}"`;
      expect(nsh).toContain(line);
    });
  }
  test("the key path matches werLocalDumps()", () => {
    expect(werLocalDumps("X.exe", "C:\\r").key.replace(/X\.exe$/, "${APP_EXECUTABLE_FILENAME}"))
      .toBe(`HKLM\\${nsh.match(/!define LUCID_WER_KEY "([^"]+)"/)![1]}`);
  });
  test("only per-machine installs write HKLM", () => {
    expect(nsh).toMatch(/\$\{if\} \$installMode == "all"\s+WriteRegExpandStr HKLM "\$\{LUCID_WER_KEY\}" "DumpFolder"/);
  });
  test("the dump folder name follows Electron's userData name per flavor", () => {
    expect(nsh).toMatch(/!if "\$\{PRODUCT_FILENAME\}" == "LucidCreator"\s+!define LUCID_DATA_DIR_NAME "\$\{PRODUCT_FILENAME\}"\s+!else\s+!define LUCID_DATA_DIR_NAME "\$\{APP_PACKAGE_NAME\}"/);
  });
  test("the installer never writes a Roaming dump folder", () => {
    expect(nsh).not.toMatch(/DumpFolder"\s+"%APPDATA%/);
  });
});

describe("crashDumpDirFor", () => {
  test("Windows uses LOCALAPPDATA with the userData folder name, per port", () => {
    expect(crashDumpDirFor("C:\\Users\\a\\AppData\\Roaming\\LucidAgentIDE", "win32", "C:\\Users\\a\\AppData\\Local"))
      .toBe("C:\\Users\\a\\AppData\\Local\\LucidAgentIDE\\crash-dumps");
    expect(crashDumpDirFor("C:\\Users\\a\\AppData\\Roaming\\LucidAgentIDE-7886", "win32", "C:\\Users\\a\\AppData\\Local"))
      .toBe("C:\\Users\\a\\AppData\\Local\\LucidAgentIDE-7886\\crash-dumps");
  });
  test("Windows without LOCALAPPDATA gets no folder rather than a roaming one", () => {
    expect(crashDumpDirFor("C:\\Users\\a\\AppData\\Roaming\\LucidAgentIDE", "win32", undefined)).toBeNull();
    expect(crashDumpDirFor("C:\\Users\\a\\AppData\\Roaming\\LucidAgentIDE", "win32", "rel")).toBeNull();
  });
  test("macOS and Linux keep <userData>/crash-dumps", () => {
    expect(crashDumpDirFor("/Users/a/Library/Application Support/LucidAgentIDE", "darwin", "C:\\x"))
      .toBe("/Users/a/Library/Application Support/LucidAgentIDE/crash-dumps");
    expect(crashDumpDirFor("/home/a/.config/LucidAgentIDE", "linux")).toBe("/home/a/.config/LucidAgentIDE/crash-dumps");
  });
});

describe("reportedCrashDumpDir", () => {
  test("shows the folder main started the reporter with", () => {
    expect(reportedCrashDumpDir("/u/LucidAgentIDE/crash-dumps")).toBe("/u/LucidAgentIDE/crash-dumps");
    expect(reportedCrashDumpDir("C:\\Users\\a\\AppData\\Local\\LucidAgentIDE\\crash-dumps")).toBe("C:\\Users\\a\\AppData\\Local\\LucidAgentIDE\\crash-dumps");
  });
  test("hides the note when main did not start it (unset, empty, relative)", () => {
    expect(reportedCrashDumpDir(undefined)).toBe("");
    expect(reportedCrashDumpDir("")).toBe("");
    expect(reportedCrashDumpDir("crash-dumps")).toBe("");
  });
});
