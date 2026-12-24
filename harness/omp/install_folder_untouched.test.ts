// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-UPDATE.2 (ADR-0742, issue #753) acceptance: nothing the gate child writes lands in the install folder.
// Written from the spec before the implementation.
//
// A simulated packaged layout: the real harness/ and scanner-sidecar/ are copied into
// <tmp>/resources/repo (node_modules is a symlink back to this checkout, so it is not part of the tree the
// test hashes). A child bun process loads the COPIED harness/omp/security_extension.ts with the env a
// packaged engine hands its omp child (LUCID_RESOURCES and LUCID_DATA_ROOT), fires one tool call through
// the real gate with the real scanner sidecar, and waits for the gate's DuckDB to appear. The install
// folder is hashed before and after; any added, removed or changed file fails the test. Every NSIS update
// deletes the install folder, so whatever the app writes there is lost on the next update.
//
// A source checkout (LUCID_RESOURCES empty) writes its DB under ~/.omp, and the engine's Memory
// panel reader (tools/memory_data.ts OBS_DB_PATH) must name the same file the gate writes.

import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { createHash } from "node:crypto";
import { cpSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, readlinkSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, relative, sep } from "node:path";

import { obsDbPath } from "../memory/obs_path.ts";

const REPO = join(import.meta.dir, "..", "..");
const DB = "agent_obs.duckdb";

let root = "";
let resources = "";
let install = "";
let childScript = "";

/** sha256 per entry of the install tree; symlinks are recorded by target and never followed. */
function hashTree(dir: string): Map<string, string> {
  const out = new Map<string, string>();
  const walk = (d: string) => {
    for (const name of readdirSync(d)) {
      const p = join(d, name);
      const rel = relative(dir, p).split(sep).join("/");
      const st = lstatSync(p);
      if (st.isSymbolicLink()) out.set(rel, `link:${readlinkSync(p)}`);
      else if (st.isDirectory()) { out.set(`${rel}/`, "dir"); walk(p); }
      else out.set(rel, createHash("sha256").update(readFileSync(p)).digest("hex"));
    }
  };
  walk(dir);
  return out;
}
function treeDiff(before: Map<string, string>, after: Map<string, string>): string[] {
  const diff: string[] = [];
  for (const [k, v] of after) if (!before.has(k)) diff.push(`+ ${k}`); else if (before.get(k) !== v) diff.push(`~ ${k}`);
  for (const k of before.keys()) if (!after.has(k)) diff.push(`- ${k}`);
  return diff.sort();
}

/** The engine's env for its omp child, minus anything inherited from the shell that would point the
 *  gate or its scanner somewhere other than the simulated install. */
function childEnv(over: Record<string, string>): Record<string, string> {
  const env: Record<string, string> = {};
  for (const [k, v] of Object.entries(process.env)) if (v !== undefined && !k.startsWith("LUCID_") && k !== "SCANNER_PYTHON") env[k] = v;
  return { ...env, ...over };
}

function runGateChild(env: Record<string, string>, waitFor: string): { code: number; out: string } {
  const r = Bun.spawnSync([process.execPath, childScript, join(install, "harness", "omp", "security_extension.ts"), waitFor], {
    cwd: root, // never the install folder: a real omp child runs in the user's workspace
    env,
    stdout: "pipe",
    stderr: "pipe",
    timeout: 60_000,
  });
  return { code: r.exitCode ?? -1, out: `${r.stdout.toString()}\n${r.stderr.toString()}` };
}

