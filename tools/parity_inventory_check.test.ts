// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from "bun:test";
import { join } from "node:path";
import { checkInventory, HEADER } from "./parity_inventory_check";

const root = join(import.meta.dir, "..");
const doc = (rows: string[], intro = "") =>
  `# t\n\n${intro}\n\n## SHELL (${rows.length} rows)\n\n${HEADER}\n|---|---|---|---|---|---|---|---|\n${rows.join("\n")}\n`;
const good = "| SHELL-001 | Splash window while the engine boots | View, launch the app, `desktop/main.ts:10-20` | | missing | no | no | no |";

test("a well-formed inventory passes", () => {
  expect(checkInventory(doc([good]), root).errors).toEqual([]);
});

test("deferred rows need a numbered ADR-R and may have no Rust equivalent", () => {
  const check = (status: string) => {
    const row = `| SHELL-001 | Splash window while the engine boots | View, launch the app, \`desktop/main.ts:10-20\` | | ${status} | no | no | no |`;
    return checkInventory(doc([row]), root).errors;
  };
  expect(check("deferred (ADR-R004)")).toEqual([]);
  for (const status of ["deferred", "deferred (later)", "deferred (owner 2026-12-22)", "deferred (ADR-R pending)"])
    expect(check(status)).toEqual(["SHELL: SHELL-001: deferred needs a numbered ADR-R reference"]);
});

test("kept rows need a numbered ADR-R, may have no Rust equivalent, are never yes on an OS and count on their own", () => {
  const check = (status: string, os = "no") => {
    const row = `| SHELL-001 | Splash window while the engine boots | View, launch the app, \`desktop/main.ts:10-20\` | | ${status} | ${os} | no | no |`;
    return checkInventory(doc([row]), root);
  };
  expect(check("kept (ADR-R010)").errors).toEqual([]);
  expect(check("kept (ADR-R010)").totals).toBe("Rows: 1. Parity: 0. Partial: 0. Missing: 0. Retired: 0. Kept: 1.");
  for (const status of ["kept", "kept (owner 2026-12-23)", "kept (ADR-R pending)"])
    expect(check(status).errors).toEqual(["SHELL: SHELL-001: kept needs a numbered ADR-R reference"]);
  expect(check("kept (ADR-R010)", "yes").errors).toEqual(["SHELL: SHELL-001: a kept row cannot be yes on an OS"]);
});

test("bad rows are reported", () => {
  const bad = [
    good,
    good, // duplicate id
    "| SHELL-003 | Tray icon menu with Quit | Menu, right-click the tray icon, `desktop/no_such_file.ts:3` | | missing | no | no | no |",
    "| SHELL-004 | Holder keeps sessions alive | Background, quit and relaunch, `desktop/main.ts:30` | | parity | yes | maybe | yes |",
    "| SHELL-005 | Window title shows the session | View, open a session, `desktop/main.ts:99999` | | done | no | no | no |",
    "| SHELL-006 | Window remembers its size | Background, resize then relaunch, `desktop/main.ts:40` | | missing | yes | no | no |",
    "| SHELL-007 | Zoom with Ctrl and plus | Shortcut, Ctrl+plus, `desktop/main.ts:50` | `native/lucid-holder/src/main.rs:1` | partial | no | no | no |",
  ];
  const e = checkInventory(doc(bad), root).errors.join("\n");
  for (const want of ["duplicate id", "no such file", "filled for parity", 'OS value "maybe"', 'status "done"', "has only", "cannot be yes", "must say what is missing"])
    expect(e).toContain(want);
});

const hrow = (id: string, loc: string) =>
  `| ${id} | Blocks a prompt the scanner cannot check | Background, send a prompt, ${loc}; test: no test | | missing | no | no | no |`;
const hdoc = (parts: [string, string[]][]) =>
  `# t\n\n${parts.map(([f, rows]) => `## HARNESS ${f} (${rows.length} rows)\n\n${HEADER}\n|---|---|---|---|---|---|---|---|\n${rows.join("\n")}\n`).join("\n")}`;
const gate = "`harness/contracts.ts:1`";

test("HARNESS rows are grouped by folder, cite harness/, and number once across folders", () => {
  const ok = checkInventory(hdoc([["security", [hrow("HARNESS-001", gate)]], ["hooks", [hrow("HARNESS-002", gate)]]]), root);
  expect(ok.errors).toEqual([]);
  expect(ok.perArea).toEqual([["HARNESS security", 1], ["HARNESS hooks", 1]]);
  const e = checkInventory(
    hdoc([["security", [hrow("HARNESS-002", gate)]], ["hooks", [hrow("HARNESS-002", gate), hrow("HARNESS-003", "`desktop/main.ts:1`")]], ["hooks", []]]),
    root,
  ).errors.join("\n");
  for (const want of ["HARNESS-002: duplicate id", "HARNESS hooks: duplicate section", "HARNESS-003: location needs a `harness/<file>:<line>` reference"])
    expect(e).toContain(want);
});

test("a stored totals line is refused", () => {
  expect(checkInventory(doc([good], "Rows: 1. Parity: 0. Partial: 0. Missing: 1. Retired: 0."), root).errors).toEqual([
    "remove the stored totals line: this check counts the rows",
  ]);
});

test("the real docs/parity/inventory.md passes", async () => {
  const text = await Bun.file(join(root, "docs/parity/inventory.md")).text();
  expect(checkInventory(text, root).errors).toEqual([]);
});
