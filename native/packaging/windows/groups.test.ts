// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";

// The Windows installer test is split over jobs by -Only: a group that no job names would never run.
test("package-rust.yml runs every group of test_installers.ps1 once", () => {
  const script = readFileSync(join(import.meta.dir, "test_installers.ps1"), "utf8");
  const set = script.match(/\[ValidateSet\(([^)]*)\)\] \[string\[\]\] \$Only/)![1]!;
  const groups = [...set.matchAll(/'([^']+)'/g)].map((m) => m[1]!).sort();
  const workflow = Bun.YAML.parse(readFileSync(join(import.meta.dir, "../../../.github/workflows/package-rust.yml"), "utf8")) as any;
  const run: string[] = workflow.jobs["installers-windows"].strategy.matrix.include.flatMap((j: any) => j.only.split(","));
  expect(run.sort()).toEqual(groups);
});
