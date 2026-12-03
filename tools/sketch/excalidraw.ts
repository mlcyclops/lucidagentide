// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// tools/sketch/excalidraw.ts - toExcalidraw(spec): the same layout as a `.excalidraw` scene, so a user who wants to
// keep editing a diagram by hand can open it in Excalidraw. One shape element per node, one arrow per edge with
// both ends bound to the shapes, bound text for labels. Deterministic: ids, seeds and timestamps are derived from
// the spec, never from the clock.

import { layoutSpec, textWidth, type FontMode } from "./layout.ts";
import { hashString, type Pt } from "./rough.ts";
import type { Direction, FillStyle, Shape, SketchSpec, Theme } from "./spec.ts";

export interface ExcalidrawOptions {
  font?: FontMode;
  direction?: Direction;
  /** Scene background and text colors; light unless "dark". */
  theme?: Theme;
}

export type ExcalidrawElement = Record<string, unknown>;

export interface ExcalidrawScene {
  type: "excalidraw";
  version: 2;
  source: string;
  elements: ExcalidrawElement[];
  appState: { gridSize: null; viewBackgroundColor: string };
  files: Record<string, never>;
}

const SHAPE_TYPE: Record<Shape, string> = { rect: "rectangle", cylinder: "rectangle", note: "rectangle", ellipse: "ellipse", diamond: "diamond" };
const FILL: Record<FillStyle, string> = { soft: "solid", hachure: "hachure", cross: "cross-hatch" };
const FONT_SIZE = 16;
const LINE_HEIGHT = 1.25;

const round = (n: number): number => Math.round(n * 100) / 100;
const seedOf = (id: string): number => hashString(id) % 2147483647;

function rgb(hex: string): [number, number, number] {
  return [parseInt(hex.slice(1, 3), 16), parseInt(hex.slice(3, 5), 16), parseInt(hex.slice(5, 7), 16)];
}

/** `hex` blended over `over` by `t` (0 = all `over`, 1 = all `hex`): a pastel fill without alpha. */
function mix(hex: string, over: string, t: number): string {
  const a = rgb(hex);
  const b = rgb(over);
  return `#${[0, 1, 2].map((i) => Math.round(b[i]! + (a[i]! - b[i]!) * t).toString(16).padStart(2, "0")).join("")}`;
}

/** Drop interior points that lie on the line between their neighbors. */
function simplify(pts: readonly Pt[]): Pt[] {
  const out: Pt[] = [];
  for (const p of pts) {
    const a = out[out.length - 2];
    const b = out[out.length - 1];
    if (b && Math.hypot(p.x - b.x, p.y - b.y) < 0.5) continue;
    if (a && b && Math.abs((b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x)) < 0.5) {
      out[out.length - 1] = p;
      continue;
    }
    out.push(p);
  }
  return out;
}

