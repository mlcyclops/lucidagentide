// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-UPDATE.2 (ADR-0742, issue #753) acceptance: where the gate child's DuckDB lives, and the one-time move
// out of the install folder. Written from the spec before the implementation.
//
// Criterion 1: a packaged engine (main.ts sets LUCID_RESOURCES only when app.isPackaged) puts
// agent_obs.duckdb under the data root (LUCID_DATA_ROOT, userData); a source checkout, including a dev
// Electron that sets LUCID_DATA_ROOT with LUCID_RESOURCES="", keeps the repo-root path.
// Criterion 2: the move is a rename of the DB and its siblings (.wal, .mirror.json); a target that already
// exists wins and nothing is merged; a failed rename leaves both sides intact and the gate still resolves
// the data-root path (it never falls back to running without its DB).

import { afterEach, describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { moveLegacyObsDb, OBS_DB_FILE, obsDbFiles, obsDbPath } from "./obs_path.ts";

const dirs: string[] = [];
function scratch(): { install: string; data: string } {
  const root = mkdtempSync(join(tmpdir(), "obs-path-"));
  dirs.push(root);
  const install = join(root, "resources", "repo");
  const data = join(root, "userData");
  mkdirSync(install, { recursive: true });
  mkdirSync(data, { recursive: true });
  return { install, data };
}
afterEach(() => {
  for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true });
});

/** Write the DB and both siblings with distinct, recognisable bytes. */
function seed(dbPath: string, tag: string): void {
  writeFileSync(dbPath, `${tag}-db`);
  writeFileSync(`${dbPath}.wal`, `${tag}-wal`);
  writeFileSync(`${dbPath}.mirror.json`, `{"tag":"${tag}"}`);
}
function contents(dbPath: string): Record<string, string | null> {
  const out: Record<string, string | null> = {};
  for (const suffix of ["", ".wal", ".mirror.json"]) {
    const p = `${dbPath}${suffix}`;
    out[suffix || "db"] = existsSync(p) ? readFileSync(p, "utf8") : null;
  }
  return out;
}
const SEEDED = (tag: string) => ({ db: `${tag}-db`, ".wal": `${tag}-wal`, ".mirror.json": `{"tag":"${tag}"}` });
const NONE = { db: null, ".wal": null, ".mirror.json": null };

describe("obsDbPath: packaged vs source (criterion 1)", () => {
  const repo = join(tmpdir(), "lucid-install", "resources", "repo");
  const data = join(tmpdir(), "lucid-userData");

  test("the file name is unchanged", () => {
    expect(OBS_DB_FILE).toBe("agent_obs.duckdb");
  });

  test("packaged: the DB resolves under the data root, not the install folder", () => {
    const p = obsDbPath({ LUCID_RESOURCES: join(tmpdir(), "lucid-install", "resources"), LUCID_DATA_ROOT: data }, repo);
    expect(p).toBe(join(data, "agent_obs.duckdb"));
    expect(p.startsWith(repo)).toBe(false);
  });

  test("a source checkout, dev Electron included, has its own folder in the user's ~/.omp", () => {
    const home = join(tmpdir(), "lucid-user"), other = join(tmpdir(), "other", "repo");
    const p = obsDbPath({}, repo, home);
    expect(p).toStartWith(join(home, ".omp", "lucid-checkouts", "repo-"));
    expect(obsDbPath({ LUCID_RESOURCES: "", LUCID_DATA_ROOT: data }, repo, home)).toBe(p);
    expect(obsDbPath({}, other, home)).not.toBe(p);
  });

  test("siblings are the .wal and the dashboard mirror beside the DB", () => {
    const db = join(data, "agent_obs.duckdb");
    expect(obsDbFiles(db)).toEqual([db, `${db}.wal`, `${db}.mirror.json`]);
  });
});

