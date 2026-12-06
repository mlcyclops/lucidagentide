// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-UPDATE.2 fix round 1 (#753): packaged fallback root, symlink-safe move, engine-side single mover
// with a lock, and a logged "failed" result.

import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { existsSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, readlinkSync, renameSync, rmSync, symlinkSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { migrateLegacyObsDb, moveLegacyObsDb, OBS_DB_FILE, obsDbPath, PENDING_FILE } from "./obs_path.ts";

let root = "", install = "", data = "", home = "";
beforeEach(() => {
  root = mkdtempSync(join(tmpdir(), "p-update-2-fix-"));
  install = join(root, "resources", "repo");
  data = join(root, "userData");
  home = join(root, "home");
  mkdirSync(install, { recursive: true });
  mkdirSync(data, { recursive: true });
});
afterEach(() => rmSync(root, { recursive: true, force: true }));

function plantLegacy(): void {
  writeFileSync(join(install, OBS_DB_FILE), "legacy-db");
  writeFileSync(join(install, `${OBS_DB_FILE}.wal`), "legacy-wal");
}

describe("obsDbPath: packaged without an absolute data root never resolves into the install folder", () => {
  test("packaged + LUCID_DATA_ROOT missing -> ~/.omp", () => {
    expect(obsDbPath({ LUCID_RESOURCES: join(root, "resources") }, install, home)).toBe(join(home, ".omp", OBS_DB_FILE));
  });
  test("packaged + LUCID_DATA_ROOT relative -> ~/.omp", () => {
    expect(obsDbPath({ LUCID_RESOURCES: join(root, "resources"), LUCID_DATA_ROOT: "userData" }, install, home)).toBe(join(home, ".omp", OBS_DB_FILE));
  });
});

describe("moveLegacyObsDb never replaces an entry at the target", () => {
  test("a dangling symlink at the target counts as present: kept-target, link and source untouched", () => {
    plantLegacy();
    const to = join(data, OBS_DB_FILE);
    symlinkSync(join(root, "nowhere"), to);
    expect(moveLegacyObsDb(join(install, OBS_DB_FILE), to)).toBe("kept-target");
    expect(lstatSync(to).isSymbolicLink()).toBe(true);
    expect(readlinkSync(to)).toBe(join(root, "nowhere"));
    expect(readFileSync(join(install, OBS_DB_FILE), "utf8")).toBe("legacy-db");
  });
  test("a target created between the check and the move is not replaced (link EEXIST): failed, source intact", () => {
    plantLegacy();
    const to = join(data, OBS_DB_FILE);
    const fs = {
      existsSync: existsSync,
      renameSync,
      linkSync: (_a: string, b: string) => { writeFileSync(b, "raced"); const e = new Error("EEXIST") as NodeJS.ErrnoException; e.code = "EEXIST"; throw e; },
      unlinkSync: (p: string) => rmSync(p),
    };
    expect(moveLegacyObsDb(join(install, OBS_DB_FILE), to, fs)).toBe("failed");
    expect(readFileSync(to, "utf8")).toBe("raced");
    expect(readFileSync(join(install, OBS_DB_FILE), "utf8")).toBe("legacy-db");
  });
});

describe("migrateLegacyObsDb: the engine's single mover", () => {
  const env = () => ({ LUCID_RESOURCES: join(root, "resources"), LUCID_DATA_ROOT: data });

  test("moves the DB and its WAL into the data root", () => {
    plantLegacy();
    expect(migrateLegacyObsDb(env(), install, () => {})).toBe("moved");
    expect(readFileSync(join(data, OBS_DB_FILE), "utf8")).toBe("legacy-db");
    expect(readFileSync(join(data, `${OBS_DB_FILE}.wal`), "utf8")).toBe("legacy-wal");
    expect(existsSync(join(install, OBS_DB_FILE))).toBe(false);
  });

  test("a fresh lock held by another engine: busy, nothing moved", () => {
    plantLegacy();
    writeFileSync(join(data, ".agent_obs.move.lock"), "");
    expect(migrateLegacyObsDb(env(), install, () => {})).toBe("busy");
    expect(existsSync(join(install, OBS_DB_FILE))).toBe(true);
    expect(existsSync(join(data, OBS_DB_FILE))).toBe(false);
  });

  test("a stale lock (crashed engine) is taken over", () => {
    plantLegacy();
    const lock = join(data, ".agent_obs.move.lock");
    writeFileSync(lock, "");
    const old = new Date(Date.now() - 10 * 60_000);
    utimesSync(lock, old, old);
    expect(migrateLegacyObsDb(env(), install, () => {})).toBe("moved");
    expect(existsSync(lock)).toBe(false);
  });

  test("two engines started together: exactly one moves, DB and WAL stay together", async () => {
    plantLegacy();
    const mod = join(import.meta.dir, "obs_path.ts");
    const script = `const m = await import(${JSON.stringify(mod)}); console.log(m.migrateLegacyObsDb(${JSON.stringify(env())}, ${JSON.stringify(install)}, () => {}));`;
    const procs = Array.from({ length: 4 }, () => Bun.spawn([process.execPath, "-e", script], { stdout: "pipe", stderr: "pipe" }));
    const outs = await Promise.all(procs.map(async (p) => (await new Response(p.stdout).text()).trim()));
    expect(outs.filter((o) => o === "moved").length).toBe(1);
    expect(outs.every((o) => ["moved", "busy", "absent", "kept-target"].includes(o))).toBe(true);
    expect(readFileSync(join(data, OBS_DB_FILE), "utf8")).toBe("legacy-db");
    expect(readFileSync(join(data, `${OBS_DB_FILE}.wal`), "utf8")).toBe("legacy-wal");
    expect(existsSync(join(install, `${OBS_DB_FILE}.wal`))).toBe(false);
  }, 30_000);

  test("DB moved, WAL move fails, rollback fails: failed is logged and never throws", () => {
    plantLegacy();
    const lines: string[] = [];
    const fs = {
      existsSync,
      renameSync: (a: string, b: string) => {
        if (a.endsWith(".wal")) throw new Error("wal locked");
        if (a.startsWith(data)) throw new Error("rollback refused");
        renameSync(a, b);
      },
    };
    expect(migrateLegacyObsDb(env(), install, (l) => lines.push(l), fs)).toBe("failed");
    expect(lines.length).toBe(1);
    expect(lines[0]).toContain("failed");
    expect(lines[0]).toContain(join(data, OBS_DB_FILE));
  });

  test("source checkout (no LUCID_RESOURCES): nothing to move", () => {
    plantLegacy();
    expect(migrateLegacyObsDb({ LUCID_DATA_ROOT: data }, install, () => {})).toBe("absent");
    expect(existsSync(join(install, OBS_DB_FILE))).toBe(true);
  });
});

// Fix round 2 (#753): cross-volume move, busy wait, pending marker, lock token, data-root mkdir failure.
describe("migrateLegacyObsDb: round 2", () => {
  const env = () => ({ LUCID_RESOURCES: join(root, "resources"), LUCID_DATA_ROOT: data });
  const exdev = () => { const e = new Error("EXDEV") as NodeJS.ErrnoException; e.code = "EXDEV"; return e; };

  test("cross-volume (EXDEV on link and rename): copy + unlink moves DB and WAL, source gone", () => {
    plantLegacy();
    const fs = {
      existsSync,
      renameSync: () => { throw exdev(); },
      linkSync: () => { throw exdev(); },
      unlinkSync: (p: string) => rmSync(p),
      copyNoReplace: (a: string, b: string) => { if (existsSync(b)) throw new Error("EEXIST"); writeFileSync(b, readFileSync(a)); },
    };
    expect(migrateLegacyObsDb(env(), install, () => {}, fs)).toBe("moved");
    expect(readFileSync(join(data, OBS_DB_FILE), "utf8")).toBe("legacy-db");
    expect(readFileSync(join(data, `${OBS_DB_FILE}.wal`), "utf8")).toBe("legacy-wal");
    expect(existsSync(join(install, OBS_DB_FILE))).toBe(false);
  });

  test("busy leaves a pending marker; next launch sets the gate's fresh DB aside and moves legacy in", () => {
    plantLegacy();
    const lock = join(data, ".agent_obs.move.lock");
    writeFileSync(lock, "other");
    expect(migrateLegacyObsDb(env(), install, () => {})).toBe("busy");
    expect(existsSync(join(data, PENDING_FILE))).toBe(true);
    rmSync(lock);
    writeFileSync(join(data, OBS_DB_FILE), "fresh-gate-db"); // the gate created a fresh DB meanwhile
    expect(migrateLegacyObsDb(env(), install, () => {})).toBe("moved");
    expect(readFileSync(join(data, OBS_DB_FILE), "utf8")).toBe("legacy-db");
    const aside = readdirSync(data).filter((f) => f.startsWith(`${OBS_DB_FILE}.pre-move-`));
    expect(aside.length).toBe(1);
    expect(readFileSync(join(data, aside[0]!), "utf8")).toBe("fresh-gate-db");
    expect(existsSync(join(data, PENDING_FILE))).toBe(false);
    expect(existsSync(join(install, OBS_DB_FILE))).toBe(false);
  }, 10_000);

  test("without a pending marker an existing target still wins (kept-target, nothing set aside)", () => {
    plantLegacy();
    writeFileSync(join(data, OBS_DB_FILE), "real-target");
    expect(migrateLegacyObsDb(env(), install, () => {})).toBe("kept-target");
    expect(readFileSync(join(data, OBS_DB_FILE), "utf8")).toBe("real-target");
    expect(readdirSync(data).some((f) => f.includes("pre-move"))).toBe(false);
  });

  test("a young lock released within the wait is acquired instead of returning busy", async () => {
    plantLegacy();
    const lock = join(data, ".agent_obs.move.lock");
    writeFileSync(lock, "other");
    const mod = join(import.meta.dir, "obs_path.ts");
    const script = `const m = await import(${JSON.stringify(mod)}); console.log(m.migrateLegacyObsDb(${JSON.stringify(env())}, ${JSON.stringify(install)}, () => {}));`;
    const p = Bun.spawn([process.execPath, "-e", script], { stdout: "pipe" });
    await Bun.sleep(500);
    rmSync(lock);
    expect((await new Response(p.stdout).text()).trim()).toBe("moved");
  }, 10_000);

  test("a data root that cannot be created is logged and returns failed", () => {
    writeFileSync(join(root, "blocker"), "");
    const lines: string[] = [];
    const r = migrateLegacyObsDb({ LUCID_RESOURCES: join(root, "resources"), LUCID_DATA_ROOT: join(root, "blocker", "sub") }, install, (l) => lines.push(l));
    expect(r).toBe("failed");
    expect(lines.length).toBe(1);
    expect(lines[0]).toContain("cannot create the data root");
  });
});
