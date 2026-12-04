// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// tools/sketch/render.ts - renderSvg(spec, opts): one self-contained SVG. Inline CSS carries the light and dark
// themes ("auto" follows prefers-color-scheme), the progressive draw-in and the flow particles. Nothing external is
// referenced and every piece of user text goes through esc(); the only numbers and colors that reach an attribute
// are computed here or validated as #rrggbb first.

import {
  arrowHeadPath, endTangent, fmt, hashString, hatchPath, jitterSegs, mulberry32, pathData, rectSegs, sketchEdge,
  sketchShape, startTangent, CYLINDER_CAP,
} from "./rough.ts";
import {
  HEAD_PX, HEAD_SUB_PX, LABEL_PX, SUB_GAP, SUB_LH, SUB_PX, TITLE_LH, TITLE_PX, ZONE_PX, layoutSpec,
  type FontMode, type PlacedEdge, type PlacedNode, type PlacedZone,
} from "./layout.ts";
import { PALETTE, sanitizeId, type Direction, type SketchSpec, type Theme } from "./spec.ts";

export interface RenderOptions {
  theme?: Theme;
  /** No draw-in animation and no flow particles. */
  static?: boolean;
  font?: FontMode;
  /** Overrides spec.direction. */
  direction?: Direction;
  /** Draw the spec title and subtitle inside the SVG (default true). */
  showTitle?: boolean;
  /** Prefix for element ids, unique per diagram when several SVGs share one page. */
  idPrefix?: string;
  /** No minimum frame and a tight margin, for a narrow column such as a phone (layout.ts LayoutOptions.compact). */
  compact?: boolean;
  /** For inline use in an HTML page: leaves out the xmlns attribute (serialization adds it back on download). */
  embed?: boolean;
}

const THEMES: readonly Theme[] = ["light", "dark", "auto"];
/** An unknown theme string (a CLI typo, hand-built options) falls back to auto. */
export const themeOf = (t: unknown): Theme => THEMES.find((x) => x === t) ?? "auto";

/** Seconds between layers revealing, and between flow particles of consecutive layers. */
const STAGGER = 0.3;
const FLOW_STAGGER = 0.8;
/** Flow particles are skipped on very large diagrams: hundreds of animations are noise, not signal. */
const MAX_COMETS = 120;

// Control characters XML 1.0 cannot carry; normalizeSpec strips them, esc() makes hand-built specs safe too.
const XML_BAD = /[\u0000-\u0008\u000B\u000C\u000E-\u001F]/g;

/** Escape text for an XML text node or a double-quoted attribute. */
export function esc(s: string): string {
  return s.replace(XML_BAD, "").replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;").replace(/'/g, "&#39;");
}

const FONT_HAND = '"Segoe Print","Bradley Hand","Chalkboard SE","Noteworthy","Chilanka","Segoe UI",system-ui,sans-serif';
const FONT_CLEAN = '"Segoe UI","Inter","Helvetica Neue",Arial,system-ui,sans-serif';
const LIGHT = "--bg:#fbfaf6;--ink:#1d1c1a;--mute:#6a665d;--edge:#55514a;--pill:#fffdf8;--pillLine:#d8d2c4;--fa:.13;--za:.07;--hatch:.34;";
const DARK = "--bg:#14161a;--ink:#ecebe6;--mute:#9d9a92;--edge:#b4b0a6;--pill:#1d2026;--pillLine:#3a3e46;--fa:.2;--za:.1;--hatch:.45;";
const DARK_COLORS: Record<string, string> = {
  blue: "#4aa3ff", purple: "#b17bf0", emerald: "#34d399", cyan: "#3cd3ee", amber: "#fbbf24", rose: "#f87171", carbon: "#d9d9d9",
};
const paletteCss = (scope: string, dark: boolean): string =>
  PALETTE.map((p) => `${scope} .c-${p.name}{--c:${dark ? (DARK_COLORS[p.name] ?? p.hex) : p.hex}}`).join("");

