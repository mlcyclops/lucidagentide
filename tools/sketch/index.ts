// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// tools/sketch/index.ts - LUCID Sketch: a native hand-drawn diagram engine. A small structured spec goes in;
// a deterministic auto-layout, a seeded hand-drawn renderer, a standalone HTML viewer and an Excalidraw export
// come out. No dependencies, nothing fetched at runtime.

export { USAGE, runCli, type CliIo } from "./cli.ts";
export { toExcalidraw, type ExcalidrawElement, type ExcalidrawOptions, type ExcalidrawScene } from "./excalidraw.ts";
export { renderHtml, type HtmlOptions } from "./html.ts";
export {
  layoutSpec, textWidth, wrapText,
  type Dir, type FontMode, type Layout, type LayoutOptions, type PlacedEdge, type PlacedNode, type PlacedZone,
} from "./layout.ts";
export { esc, renderSvg, type RenderOptions } from "./render.ts";
export { flatten, hashString, mulberry32, type Cubic, type Pt } from "./rough.ts";
export {
  LIMITS, PALETTE, normalizeDoc, normalizeSpec, resolveColor, sanitizeId,
  type ArrowMode, type Dash, type Direction, type FillStyle, type LegendEntry, type PaletteEntry, type Route, type Shape,
  type SketchDiagram, type SketchDoc, type SketchEdge, type SketchNode, type SketchSpec, type SketchZone, type Theme,
} from "./spec.ts";
