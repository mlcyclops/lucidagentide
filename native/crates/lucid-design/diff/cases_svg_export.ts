// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
import { createDoc } from "../../../../harness/creator/design/doc.ts";
import { exportSvg, type SvgExportOptions } from "../../../../harness/creator/design/svg_export.ts";
import type { DesignDoc, Layer, VShape } from "../../../../harness/creator/design/types.ts";

const base = { visible: true, locked: false, opacity: 1, blend: "normal" as const, x: 0, y: 0, scale: 1, rotation: 0, anchorX: 0, anchorY: 0 };

function doc(): DesignDoc {
  const d = createDoc("svg", 640, 480, "rgba(10, 20, 30, 0.5)");
  d.id = "doc_svg";
  const shapes: VShape[] = [
    { id: "p", kind: "path", d: [{ c: "M", x: 0.00049, y: -0.0004 }, { c: "C", x1: 1.0005, y1: 2.5, x2: 1e7 / 3, y2: -7.125, x: 100, y: 0.1 + 0.2 }, { c: "Q", x1: 3, y1: 4, x: 5, y: 6 }, { c: "Z" }], paint: { fill: "#ABCDEF", stroke: "#11223344", strokeWidth: 0.3333333, opacity: 0.123456, lineCap: "square", lineJoin: "bevel" } },
    { id: "r", kind: "rect", rect: { x: -1.5, y: 2.0005, w: 30, h: 0 }, rx: 0, paint: { fill: null, stroke: null, strokeWidth: 3, opacity: 1 }, transform: [1, 0, 0, 1, 0, 0] },
    { id: "e", kind: "ellipse", rect: { x: 1.1, y: 2.2, w: 3.3, h: 4.4 }, paint: { fill: "#ff0000", stroke: null, strokeWidth: 0, opacity: 0 }, transform: [0.5, 0.25, -0.25, 0.5, 10.1234567, -3] },
    { id: "t", kind: "text", rect: { x: 4, y: 5, w: 0, h: 0 }, text: { content: "a:b (c) <&\"'> 猫 😀", size: 13.75, family: "monospace" }, paint: { fill: "#000000", stroke: "#ffffff", strokeWidth: 1, opacity: 1 } },
  ];
  const layers: Layer[] = [
    { ...base, id: "vec", name: "v", kind: "vector", shapes, x: 12.3456789, y: -4, rotation: 33.3, scale: 1.25, anchorX: 10, anchorY: 20.5, opacity: 0.75, blend: "color-dodge" },
    { ...base, id: "img", name: "i", kind: "raster", width: 16, height: 9, rotation: 90, parentId: "grp" },
    { ...base, id: "moving", name: "m", kind: "raster", width: 4, height: 4, anchorX: 2, anchorY: 2, parentId: "grp" },
    { ...base, id: "grp", name: "g", kind: "group", children: ["img", "moving"], scale: 0.5 },
  ];
  for (const l of layers) d.layers[l.id] = l;
  d.order = ["grp", "vec"];
  d.timeline = {
    fps: 12, durationMs: 1500, loop: false,
    tracks: [
      { layerId: "moving", prop: "x", keys: [{ t: 0, v: 0, ease: "linear" }, { t: 1500, v: 90, ease: "linear" }] },
      { layerId: "moving", prop: "rotation", keys: [{ t: 0, v: 0, ease: "ease-in-out" }, { t: 700, v: 180, ease: { cubic: [0.1, 0.9, 0.3, 1] } }, { t: 1500, v: 360, ease: "hold" }] },
      { layerId: "vec", prop: "opacity", keys: [{ t: 100, v: 1, ease: "hold" }, { t: 800, v: 0.25, ease: "ease-out" }, { t: 1400, v: 0.9, ease: "ease" }] },
      { layerId: "vec", prop: "scale", keys: [{ t: 0, v: 1, ease: "ease-in" }, { t: 1000, v: 2.5, ease: "linear" }] },
    ],
  };
  return d;
}

export default function cases(): unknown {
  const d = doc();
  const href = "data:image/png;base64,iVBORw0KGgo=";
  const options: Omit<SvgExportOptions, "rasterHref">[] = [
    { animate: false }, { animate: true }, { animate: true, precision: 0, idPrefix: "Z_-" }, { animate: false, precision: 6 },
  ];
  const out = options.map((o) => ({ animate: o.animate, precision: o.precision ?? null, prefix: o.idPrefix ?? null, svg: exportSvg(d, { ...o, rasterHref: () => href }) }));
  return { doc: JSON.parse(JSON.stringify(d)), href, out };
}
