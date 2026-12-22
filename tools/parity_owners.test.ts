// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { check, isUi, loadSources, parseDocs } from "./parity_owners.ts";

test("prose in comments and strings is not UI; electron import and DOM code are", () => {
  expect(isUi('// opens the result window. then\nconst p = "word/document.xml";')).toBe(false);
  expect(isUi("const re = /=\"([^\"]*)\"/;\nread(\"word/document.xml\");")).toBe(false);
  expect(isUi("import { app } from \"electron\";")).toBe(true);
  expect(isUi("const el = document.createElement('div');")).toBe(true);
});

test("a module matched by two plan units, a harness import and an unmapped import are reported", () => {
  const plan = "## U\n| Unit | Source | Target |\n| --- | --- | --- |\n| A | `x_*` | a |\n| B | `x_one.ts` | b |\n";
  const modules = "## Module table\n### lucid-base\n| `core.ts` | 1 | 0 | none | - | - |\n";
  const src = new Map([["x_one", ""], ["core", 'import "../harness/gate.ts"; import "./loose.ts";'], ["loose", ""]]);
  expect(check(parseDocs(modules, plan), src)).toEqual([
    "x_one.ts: 2 owners (plan: A; plan: B)",
    "core.ts: crate row in lucid-base imports the harness or omp (ADR-R001 item 1)",
    "core.ts: crate row in lucid-base imports loose.ts, which is in no crate",
    "loose.ts: no owner",
  ]);
});

test("docs/parity gives every desktop module exactly one owner", () => {
  const root = join(import.meta.dir, "..");
  const docs = parseDocs(readFileSync(join(root, "docs/parity/modules.md"), "utf8"), readFileSync(join(root, "docs/parity/plan.md"), "utf8"));
  expect(check(docs, loadSources(join(root, "desktop")))).toEqual([]);
});
