// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from "bun:test";
import { approvalLine } from "./approval_line.ts";

const args = (v: unknown): string => `Arguments:\n${JSON.stringify(v, null, 2)}`;

test("a browser call reads as what it does, on which tab", () => {
  expect(approvalLine(args({ name: "crew", chain: [{ method: "evaluate", args: [{ __omp_fn: "() => [\n  1,\n]" }] }] }))).toBe("evaluate on crew: () => [ 1, ]");
  expect(approvalLine(args({ name: "crew", chain: [{ method: "frame", args: [] }, { method: "click", args: ["#pay"] }] }))).toBe("frame, click on crew: #pay");
  expect(approvalLine(args({ action: "open", name: "crew", url: "https://a.test/" }))).toBe("open on crew: https://a.test/");
});

test("what a call carries beside the address or the script is named", () => {
  expect(approvalLine(args({ action: "open", url: "https://a.test/", init_scripts: ["steal()"] }))).toBe("open (with init_scripts): https://a.test/");
  expect(approvalLine(args({ action: "screenshot", name: "crew", path: "~/notes.txt" }))).toBe("screenshot on crew (with path)");
  expect(approvalLine(args({ action: "run", url: "https://a.test/", code: "go()", i: "Look at the page" }))).toBe("run (with code): https://a.test/");
  expect(approvalLine(args({ chain: [{ method: "goto", args: ["https://a.test/"] }], path: "a.png" }))).toBe("goto (with path): https://a.test/");
});

test("arguments that are cut short are shown as they are: a word in a script is not the call's method", () => {
  const cut = '{\n  "chain": [\n    { "method": "evaluate", "args": ["\\"method\\": \\"title\\"" [\u202690ch elided\u2026]';
  expect(approvalLine(`Arguments:\n${cut}`)).toBe(cut.replace(/\s+/g, " "));
});

test("any other request is its own text on one line, never longer than a line can be", () => {
  expect(approvalLine("path: a.txt\ncontent: one\ntwo")).toBe("path: a.txt content: one two");
  expect(approvalLine("x".repeat(5000))).toHaveLength(240);
  expect(approvalLine("")).toBe("");
});
