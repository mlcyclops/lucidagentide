// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/launcher/cockpit_cli.test.ts
//
// P-COCKPIT.1 (ADR-0750): the terminal view is `lucid cockpit`, and `lucid hub` keeps working as an
// alias. A script written against `lucid hub` must get the same answer, byte for byte, including the
// wire error code `no_hub`, which the rename does not touch.

import { afterEach, expect, test } from "bun:test";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { main } from "./lucid_acp.ts";
import { HUB_HELP } from "./hub_cli.ts";

const dirs: string[] = [];
afterEach(() => { for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true }); });

/** Run `lucid <argv>` and capture both streams. */
async function run(argv: string[], env: Record<string, string | undefined> = process.env): Promise<{ code: number; out: string; err: string }> {
  let out = "", err = "";
  const o = process.stdout.write.bind(process.stdout), e = process.stderr.write.bind(process.stderr);
  process.stdout.write = ((c: string | Uint8Array) => { out += String(c); return true; }) as typeof process.stdout.write;
  process.stderr.write = ((c: string | Uint8Array) => { err += String(c); return true; }) as typeof process.stderr.write;
  try { return { code: await main(argv, env), out, err }; }
  finally { process.stdout.write = o; process.stderr.write = e; }
}

test("`lucid cockpit --help` and the `lucid hub --help` alias print the same Cockpit help", async () => {
  const cockpit = await run(["cockpit", "--help"]);
  const hub = await run(["hub", "--help"]);
  expect(cockpit.code).toBe(0);
  expect(cockpit.out).toBe(HUB_HELP);
  expect(hub).toEqual(cockpit);
  expect(HUB_HELP).toContain("lucid cockpit --headless");
  expect(HUB_HELP).toContain("lucid hub ...            the same command (alias");
});

test("with nothing running, both names refuse with the unchanged wire code no_hub", async () => {
  const dir = mkdtempSync(join(tmpdir(), "cockpit-"));
  dirs.push(dir);
  const env = { ...process.env, LUCID_DATA_ROOT: dir };
  const cockpit = await run(["cockpit", "status"], env);
  const hub = await run(["hub", "status"], env);
  expect(cockpit.code).toBe(1);
  expect(JSON.parse(cockpit.err)).toEqual({ error: "no_hub", message: expect.stringContaining("lucid cockpit --headless") });
  expect(hub).toEqual(cockpit);
});

test("`lucid --help` lists cockpit and names hub as its alias", async () => {
  const r = await run(["--help"]);
  expect(r.err).toContain("lucid cockpit [--headless");
  expect(r.err).toContain("  cockpit         Cockpit, the terminal view");
  expect(r.err).toContain("`lucid hub` is the same command (alias)");
});
