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

test("a module matched by two plan units, an unmapped import are reported", () => {
  const plan = "## U\n| Unit | Source | Target |\n| --- | --- | --- |\n| A | `x_*` | a |\n| B | `x_one.ts` | b |\n";
  const modules = "## Module table\n### lucid-base\n| `core.ts` | 1 | 0 | none | - | - |\n\n## Moves last: x\n| `engine.ts` | @oh-my-pi |\n";
  const src = new Map([["x_one", ""], ["core", 'import "../harness/gate.ts"; import "./engine.ts"; import "./loose.ts";'], ["engine", ""], ["loose", ""]]);
  expect(check(parseDocs(modules, plan), src)).toEqual([
    "x_one.ts: 2 owners (plan: A; plan: B)",
    "core.ts: crate row in lucid-base imports loose.ts, which is in no crate",
    "loose.ts: no owner",
  ]);
});

test("a harness file is owned by the moves-last list, else by its folder's crate, never by both or neither", () => {
  const modules = [
    "## Module table",
    "### lucid-base",
    "| `harness/twice.ts` | 1 | 0 | none | - | - |",
    "## Moves last: x",
    "| `harness/security/gate.ts` | gate |",
    "| `harness/twice.ts` | gate |",
    "## Harness folders",
    "| `harness/security/` | lucid-base |",
    "| `harness/voice/` | lucid-nope |",
    "| `harness/gone/` | lucid-base |",
    "",
  ].join("\n");
  const src = new Map([["harness/security/gate", ""], ["harness/security/notice", ""], ["harness/twice", ""], ["harness/voice/a", ""], ["harness/new/b", ""]]);
  expect(check(parseDocs(modules, ""), src)).toEqual([
    "harness/twice.ts: 2 owners (lucid-base; moves last)",
    "harness/new/b.ts: no owner",
    "harness/voice/: unknown crate lucid-nope",
    "harness/gone/: covers no file",
  ]);
});

test("docs/parity gives every desktop module and harness file exactly one owner", () => {
  const root = join(import.meta.dir, "..");
  const docs = parseDocs(readFileSync(join(root, "docs/parity/modules.md"), "utf8"), readFileSync(join(root, "docs/parity/plan.md"), "utf8"));
  expect(check(docs, loadSources(root))).toEqual([]);
});
