// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// tools/sketch/layout.ts - deterministic auto-layout for LUCID Sketch.
//
// Layered, cycle-safe: a DFS finds back edges (they are reversed for layering and drawn as feedback arcs), longest
// path assigns layers, long edges get dummy slots so they route between nodes, barycenter sweeps order each layer,
// and a pool-adjacent-violators pass spaces it. Zones are laid out first as self-contained blocks and then placed as
// one unit, so a zone rectangle holds exactly its members and nothing else. LR or TB is picked to fit a 16:10 frame.
// Nothing here uses randomness: the same spec always yields the same coordinates.

import { CYLINDER_CAP, flatten, line, roundedPolylineSegs, sCurve, type Cubic, type Pt, type Rect } from "./rough.ts";
import type { Direction, Shape, SketchEdge, SketchNode, SketchSpec, SketchZone } from "./spec.ts";

export type FontMode = "hand" | "clean";
export type Dir = "LR" | "TB";

export interface LayoutOptions {
  font?: FontMode;
  /** Overrides spec.direction. */
  direction?: Direction;
  /** Reserve room for the title and subtitle (default true when the spec has a title). */
  header?: boolean;
  /** For a narrow column (a phone): no minimum frame and a tight margin, so a top-down chain keeps its labels
   *  near full size instead of being padded out to the desktop minimum and scaled down. */
  compact?: boolean;
}

export const FRAME_RATIO = 1.6;
const LR_BIAS = 0.1;
export const MARGIN = 56;
const MIN_W = 720;
const MIN_H = 360;
/** The compact margin still clears a feedback arc's bow (BOW) and an edge label pill. */
const COMPACT_MARGIN = 32;

export const TITLE_PX = 17;
export const SUB_PX = 12.5;
export const TITLE_LH = 21;
export const SUB_LH = 16;
export const SUB_GAP = 4;
export const LABEL_PX = 12;
export const LABEL_H = 22;
export const ZONE_PX = 12.5;
export const HEAD_PX = 26;
export const HEAD_SUB_PX = 14;
export const LEGEND_PX = 13;
const ZPAD_X = 30;
const ZPAD_TOP = 48;
const ZPAD_BOTTOM = 28;
const BOW = 28;
const DUMMY = 10;

// ---- text ----

const NARROW = "iljtfrI.,;:'!|()[]/ -";
const WIDE = "mwMW@%";

/** Estimated advance width of `s`. Conservative on purpose: boxes are sized from it, fonts vary by machine. */
export function textWidth(s: string, size: number, font: FontMode): number {
  let em = 0;
  for (const ch of s) {
    if (NARROW.includes(ch)) em += 0.36;
    else if (WIDE.includes(ch)) em += 0.86;
    else if (ch >= "A" && ch <= "Z") em += 0.66;
    else if ((ch.codePointAt(0) ?? 0) > 0x2e7f) em += 1;
    else em += 0.54;
  }
  return em * size * (font === "hand" ? 1.05 : 1);
}

/** Greedy word wrap to `maxW` px, at most `maxLines` lines; the last line ends in an ellipsis when text is cut. */
export function wrapText(text: string, maxW: number, size: number, font: FontMode, maxLines: number): string[] {
  const width = (s: string): number => textWidth(s, size, font);
  const lines: string[] = [];
  let cur = "";
  for (const word of text.split(/\s+/).filter(Boolean)) {
    const joined = cur ? `${cur} ${word}` : word;
    if (width(joined) <= maxW) {
      cur = joined;
      continue;
    }
    if (cur) lines.push(cur);
    let rest = Array.from(word);
    while (width(rest.join("")) > maxW && rest.length > 1) {
      let k = 1;
      while (k < rest.length - 1 && width(rest.slice(0, k + 1).join("")) <= maxW) k++;
      lines.push(rest.slice(0, k).join(""));
      rest = rest.slice(k);
    }
    cur = rest.join("");
  }
  if (cur) lines.push(cur);
  if (lines.length <= maxLines) return lines;
  const kept = lines.slice(0, maxLines);
  let last = Array.from(kept[maxLines - 1]!);
  while (last.length > 1 && width(`${last.join("")}\u2026`) > maxW) last = last.slice(0, -1);
  kept[maxLines - 1] = `${last.join("").trimEnd()}\u2026`;
  return kept;
}

// ---- node sizes ----

interface Metrics { w: number; h: number; titleLines: string[]; subLines: string[]; textDy: number }

const WRAP: Record<Shape, readonly [number, number]> = {
  rect: [200, 230], ellipse: [170, 200], diamond: [110, 140], cylinder: [190, 220], note: [200, 230],
};
const MIN_SIZE: Record<Shape, readonly [number, number]> = {
  rect: [150, 70], ellipse: [150, 80], diamond: [150, 100], cylinder: [130, 86], note: [140, 70],
};
const ceil10 = (n: number): number => Math.ceil(n / 10) * 10;

function measureNode(n: SketchNode, font: FontMode): Metrics {
  const [wt, ws] = WRAP[n.shape];
  const titleLines = wrapText(n.title, wt, TITLE_PX, font, 2);
  const subLines = wrapText(n.subtitle, ws, SUB_PX, font, 2);
  let tw = 0;
  for (const l of titleLines) tw = Math.max(tw, textWidth(l, TITLE_PX, font));
  for (const l of subLines) tw = Math.max(tw, textWidth(l, SUB_PX, font));
  const th = titleLines.length * TITLE_LH + (subLines.length ? SUB_GAP + subLines.length * SUB_LH : 0);
  let w: number;
  let h: number;
  let textDy = 0;
  switch (n.shape) {
    case "ellipse":
      w = tw * 1.4 + 28;
      h = th * 1.4 + 20;
      break;
    case "diamond":
      w = tw * 2.1 + 20;
      h = th * 2.1 + 14;
      break;
    case "cylinder":
      w = tw + 52;
      h = th + 34 + 2 * CYLINDER_CAP;
      textDy = CYLINDER_CAP * 0.6;
      break;
    case "note":
      w = tw + 46;
      h = th + 32;
      break;
    default:
      w = tw + 52;
      h = th + 34;
  }
  const [minW, minH] = MIN_SIZE[n.shape];
  return { w: ceil10(Math.max(w, minW)), h: ceil10(Math.max(h, minH)), titleLines, subLines, textDy };
}

