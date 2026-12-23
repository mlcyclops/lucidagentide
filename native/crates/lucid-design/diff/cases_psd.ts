// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// The PSD writer holds no platform compressor: the bytes must match exactly.
import { createDoc } from "../../../../harness/creator/design/doc.ts";
import { writePsd } from "../../../../harness/creator/design/psd.ts";
import { BLEND_MODES, type DesignDoc, type Layer, type RasterData } from "../../../../harness/creator/design/types.ts";
import { hex, noise, raster } from "./export_util.ts";

const base = { visible: true, locked: false, opacity: 1, blend: "normal" as const, x: 0, y: 0, scale: 1, rotation: 0, anchorX: 0, anchorY: 0 };

export default function cases(): unknown {
  const doc: DesignDoc = createDoc("psd", 21, 13, null);
  doc.id = "doc_psd";
  const names = ["Café 猫", "  spaced  ", "emoji 😀 pair", "x".repeat(198) + "😀", "", "tab\u0009bidi‮end", "paren (1)", "ü".repeat(130)];
  const rasters: Record<string, RasterData> = {};
  const add = (l: Layer, r?: RasterData, top = true): void => {
    doc.layers[l.id] = l;
    if (top) doc.order.push(l.id);
    if (r) rasters[l.id] = r;
  };
  BLEND_MODES.forEach((blend, i) => {
    const r = noise(3 + (i % 4), 2 + (i % 3), 100 + i);
    add({ ...base, id: `b${i}`, name: names[i % names.length]!, kind: "raster", width: r.width, height: r.height, blend, opacity: i / 15, visible: i % 3 !== 0, x: i * 1.5 - 4, y: 2.5 - i }, r);
  });
  add({ ...base, id: "g", name: "group", kind: "group", opacity: 0.6, children: ["a", "h"] });
  add({ ...base, id: "a", name: "in group", kind: "raster", width: 140, height: 1, parentId: "g", opacity: 0.5 }, noise(140, 1, 9, "opaque"), false);
  add({ ...base, id: "h", name: "hidden in group", kind: "raster", width: 1, height: 1, parentId: "g", visible: false }, noise(1, 1, 4), false);
  const flat = { width: 130, height: 3, rgba: new Uint8ClampedArray(130 * 3 * 4).fill(9) };
  add({ ...base, id: "f", name: "flat", kind: "raster", width: 130, height: 3 }, flat);
  add({ ...base, id: "none", name: "no pixels", kind: "vector", shapes: [] });
  const composite = noise(21, 13, 77);
  const json = JSON.parse(JSON.stringify(doc));
  const out = [false, true].map((psb) => hex(writePsd(doc, (id) => rasters[id] ?? null, { psb, composite })));
  return { doc: json, rasters: Object.fromEntries(Object.entries(rasters).map(([k, v]) => [k, raster(v)])), composite: raster(composite), psd: out[0], psb: out[1] };
}
