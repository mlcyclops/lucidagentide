// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// sandbox.json is what the TypeScript sandbox builds today. The Rust differential test of native/crates/lucid-cli
// reads that file, so a change to harness/runs/sandbox_exec.ts without a new export must fail here.
// Linux only: the layout with links lies under /tmp, which has another real path elsewhere.
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { sandboxGolden } from "./sandbox_export.ts";

test.skipIf(process.platform !== "linux")("sandbox.json equals what sandbox_export.ts builds from the TypeScript today", async () => {
  const built = await sandboxGolden();
  const onDisk = readFileSync(join(import.meta.dir, "sandbox.json"), "utf8");
  // Compared by a boolean first: a mismatch would print two files of a megabyte.
  expect(built === onDisk).toBe(true);
  const golden = JSON.parse(built) as { plans: unknown[]; decisions: unknown[]; linked: unknown[]; covered: unknown[]; files: unknown[] };
  expect(golden.plans.length).toBe(11);
  expect(golden.decisions.length).toBe(1612);
  expect(golden.linked.length).toBe(28);
  expect(golden.covered.length).toBe(45);
  expect(golden.files.length).toBe(10);
});