const STYLE = [
  `.sk{${LIGHT}}`,
  `.sk-hand{--font:${FONT_HAND}}.sk-clean{--font:${FONT_CLEAN}}`,
  paletteCss(".sk", false),
  `@media (prefers-color-scheme:dark){.sk-auto{${DARK}}${paletteCss(".sk-auto", true)}}`,
  `.sk-dark{${DARK}}${paletteCss(".sk-dark", true)}`,
  ".sk-bg{fill:var(--bg)}",
  ".sk text{font-family:var(--font);fill:var(--ink)}",
  `.sk .sk-title{font-size:${HEAD_PX}px;font-weight:700}`,
  `.sk .sk-sub{font-size:${HEAD_SUB_PX}px;fill:var(--mute)}`,
  `.sk .sk-t1{font-size:${TITLE_PX}px;font-weight:600}`,
  `.sk .sk-t2{font-size:${SUB_PX}px;fill:var(--mute)}`,
  `.sk .sk-zl{font-size:${ZONE_PX}px;font-weight:700;letter-spacing:.09em;fill:var(--c)}`,
  `.sk .sk-lt{font-size:${LABEL_PX}px;fill:var(--mute)}`,
  ".sk .sk-bt{font-size:12px;font-weight:700;fill:var(--bg)}",
  ".sk .sk-lgt{font-size:13px;fill:var(--mute)}",
  ".sk .sk-empty{font-size:16px;fill:var(--mute)}",
  ".sk-zfill{fill:var(--c);fill-opacity:var(--za);stroke:none}",
  ".sk-zline{fill:none;stroke:var(--c);stroke-opacity:.55;stroke-width:1.5;stroke-dasharray:7 7;stroke-linecap:round}",
  ".sk-fill{fill:var(--c);fill-opacity:var(--fa);stroke:none}",
  ".sk-line{fill:none;stroke:var(--c);stroke-width:1.9;stroke-linecap:round;stroke-linejoin:round}",
  ".sk-p2{stroke-width:1.2;opacity:.5}",
  ".sk-hatch{fill:none;stroke:var(--c);stroke-opacity:var(--hatch);stroke-width:1.2;stroke-linecap:round}",
  ".sk-edge .sk-line{stroke:var(--c,var(--edge));stroke-width:1.8}",
  ".sk-edge .sk-p2{stroke-width:1.1;opacity:.4}",
  ".sk-edge .sk-dash{stroke-dasharray:9 7}",
  ".sk-edge .sk-dot{stroke-dasharray:1.5 7}",
  ".sk-pill{fill:var(--pill);stroke:var(--pillLine);stroke-width:1}",
  ".sk-bdg{fill:var(--c,var(--ink))}",
  ".sk-lsw{fill:var(--c);fill-opacity:.25;stroke:var(--c);stroke-width:1.5}",
  ".sk-comet circle{fill:var(--c,var(--edge))}",
  "@keyframes sk-draw{from{stroke-dasharray:1 1;stroke-dashoffset:1}to{stroke-dasharray:1 1;stroke-dashoffset:0}}",
  "@keyframes sk-fade{from{opacity:0}to{opacity:1}}",
  "@media (prefers-reduced-motion:no-preference){",
  ".sk-live .sk-draw{animation:sk-draw .8s ease-out var(--d,0s) backwards}",
  ".sk-live .sk-fade{animation:sk-fade .55s ease-out var(--d,0s) backwards}",
  "}",
  "@media (prefers-reduced-motion:reduce){.sk-comet{display:none}}",
].join("\n");

const PALETTE_NAME = new Map(PALETTE.map((p) => [p.hex, p.name] as const));
const HEX = /^#[0-9a-f]{6}$/;