export function toExcalidraw(spec: SketchSpec, opts: ExcalidrawOptions = {}): ExcalidrawScene {
  const font: FontMode = opts.font === "clean" ? "clean" : "hand";
  const dark = opts.theme === "dark";
  const bg = dark ? "#1e1e1e" : "#ffffff";
  const ink = dark ? "#e6e6e6" : "#1e1e1e";
  const L = layoutSpec(spec, { font, direction: opts.direction });
  const elements: ExcalidrawElement[] = [];
  const stroke = (hex: string): string => (dark && hex === "#171717" ? "#d9d9d9" : hex);

  const make = (id: string, type: string, x: number, y: number, w: number, h: number, extra: ExcalidrawElement): ExcalidrawElement => ({
    id,
    type,
    x: round(x),
    y: round(y),
    width: round(w),
    height: round(h),
    angle: 0,
    strokeColor: ink,
    backgroundColor: "transparent",
    fillStyle: "solid",
    strokeWidth: 2,
    strokeStyle: "solid",
    roughness: 1,
    opacity: 100,
    groupIds: [],
    frameId: null,
    roundness: null,
    seed: seedOf(id),
    version: 1,
    versionNonce: seedOf(`${id}#n`),
    isDeleted: false,
    boundElements: null,
    updated: 1,
    link: null,
    locked: false,
    ...extra,
  });

  const textEl = (id: string, x: number, y: number, content: string, size: number, color: string, extra: ExcalidrawElement): ExcalidrawElement => {
    const lines = content.split("\n");
    const w = Math.max(...lines.map((l) => textWidth(l, size, font)));
    return make(id, "text", x, y, w, lines.length * size * LINE_HEIGHT, {
      strokeColor: color,
      text: content,
      originalText: content,
      fontSize: size,
      fontFamily: 1,
      textAlign: "left",
      verticalAlign: "top",
      containerId: null,
      lineHeight: LINE_HEIGHT,
      autoResize: true,
      ...extra,
    });
  };

  // zones first so everything else draws over them
  for (const z of L.zones) {
    const x = z.x + L.ox;
    const y = z.y + L.oy;
    const c = stroke(z.zone.color);
    elements.push(make(`z-${z.id}`, "rectangle", x, y, z.w, z.h, {
      strokeColor: c,
      backgroundColor: mix(z.zone.color, bg, 0.08),
      strokeStyle: "dashed",
      strokeWidth: 1,
      opacity: 80,
      roundness: { type: 3 },
    }));
    elements.push(textEl(`zt-${z.id}`, x + 16, y + 12, z.zone.label.toUpperCase(), 14, c, {}));
  }

  // arrows reference shapes by id, so collect which arrows touch each node before building the shapes
  const arrowsOf = new Map<string, ExcalidrawElement[]>();
  for (const pe of L.edges) {
    const ref = { id: `e-${pe.id}`, type: "arrow" };
    for (const nodeId of [pe.from, pe.to]) arrowsOf.set(nodeId, [...(arrowsOf.get(nodeId) ?? []), ref]);
  }

  for (const pn of L.nodes) {
    const n = pn.node;
    const c = stroke(n.color);
    const x = pn.x + L.ox;
    const y = pn.y + L.oy;
    const label = [n.step !== null ? `${n.step}. ${n.title}` : n.title, n.subtitle].filter(Boolean).join("\n");
    elements.push(make(`n-${n.id}`, SHAPE_TYPE[n.shape], x, y, pn.w, pn.h, {
      strokeColor: c,
      backgroundColor: mix(n.color, bg, n.shape === "note" ? 0.3 : 0.14),
      fillStyle: FILL[n.fill],
      roundness: n.shape === "ellipse" ? null : { type: n.shape === "diamond" ? 2 : 3 },
      boundElements: [{ id: `nt-${n.id}`, type: "text" }, ...(arrowsOf.get(n.id) ?? [])],
    }));
    const lines = label.split("\n");
    const tw = Math.max(...lines.map((l) => textWidth(l, FONT_SIZE, font)));
    const th = lines.length * FONT_SIZE * LINE_HEIGHT;
    elements.push(textEl(`nt-${n.id}`, pn.cx + L.ox - tw / 2, pn.cy + L.oy - th / 2, label, FONT_SIZE, ink, {
      textAlign: "center",
      verticalAlign: "middle",
      containerId: `n-${n.id}`,
    }));
  }

  for (const pe of L.edges) {
    const e = pe.edge;
    const pts = simplify(pe.pts.map((p) => ({ x: p.x + L.ox, y: p.y + L.oy })));
    const o = pts[0]!;
    const rel = pts.map((p) => [round(p.x - o.x), round(p.y - o.y)]);
    const xs = pts.map((p) => p.x);
    const ys = pts.map((p) => p.y);
    const color = e.color ? stroke(e.color) : dark ? "#adb5bd" : "#495057";
    elements.push(make(`e-${e.id}`, "arrow", o.x, o.y, Math.max(...xs) - Math.min(...xs), Math.max(...ys) - Math.min(...ys), {
      strokeColor: color,
      strokeStyle: e.dash,
      strokeWidth: 2,
      roundness: e.route === "curved" ? { type: 2 } : null,
      points: rel,
      lastCommittedPoint: null,
      startBinding: { elementId: `n-${e.from}`, focus: 0, gap: 6 },
      endBinding: { elementId: `n-${e.to}`, focus: 0, gap: 6 },
      startArrowhead: e.arrow === "both" ? "arrow" : null,
      endArrowhead: e.arrow === "none" ? null : "arrow",
      boundElements: e.label ? [{ id: `et-${e.id}`, type: "text" }] : null,
    }));
    if (e.label) {
      const w = textWidth(e.label, 14, font);
      elements.push(textEl(`et-${e.id}`, pe.mid.x + L.ox - w / 2, pe.mid.y + L.oy - 8.75, e.label, 14, ink, {
        textAlign: "center",
        verticalAlign: "middle",
        containerId: `e-${e.id}`,
      }));
    }
  }

  if (L.title) elements.push(textEl("title", L.title.x, L.title.y - 26, spec.title, 28, ink, {}));
  if (L.subtitle) elements.push(textEl("subtitle", L.subtitle.x, L.subtitle.y - 14, spec.subtitle, 16, dark ? "#adb5bd" : "#868e96", {}));

  return {
    type: "excalidraw",
    version: 2,
    source: "lucid-sketch",
    elements,
    appState: { gridSize: null, viewBackgroundColor: bg },
    files: {},
  };
}
