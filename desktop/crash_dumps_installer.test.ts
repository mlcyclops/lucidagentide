// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/crash_dumps_installer.test.ts - P-CRASHDUMP.1 (ADR-0748): the NSIS installer writes the WER LocalDumps
// values by hand, so pin them to werLocalDumps() (a drift to DumpType 2 would write full dumps with every secret),
// and pin the Windows dump folder to the non-roaming profile for both writers.

import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { CREATOR_FLAVOR } from "./build_flavor.ts";
import { crashDumpDirFor, pruneCrashDumps, reportedCrashDumpDir, werLocalDumps } from "./crash_dumps.ts";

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
    expect(nsh).toMatch(/\$\{if\} \$installMode == "all"\s+(?:#[^\n]*\s+)?SetRegView 64\s+WriteRegExpandStr HKLM "\$\{LUCID_WER_KEY\}" "DumpFolder"/);
  });
  test("the dump folder name follows Electron's userData name per flavor", () => {
    expect(nsh).toMatch(/!if "\$\{PRODUCT_FILENAME\}" == "LucidCreator"\s+!define LUCID_DATA_DIR_NAME "\$\{PRODUCT_FILENAME\}"\s+!else\s+!define LUCID_DATA_DIR_NAME "\$\{APP_PACKAGE_NAME\}"/);
  });
  test("the Creator branch keys on the Creator product name main passes to app.setName", () => {
    expect(nsh).toContain(`!if "\${PRODUCT_FILENAME}" == "${CREATOR_FLAVOR.productName}"`);
  });
  test("HKLM writes and the uninstall delete use the 64-bit registry view WER reads", () => {
    expect(nsh).toMatch(/SetRegView 64\s+WriteRegExpandStr HKLM "\$\{LUCID_WER_KEY\}" "DumpFolder"[\s\S]*?"DumpType" 1\s+SetRegView lastused/);
    expect(nsh).toMatch(/SetRegView 64\s+DeleteRegKey HKLM "\$\{LUCID_WER_KEY\}"\s+SetRegView lastused/);
  });
  test("a real uninstall (not an update) removes the dump folders and their -<port> siblings", () => {
    const un = nsh.slice(nsh.indexOf("!macro customUnInstall"));
    expect(un).toMatch(/\$\{ifNot\} \$\{isUpdated\}[\s\S]*SetShellVarContext current[\s\S]*!insertmacro lucidRemoveCrashDumps/);
    expect(nsh).toContain('RMDir /r "$LOCALAPPDATA\\${LUCID_DATA_DIR_NAME}\\crash-dumps"');
    expect(nsh).toContain('FindFirst $R0 $R1 "$LOCALAPPDATA\\${LUCID_DATA_DIR_NAME}-*"');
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
    expect(crashDumpDirFor("/home/a/.config/LucidAgentIDE", "linux", undefined)).toBe("/home/a/.config/LucidAgentIDE/crash-dumps");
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

// Runs only on the windows-latest full test gate: the real LOCALAPPDATA, win32 path rules and NTFS.
describe.skipIf(process.platform !== "win32")("Windows host", () => {
  test("the dump folder sits under the real LOCALAPPDATA, never APPDATA", () => {
    const dir = crashDumpDirFor(join(process.env.APPDATA!, "LucidAgentIDE"), process.platform, process.env.LOCALAPPDATA);
    expect(dir).toBe(join(process.env.LOCALAPPDATA!, "LucidAgentIDE", "crash-dumps"));
  });
  test("prune keeps a WER dump of a recorded main pid on NTFS", () => {
    const dir = mkdtempSync(join(tmpdir(), "crash-dumps-win-"));
    try {
      const main = join(dir, "LucidAgentIDE.exe.4242.dmp");
      writeFileSync(main, "MDMP");
      mkdirSync(join(dir, "reports"));
      for (let i = 0; i < 3; i++) writeFileSync(join(dir, "reports", `r${i}.dmp`), "MDMP");
      writeFileSync(join(dir, "main-pids"), "4242\r\n");
      pruneCrashDumps(dir, { keep: 1, now: Date.now() + 60_000 });
      expect(readFileSync(main, "utf8")).toBe("MDMP");
    } finally { rmSync(dir, { recursive: true, force: true }); }
  });
});