/** `class` (and `style`) attributes that carry a color through the `--c` custom property. */
function cattr(base: string, hex: string | null, extraStyle = ""): string {
  const safe = hex !== null && HEX.test(hex) ? hex : null;
  const name = safe ? PALETTE_NAME.get(safe) : undefined;
  const style = `${safe && !name ? `--c:${safe};` : ""}${extraStyle}`;
  return `class="${name ? `${base} c-${name}` : base}"${style ? ` style="${style}"` : ""}`;
}

const secs = (n: number): string => `${n.toFixed(2)}s`;

function renderZone(pz: PlacedZone, spec: SketchSpec): string {
  const rnd = mulberry32(hashString(`${spec.seed}|z|${pz.id}`));
  const base = rectSegs(pz.x, pz.y, pz.w, pz.h, 18);
  const fill = pathData(jitterSegs(base, rnd, 1.1, false), true);
  const outline = pathData(jitterSegs(base, rnd, 1.4, true));
  return `<g ${cattr("sk-zone", pz.zone.color, "--d:0s")} data-zone="${esc(pz.id)}">`
    + `<path class="sk-zfill sk-fade" d="${fill}"/><path class="sk-zline sk-fade" d="${outline}"/>`
    + `<text class="sk-zl sk-fade" x="${fmt(pz.x + 20)}" y="${fmt(pz.y + 29)}">${esc(pz.zone.label.toUpperCase())}</text></g>`;
}

/** Where a step badge sits on a node: its top-left, on the outline for the round shapes. */
function badgeSpot(pn: PlacedNode): { x: number; y: number } {
  switch (pn.node.shape) {
    case "ellipse": return { x: pn.cx - (pn.w / 2) * 0.7071, y: pn.cy - (pn.h / 2) * 0.7071 };
    case "diamond": return { x: pn.cx - pn.w / 4, y: pn.cy - pn.h / 4 };
    case "cylinder": return { x: pn.x + 6, y: pn.y + CYLINDER_CAP + 4 };
    default: return { x: pn.x + 6, y: pn.y + 6 };
  }
}

function badge(x: number, y: number, n: number): string {
  return `<g class="sk-badge sk-fade"><circle class="sk-bdg" cx="${fmt(x)}" cy="${fmt(y)}" r="11.5"/>`
    + `<text class="sk-bt" x="${fmt(x)}" y="${fmt(y + 4.2)}" text-anchor="middle">${n}</text></g>`;
}

function renderNode(pn: PlacedNode, spec: SketchSpec, pre: string): string {
  const n = pn.node;
  const rnd = mulberry32(hashString(`${spec.seed}|n|${n.id}`));
  const ink = sketchShape(n.shape, { x: pn.x, y: pn.y, w: pn.w, h: pn.h }, rnd);
  const tilt = n.shape === "note" ? ((hashString(n.id) % 5) - 2) * 0.6 : 0;
  const rot = tilt === 0 ? "" : ` transform="rotate(${tilt.toFixed(2)} ${fmt(pn.cx)} ${fmt(pn.cy)})"`;
  const out: string[] = [`<g ${cattr("sk-node", n.color, `--d:${secs(pn.layer * STAGGER)}`)} data-id="${esc(n.id)}"${rot}>`];
  out.push(`<path class="sk-fill sk-fade" d="${ink.fill}"/>`);
  if (n.fill !== "soft") {
    const clip = `${pre}-k${pn.index}`;
    const box = { x: pn.x, y: pn.y, w: pn.w, h: pn.h };
    const hatch = hatchPath(box, 1, 7, rnd) + (n.fill === "cross" ? hatchPath(box, -1, 7, rnd) : "");
    out.push(`<clipPath id="${clip}"><path d="${ink.fill}"/></clipPath>`);
    out.push(`<g clip-path="url(#${clip})"><path class="sk-hatch sk-fade" d="${hatch}"/></g>`);
  }
  out.push(`<path class="sk-line sk-draw" pathLength="1" d="${ink.strokes[0]}"/>`);
  out.push(`<path class="sk-line sk-p2 sk-draw" pathLength="1" d="${ink.strokes[1]}"/>`);
  for (const d of ink.extra) out.push(`<path class="sk-line sk-draw" pathLength="1" d="${d}"/>`);

  const blockH = pn.titleLines.length * TITLE_LH + (pn.subLines.length ? SUB_GAP + pn.subLines.length * SUB_LH : 0);
  let y = pn.cy + pn.textDy - blockH / 2;
  for (const line of pn.titleLines) {
    out.push(`<text class="sk-t1 sk-fade" x="${fmt(pn.cx)}" y="${fmt(y + TITLE_LH * 0.5 + TITLE_PX * 0.34)}" text-anchor="middle">${esc(line)}</text>`);
    y += TITLE_LH;
  }
  if (pn.subLines.length) y += SUB_GAP;
  for (const line of pn.subLines) {
    out.push(`<text class="sk-t2 sk-fade" x="${fmt(pn.cx)}" y="${fmt(y + SUB_LH * 0.5 + SUB_PX * 0.34)}" text-anchor="middle">${esc(line)}</text>`);
    y += SUB_LH;
  }
  if (n.step !== null) {
    const spot = badgeSpot(pn);
    out.push(badge(spot.x, spot.y, n.step));
  }
  out.push("</g>");
  return out.join("");
}

