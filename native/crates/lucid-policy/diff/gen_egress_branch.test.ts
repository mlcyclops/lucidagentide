// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// tests/fixtures/egress_branch.json is what gen_egress_branch.ts writes from the TypeScript of this checkout. When the
// TypeScript's decision for a case changes, this fails until the file is written again, and tests/diff_egress_branch.rs
// then sees the new decision.
import { expect, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const here = import.meta.dir;

test.skipIf(process.platform !== "linux")(
  "egress_branch.json is what gen_egress_branch.ts writes today",
  () => {
    const folder = mkdtempSync(join(tmpdir(), "lucid-egress-test-"));
    try {
      const out = join(folder, "egress_branch.json");
      const run = spawnSync(process.execPath, [join(here, "gen_egress_branch.ts"), out]);
      expect(run.stderr.toString()).toBe("");
      expect(run.status).toBe(0);
      // Compared as one yes or no: a difference in a large file is not printed.
      const kept = readFileSync(join(here, "..", "tests", "fixtures", "egress_branch.json"));
      expect(readFileSync(out).equals(kept)).toBe(true);
    } finally {
      rmSync(folder, { recursive: true, force: true });
    }
  },
  120_000,
);
