// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/crash_dumps.test.ts - P-CRASHDUMP.1 (ADR-0748, issue #764): acceptance tests for the pure parts of
// local crash dumps, written from the spec before the implementation.
//   - where dumps live: <data root>/crash-dumps, never a relative or missing root
//   - the cap: at most CRASH_DUMP_KEEP dumps survive a startup prune, the oldest go first, and nothing that
//     is not a dump (crashpad's settings.dat, metadata, attachments) is ever deleted
//   - the Windows Error Reporting LocalDumps values: per-app key under HKLM (Microsoft documents LocalDumps
//     as read from HKEY_LOCAL_MACHINE only, admin required), minidump type, a small count cap, and a dump
//     folder under the data root

import { afterEach, describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { CRASH_DUMP_DIR_NAME, CRASH_DUMP_KEEP, crashDumpDir, planDumpPrune, pruneCrashDumps, werLocalDumps } from "./crash_dumps.ts";

describe("crashDumpDir", () => {
  test("the dump folder is <data root>/crash-dumps", () => {
    expect(CRASH_DUMP_DIR_NAME).toBe("crash-dumps");
    const root = join(tmpdir(), "lucid-data-root");
    expect(crashDumpDir(root)).toBe(join(root, "crash-dumps"));
  });

  test("a port-suffixed data root keeps its own dump folder", () => {
    const root = join(tmpdir(), "LucidAgentIDE-7886");
    expect(crashDumpDir(root)).toBe(join(root, "crash-dumps"));
  });

  test("the data root is normalized before the folder is appended", () => {
    const root = join(tmpdir(), "a", "..", "lucid-root") + "/";
    expect(crashDumpDir(root)).toBe(join(resolve(root), "crash-dumps"));
  });

  test("no usable data root means no dump folder, never one relative to the working directory", () => {
    expect(crashDumpDir(undefined)).toBeNull();
    expect(crashDumpDir("")).toBeNull();
    expect(crashDumpDir("relative/root")).toBeNull();
    expect(crashDumpDir("./data")).toBeNull();
  });
});

describe("planDumpPrune", () => {
  const dmp = (name: string, mtimeMs: number) => ({ path: join("/dumps", name), mtimeMs });

  test("the cap is small and positive", () => {
    expect(Number.isInteger(CRASH_DUMP_KEEP)).toBe(true);
    expect(CRASH_DUMP_KEEP).toBeGreaterThanOrEqual(1);
    expect(CRASH_DUMP_KEEP).toBeLessThanOrEqual(10);
  });

  test("at or under the cap nothing is deleted", () => {
    const files = Array.from({ length: CRASH_DUMP_KEEP }, (_, i) => dmp(`d${i}.dmp`, 1000 + i));
    expect(planDumpPrune(files)).toEqual([]);
    expect(planDumpPrune([])).toEqual([]);
  });

  test("over the default cap the oldest dumps go and the newest CRASH_DUMP_KEEP stay", () => {
    const files = Array.from({ length: CRASH_DUMP_KEEP + 3 }, (_, i) => dmp(`d${i}.dmp`, 1000 + i));
    // Shuffle so the plan cannot rely on input order.
    const shuffled = [files[3], files[0], files[files.length - 1], files[1], ...files.slice(4, -1), files[2]];
    const doomed = planDumpPrune(shuffled);
    expect(new Set(doomed)).toEqual(new Set([files[0].path, files[1].path, files[2].path]));
    expect(doomed.length).toBe(3);
  });

  test("an explicit keep is honored", () => {
    const files = [dmp("a.dmp", 10), dmp("b.dmp", 30), dmp("c.dmp", 20), dmp("d.dmp", 40)];
    expect(new Set(planDumpPrune(files, 2))).toEqual(new Set([join("/dumps", "a.dmp"), join("/dumps", "c.dmp")]));
    expect(new Set(planDumpPrune(files, 0))).toEqual(new Set(files.map((f) => f.path)));
  });

  test("only minidumps count toward the cap and only minidumps are ever deleted", () => {
    const files = [
      dmp("settings.dat", 1),
      dmp("metadata", 2),
      dmp("old.json", 3),
      dmp("x.dmp", 100),
      dmp("y.DMP", 200),
      dmp("z.dmp", 300),
    ];
    expect(planDumpPrune(files, 2)).toEqual([join("/dumps", "x.dmp")]);
    expect(planDumpPrune(files, 3)).toEqual([]);
  });
});

describe("pruneCrashDumps", () => {
  const dirs: string[] = [];
  afterEach(() => {
    for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true });
  });
  const scratch = () => {
    const d = mkdtempSync(join(tmpdir(), "crash-dumps-test-"));
    dirs.push(d);
    return d;
  };
  const put = (path: string, ageSeconds: number) => {
    mkdirSync(join(path, ".."), { recursive: true });
    writeFileSync(path, "MDMP");
    const t = Date.now() / 1000 - ageSeconds;
    utimesSync(path, t, t);
  };

  test("deletes the oldest dumps beyond the cap, including crashpad's nested report folders", () => {
    const dir = scratch();
    // Crashpad keeps reports in subfolders (completed/, pending/, new/); WER writes into the folder itself.
    const paths = [
      join(dir, "completed", "r1.dmp"),
      join(dir, "pending", "r2.dmp"),
      join(dir, "LucidAgentIDE.exe.1234.dmp"),
      join(dir, "completed", "r4.dmp"),
      join(dir, "new", "r5.dmp"),
    ];
    paths.forEach((p, i) => put(p, 1000 - i * 100)); // paths[0] oldest, paths[4] newest
    const settings = join(dir, "settings.dat");
    writeFileSync(settings, "x");
    utimesSync(settings, 1, 1); // the oldest file of all, and still not a dump

    const deleted = pruneCrashDumps(dir, 2);
    expect(new Set(deleted)).toEqual(new Set(paths.slice(0, 3)));
    for (const p of paths.slice(0, 3)) expect(existsSync(p)).toBe(false);
    for (const p of paths.slice(3)) expect(existsSync(p)).toBe(true);
    expect(existsSync(settings)).toBe(true);
  });

  test("uses CRASH_DUMP_KEEP by default", () => {
    const dir = scratch();
    const paths = Array.from({ length: CRASH_DUMP_KEEP + 2 }, (_, i) => join(dir, `d${i}.dmp`));
    paths.forEach((p, i) => put(p, 1000 - i * 10));
    const deleted = pruneCrashDumps(dir);
    expect(new Set(deleted)).toEqual(new Set(paths.slice(0, 2)));
    for (const p of paths.slice(2)) expect(existsSync(p)).toBe(true);
  });

  test("a missing folder prunes nothing and does not throw", () => {
    const dir = join(scratch(), "never-created");
    expect(pruneCrashDumps(dir)).toEqual([]);
    expect(existsSync(dir)).toBe(false);
  });
});

