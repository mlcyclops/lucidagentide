// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// run/ is what export_run.ts writes from the TypeScript launcher of this checkout: no file is stale or edited by hand.
import { expect, test } from "bun:test";
import { mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const read = (dir: string) => Object.fromEntries(readdirSync(dir).sort().map((f) => [f, readFileSync(join(dir, f), "utf8")]));

test.skipIf(process.platform !== "linux")("run/ holds what the exporter writes today", () => {
  const out = mkdtempSync(join(tmpdir(), "lucid-export-run-"));
  try {
    const run = Bun.spawnSync([process.execPath, join(import.meta.dir, "export_run.ts")], { env: { ...process.env, LUCID_EXPORT_RUN_OUT: out } });
    expect(run.stderr.toString()).toBe("");
    expect(run.exitCode).toBe(0);
    expect(read(out)).toEqual(read(join(import.meta.dir, "run")));
  } finally {
    rmSync(out, { recursive: true, force: true });
  }
}, 30_000);