// ---- generic arrangement of boxes (nodes or whole zone blocks) ----

interface Item { w: number; h: number }
interface ItemEdge { a: number; b: number; label: number; eis: number[] }
interface Col { lo: number; hi: number }

interface Ctx {
  hor: boolean;
  /** Gap between layers along the layer axis. */
  gapU: number;
  /** Gap between neighbors inside one layer. */
  gapV: number;
  gridGap: number;
  /** Target width/height of an edge-less grid. */
  target: number;
  /** An edge-less group of at most this many items is one stack along the layer axis instead of a grid. */
  stackMax: number;
}

interface Arr {
  w: number;
  h: number;
  cx: number[];
  cy: number[];
  layer: number[];
  colLo: number[];
  colHi: number[];
  /** Per item edge: pairs of points (column entry, column exit), ordered from the low layer to the high one. */
  mids: Pt[][];
  /** Per item edge: number of gap pieces the route crosses, and which of them carries the label. */
  n: number[];
  piece: number[];
}

function gridSize(items: readonly Item[], cols: number, gap: number): { colW: number[]; rowH: number[]; w: number; h: number } {
  const rows = Math.ceil(items.length / cols);
  const colW = new Array<number>(cols).fill(0);
  const rowH = new Array<number>(rows).fill(0);
  items.forEach((it, i) => {
    colW[i % cols] = Math.max(colW[i % cols]!, it.w);
    rowH[Math.floor(i / cols)] = Math.max(rowH[Math.floor(i / cols)]!, it.h);
  });
  const sum = (a: number[]): number => a.reduce((s, x) => s + x, 0);
  return { colW, rowH, w: sum(colW) + (cols - 1) * gap, h: sum(rowH) + (rows - 1) * gap };
}

function gridArrange(items: readonly Item[], c: Ctx): Arr {
  const n = items.length;
  const out: Arr = { w: 0, h: 0, cx: [], cy: [], layer: [], colLo: [], colHi: [], mids: [], n: [], piece: [] };
  if (n === 0) return out;
  let cols = 1;
  if (n <= c.stackMax) cols = c.hor ? 1 : n;
  else {
    let best = Infinity;
    for (let k = 1; k <= n; k++) {
      const g = gridSize(items, k, c.gridGap);
      const score = Math.abs(Math.log(g.w / g.h / c.target)) + g.w * g.h * 1e-9;
      if (score < best - 1e-9) {
        best = score;
        cols = k;
      }
    }
  }
  const g = gridSize(items, cols, c.gridGap);
  const colX: number[] = [];
  const rowY: number[] = [];
  let acc = 0;
  for (const w of g.colW) {
    colX.push(acc);
    acc += w + c.gridGap;
  }
  acc = 0;
  for (const h of g.rowH) {
    rowY.push(acc);
    acc += h + c.gridGap;
  }
  items.forEach((it, i) => {
    const col = i % cols;
    const row = Math.floor(i / cols);
    const x = colX[col]! + g.colW[col]! / 2;
    const y = rowY[row]! + g.rowH[row]! / 2;
    out.cx.push(x);
    out.cy.push(y);
    out.layer.push(col + row);
    out.colLo.push(c.hor ? x - it.w / 2 : y - it.h / 2);
    out.colHi.push(c.hor ? x + it.w / 2 : y + it.h / 2);
  });
  out.w = g.w;
  out.h = g.h;
  return out;
}

/** Isotonic placement: centers closest to `desired` that keep every neighbor at least its separation apart. */
function spread(sizes: readonly number[], desired: readonly number[], gap: number): number[] {
  const m = desired.length;
  const off: number[] = [0];
  for (let i = 1; i < m; i++) off.push(off[i - 1]! + (sizes[i - 1]! + sizes[i]!) / 2 + gap);
  const blocks: { sum: number; n: number; start: number }[] = [];
  for (let i = 0; i < m; i++) {
    blocks.push({ sum: desired[i]! - off[i]!, n: 1, start: i });
    while (blocks.length > 1) {
      const b = blocks[blocks.length - 1]!;
      const a = blocks[blocks.length - 2]!;
      if (a.sum / a.n <= b.sum / b.n) break;
      a.sum += b.sum;
      a.n += b.n;
      blocks.pop();
    }
  }
  const res: number[] = [];
  for (const b of blocks) {
    const mean = b.sum / b.n;
    for (let i = b.start; i < b.start + b.n; i++) res[i] = mean + off[i]!;
  }
  return res;
}