describe("werLocalDumps", () => {
  const PREFIX = "HKLM\\SOFTWARE\\Microsoft\\Windows\\Windows Error Reporting\\LocalDumps\\";
  const ROOT = "%APPDATA%\\LucidAgentIDE";

  test("a per-app LocalDumps key under HKLM, named for the executable", () => {
    expect(werLocalDumps("LucidAgentIDE.exe", ROOT).key).toBe(`${PREFIX}LucidAgentIDE.exe`);
    expect(werLocalDumps("Lucid Creator.exe", ROOT).key).toBe(`${PREFIX}Lucid Creator.exe`);
  });

  test("minidumps, capped, written under the data root", () => {
    const { values } = werLocalDumps("LucidAgentIDE.exe", ROOT);
    const byName = new Map(values.map((v) => [v.name, v]));
    expect([...byName.keys()].sort()).toEqual(["DumpCount", "DumpFolder", "DumpType"]);
    expect(values.length).toBe(3);

    // DumpType 1 = mini dump (2 would be a full dump: the whole address space, every prompt and secret).
    expect(byName.get("DumpType")).toEqual({ name: "DumpType", type: "REG_DWORD", data: 1 });
    expect(byName.get("DumpCount")).toEqual({ name: "DumpCount", type: "REG_DWORD", data: CRASH_DUMP_KEEP });
    // REG_EXPAND_SZ so %APPDATA% expands for the user whose process crashed, not the installing admin.
    expect(byName.get("DumpFolder")).toEqual({ name: "DumpFolder", type: "REG_EXPAND_SZ", data: `${ROOT}\\crash-dumps` });
  });

  test("the dump folder follows the data root it is given", () => {
    const { values } = werLocalDumps("LucidAgentIDE.exe", "C:\\Users\\a\\AppData\\Roaming\\LucidAgentIDE\\");
    const folder = values.find((v) => v.name === "DumpFolder");
    expect(folder?.data).toBe("C:\\Users\\a\\AppData\\Roaming\\LucidAgentIDE\\crash-dumps");
  });

  test("refuses anything but a bare executable name, so the key cannot escape LocalDumps", () => {
    for (const bad of ["", "LucidAgentIDE", "..\\Run.exe", "x\\y.exe", "x/y.exe", "C:\\Program Files\\LucidAgentIDE.exe", "a\".exe"]) {
      expect(() => werLocalDumps(bad, ROOT)).toThrow();
    }
  });
});
