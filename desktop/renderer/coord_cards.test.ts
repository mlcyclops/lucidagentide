// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-COORD.1 (ADR-0785): the coordinator UI's pure builders. What matters: the depth picker offers exactly the engine's
// range with the stored value selected, the row (inside the Subagents card) keeps one swappable host, loading is not a
// failure and a failed load offers no picker, and the fleet badge and its tip carry the coordinator and the depth.

import { expect, test } from "bun:test";
import { coordBadgeText, coordBadgeTip, coordDepthOptions, coordDepthRowHtml } from "./coord_cards.ts";
import { resolveSettingsTarget, searchSettings } from "./settings_nav.ts";

const view = { maxDepth: 3, min: 1, max: 8, default: 4, off: null };

test("the depth picker offers the engine's whole range with exactly the stored depth selected", () => {
  const html = coordDepthOptions(view);
  expect([...html.matchAll(/<option value="(\d+)"/g)].map((m) => Number(m[1]))).toEqual([1, 2, 3, 4, 5, 6, 7, 8]);
  expect([...html.matchAll(/<option value="(\d+)" selected>/g)].map((m) => Number(m[1]))).toEqual([3]);
  expect([...coordDepthOptions({ ...view, min: 2, max: 5, maxDepth: 5 }).matchAll(/<option value="(\d+)"( selected)?>/g)].map((m) => [Number(m[1]), !!m[2]]))
    .toEqual([[2, false], [3, false], [4, false], [5, true]]);
});

test("the row is one swappable host, is not a card of its own, and locks while saving", () => {
  const row = coordDepthRowHtml(view, false);
  expect(row.match(/data-coord-host/g)?.length).toBe(1);
  expect(row).not.toContain("data-sec=");
  expect(row).not.toContain("data-setcard=");
  expect(coordDepthRowHtml(view, true)).toMatch(/data-coord-depth[^>]*disabled/);
  expect(row).not.toMatch(/data-coord-depth[^>]*disabled/);
});

test("loading shows a skeleton, a failed load offers no picker, and both keep the host for the next hydrate", () => {
  const loading = coordDepthRowHtml(undefined, false);
  expect(loading).toContain("set-skel");
  expect(loading).not.toContain("danger");
  const failed = coordDepthRowHtml(null, false);
  expect(failed).not.toContain("data-coord-depth");
  expect(failed).toContain("danger");
  for (const html of [loading, failed]) expect(html).toContain("data-coord-host");
});

test("when the org turned coordinator agents off, the row's note carries its reason (escaped) in place of the explainer", () => {
  const reason = "Coordinator agents is turned off by <Acme> (FeatureCoordinator).";
  const off = coordDepthRowHtml({ ...view, off: reason }, false);
  expect(off.match(/data-coord-host/g)?.length).toBe(1);
  expect(off).toContain("data-coord-off");
  expect(off).toContain("&lt;Acme&gt;");
  expect(off).not.toContain("<Acme>");
  expect(off.match(/class="set-note/g)?.length).toBe(1); // the existing note slot, not a second note
  expect(coordDepthRowHtml(view, false)).not.toContain("data-coord-off");
});

test("search and the deep link land on the Subagents card, in Models & providers", () => {
  expect(searchSettings("nesting depth").map((s) => s.sec)).toEqual(["subagents"]);
  expect(searchSettings("coordinator").map((s) => s.sec)).toContain("subagents");
  expect(resolveSettingsTarget("subagents")).toEqual({ cat: "models", sec: "subagents" });
});

test("the fleet badge and its tip carry the coordinator and the depth", () => {
  const lane = { parent: "lane-0000000a", parentName: "planner", depth: 2 };
  const text = coordBadgeText(lane);
  expect(text).toContain("planner");
  expect(text).toMatch(/\b2\b/);
  expect(text).not.toContain("\n"); // one line: the card ellipsizes it, never wraps it
  const tip = coordBadgeTip(lane);
  for (const part of ["planner", "lane-0000000a"]) expect(tip).toContain(part);
  expect(tip).toMatch(/\b2\b/);
  const master = { parent: "master", parentName: "main session", depth: 1 };
  expect(coordBadgeText(master)).toContain("main session");
  expect(coordBadgeTip(master)).toMatch(/\b1\b/);
  expect(coordBadgeText({ ...lane, depth: 4 })).not.toBe(text); // the depth is live, not fixed text
});