function layerArrange(items: readonly Item[], iedges: readonly ItemEdge[], c: Ctx): Arr {
  const n = items.length;
  const m = iedges.length;
  const thick = items.map((it) => (c.hor ? it.w : it.h));
  const across = items.map((it) => (c.hor ? it.h : it.w));

  // 1. back edges by DFS from the sources, in input order
  const outE: number[][] = Array.from({ length: n }, () => []);
  const hasIn = new Uint8Array(n);
  const connected = new Uint8Array(n);
  iedges.forEach((e, i) => {
    outE[e.a]!.push(i);
    hasIn[e.b] = 1;
    connected[e.a] = 1;
    connected[e.b] = 1;
  });
  const state = new Uint8Array(n);
  const back = new Uint8Array(m);
  const visit = (v: number): void => {
    state[v] = 1;
    for (const ei of outE[v]!) {
      const w = iedges[ei]!.b;
      if (state[w] === 1) back[ei] = 1;
      else if (state[w] === 0) visit(w);
    }
    state[v] = 2;
  };
  for (let v = 0; v < n; v++) if (!hasIn[v] && state[v] === 0) visit(v);
  for (let v = 0; v < n; v++) if (state[v] === 0) visit(v);

  // 2. longest-path layers over the acyclic orientation (low layer to high layer)
  const lo = iedges.map((e, i) => (back[i] ? e.b : e.a));
  const hi = iedges.map((e, i) => (back[i] ? e.a : e.b));
  const dagOut: number[][] = Array.from({ length: n }, () => []);
  const indeg = new Array<number>(n).fill(0);
  for (let i = 0; i < m; i++) {
    dagOut[lo[i]!]!.push(i);
    indeg[hi[i]!] = indeg[hi[i]!]! + 1;
  }
  const hasPred = indeg.map((d) => d > 0);
  const layer = new Array<number>(n).fill(0);
  const topo: number[] = [];
  for (let v = 0; v < n; v++) if (indeg[v] === 0) topo.push(v);
  for (let head = 0; head < topo.length; head++) {
    const v = topo[head]!;
    for (const ei of dagOut[v]!) {
      const w = hi[ei]!;
      layer[w] = Math.max(layer[w]!, layer[v]! + 1);
      indeg[w] = indeg[w]! - 1;
      if (indeg[w] === 0) topo.push(w);
    }
  }
  // a source with a deep only-child sits next to it instead of dragging a long edge across the diagram
  for (let i = topo.length - 1; i >= 0; i--) {
    const v = topo[i]!;
    if (hasPred[v] || dagOut[v]!.length === 0) continue;
    let minL = Infinity;
    for (const ei of dagOut[v]!) minL = Math.min(minL, layer[hi[ei]!]!);
    layer[v] = minL - 1;
  }
  let nL = 1;
  for (let v = 0; v < n; v++) if (connected[v]) nL = Math.max(nL, layer[v]! + 1);
  const counts = new Array<number>(nL).fill(0);
  for (let v = 0; v < n; v++) if (connected[v]) counts[layer[v]!] = counts[layer[v]!]! + 1;
  for (let v = 0; v < n; v++) {
    if (connected[v]) continue;
    let k = 0;
    for (let j = 1; j < nL; j++) if (counts[j]! < counts[k]!) k = j;
    layer[v] = k;
    counts[k] = counts[k]! + 1;
  }

  // 3. level graph: a dummy slot in every layer a long edge crosses
  const layerOf = layer.slice();
  const size = across.slice();
  const up: number[][] = Array.from({ length: n }, () => []);
  const down: number[][] = Array.from({ length: n }, () => []);
  const chain: number[][] = Array.from({ length: m }, () => []);
  const link = (a: number, b: number): void => {
    down[a]!.push(b);
    up[b]!.push(a);
  };
  for (let i = 0; i < m; i++) {
    const a = lo[i]!;
    const b = hi[i]!;
    if (layer[b]! <= layer[a]!) continue;
    let prev = a;
    for (let L = layer[a]! + 1; L < layer[b]!; L++) {
      const d = layerOf.length;
      layerOf.push(L);
      size.push(DUMMY);
      up.push([]);
      down.push([]);
      link(prev, d);
      chain[i]!.push(d);
      prev = d;
    }
    link(prev, b);
  }
  const total = layerOf.length;

  // 4. order within layers: DFS pre-order, then barycenter sweeps keeping the best crossing count
  const layers: number[][] = Array.from({ length: nL }, () => []);
  const placed = new Uint8Array(total);
  const dfs = (v: number): void => {
    placed[v] = 1;
    layers[layerOf[v]!]!.push(v);
    for (const w of down[v]!) if (!placed[w]) dfs(w);
  };
  const byLayer = Array.from({ length: total }, (_, i) => i).sort((a, b) => layerOf[a]! - layerOf[b]! || a - b);
  for (const v of byLayer) if (!placed[v]) dfs(v);
  const pos = new Array<number>(total).fill(0);
  const reindex = (k: number): void => layers[k]!.forEach((v, i) => {
    pos[v] = i;
  });
  for (let k = 0; k < nL; k++) reindex(k);
  const sweep = (k: number, neigh: number[][]): void => {
    const keyed = layers[k]!.map((v, i) => {
      const ns = neigh[v]!;
      return { v, i, key: ns.length ? ns.reduce((s, x) => s + pos[x]!, 0) / ns.length : i };
    });
    keyed.sort((a, b) => a.key - b.key || a.i - b.i);
    layers[k] = keyed.map((x) => x.v);
    reindex(k);
  };
  const crossings = (): number => {
    let cnt = 0;
    for (let k = 0; k < nL - 1; k++) {
      const ps: [number, number][] = [];
      for (const v of layers[k]!) for (const w of down[v]!) ps.push([pos[v]!, pos[w]!]);
      for (let i = 0; i < ps.length; i++) {
        for (let j = i + 1; j < ps.length; j++) {
          if ((ps[i]![0] - ps[j]![0]) * (ps[i]![1] - ps[j]![1]) < 0) cnt++;
        }
      }
    }
    return cnt;
  };
  let best = layers.map((l) => l.slice());
  let bestCross = crossings();
  for (let pass = 0; pass < 16 && bestCross > 0; pass++) {
    if (pass % 2 === 0) for (let k = 1; k < nL; k++) sweep(k, up);
    else for (let k = nL - 2; k >= 0; k--) sweep(k, down);
    const cc = crossings();
    if (cc < bestCross) {
      bestCross = cc;
      best = layers.map((l) => l.slice());
    }
  }
  for (let k = 0; k < nL; k++) {
    layers[k] = best[k]!;
    reindex(k);
  }

  // 5. cross-axis positions: stack, then pull each layer toward its neighbors
  const cv = new Array<number>(total).fill(0);
  for (let k = 0; k < nL; k++) {
    const arr = layers[k]!;
    let acc = 0;
    const cen: number[] = [];
    arr.forEach((v, i) => {
      if (i > 0) acc += (size[arr[i - 1]!]! + size[v]!) / 2 + c.gapV;
      cen.push(acc);
    });
    const mid = (cen[cen.length - 1] ?? 0) / 2;
    arr.forEach((v, i) => {
      cv[v] = cen[i]! - mid;
    });
  }
  const relax = (k: number, neigh: number[][]): void => {
    const arr = layers[k]!;
    const desired = arr.map((v) => {
      const ns = neigh[v]!;
      return ns.length ? ns.reduce((s, x) => s + cv[x]!, 0) / ns.length : cv[v]!;
    });
    const res = spread(arr.map((v) => size[v]!), desired, c.gapV);
    arr.forEach((v, i) => {
      cv[v] = res[i]!;
    });
  };
  for (let it = 0; it < 8; it++) {
    for (let k = 1; k < nL; k++) relax(k, up);
    for (let k = nL - 2; k >= 0; k--) relax(k, down);
  }
  let minV = Infinity;
  let maxV = -Infinity;
  for (let v = 0; v < total; v++) {
    minV = Math.min(minV, cv[v]! - size[v]! / 2);
    maxV = Math.max(maxV, cv[v]! + size[v]! / 2);
  }
  for (let v = 0; v < total; v++) cv[v] = cv[v]! - minV;
  const extV = maxV - minV;

  // 6. layer-axis positions; a gap widens to fit the label sitting in it
  const layerThick = new Array<number>(nL).fill(0);
  for (let v = 0; v < n; v++) layerThick[layer[v]!] = Math.max(layerThick[layer[v]!]!, thick[v]!);
  const need = new Array<number>(nL).fill(0);
  iedges.forEach((e, i) => {
    const span = layer[hi[i]!]! - layer[lo[i]!]!;
    if (e.label <= 0 || span < 1) return;
    const g = layer[lo[i]!]! + Math.floor((span - 1) / 2);
    need[g] = Math.max(need[g]!, e.label + 36);
  });
  const start: number[] = [0];
  for (let k = 0; k < nL - 1; k++) start.push(start[k]! + layerThick[k]! + Math.max(c.gapU, need[k]!));
  const extU = start[nL - 1]! + layerThick[nL - 1]!;

  const P = (u: number, v: number): Pt => (c.hor ? { x: u, y: v } : { x: v, y: u });
  const out: Arr = {
    w: c.hor ? extU : extV,
    h: c.hor ? extV : extU,
    cx: [],
    cy: [],
    layer: layer.slice(),
    colLo: [],
    colHi: [],
    mids: [],
    n: [],
    piece: [],
  };
  for (let v = 0; v < n; v++) {
    const L = layer[v]!;
    const p = P(start[L]! + layerThick[L]! / 2, cv[v]!);
    out.cx.push(p.x);
    out.cy.push(p.y);
    out.colLo.push(start[L]!);
    out.colHi.push(start[L]! + layerThick[L]!);
  }
  for (let i = 0; i < m; i++) {
    const pts: Pt[] = [];
    for (const d of chain[i]!) {
      const L = layerOf[d]!;
      pts.push(P(start[L]!, cv[d]!), P(start[L]! + layerThick[L]!, cv[d]!));
    }
    out.mids.push(pts);
    const span = Math.max(1, layer[hi[i]!]! - layer[lo[i]!]!);
    out.n.push(span);
    out.piece.push(Math.floor((span - 1) / 2));
  }
  return out;
}

