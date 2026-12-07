// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-UPDATE.2 (ADR-0742, issue #753) acceptance, child level: the gate child (security_extension.ts) never
// performs the legacy install-folder DB move itself (the engine does it once, before any child exists), and
// two gate children starting at the same moment against one data root never split a DB from its WAL.
//
// Simulated packaged layout as in install_folder_untouched.test.ts. A legacy DB and WAL with sentinel bytes sit
// in the install folder. Two child processes load the copied gate, fire one tool call each, concurrently.
// Afterwards the legacy pair must be byte-identical and still in place (no child moved either half), and
// neither sentinel may appear in the data root.

import { afterAll, beforeAll, expect, test } from "bun:test";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const REPO = join(import.meta.dir, "..", "..");
const DB = "agent_obs.duckdb";
const DB_BYTES = "LEGACY-DB-SENTINEL";
const WAL_BYTES = "LEGACY-WAL-SENTINEL";

let root = "";
let resources = "";
let install = "";
let childScript = "";

function childEnv(over: Record<string, string>): Record<string, string> {
  const env: Record<string, string> = {};
  for (const [k, v] of Object.entries(process.env)) if (v !== undefined && !k.startsWith("LUCID_") && k !== "SCANNER_PYTHON") env[k] = v;
  return { ...env, ...over };
}

beforeAll(() => {
  root = realpathSync(mkdtempSync(join(tmpdir(), "p-update-2-child-")));
  resources = join(root, "resources");
  install = join(resources, "repo");
  mkdirSync(install, { recursive: true });
  const skip = (src: string) => !/[\\/](\.venv|__pycache__|node_modules|release|\.git)([\\/]|$)/.test(src) && !src.endsWith(DB) && !src.includes(`${DB}.`);
  for (const rel of ["harness", "desktop", "tools", "scanner-sidecar"]) cpSync(join(REPO, rel), join(install, rel), { recursive: true, filter: skip });
  cpSync(join(REPO, "package.json"), join(install, "package.json"));
  symlinkSync(join(REPO, "node_modules"), join(install, "node_modules"), process.platform === "win32" ? "junction" : "dir"); // a junction needs no symlink privilege on Windows
  writeFileSync(join(install, DB), DB_BYTES);
  writeFileSync(join(install, `${DB}.wal`), WAL_BYTES);

  childScript = join(root, "gate_child.ts");
  writeFileSync(childScript, `
const [ext, waitFor] = process.argv.slice(2);
const handlers = {};
const mod = await import(ext);
mod.default({ on: (name, fn) => { handlers[name] = fn; } });
const decision = await handlers.tool_call({ type: "tool_call", toolName: "bash", toolCallId: "t1", input: { command: "echo concurrent child" } });
const { existsSync } = await import("node:fs");
const t0 = Date.now();
while (!existsSync(waitFor) && Date.now() - t0 < 20000) await Bun.sleep(100);
console.log("RESULT " + JSON.stringify({ dbPath: mod.DB_PATH ?? null, blocked: !!decision?.block }));
process.exit(0);
`);
}, 120_000);
afterAll(() => {
  if (root) rmSync(root, { recursive: true, force: true });
});

test("two concurrent gate children leave the legacy DB+WAL untouched and never move either half", async () => {
  const data = join(root, "userData");
  mkdirSync(data, { recursive: true });
  const env = childEnv({ LUCID_RESOURCES: resources, LUCID_DATA_ROOT: data });
  const spawnOne = () =>
    Bun.spawn([process.execPath, childScript, join(install, "harness", "omp", "security_extension.ts"), join(data, DB)], {
      cwd: root, env, stdout: "pipe", stderr: "pipe",
    });
  const kids = [spawnOne(), spawnOne()];
  const outs = await Promise.all(kids.map(async (k) => {
    const [o, e] = await Promise.all([new Response(k.stdout).text(), new Response(k.stderr).text()]);
    await k.exited;
    return { code: k.exitCode, out: `${o}\n${e}` };
  }));
  for (const { code, out } of outs) {
    expect(code, out.slice(-3000)).toBe(0);
    const line = out.split("\n").find((l) => l.startsWith("RESULT "));
    expect(line, out.slice(-3000)).toBeDefined();
    expect(JSON.parse(line!.slice(7)).dbPath).toBe(join(data, DB));
  }
  // The legacy pair: both halves present, byte-identical (the child never moved, opened or rewrote them).
  expect(readFileSync(join(install, DB), "utf8")).toBe(DB_BYTES);
  expect(readFileSync(join(install, `${DB}.wal`), "utf8")).toBe(WAL_BYTES);
  // Neither half reached the data root: the DB there is the fresh one a child created, and no WAL from the
  // legacy pair sits next to it.
  expect(existsSync(join(data, DB))).toBe(true);
  expect(readFileSync(join(data, DB)).includes(Buffer.from(DB_BYTES))).toBe(false);
  if (existsSync(join(data, `${DB}.wal`))) expect(readFileSync(join(data, `${DB}.wal`)).includes(Buffer.from(WAL_BYTES))).toBe(false);
}, 120_000);
