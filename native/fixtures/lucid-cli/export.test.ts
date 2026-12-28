// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The files the Rust tests compare with are what export.ts writes from the TypeScript of this checkout. When the
// TypeScript's decision for a case changes, this fails until the files are written again, and the Rust test then sees
// the new decision.
import { expect, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const here = import.meta.dir;
const policy = join(here, "..", "..", "crates", "lucid-cli", "policy");

// Linux only: the files hold what the TypeScript decides there (the app's folder under ~/.config, Linux signal names).
test.skipIf(process.platform !== "linux")(
  "the checked-in files are what export.ts writes today",
  () => {
    const out = mkdtempSync(join(tmpdir(), "lucid-cli-export-test-"));
    try {
      const run = spawnSync(process.execPath, [join(here, "export.ts")], { env: { ...process.env, LUCID_CLI_EXPORT_OUT: out } });
      expect(run.stderr.toString()).toBe("");
      expect(run.status).toBe(0);
      const files = readdirSync(out);
      expect(files).toContain("looser.json");
      // Compared as one yes or no each: a difference in a large file is not printed.
      const old = files.filter((f) => {
        const kept = join(f === "appended.txt" || f === "master.txt" ? policy : here, f);
        return !readFileSync(join(out, f)).equals(readFileSync(kept));
      });
      expect(old).toEqual([]);
    } finally {
      rmSync(out, { recursive: true, force: true });
    }
  },
  120_000,
);