function arrange(items: readonly Item[], iedges: readonly ItemEdge[], c: Ctx): Arr {
  return iedges.length === 0 ? gridArrange(items, c) : layerArrange(items, iedges, c);
}

// ---- the whole diagram ----

export interface PlacedNode {
  id: string;
  index: number;
  node: SketchNode;
  x: number;
  y: number;
  w: number;
  h: number;
  cx: number;
  cy: number;
  /** Reveal order for the draw-in animation: roughly the layer, fractional inside zones. */
  layer: number;
  titleLines: string[];
  subLines: string[];
  /** Vertical nudge of the text block (a cylinder's cap takes room at the top). */
  textDy: number;
}

export interface PlacedEdge {
  id: string;
  from: string;
  to: string;
  edge: SketchEdge;
  /** The route, source to target, as cubics in content coordinates. */
  path: Cubic[];
  /** The key points of the route (ports and waypoints), source to target. */
  pts: Pt[];
  start: Pt;
  end: Pt;
  /** Where the label pill (and a step badge) sits: on the route. */
  mid: Pt;
  /** Pill size when the edge has a label. */
  label: { w: number; h: number } | null;
  kind: "forward" | "skip" | "back";
  /** Reveal order for draw-in and flow particles. */
  order: number;
  /** True when the direct route hit a node and a grid search found a way around. */
  rerouted: boolean;
}

export interface PlacedZone { id: string; zone: SketchZone; x: number; y: number; w: number; h: number }
export interface LegendItem { x: number; w: number; color: string; label: string }

export interface Layout {
  dir: Dir;
  /** Canvas size. */
  width: number;
  height: number;
  /** Content (diagram) offset inside the canvas; node and edge coordinates are relative to it. */
  ox: number;
  oy: number;
  contentW: number;
  contentH: number;
  title: { x: number; y: number } | null;
  subtitle: { x: number; y: number } | null;
  legend: { y: number; items: LegendItem[] } | null;
  nodes: PlacedNode[];
  edges: PlacedEdge[];
  zones: PlacedZone[];
  /** Largest reveal order of any edge: flow particles are timed against it. */
  maxOrder: number;
  font: FontMode;
}

interface EInfo { mids: Pt[]; n: number; piece: number; srcCol: Col; dstCol: Col }

interface Model {
  spec: SketchSpec;
  font: FontMode;
  boxes: Metrics[];
  index: Map<string, number>;
  edges: SketchEdge[];
  from: number[];
  to: number[];
  labelW: number[];
  /** Node index to zone index (first zone wins), or -1. */
  zoneOf: number[];
}

interface Placement {
  dir: Dir;
  w: number;
  h: number;
  rect: Rect[];
  layer: number[];
  /** One rect per spec zone that has members, else null. */
  zones: (Rect | null)[];
  einfo: (EInfo | null)[];
}

