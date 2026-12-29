// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// Regenerates tests/fixtures/geom_<module>.json from the TS modules.
// Run: bun native/crates/lucid-design/diff/gen_geom.ts
// Shape: { "<fn>": [ { "input": ..., "output": ... } ] }
import { mkdirSync, readdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import type { Case } from "./geom_rand.ts";

const modules = new Set(["path", "fit", "freehand", "mask", "trace"]);
const here = dirname(fileURLToPath(import.meta.url));
const out = join(here, "..", "tests", "fixtures");
mkdirSync(out, { recursive: true });
for (const file of readdirSync(here)) {
  const module = /^cases_([a-z]+)\.ts$/.exec(file)?.[1];
  if (module === undefined || !modules.has(module)) continue;
  const cases = (await import(`./${file}`)).default as () => Record<string, Case[]>;
  writeFileSync(join(out, `geom_${module}.json`), JSON.stringify(cases()) + "\n");
}
