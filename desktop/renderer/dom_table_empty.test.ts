// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/dom_table_empty.test.ts - issue #808: an empty table names what is missing,
// so two empty Security sections never both read a generic "no rows".
import { expect, test } from "bun:test";
import { table } from "./dom";

const cols = [{ key: "a", label: "a" }];

test("empty table shows the caller's section-specific text", () => {
  expect(table(cols, [], undefined, "Nothing quarantined")).toBe(`<div class="empty">Nothing quarantined</div>`);
});

test("empty text is escaped", () => {
  expect(table(cols, [], undefined, "<b>x</b>")).toContain("&lt;b&gt;");
});

test("default empty text is unchanged for other callers", () => {
  expect(table(cols, [])).toBe(`<div class="empty">no rows</div>`);
});