function buildModel(spec: SketchSpec, font: FontMode): Model {
  const index = new Map(spec.nodes.map((n, i) => [n.id, i] as const));
  const edges = spec.edges.filter((e) => index.has(e.from) && index.has(e.to) && e.from !== e.to);
  const zoneOf = new Array<number>(spec.nodes.length).fill(-1);
  spec.zones.forEach((z, zi) => {
    for (const id of z.nodes) {
      const i = index.get(id);
      if (i !== undefined && zoneOf[i] === -1) zoneOf[i] = zi;
    }
  });
  return {
    spec,
    font,
    boxes: spec.nodes.map((n) => measureNode(n, font)),
    index,
    edges,
    from: edges.map((e) => index.get(e.from)!),
    to: edges.map((e) => index.get(e.to)!),
    labelW: edges.map((e) => (e.label ? Math.ceil(textWidth(e.label, LABEL_PX, font)) + 22 : 0)),
    zoneOf,
  };
}

interface Block {
  zi: number;
  members: number[];
  arr: Arr;
  pairs: ItemEdge[];
  w: number;
  h: number;
  innerX: number;
}

function placeAll(m: Model, dir: Dir): Placement {
  const hor = dir === "LR";
  const ctx = (target: number, stackMax: number): Ctx => ({
    hor,
    gapU: hor ? 120 : 92,
    gapV: hor ? 44 : 56,
    gridGap: 52,
    target,
    stackMax,
  });
  const N = m.boxes.length;
  const rect: Rect[] = m.boxes.map(() => ({ x: 0, y: 0, w: 0, h: 0 }));
  const layer = new Array<number>(N).fill(0);
  const zones: (Rect | null)[] = m.spec.zones.map(() => null);
  const einfo: (EInfo | null)[] = m.edges.map(() => null);
  const labelExt = (ei: number): number => (m.labelW[ei]! > 0 ? (hor ? m.labelW[ei]! : LABEL_H + 4) : 0);
  const collect = (eis: number[], itemOf: (node: number) => number): ItemEdge[] => {
    const byKey = new Map<string, ItemEdge>();
    for (const ei of eis) {
      const a = itemOf(m.from[ei]!);
      const b = itemOf(m.to[ei]!);
      const k = `${a}>${b}`;
      let p = byKey.get(k);
      if (!p) {
        p = { a, b, label: 0, eis: [] };
        byKey.set(k, p);
      }
      p.label = Math.max(p.label, labelExt(ei));
      p.eis.push(ei);
    }
    return [...byKey.values()];
  };

  // zone blocks: each zone is arranged on its own, then moves as one rectangle
  const internal: number[][] = m.spec.zones.map(() => []);
  const outer: number[] = [];
  m.edges.forEach((_, ei) => {
    const za = m.zoneOf[m.from[ei]!]!;
    if (za >= 0 && za === m.zoneOf[m.to[ei]!]) internal[za]!.push(ei);
    else outer.push(ei);
  });
  const blocks = new Map<number, Block>();
  m.spec.zones.forEach((z, zi) => {
    const members: number[] = [];
    m.zoneOf.forEach((zz, i) => {
      if (zz === zi) members.push(i);
    });
    if (members.length === 0) return;
    const local = new Map(members.map((nodeIdx, li) => [nodeIdx, li] as const));
    const pairs = collect(internal[zi]!, (nodeIdx) => local.get(nodeIdx)!);
    const arr = arrange(members.map((i) => ({ w: m.boxes[i]!.w, h: m.boxes[i]!.h })), pairs, ctx(1.4, 4));
    const labelMin = textWidth(z.label.toUpperCase(), ZONE_PX, m.font) * 1.15 + 56;
    const w = Math.max(arr.w + 2 * ZPAD_X, labelMin);
    blocks.set(zi, { zi, members, arr, pairs, w, h: arr.h + ZPAD_TOP + ZPAD_BOTTOM, innerX: (w - arr.w) / 2 });
  });

  // top level: blocks and loose nodes, in order of first appearance
  const items: Item[] = [];
  const kinds: ({ node: number } | { block: Block })[] = [];
  const itemOf = new Array<number>(N).fill(0);
  const blockItem = new Map<number, number>();
  for (let i = 0; i < N; i++) {
    const zi = m.zoneOf[i]!;
    if (zi >= 0) {
      let it = blockItem.get(zi);
      if (it === undefined) {
        it = items.length;
        blockItem.set(zi, it);
        const b = blocks.get(zi)!;
        items.push({ w: b.w, h: b.h });
        kinds.push({ block: b });
      }
      itemOf[i] = it;
    } else {
      itemOf[i] = items.length;
      items.push({ w: m.boxes[i]!.w, h: m.boxes[i]!.h });
      kinds.push({ node: i });
    }
  }
  const outerPairs = collect(outer, (nodeIdx) => itemOf[nodeIdx]!);
  const top = arrange(items, outerPairs, ctx(FRAME_RATIO, 0));

  items.forEach((it, idx) => {
    const kind = kinds[idx]!;
    const ox = top.cx[idx]! - it.w / 2;
    const oy = top.cy[idx]! - it.h / 2;
    if ("node" in kind) {
      rect[kind.node] = { x: ox, y: oy, w: it.w, h: it.h };
      layer[kind.node] = top.layer[idx]!;
      return;
    }
    const b = kind.block;
    zones[b.zi] = { x: ox, y: oy, w: it.w, h: it.h };
    const ix = ox + b.innerX;
    const iy = oy + ZPAD_TOP;
    b.members.forEach((nodeIdx, li) => {
      const box = m.boxes[nodeIdx]!;
      rect[nodeIdx] = { x: ix + b.arr.cx[li]! - box.w / 2, y: iy + b.arr.cy[li]! - box.h / 2, w: box.w, h: box.h };
      layer[nodeIdx] = top.layer[idx]! + b.arr.layer[li]! * 0.35;
    });
    const du = hor ? ix : iy;
    b.pairs.forEach((p, k) => {
      for (const ei of p.eis) {
        einfo[ei] = {
          mids: b.arr.mids[k]!.map((q) => ({ x: q.x + ix, y: q.y + iy })),
          n: b.arr.n[k]!,
          piece: b.arr.piece[k]!,
          srcCol: { lo: b.arr.colLo[p.a]! + du, hi: b.arr.colHi[p.a]! + du },
          dstCol: { lo: b.arr.colLo[p.b]! + du, hi: b.arr.colHi[p.b]! + du },
        };
      }
    });
  });
  outerPairs.forEach((p, k) => {
    for (const ei of p.eis) {
      einfo[ei] = {
        mids: top.mids[k]!,
        n: top.n[k]!,
        piece: top.piece[k]!,
        srcCol: { lo: top.colLo[p.a]!, hi: top.colHi[p.a]! },
        dstCol: { lo: top.colLo[p.b]!, hi: top.colHi[p.b]! },
      };
    }
  });
  return { dir, w: top.w, h: top.h, rect, layer, zones, einfo };
}

