// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from "bun:test";
import { VIEWS, vizStateError } from "./views_electron.mjs";

test("every Visualize spec names the view and style it must be measured in", () => {
  const viz = VIEWS.filter((v) => v.id.startsWith("viz-"));
  expect(viz.map((v) => [v.id, v.viz])).toEqual([
    ["viz-3d-anime", { view: "3d", style: "anime" }],
    ["viz-3d-professional", { view: "3d", style: "professional" }],
    ["viz-2d", { view: "2d", style: "anime" }],
  ]);
});

test("a remembered 2D Professional state fails the 3D spec instead of being recorded", () => {
  const pro = VIEWS.find((v) => v.id === "viz-3d-professional");
  expect(vizStateError(pro, { view: "2d", style: "professional" })).toMatch(/viz-3d-professional.*view 2d.*3d/);
  expect(vizStateError(pro, { view: "3d", style: "professional" })).toBeNull();
  expect(vizStateError(pro, { view: null, style: null })).not.toBeNull();
});