function comet(d: string, begin: number, dur: number, r: number, peak: number): string {
  const t = dur.toFixed(2);
  const b = begin.toFixed(2);
  return `<circle r="${r}" cx="0" cy="0" opacity="0">`
    + `<animateMotion dur="${t}s" begin="${b}s" repeatCount="indefinite" path="${d}" keyPoints="0;1;1" keyTimes="0;0.34;1" calcMode="linear"/>`
    + `<animate attributeName="opacity" dur="${t}s" begin="${b}s" repeatCount="indefinite" values="0;${peak};${peak};0;0" keyTimes="0;0.03;0.34;0.38;1"/>`
    + `</circle>`;
}

function renderEdge(pe: PlacedEdge, spec: SketchSpec): string {
  const e = pe.edge;
  const rnd = mulberry32(hashString(`${spec.seed}|e|${e.id}|${e.from}>${e.to}`));
  const solid = e.dash === "solid";
  const ink = sketchEdge(pe.path, rnd, solid);
  const dashCls = e.dash === "dashed" ? " sk-dash" : e.dash === "dotted" ? " sk-dot" : "";
  const out: string[] = [`<g ${cattr("sk-edge", e.color, `--d:${secs(pe.order * STAGGER + 0.25)}`)} data-from="${esc(e.from)}" data-to="${esc(e.to)}">`];
  out.push(`<path class="sk-line ${solid ? "sk-draw" : "sk-fade"}${dashCls}"${solid ? ' pathLength="1"' : ""} d="${ink.main}"/>`);
  if (ink.second) out.push(`<path class="sk-line sk-p2 sk-draw" pathLength="1" d="${ink.second}"/>`);
  let heads = "";
  if (e.arrow !== "none") heads += arrowHeadPath(pe.end, endTangent(pe.path), rnd);
  if (e.arrow === "both") heads += arrowHeadPath(pe.start, startTangent(pe.path), rnd);
  if (heads) out.push(`<path class="sk-line sk-fade" d="${heads}"/>`);
  out.push("</g>");
  return out.join("");
}

function renderEdgeLabel(pe: PlacedEdge): string {
  const e = pe.edge;
  if (!pe.label && e.step === null) return "";
  const out: string[] = [`<g ${cattr("sk-elbl", e.color, `--d:${secs(pe.order * STAGGER + 0.45)}`)}>`];
  let bx = pe.mid.x;
  if (pe.label) {
    const { w, h } = pe.label;
    out.push(`<g class="sk-fade"><rect class="sk-pill" x="${fmt(pe.mid.x - w / 2)}" y="${fmt(pe.mid.y - h / 2)}" width="${fmt(w)}" height="${fmt(h)}" rx="${h / 2}"/>`
      + `<text class="sk-lt" x="${fmt(pe.mid.x)}" y="${fmt(pe.mid.y + 4.2)}" text-anchor="middle">${esc(e.label)}</text></g>`);
    bx = pe.mid.x - w / 2 - 6;
  }
  if (e.step !== null) out.push(badge(bx, pe.mid.y, e.step));
  out.push("</g>");
  return out.join("");
}