describe("moveLegacyObsDb: one-time move out of the install folder (criterion 2)", () => {
  test("target absent: DB and siblings are renamed into the data root, bytes intact", () => {
    const { install, data } = scratch();
    const from = join(install, OBS_DB_FILE);
    const to = join(data, OBS_DB_FILE);
    seed(from, "old");

    expect(moveLegacyObsDb(from, to)).toBe("moved");
    expect(contents(to)).toEqual(SEEDED("old"));
    expect(contents(from)).toEqual(NONE);
    expect(readdirSync(install)).toEqual([]);
  });

  test("target present: the target wins, the old file stays, nothing is merged", () => {
    const { install, data } = scratch();
    const from = join(install, OBS_DB_FILE);
    const to = join(data, OBS_DB_FILE);
    seed(from, "old");
    writeFileSync(to, "new-db"); // the data root already holds a DB, with no WAL of its own

    expect(moveLegacyObsDb(from, to)).toBe("kept-target");
    expect(contents(from)).toEqual(SEEDED("old"));
    // The old WAL must never land beside the new DB: replaying it there would corrupt the target.
    expect(contents(to)).toEqual({ db: "new-db", ".wal": null, ".mirror.json": null });
  });

  test("target present as a sibling only (a stray WAL in the data root): nothing moves", () => {
    const { install, data } = scratch();
    const from = join(install, OBS_DB_FILE);
    const to = join(data, OBS_DB_FILE);
    seed(from, "old");
    writeFileSync(`${to}.wal`, "stray-wal");

    expect(moveLegacyObsDb(from, to)).toBe("kept-target");
    expect(contents(from)).toEqual(SEEDED("old"));
    expect(contents(to)).toEqual({ db: null, ".wal": "stray-wal", ".mirror.json": null });
  });

  test("nothing in the install folder: no-op, the data root is not touched", () => {
    const { install, data } = scratch();
    expect(moveLegacyObsDb(join(install, OBS_DB_FILE), join(data, OBS_DB_FILE))).toBe("absent");
    expect(readdirSync(data)).toEqual([]);
  });

  test("source checkout (from == to): the DB is left exactly where it is", () => {
    const { install } = scratch();
    const p = join(install, OBS_DB_FILE);
    seed(p, "src");
    expect(() => moveLegacyObsDb(p, p)).not.toThrow();
    expect(contents(p)).toEqual(SEEDED("src"));
  });

  test("second launch after a move is a no-op", () => {
    const { install, data } = scratch();
    const from = join(install, OBS_DB_FILE);
    const to = join(data, OBS_DB_FILE);
    seed(from, "old");
    expect(moveLegacyObsDb(from, to)).toBe("moved");
    expect(moveLegacyObsDb(from, to)).toBe("absent");
    expect(contents(to)).toEqual(SEEDED("old"));
  });

  test("rename failure on every file: both sides intact, never throws, the gate still uses the data-root path", () => {
    const { install, data } = scratch();
    const from = join(install, OBS_DB_FILE);
    const to = join(data, OBS_DB_FILE);
    seed(from, "old");
    const fs = {
      existsSync,
      renameSync: () => {
        throw Object.assign(new Error("EXDEV: cross-device link not permitted"), { code: "EXDEV" });
      },
    };

    let r: string | undefined;
    expect(() => { r = moveLegacyObsDb(from, to, fs); }).not.toThrow();
    expect(r).toBe("failed");
    expect(contents(from)).toEqual(SEEDED("old"));
    expect(contents(to)).toEqual(NONE);
    // Resolution never depends on the move: the gate opens (or creates) its DB in the data root.
    expect(obsDbPath({ LUCID_RESOURCES: join(install, ".."), LUCID_DATA_ROOT: data }, install)).toBe(to);
  });

  test("rename failure part way: files already moved are put back, so the DB never sits apart from its WAL", () => {
    const { install, data } = scratch();
    const from = join(install, OBS_DB_FILE);
    const to = join(data, OBS_DB_FILE);
    seed(from, "old");
    let forwardCalls = 0;
    const fs = {
      existsSync,
      renameSync: (a: string, b: string) => {
        // Let the first forward rename succeed and fail the second, whichever order the code picks.
        // Renames back into the install folder (the rollback) always succeed.
        if (a.startsWith(install) && b.startsWith(data) && ++forwardCalls === 2) {
          throw Object.assign(new Error("EPERM: operation not permitted"), { code: "EPERM" });
        }
        renameSync(a, b);
      },
    };

    expect(moveLegacyObsDb(from, to, fs)).toBe("failed");
    expect(forwardCalls).toBe(2);
    expect(contents(from)).toEqual(SEEDED("old"));
    expect(contents(to)).toEqual(NONE);
  });
});
