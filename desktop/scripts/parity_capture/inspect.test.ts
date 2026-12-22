// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The inspect reduction and nearest-name ranking are pure: no page, no process. Fabricated trees prove them here; the
// command that gathers a real tree is exercised by the demo.
import { describe, expect, test } from "bun:test";
// @ts-ignore .mjs without types
import { editDistance, nearestNames, reduceTree } from "./inspect.mjs";

describe("editDistance", () => {
  test("counts insert, delete and substitute", () => {
    expect(editDistance("", "")).toBe(0);
    expect(editDistance("abc", "abc")).toBe(0);
    expect(editDistance("abc", "")).toBe(3);
    expect(editDistance("kitten", "sitting")).toBe(3);
    expect(editDistance("save", "saved")).toBe(1);
    expect(editDistance("Save", "save")).toBe(1); // case-sensitive here; nearestNames lower-cases first
  });
});

describe("reduceTree", () => {
  const tree = [
    { role: "button", name: "Save", visible: true, inViewport: true },
    { role: "generic", name: "wrapper", visible: true, inViewport: true }, // dropped: not an inspect role
    { role: "textbox", name: "", visible: true, inViewport: true }, // dropped: no name
    { role: "heading", name: "Settings", visible: true, inViewport: false },
    { role: "link", name: "Docs", visible: false, inViewport: false },
    { role: "image", name: "logo", visible: true, inViewport: true }, // dropped: not an inspect role
  ];
  test("keeps only inspect roles with a name, fixed shape", () => {
    expect(reduceTree(tree)).toEqual([
      { role: "button", name: "Save", visible: true, inViewport: true },
      { role: "heading", name: "Settings", visible: true, inViewport: false },
      { role: "link", name: "Docs", visible: false, inViewport: false },
    ]);
  });
  test("coerces visible and inViewport to booleans", () => {
    const [n] = reduceTree([{ role: "button", name: "X" }]);
    expect(n).toEqual({ role: "button", name: "X", visible: false, inViewport: false });
  });
  test("caps the number of nodes", () => {
    const many = Array.from({ length: 500 }, (_, i) => ({ role: "button", name: `b${i}`, visible: true, inViewport: true }));
    expect(reduceTree(many, { cap: 400 }).length).toBe(400);
    expect(reduceTree(many, { cap: 10 }).length).toBe(10);
  });
});

describe("nearestNames", () => {
  const tree = [
    { role: "button", name: "Save" },
    { role: "button", name: "Save as" },
    { role: "button", name: "Cancel" },
    { role: "button", name: "Save" }, // duplicate: collapses
    { role: "link", name: "Saved items" }, // other role: not a candidate
    { role: "button", name: "Delete" },
  ];
  test("ranks same-role names by distance to the target, nearest first", () => {
    const near = nearestNames(tree, { role: "button", name: "save" }, { k: 3 });
    expect(near[0]).toEqual({ name: "Save", distance: 0 });
    expect(near.map((n) => n.name)).not.toContain("Saved items"); // wrong role
    expect(near.length).toBe(3);
  });
  test("collapses duplicate names to one suggestion", () => {
    const names = nearestNames(tree, { role: "button", name: "Save" }).map((n) => n.name);
    expect(names.filter((n) => n === "Save").length).toBe(1);
  });
  test("ties break by name", () => {
    const t = [{ role: "tab", name: "bbb" }, { role: "tab", name: "aaa" }];
    expect(nearestNames(t, { role: "tab", name: "zzz" }).map((n) => n.name)).toEqual(["aaa", "bbb"]);
  });
  test("returns at most k", () => {
    const many = Array.from({ length: 30 }, (_, i) => ({ role: "button", name: `name-${i}` }));
    expect(nearestNames(many, { role: "button", name: "name-0" }, { k: 10 }).length).toBe(10);
  });
});