beforeAll(() => {
  root = realpathSync(mkdtempSync(join(tmpdir(), "p-update-2-install-"))); // macOS: /var -> /private/var
  resources = join(root, "resources");
  install = join(resources, "repo");
  mkdirSync(install, { recursive: true });
  const skip = (src: string) => !/[\\/](\.venv|__pycache__|node_modules|release|\.git)([\\/]|$)/.test(src) && !src.endsWith(DB) && !src.includes(`${DB}.`);
  // A packaged install ships harness/, desktop/, tools/ and scanner-sidecar/ under resources/repo; the gate imports across them.
  for (const rel of ["harness", "desktop", "tools", "scanner-sidecar"]) cpSync(join(REPO, rel), join(install, rel), { recursive: true, filter: skip });
  cpSync(join(REPO, "package.json"), join(install, "package.json"));
  symlinkSync(join(REPO, "node_modules"), join(install, "node_modules"), process.platform === "win32" ? "junction" : "dir"); // a junction needs no symlink privilege on Windows

  // The child: load the gate the way omp does (default export called with `pi`), fire one tool call,
  // wait for the gate's DB and its dashboard mirror to appear, report, exit. It lives outside the install
  // folder. The import is dynamic because the path is the COPIED extension, picked at run time. The gate
  // opens its DB fire-and-forget with no signal to await, so the child polls the filesystem for it.
  childScript = join(root, "gate_child.ts");
  writeFileSync(childScript, `
const [ext, waitFor] = process.argv.slice(2);
const handlers = {};
const mod = await import(ext);
mod.default({ on: (name, fn) => { handlers[name] = fn; } });
const decision = await handlers.tool_call({ type: "tool_call", toolName: "bash", toolCallId: "t1", input: { command: "echo hello from the install-folder smoke" } });
const { existsSync } = await import("node:fs");
const t0 = Date.now();
while (!(existsSync(waitFor) && existsSync(waitFor + ".mirror.json")) && Date.now() - t0 < 30000) await Bun.sleep(100);
console.log("RESULT " + JSON.stringify({ dbPath: mod.DB_PATH ?? null, blocked: !!decision?.block, dbSeen: existsSync(waitFor) }));
process.exit(0);
`);
}, 120_000); // copying desktop/ into the simulated install can exceed bun's 5s hook default on a cold cache
afterAll(() => {
  if (root) rmSync(root, { recursive: true, force: true });
});

function result(out: string): { dbPath: string | null; blocked: boolean; dbSeen: boolean } {
  const line = out.split("\n").find((l) => l.startsWith("RESULT "));
  if (!line) throw new Error(`gate child printed no RESULT:\n${out.slice(-3000)}`);
  return JSON.parse(line.slice("RESULT ".length));
}

describe("packaged layout: the install folder is byte-identical after a gated tool call (criteria 1 and 4)", () => {
  test("the gate's DB lands in the data root and no file in the install folder is added, removed or changed", () => {
    const data = join(root, "userData-packaged");
    mkdirSync(data, { recursive: true });
    const before = hashTree(install);

    const { code, out } = runGateChild(childEnv({ LUCID_RESOURCES: resources, LUCID_DATA_ROOT: data }), join(data, DB));
    expect(code, out.slice(-3000)).toBe(0);
    const r = result(out);

    const changed = treeDiff(before, hashTree(install));
    expect(changed, `install folder changed:\n${changed.join("\n")}`).toEqual([]);
    expect(r.dbSeen, out.slice(-3000)).toBe(true);
    expect(existsSync(join(data, DB))).toBe(true);
    expect(r.dbPath).toBe(join(data, DB));
    // The clean command passes the gate: a real scan ran (a dead sidecar would have blocked it, fail-closed).
    expect(r.blocked, out.slice(-3000)).toBe(false);
  }, 90_000);
});

describe("source checkout: the DB is in the user's ~/.omp", () => {
  test("LUCID_RESOURCES empty (dev Electron sets LUCID_DATA_ROOT anyway): the gate writes there and not into the checkout", () => {
    const data = join(root, "userData-dev");
    mkdirSync(data, { recursive: true });
    const home = join(root, "home-dev");
    const db = obsDbPath({}, install, home);
    const { code, out } = runGateChild(childEnv({ LUCID_RESOURCES: "", LUCID_DATA_ROOT: data, HOME: home, USERPROFILE: home, NODE_ENV: "" }), db);
    expect(code, out.slice(-3000)).toBe(0);
    const r = result(out);
    expect(r.dbSeen, out.slice(-3000)).toBe(true);
    expect(r.dbPath).toBe(db);
    expect(existsSync(join(install, DB))).toBe(false);
    expect(existsSync(join(data, DB))).toBe(false);
  }, 90_000);
});

describe("the engine's Memory panel reader names the file the gate writes", () => {
  test("packaged env: tools/memory_data.ts OBS_DB_PATH is the data-root DB", () => {
    const data = join(root, "userData-reader");
    const r = Bun.spawnSync([process.execPath, "-e", `const m = await import(${JSON.stringify(join(REPO, "tools", "memory_data.ts"))}); console.log("OBS " + m.OBS_DB_PATH); process.exit(0);`], {
      cwd: root,
      env: childEnv({ LUCID_RESOURCES: resources, LUCID_DATA_ROOT: data }),
      stdout: "pipe",
      stderr: "pipe",
      timeout: 60_000,
    });
    const out = `${r.stdout.toString()}\n${r.stderr.toString()}`;
    const line = out.split("\n").find((l) => l.startsWith("OBS "));
    expect(line, out.slice(-3000)).toBeDefined();
    expect(line!.slice(4)).toBe(join(data, DB));
  }, 90_000);
});
