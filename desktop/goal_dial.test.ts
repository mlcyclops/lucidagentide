// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/goal_dial.test.ts - P-GOAL.DIAL2 (ADR-0866)

import { expect, test } from "bun:test";
import { DIAL_TYPES, loopVerdict } from "./exec_policy.ts";
import { DIAL_DEFAULT, dialRow, ROW_TIER } from "./goal_dial.ts";

test("a goal nobody set up can write, look things up and delegate, and deletes nothing", () => {
  const runs = Object.fromEntries(DIAL_TYPES.filter((r) => r !== "shell").map((r) => [r, loopVerdict(DIAL_DEFAULT[r], ROW_TIER[r as keyof typeof ROW_TIER])]));
  expect(runs).toEqual({ edit: "auto", delete: "block", "web-fetch": "auto", "web-search": "auto", subagent: "auto" });
  expect(DIAL_DEFAULT.shell).toBe("T0");
});

test("an edit that removes a file is a delete, however it is asked about", () => {
  expect(dialRow("edit")).toBe("edit");
  expect(dialRow("edit", "Delete src/a.ts")).toBe("delete");
  expect(dialRow("edit", "", { path: "a.ts", op: "delete" })).toBe("delete");
  expect(dialRow("edit", "", { edits: [{ op: "replace" }, { op: "delete" }] })).toBe("delete");
  expect(dialRow("edit", "", { input: "*** Begin Patch\n*** Delete File: a.ts\n*** End Patch" })).toBe("delete");
  expect(dialRow("edit", "", { input: "[a.ts#1a2b]\nREM\n" })).toBe("delete");
  expect(dialRow("edit", "", { input: "*** Begin Patch\n*** Update File: a.bat\n+REM a note\n*** End Patch" })).toBe("edit");
  expect(dialRow("write", "", { path: "Delete me.txt", content: '{"op":"delete"}' })).toBe("edit");
});

test("reading and tools no row covers are not the dial's", () => {
  for (const tool of ["read", "grep", "mcp__x_do", "bash", "toString"]) expect([tool, dialRow(tool)]).toEqual([tool, null]);
});
