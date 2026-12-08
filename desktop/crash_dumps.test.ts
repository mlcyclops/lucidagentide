// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/crash_dumps.test.ts - P-CRASHDUMP.1 (ADR-0748, issue #764): acceptance tests for the pure parts of
// local crash dumps, written from the spec before the implementation.
//   - the cap: at most CRASH_DUMP_KEEP dumps survive a startup prune, the oldest go first, and nothing that
//     is not a dump (crashpad's settings.dat, metadata, attachments) is ever deleted
//   - the Windows Error Reporting LocalDumps values: per-app key under HKLM (Microsoft documents LocalDumps
//     as read from HKEY_LOCAL_MACHINE only, admin required), minidump type, a small count cap, and a dump
//     folder under the data root

import { afterEach, describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { CRASH_DUMP_DIR_NAME, CRASH_DUMP_KEEP, CRASH_DUMP_MAX_AGE_MS, isMainProcessDump, planDumpPrune, pruneCrashDumps, werLocalDumps } from "./crash_dumps.ts";

describe("planDumpPrune", () => {
  const dmp = (name: string, mtimeMs: number) => ({ path: join("/dumps", name), mtimeMs });

  test("the cap is small and positive", () => {
    expect(Number.isInteger(CRASH_DUMP_KEEP)).toBe(true);
    expect(CRASH_DUMP_KEEP).toBeGreaterThanOrEqual(1);
    expect(CRASH_DUMP_KEEP).toBeLessThanOrEqual(10);
  });

  test("at or under the cap nothing is deleted", () => {
    const files = Array.from({ length: CRASH_DUMP_KEEP }, (_, i) => dmp(`d${i}.dmp`, 1000 + i));
    expect(planDumpPrune(files, { now: 2000 })).toEqual([]);
    expect(planDumpPrune([])).toEqual([]);
  });

  test("over the default cap the oldest dumps go and the newest CRASH_DUMP_KEEP stay", () => {
    const files = Array.from({ length: CRASH_DUMP_KEEP + 3 }, (_, i) => dmp(`d${i}.dmp`, 1000 + i));
    // Shuffle so the plan cannot rely on input order.
    const shuffled = [files[3], files[0], files[files.length - 1], files[1], ...files.slice(4, -1), files[2]];
    const doomed = planDumpPrune(shuffled, { now: 2000 });
    expect(new Set(doomed)).toEqual(new Set([files[0].path, files[1].path, files[2].path]));
    expect(doomed.length).toBe(3);
  });

  test("an explicit keep is honored", () => {
    const files = [dmp("a.dmp", 10), dmp("b.dmp", 30), dmp("c.dmp", 20), dmp("d.dmp", 40)];
    expect(new Set(planDumpPrune(files, { keep: 2, now: 2000 }))).toEqual(new Set([join("/dumps", "a.dmp"), join("/dumps", "c.dmp")]));
    expect(new Set(planDumpPrune(files, { keep: 0, now: 2000 }))).toEqual(new Set(files.map((f) => f.path)));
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
    expect(planDumpPrune(files, { keep: 2, now: 2000 })).toEqual([join("/dumps", "x.dmp")]);
    expect(planDumpPrune(files, { keep: 3, now: 2000 })).toEqual([]);
  });
  test("dumps older than the maximum age go even under the cap", () => {
    const now = 100 * CRASH_DUMP_MAX_AGE_MS;
    const files = [dmp("old.dmp", now - CRASH_DUMP_MAX_AGE_MS - 1), dmp("fresh.dmp", now - 1000)];
    expect(planDumpPrune(files, { now })).toEqual([join("/dumps", "old.dmp")]);
    expect(planDumpPrune(files, { now, maxAgeMs: 2 * CRASH_DUMP_MAX_AGE_MS })).toEqual([]);
  });

  test("a renderer or GPU crash loop never evicts the newest main-process dump", () => {
    const now = 1_000_000;
    const files = [
      { path: join("/dumps", "main-old.dmp"), mtimeMs: now - 500, main: true },
      { path: join("/dumps", "main-new.dmp"), mtimeMs: now - 400, main: true },
      ...Array.from({ length: 6 }, (_, i) => dmp(`gpu${i}.dmp`, now - 300 + i)),
    ];
    const doomed = new Set(planDumpPrune(files, { keep: 2, now }));
    expect(doomed.has(join("/dumps", "main-new.dmp"))).toBe(false);
    expect(doomed.has(join("/dumps", "main-old.dmp"))).toBe(true);
    expect(doomed.has(join("/dumps", "gpu5.dmp"))).toBe(false);
    expect(doomed.size).toBe(5);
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

    const deleted = pruneCrashDumps(dir, { keep: 2 });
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

  test("keeps the newest main-process dump: crashpad ptype=browser and WER dumps of a recorded main pid", () => {
    const dir = scratch();
    const str = (t: string) => { const b = Buffer.alloc(4 + t.length + 1); b.writeUInt32LE(t.length, 0); b.write(t, 4); return b; };
    const crashpadMain = join(dir, "pending", "main.dmp");
    const werMain = join(dir, "LucidAgentIDE.exe.4242.dmp");
    const werOther = join(dir, "LucidAgentIDE.exe.777.dmp");
    put(crashpadMain, 900); writeFileSync(crashpadMain, Buffer.concat([Buffer.from("MDMP"), str("ptype"), str("browser")]));
    utimesSync(crashpadMain, Date.now() / 1000 - 900, Date.now() / 1000 - 900);
    put(werMain, 800); put(werOther, 700);
    for (let i = 0; i < 3; i++) put(join(dir, "pending", `gpu${i}.dmp`), 100 - i);
    writeFileSync(join(dir, "main-pids"), "4242\n");
    const deleted = new Set(pruneCrashDumps(dir, { keep: 2 }));
    expect(existsSync(werMain)).toBe(true); // newest main dump
    expect(deleted.has(crashpadMain)).toBe(true); // older main dump: only the newest is protected
    expect(deleted.has(werOther)).toBe(true);
  });

  test("detects a crashpad main-process dump but not a renderer one", () => {
    const dir = scratch();
    const str = (t: string) => { const b = Buffer.alloc(4 + t.length + 1); b.writeUInt32LE(t.length, 0); b.write(t, 4); return b; };
    const main = join(dir, "m.dmp"), rend = join(dir, "r.dmp");
    writeFileSync(main, Buffer.concat([Buffer.from("MDMP"), str("ptype"), str("browser")]));
    writeFileSync(rend, Buffer.concat([Buffer.from("MDMP"), str("ptype"), str("renderer")]));
    expect(isMainProcessDump(main, new Set())).toBe(true);
    expect(isMainProcessDump(rend, new Set())).toBe(false);
  });

  test("a missing folder prunes nothing and does not throw", () => {
    const dir = join(scratch(), "never-created");
    expect(pruneCrashDumps(dir)).toEqual([]);
    expect(existsSync(dir)).toBe(false);
  });
});

describe("werLocalDumps", () => {
  const PREFIX = "HKLM\\SOFTWARE\\Microsoft\\Windows\\Windows Error Reporting\\LocalDumps\\";
  const ROOT = "%LOCALAPPDATA%\\LucidAgentIDE";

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
    // REG_EXPAND_SZ so %LOCALAPPDATA% expands for the user whose process crashed, not the installing admin.
    expect(byName.get("DumpFolder")).toEqual({ name: "DumpFolder", type: "REG_EXPAND_SZ", data: `${ROOT}\\crash-dumps` });
  });

  test("the dump folder follows the data root it is given", () => {
    const { values } = werLocalDumps("LucidAgentIDE.exe", "C:\\Users\\a\\AppData\\Local\\LucidAgentIDE\\");
    const folder = values.find((v) => v.name === "DumpFolder");
    expect(folder?.data).toBe("C:\\Users\\a\\AppData\\Local\\LucidAgentIDE\\crash-dumps");
  });

  test("refuses anything but a bare executable name, so the key cannot escape LocalDumps", () => {
    for (const bad of ["", "LucidAgentIDE", "..\\Run.exe", "x\\y.exe", "x/y.exe", "C:\\Program Files\\LucidAgentIDE.exe", "a\".exe"]) {
      expect(() => werLocalDumps(bad, ROOT)).toThrow();
    }
  });
});
