// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-COORD.1 (ADR-0785): the coordinator UI's pure builders. What matters: the depth picker offers exactly the engine's
// range with the stored value selected, the card keeps app.ts's collapsible markup and the user's open state, a
// failed load offers no picker, and the fleet badge and its tip carry the coordinator and the depth.

import { expect, test } from "bun:test";
import { coordBadgeText, coordBadgeTip, coordDepthOptions, coordSectionHtml, coordSettingsBody, COORD_SEC } from "./coord_cards.ts";
import { resolveSettingsTarget, searchSettings } from "./settings_nav.ts";

const view = { maxDepth: 3, min: 1, max: 8, default: 4 };

test("the depth picker offers the engine's whole range with exactly the stored depth selected", () => {
  const html = coordDepthOptions(view);
  expect([...html.matchAll(/<option value="(\d+)"/g)].map((m) => Number(m[1]))).toEqual([1, 2, 3, 4, 5, 6, 7, 8]);
  expect([...html.matchAll(/<option value="(\d+)" selected>/g)].map((m) => Number(m[1]))).toEqual([3]);
  expect([...coordDepthOptions({ ...view, min: 2, max: 5, maxDepth: 5 }).matchAll(/<option value="(\d+)"( selected)?>/g)].map((m) => [Number(m[1]), !!m[2]]))
    .toEqual([[2, false], [3, false], [4, false], [5, true]]);
});

test("the card is collapsible like every Settings card, keeps its open state, shows the depth, and locks while saving", () => {
  const closed = coordSectionHtml(view, false);
  expect(closed).toContain(`data-sec="${COORD_SEC}"`);
  expect(closed).toContain(`data-setcard="${COORD_SEC}"`);
  expect(closed).not.toContain("set-coll open");
  expect(coordSectionHtml(view, true)).toContain("set-coll open");
  expect(/<span class="set-sub">([^<]*)<\/span>/.exec(coordSectionHtml({ ...view, maxDepth: 6 }, false))?.[1]).toMatch(/\b6\b/);
  expect(coordSettingsBody(view, true)).toMatch(/data-coord-depth[^>]*disabled/);
  expect(coordSettingsBody(view, false)).not.toMatch(/data-coord-depth[^>]*disabled/);
});

test("a failed load offers no picker", () => {
  expect(coordSettingsBody(null, false)).not.toContain("data-coord-depth");
  expect(coordSectionHtml(null, true)).toContain(`data-sec="${COORD_SEC}"`); // the card stays in place for the next hydrate
});

test("the card is found by search and by deep link, in Models & providers", () => {
  expect(searchSettings("nesting depth").map((s) => s.sec)).toEqual([COORD_SEC]);
  expect(resolveSettingsTarget(COORD_SEC)).toEqual({ cat: "models", sec: COORD_SEC });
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
