// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Shared by the diff/cases_<module>.ts generators: record {in, out} pairs and write one fixture per module.

import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";

export const desktop = (name: string) => join(import.meta.dir, "..", "..", "..", "..", "desktop", `${name}.ts`);

// A lone surrogate becomes U+FFFD, as in the Rust port: serde_json cannot read one.
const wellFormed = (_: string, v: unknown) => (typeof v === "string" ? v.toWellFormed() : v);
const json = (x: unknown) => JSON.parse(JSON.stringify(x === undefined ? null : x, wellFormed));
export const rec = (i: unknown, o: unknown) => ({ in: json(i), out: json(o) });

export function emit(module: string, sections: Record<string, unknown[]>): void {
  const dest = resolve(import.meta.dir, "..", "tests", "fixtures", `diff_${module}.json`);
  mkdirSync(dirname(dest), { recursive: true });
  // em/en dashes are written as JSON escapes so no dash character appears in the repo
  // One record per line keeps the file small and a diff readable.
  const body = Object.entries(sections).map(([k, records]) => `${JSON.stringify(k)}: [\n${records.map((r) => JSON.stringify(r)).join(",\n")}\n]`);
  const text = `{\n${body.join(",\n")}\n}`.replace(/[\u2013\u2014]/g, (c) => `\\u${c.charCodeAt(0).toString(16)}`);
  writeFileSync(dest, `${text}\n`);
  console.log("wrote", dest, Object.entries(sections).map(([k, v]) => `${k}=${v.length}`).join(" "));
}
