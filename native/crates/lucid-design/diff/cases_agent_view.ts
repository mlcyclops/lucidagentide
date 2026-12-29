// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// The manifest of the full document and of variants that reach every box and rounding branch.
import { buildAgentManifest } from "../../../../harness/creator/design/agent_view.ts";
import { validateDoc } from "../../../../harness/creator/design/doc.ts";
import { rich } from "./cases_doc.ts";

type Doc = Record<string, any>;

const variants: ((d: Doc) => void)[] = [
  () => {},
  (d) => { d.layers.a_raster.meta = { source: "user", label: "", area: 2.5 }; d.layers.a_raster.x = -0.125; d.layers.a_raster.y = 0.125; d.layers.a_raster.opacity = 0.125; },
  (d) => { d.layers.c_child.meta = { source: "import", label: "x" }; d.layers.c_child.rotation = 45; d.layers.c_child.anchorX = 50; d.layers.b_group.x = 1.005; d.layers.b_group.scale = 0; },
  (d) => { d.layers.d_vector.meta = { source: "agent", labelSource: "user", label: "l", depth: 0.005 }; d.layers.d_vector.shapes = []; },
  (d) => { d.layers.d_vector.shapes = [d.layers.d_vector.shapes[3]]; const t = d.layers.d_vector.shapes[0]; t.text.content = "a😀é"; t.rect = { x: 10, y: 20, w: 1, h: 1 }; t.paint.stroke = "#000"; t.paint.stroke = "#000000"; t.paint.strokeWidth = 3; },
  (d) => { d.layers.d_vector.shapes = [d.layers.d_vector.shapes[3]]; },
  (d) => { d.layers.d_vector.shapes = [{ ...d.layers.d_vector.shapes[0], d: [] }]; },
  (d) => { d.layers.d_vector.shapes = [d.layers.d_vector.shapes[0]]; d.layers.d_vector.shapes[0].transform = [0, 2, -2, 0, 7, -3]; },
  (d) => { d.layers.b_group.children = []; delete d.layers.c_child; delete d.layers.d_vector; d.timeline.tracks.pop(); },
];

export default function cases(): unknown[] {
  return variants.map((change) => {
    const raw = JSON.parse(JSON.stringify(rich));
    change(raw);
    const v = validateDoc(raw);
    if (!v.ok) throw new Error(v.error);
    return { raw, manifest: buildAgentManifest(v.doc) };
  });
}
