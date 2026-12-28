// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The two files the Rust check before a start is compared with are what export.ts writes from the TypeScript of this
// checkout. When the TypeScript's decision for a case changes, this fails until the files are written again, and the
// Rust test then sees the new decision.
import { expect, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const here = import.meta.dir;

// Linux only: the files hold what the TypeScript decides there (the app's folder under ~/.config, Linux signal names).
test.skipIf(process.platform !== "linux")(
  "check.json and preflight_cases.json are what export.ts writes today",
  () => {
    const out = mkdtempSync(join(tmpdir(), "lucid-cli-export-test-"));
    try {
      const run = spawnSync(process.execPath, [join(here, "export.ts")], { env: { ...process.env, LUCID_CLI_EXPORT_OUT: out } });
      expect(run.stderr.toString()).toBe("");
      expect(run.status).toBe(0);
      for (const file of ["check.json", "preflight_cases.json"]) {
        expect(readFileSync(join(out, file), "utf8")).toBe(readFileSync(join(here, file), "utf8"));
      }
    } finally {
      rmSync(out, { recursive: true, force: true });
    }
  },
  120_000,
);