// ---- routing ----

const fitScore = (p: Placement): number => (p.w > 0 && p.h > 0 ? Math.abs(Math.log(p.w / p.h / FRAME_RATIO)) : 0);

function buildPath(pts: readonly Pt[], route: SketchEdge["route"], hor: boolean): Cubic[] {
  if (route === "straight") return pts.slice(1).map((q, i) => line(pts[i]!, q));
  if (route === "curved") return pts.slice(1).map((q, i) => sCurve(pts[i]!, q, hor));
  const poly: Pt[] = [pts[0]!];
  for (let i = 1; i < pts.length; i++) {
    const p = pts[i - 1]!;
    const q = pts[i]!;
    if (Math.abs(p.x - q.x) > 0.5 && Math.abs(p.y - q.y) > 0.5) {
      if (hor) {
        const xm = (p.x + q.x) / 2;
        poly.push({ x: xm, y: p.y }, { x: xm, y: q.y });
      } else {
        const ym = (p.y + q.y) / 2;
        poly.push({ x: p.x, y: ym }, { x: q.x, y: ym });
      }
    }
    poly.push(q);
  }
  return roundedPolylineSegs(poly, 10);
}

function hitsNode(path: readonly Cubic[], rects: readonly Rect[], a: number, b: number, clear: number): boolean {
  for (const p of flatten(path, 8)) {
    for (let i = 0; i < rects.length; i++) {
      if (i === a || i === b) continue;
      const r = rects[i]!;
      if (p.x > r.x - clear && p.x < r.x + r.w + clear && p.y > r.y - clear && p.y < r.y + r.h + clear) return true;
    }
  }
  return false;
}

/** Orthogonal A* on a coarse grid around every node but the two endpoints; null when no way through exists. */
function routeAround(sp: Pt, sn: Pt, dp: Pt, dn: Pt, rects: readonly Rect[], ends: readonly [number, number], bounds: Rect): Pt[] | null {
  const CS = 10;
  const cols = Math.max(1, Math.ceil(bounds.w / CS));
  const rows = Math.max(1, Math.ceil(bounds.h / CS));
  const cellX = (x: number): number => Math.min(cols - 1, Math.max(0, Math.floor((x - bounds.x) / CS)));
  const cellY = (y: number): number => Math.min(rows - 1, Math.max(0, Math.floor((y - bounds.y) / CS)));
  const blocked = new Uint8Array(cols * rows);
  rects.forEach((r, i) => {
    const pad = i === ends[0] || i === ends[1] ? 0 : 4;
    for (let y = cellY(r.y - pad); y <= cellY(r.y + r.h + pad); y++) {
      for (let x = cellX(r.x - pad); x <= cellX(r.x + r.w + pad); x++) blocked[y * cols + x] = 1;
    }
  });
  const sc = { c: cellX(sp.x + sn.x * CS * 1.5), r: cellY(sp.y + sn.y * CS * 1.5) };
  const gc = { c: cellX(dp.x + dn.x * CS * 1.5), r: cellY(dp.y + dn.y * CS * 1.5) };
  blocked[sc.r * cols + sc.c] = 0;
  blocked[gc.r * cols + gc.c] = 0;

  const DX = [1, 0, -1, 0];
  const DY = [0, 1, 0, -1];
  const dirOf = (n: Pt): number => (Math.abs(n.x) > Math.abs(n.y) ? (n.x > 0 ? 0 : 2) : n.y > 0 ? 1 : 3);
  const states = cols * rows * 4;
  const g = new Float64Array(states).fill(Infinity);
  const parent = new Int32Array(states).fill(-1);
  const closed = new Uint8Array(states);
  const heapF: number[] = [];
  const heapS: number[] = [];
  const swap = (i: number, j: number): void => {
    [heapF[i], heapF[j]] = [heapF[j]!, heapF[i]!];
    [heapS[i], heapS[j]] = [heapS[j]!, heapS[i]!];
  };
  const push = (f: number, s: number): void => {
    let i = heapF.length;
    heapF.push(f);
    heapS.push(s);
    while (i > 0) {
      const p = (i - 1) >> 1;
      if (heapF[p]! <= heapF[i]!) break;
      swap(p, i);
      i = p;
    }
  };
  const pop = (): number => {
    const topS = heapS[0]!;
    const lastF = heapF.pop()!;
    const lastS = heapS.pop()!;
    const len = heapS.length;
    if (len > 0) {
      heapF[0] = lastF;
      heapS[0] = lastS;
      let i = 0;
      for (;;) {
        const l = 2 * i + 1;
        const r = l + 1;
        let small = i;
        if (l < len && heapF[l]! < heapF[small]!) small = l;
        if (r < len && heapF[r]! < heapF[small]!) small = r;
        if (small === i) break;
        swap(i, small);
        i = small;
      }
    }
    return topS;
  };
  const first = (sc.r * cols + sc.c) * 4 + dirOf(sn);
  g[first] = 0;
  push(Math.abs(sc.c - gc.c) + Math.abs(sc.r - gc.r), first);
  let goal = -1;
  while (heapS.length > 0) {
    const st = pop();
    if (closed[st]) continue;
    closed[st] = 1;
    const cell = st >> 2;
    const d = st & 3;
    const cx = cell % cols;
    const cy = (cell - cx) / cols;
    if (cx === gc.c && cy === gc.r) {
      goal = st;
      break;
    }
    for (let nd = 0; nd < 4; nd++) {
      if (nd === ((d + 2) & 3)) continue;
      const nx = cx + DX[nd]!;
      const ny = cy + DY[nd]!;
      if (nx < 0 || ny < 0 || nx >= cols || ny >= rows) continue;
      const nc = ny * cols + nx;
      if (blocked[nc]) continue;
      const ns = nc * 4 + nd;
      const cost = g[st]! + 1 + (nd === d ? 0 : 6);
      if (cost < g[ns]!) {
        g[ns] = cost;
        parent[ns] = st;
        push(cost + Math.abs(nx - gc.c) + Math.abs(ny - gc.r), ns);
      }
    }
  }
  if (goal < 0) return null;
  const cells: Pt[] = [];
  for (let st = goal; st >= 0; st = parent[st]!) {
    const cell = st >> 2;
    cells.push({ x: bounds.x + (cell % cols) * CS + CS / 2, y: bounds.y + Math.floor(cell / cols) * CS + CS / 2 });
  }
  cells.reverse();
  const pts: Pt[] = [sp, ...cells, dp];
  pts[1] = Math.abs(sn.x) > 0 ? { x: pts[1]!.x, y: sp.y } : { x: sp.x, y: pts[1]!.y };
  const li = pts.length - 2;
  pts[li] = Math.abs(dn.x) > 0 ? { x: pts[li]!.x, y: dp.y } : { x: dp.x, y: pts[li]!.y };
  // make every step axis-aligned, then drop collinear points
  const ortho: Pt[] = [sp];
  let horiz = Math.abs(sn.x) > 0;
  for (let i = 1; i < pts.length; i++) {
    const q = pts[i]!;
    const p = ortho[ortho.length - 1]!;
    if (Math.abs(q.x - p.x) > 0.5 && Math.abs(q.y - p.y) > 0.5) ortho.push(horiz ? { x: q.x, y: p.y } : { x: p.x, y: q.y });
    ortho.push(q);
    const a = ortho[ortho.length - 2]!;
    horiz = Math.abs(q.x - a.x) > Math.abs(q.y - a.y);
  }
  const out: Pt[] = [];
  for (const p of ortho) {
    const a = out[out.length - 2];
    const b = out[out.length - 1];
    if (b && Math.abs(b.x - p.x) < 0.5 && Math.abs(b.y - p.y) < 0.5) continue;
    if (a && b && ((Math.abs(a.x - b.x) < 0.5 && Math.abs(b.x - p.x) < 0.5) || (Math.abs(a.y - b.y) < 0.5 && Math.abs(b.y - p.y) < 0.5))) {
      out[out.length - 1] = p;
      continue;
    }
    out.push(p);
  }
  return out;
}