/** Render one diagram as a standalone `<svg>` element. */
export function renderSvg(spec: SketchSpec, opts: RenderOptions = {}): string {
  const font: FontMode = opts.font === "clean" ? "clean" : "hand";
  const theme = themeOf(opts.theme);
  const live = opts.static !== true;
  const pre = sanitizeId(opts.idPrefix, "sk");
  const showTitle = opts.showTitle !== false;
  const L = layoutSpec(spec, { font, direction: opts.direction, header: showTitle, compact: opts.compact });
  const nodeColor = new Map(spec.nodes.map((n) => [n.id, n.color] as const));
  const label = showTitle && spec.title ? spec.title : "Diagram";

  const body: string[] = [];
  for (const z of L.zones) body.push(renderZone(z, spec));
  for (const e of L.edges) body.push(renderEdge(e, spec));
  if (live && L.edges.length > 0 && L.edges.length <= MAX_COMETS) {
    const dur = (L.maxOrder + 1) * FLOW_STAGGER + 2.6;
    for (const e of L.edges) {
      const d = pathData(e.path);
      const begin = 1.4 + e.order * FLOW_STAGGER;
      body.push(`<g ${cattr("sk-comet", e.edge.color ?? nodeColor.get(e.from) ?? null)}>`
        + comet(d, begin, dur, 3.8, 1) + comet(d, begin + 0.14, dur, 2.6, 0.5) + comet(d, begin + 0.28, dur, 1.8, 0.28) + "</g>");
    }
  }
  for (const n of L.nodes) body.push(renderNode(n, spec, pre));
  for (const e of L.edges) body.push(renderEdgeLabel(e));
  if (L.nodes.length === 0) {
    body.push(`<text class="sk-empty" x="${fmt(L.contentW / 2 || 0)}" y="40" text-anchor="middle">Empty diagram</text>`);
  }

  const head: string[] = [];
  if (L.title) head.push(`<text class="sk-title" x="${fmt(L.title.x)}" y="${fmt(L.title.y)}">${esc(spec.title)}</text>`);
  if (L.subtitle) head.push(`<text class="sk-sub" x="${fmt(L.subtitle.x)}" y="${fmt(L.subtitle.y)}">${esc(spec.subtitle)}</text>`);
  const legend: string[] = [];
  if (L.legend) {
    for (const it of L.legend.items) {
      legend.push(`<g ${cattr("sk-legend", it.color)}><rect class="sk-lsw" x="${fmt(it.x)}" y="${fmt(L.legend.y - 8)}" width="16" height="16" rx="5"/>`
        + `<text class="sk-lgt" x="${fmt(it.x + 25)}" y="${fmt(L.legend.y + 4.5)}">${esc(it.label)}</text></g>`);
    }
  }

  const classes = `sk sk-${font} sk-${theme}${live ? " sk-live" : ""}`;
  const ns = opts.embed ? "" : 'xmlns="http://www.w3.org/2000/svg" ';
  return `<svg ${ns}class="${classes}" viewBox="0 0 ${L.width} ${L.height}" width="${L.width}" height="${L.height}" role="img" aria-label="${esc(label)}">`
    + `<title>${esc(label)}</title><desc>${L.nodes.length} nodes, ${L.edges.length} connections</desc>`
    + `<style>${STYLE}</style>`
    + `<rect class="sk-bg" x="0" y="0" width="${L.width}" height="${L.height}"/>`
    + head.join("")
    + `<g transform="translate(${fmt(L.ox)} ${fmt(L.oy)})">${body.join("")}</g>`
    + legend.join("")
    + `</svg>`;
}
