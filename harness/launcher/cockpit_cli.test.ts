// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/launcher/cockpit_cli.test.ts
//
// P-COCKPIT.1 (ADR-0750): the terminal view is `lucid cockpit`, and its old name is retired, not
// aliased, because Lucid Hub is a separate product. `lucid hub` must refuse and point at the new
// command, never fall through to the default gated TUI with "hub" as a prompt.

import { afterEach, expect, test } from "bun:test";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { main } from "./lucid_acp.ts";
import { COCKPIT_HELP } from "./cockpit_cli.ts";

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

test("`lucid cockpit --help` prints the Cockpit help, which never names the retired command", async () => {
  const r = await run(["cockpit", "--help"]);
  expect(r.code).toBe(0);
  expect(r.out).toBe(COCKPIT_HELP);
  expect(COCKPIT_HELP).toContain("lucid cockpit --headless");
  expect(COCKPIT_HELP).not.toMatch(/lucid hub|\bhub\b/i);
});

test("`lucid hub` refuses with a pointer to `lucid cockpit` and starts nothing", async () => {
  for (const argv of [["hub"], ["hub", "status"], ["hub", "--help"]]) {
    const r = await run(argv);
    expect(r.code).toBe(2);
    expect(r.out).toBe("");
    expect(r.err).toContain("`lucid cockpit`");
  }
});

test("with nothing running, `lucid cockpit status` refuses with the error code no_cockpit", async () => {
  const dir = mkdtempSync(join(tmpdir(), "cockpit-"));
  dirs.push(dir);
  const r = await run(["cockpit", "status"], { ...process.env, LUCID_DATA_ROOT: dir });
  expect(r.code).toBe(1);
  expect(JSON.parse(r.err)).toEqual({ error: "no_cockpit", message: expect.stringContaining("lucid cockpit --headless") });
});

test("`lucid --help` lists cockpit and no hub subcommand", async () => {
  const r = await run(["--help"]);
  expect(r.err).toContain("lucid cockpit [--headless");
  expect(r.err).toMatch(/^  cockpit +Cockpit, the terminal view/m);
  expect(r.err).not.toMatch(/^  hub /m);
  expect(r.err).not.toContain("lucid hub");
});