function routeAll(m: Model, p: Placement): PlacedEdge[] {
  const hor = p.dir === "LR";
  const U = (q: Pt): number => (hor ? q.x : q.y);
  const V = (q: Pt): number => (hor ? q.y : q.x);
  const at = (u: number, v: number): Pt => (hor ? { x: u, y: v } : { x: v, y: u });
  const port = (r: Rect, side: number): Pt => (hor
    ? { x: side > 0 ? r.x + r.w : r.x, y: r.y + r.h / 2 }
    : { x: r.x + r.w / 2, y: side > 0 ? r.y + r.h : r.y });
  const bounds: Rect = { x: -40, y: -40, w: p.w + 80, h: p.h + 80 };
  const out: PlacedEdge[] = [];

  m.edges.forEach((e, ei) => {
    const info = p.einfo[ei];
    if (!info) return;
    const a = m.from[ei]!;
    const b = m.to[ei]!;
    const ra = p.rect[a]!;
    const rb = p.rect[b]!;
    const sign = U({ x: rb.x + rb.w / 2, y: rb.y + rb.h / 2 }) >= U({ x: ra.x + ra.w / 2, y: ra.y + ra.h / 2 }) ? 1 : -1;
    const sp = port(ra, sign);
    const dp = port(rb, -sign);

    let pts: Pt[] = [sp];
    let gaps: number[] = [];
    const sEdge = sign > 0 ? info.srcCol.hi : info.srcCol.lo;
    if (Math.abs(sEdge - U(sp)) > 0.5) pts.push(at(sEdge, V(sp)));
    const mids = sign > 0 ? info.mids : info.mids.slice().reverse();
    mids.forEach((q, i) => {
      pts.push(q);
      if (i % 2 === 0) gaps.push(pts.length - 1);
    });
    const dEdge = sign > 0 ? info.dstCol.lo : info.dstCol.hi;
    if (Math.abs(dEdge - U(dp)) > 0.5) {
      pts.push(at(dEdge, V(dp)));
      gaps.push(pts.length - 1);
      pts.push(dp);
    } else {
      pts.push(dp);
      gaps.push(pts.length - 1);
    }

    let mid: Pt;
    if (sign < 0 && gaps.length === 1) {
      // a feedback edge between neighbors bows aside so it never lies on top of a forward edge
      const gi = gaps[0]!;
      const p0 = pts[gi - 1]!;
      const p1 = pts[gi]!;
      mid = at((U(p0) + U(p1)) / 2, (V(p0) + V(p1)) / 2 + BOW);
      pts.splice(gi, 0, mid);
      gaps = [gi, gi + 1];
    } else {
      const want = sign < 0 ? gaps.length - 1 - info.piece : info.piece;
      const gi = gaps[Math.min(gaps.length - 1, Math.max(0, want))]!;
      const p0 = pts[gi - 1]!;
      const p1 = pts[gi]!;
      mid = { x: (p0.x + p1.x) / 2, y: (p0.y + p1.y) / 2 };
    }

    let path = buildPath(pts, e.route, hor);
    let rerouted = false;
    if (hitsNode(path, p.rect, a, b, 3)) {
      const alt = routeAround(sp, hor ? { x: sign, y: 0 } : { x: 0, y: sign }, dp, hor ? { x: -sign, y: 0 } : { x: 0, y: -sign }, p.rect, [a, b], bounds);
      if (alt && alt.length >= 2) {
        pts = alt;
        path = roundedPolylineSegs(alt, 10);
        rerouted = true;
        let total = 0;
        for (let i = 1; i < alt.length; i++) total += Math.hypot(alt[i]!.x - alt[i - 1]!.x, alt[i]!.y - alt[i - 1]!.y);
        let walked = 0;
        mid = alt[0]!;
        for (let i = 1; i < alt.length; i++) {
          const seg = Math.hypot(alt[i]!.x - alt[i - 1]!.x, alt[i]!.y - alt[i - 1]!.y);
          if (walked + seg >= total / 2) {
            const t = seg > 0 ? (total / 2 - walked) / seg : 0;
            mid = { x: alt[i - 1]!.x + (alt[i]!.x - alt[i - 1]!.x) * t, y: alt[i - 1]!.y + (alt[i]!.y - alt[i - 1]!.y) * t };
            break;
          }
          walked += seg;
        }
      }
    }
    out.push({
      id: e.id,
      from: e.from,
      to: e.to,
      edge: e,
      path,
      pts,
      start: sp,
      end: dp,
      mid,
      label: m.labelW[ei]! > 0 ? { w: m.labelW[ei]!, h: LABEL_H } : null,
      kind: sign < 0 ? "back" : info.n > 1 ? "skip" : "forward",
      order: e.step !== null ? e.step - 1 : Math.min(p.layer[a]!, p.layer[b]!),
      rerouted,
    });
  });
  return out;
}

