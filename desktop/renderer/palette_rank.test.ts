// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, test } from "bun:test";
import { rankPalette } from "./palette_rank.ts";

const items = [
  { title: "Open Security panel", hint: "panel" },
  { title: "Settings: Theme", hint: "Appearance", keywords: "light and dark/theme/dark/light/color" },
  { title: "Security", hint: "view", keywords: "Findings, quarantine & approvals" },
  { title: "New session" },
  { title: "Settings: Workspace", hint: "Workspace & profile", keywords: "folder/repo/git" },
];
const titles = (q: string) => rankPalette(items, q).map((i) => i.title);

describe("rankPalette (P-SEARCH.1)", () => {
  test("empty query keeps every item in order", () => {
    expect(titles("  ")).toEqual(items.map((i) => i.title));
  });
  test("a prefix outranks a later substring", () => {
    expect(titles("secur").slice(0, 2)).toEqual(["Security", "Open Security panel"]);
  });
  test("an in-order subsequence matches; out of order does not", () => {
    expect(titles("osp")).toContain("Open Security panel");
    expect(titles("pso")).not.toContain("Open Security panel");
  });
  test("keywords and hints are searched", () => {
    expect(titles("quarantine")).toEqual(["Security"]);
    expect(titles("repo")).toEqual(["Settings: Workspace"]);
  });
  test("several words match when each one matches somewhere", () => {
    expect(titles("dark theme")[0]).toBe("Settings: Theme");
    expect(titles("dark zebra")).toEqual([]);
  });
  test("per-word prefixes beat a loose whole-query subsequence", () => {
    // "set the" is only a scattered subsequence of "Settings: Theme" (144) but both words start its words (600);
    // "Reset theater" holds it as a mid-word substring (400).
    expect(rankPalette([{ title: "Reset theater" }, { title: "Settings: Theme" }], "set the")[0]!.title).toBe("Settings: Theme");
  });
  test("equal match kinds go to the shorter title, wherever the word sits", () => {
    const cards = [{ title: "Settings: Vault destinations (Enterprise)" }, { title: "Settings: Credential vault" }];
    expect(rankPalette(cards, "vault")[0]!.title).toBe("Settings: Credential vault");
  });
  test("nothing matching returns nothing", () => {
    expect(titles("zzzq")).toEqual([]);
  });
  test("a late keyword substring outranks a title subsequence (windows hello)", () => {
    const rows = [
      { title: "Help with local logs", hint: "command" },
      { title: "Settings: Personalization", hint: "Appearance", keywords: "accent color/wallpaper/background image/display name/avatar/greeting/windows hello" },
    ];
    expect(rankPalette(rows, "hello").map((r) => r.title)).toEqual(["Settings: Personalization", "Help with local logs"]);
  });
});