/** Place and route a spec. Deterministic: depends on the spec, the font mode and the direction override only. */
export function layoutSpec(spec: SketchSpec, opts: LayoutOptions = {}): Layout {
  const font: FontMode = opts.font === "clean" ? "clean" : "hand";
  const m = buildModel(spec, font);
  const want = opts.direction && opts.direction !== "auto" ? opts.direction : spec.direction;
  let plan: Placement;
  if (want !== "auto") plan = placeAll(m, want);
  else if (m.edges.length === 0) plan = placeAll(m, "LR");
  else {
    const lr = placeAll(m, "LR");
    const tb = placeAll(m, "TB");
    plan = fitScore(tb) + LR_BIAS < fitScore(lr) ? tb : lr;
  }
  const edges = routeAll(m, plan);

  const nodes: PlacedNode[] = spec.nodes.map((node, i) => {
    const r = plan.rect[i]!;
    const box = m.boxes[i]!;
    return {
      id: node.id,
      index: i,
      node,
      x: r.x,
      y: r.y,
      w: r.w,
      h: r.h,
      cx: r.x + r.w / 2,
      cy: r.y + r.h / 2,
      layer: plan.layer[i]!,
      titleLines: box.titleLines,
      subLines: box.subLines,
      textDy: box.textDy,
    };
  });
  const zones: PlacedZone[] = [];
  spec.zones.forEach((zone, zi) => {
    const r = plan.zones[zi];
    if (r) zones.push({ id: zone.id, zone, x: r.x, y: r.y, w: r.w, h: r.h });
  });

  const header = opts.header !== false && spec.title !== "";
  const headW = Math.max(
    header ? textWidth(spec.title, HEAD_PX, font) : 0,
    header && spec.subtitle ? textWidth(spec.subtitle, HEAD_SUB_PX, font) : 0,
  );
  const headH = header ? (spec.subtitle ? 94 : 70) : 0;
  const legendItems: LegendItem[] = [];
  let legendW = 0;
  for (const entry of spec.legend) {
    const w = Math.ceil(textWidth(entry.label, LEGEND_PX, font)) + 34;
    legendItems.push({ x: legendW, w, color: entry.color, label: entry.label });
    legendW += w + 14;
  }
  legendW = Math.max(0, legendW - 14);

  const contentW = plan.w;
  const contentH = plan.h;
  // A feedback arc and the label pill on it can bow past the node box; the frame takes them in (a compact frame
  // has no slack to hide the overhang).
  let minX = 0, maxX = contentW, minY = 0, maxY = contentH;
  for (const e of edges) {
    for (const c of e.path) {
      for (const p of [c.a, c.b, c.c, c.d]) {
        minX = Math.min(minX, p.x); maxX = Math.max(maxX, p.x); minY = Math.min(minY, p.y); maxY = Math.max(maxY, p.y);
      }
    }
    if (e.label) {
      minX = Math.min(minX, e.mid.x - e.label.w / 2); maxX = Math.max(maxX, e.mid.x + e.label.w / 2);
      minY = Math.min(minY, e.mid.y - e.label.h / 2); maxY = Math.max(maxY, e.mid.y + e.label.h / 2);
    }
  }
  const spanW = maxX - minX;
  const spanH = maxY - minY;
  const innerW = Math.max(spanW, legendW);
  const margin = opts.compact ? COMPACT_MARGIN : MARGIN;
  const minH = opts.compact ? 0 : MIN_H;
  const width = Math.max(opts.compact ? 0 : MIN_W, Math.ceil(Math.max(innerW, headW) + 2 * margin));
  const legendH = legendItems.length ? 62 : 0;
  let height = margin + headH + spanH + legendH + margin;
  let extra = 0;
  if (height < minH) {
    extra = (minH - height) / 2;
    height = minH;
  }
  const ox = (width - spanW) / 2 - minX;
  const oy = margin + headH + extra - minY;
  const legendStart = (width - legendW) / 2;
  const maxOrder = edges.reduce((mx, e) => Math.max(mx, e.order), 0);

  return {
    dir: plan.dir,
    width,
    height: Math.ceil(height),
    ox,
    oy,
    contentW,
    contentH,
    title: header ? { x: margin, y: margin + 26 } : null,
    subtitle: header && spec.subtitle ? { x: margin, y: margin + 52 } : null,
    legend: legendItems.length
      ? { y: oy + maxY + 44, items: legendItems.map((it) => ({ ...it, x: it.x + legendStart })) }
      : null,
    nodes,
    edges,
    zones,
    maxOrder,
    font,
  };
}
