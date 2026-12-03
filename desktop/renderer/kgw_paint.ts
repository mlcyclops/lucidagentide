// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_paint.ts - P-WORLDS.KG5 (ADR-0711): the picture frames' paint pad. The drawing canvas is the
// frame's real pixel size, shown scaled to fit its box, on warm canvas paper. Tools: a brush (pressure when a pen
// reports it), a flat translucent marker, an eraser (paints paper back), a fill bucket (kgw_image_fit.ts floodFill,
// bounded scanline with a tolerance), twelve natural swatches plus a custom color, a size slider, undo / redo (20
// ImageData snapshots; Ctrl+Z, Ctrl+Y or Ctrl+Shift+Z) and Clear. toBlob encodes PNG at the frame's size.

import { esc } from "./format.ts";
import { icon } from "./icons.ts";
import { fitInside, floodFill } from "./kgw_image_fit.ts";
import { tipValue } from "./tip_text.ts";

export interface PaintPad {
  toBlob(): Promise<Blob | null>;
  clear(): void;
  destroy(): void;
  /** Anything painted since the pad opened or was cleared. */
  dirty(): boolean;
}

type Tool = "brush" | "marker" | "eraser" | "fill";

export const PAINT_PAPER = "#f3ead8";
const UNDO_MAX = 20;
const FILL_TOLERANCE = 32;
const MARKER_ALPHA = 0.35;
const SIZE_MIN = 2, SIZE_MAX = 80, SIZE_DEFAULT = 12;

const SWATCHES: readonly { hex: string; name: string }[] = [
  { hex: "#2b2622", name: "Charcoal" },
  { hex: "#6b4a2f", name: "Bark" },
  { hex: "#b4532a", name: "Rust" },
  { hex: "#d39b2a", name: "Ochre" },
  { hex: "#f0c93c", name: "Sunflower" },
  { hex: "#6f7d3a", name: "Moss" },
  { hex: "#3f7d4e", name: "Leaf" },
  { hex: "#24533f", name: "Pine" },
  { hex: "#3b6e8f", name: "River" },
  { hex: "#8fbfd9", name: "Sky" },
  { hex: "#6d4767", name: "Plum" },
  { hex: "#fbf7ee", name: "Cream" },
];

const TOOLS: readonly { id: Tool; label: string; tip: string }[] = [
  { id: "brush", label: "Brush", tip: "Round strokes. A pen draws thicker when you press harder." },
  { id: "marker", label: "Marker", tip: "Flat, see-through strokes for washes and shading." },
  { id: "eraser", label: "Eraser", tip: "Paints the paper back." },
  { id: "fill", label: "Fill", tip: "Click an area to fill it with the color." },
];

const tipAttr = (title: string, desc?: string): string => esc(tipValue(title, desc));

function hexRgb(hex: string): [number, number, number] {
  const n = Number.parseInt(hex.replace("#", "").slice(0, 6), 16);
  return Number.isFinite(n) ? [(n >> 16) & 255, (n >> 8) & 255, n & 255] : [0, 0, 0];
}

export function mountPaint(host: HTMLElement, o: { aspect: number; px: { w: number; h: number } }): PaintPad {
  let tool: Tool = "brush";
  let color = SWATCHES[0]!.hex;
  let size = SIZE_DEFAULT;
  let isDirty = false;
  const undo: ImageData[] = [];
  const redo: ImageData[] = [];

  const root = document.createElement("div");
  root.className = "kgw-paint";
  root.tabIndex = -1;
  root.innerHTML = `
    <div class="kgw-paint-tools" role="toolbar" aria-label="Paint tools">
      <div class="kgw-paint-group" role="radiogroup" aria-label="Tool">
        ${TOOLS.map((t) => `<button type="button" class="btn-mini kgw-paint-tool" role="radio" data-paint-tool="${t.id}" aria-checked="${t.id === tool}" data-tip="${tipAttr(t.label, t.tip)}"><span>${esc(t.label)}</span></button>`).join("")}
      </div>
      <div class="kgw-paint-swatches" role="radiogroup" aria-label="Color">
        ${SWATCHES.map((s) => `<button type="button" class="kgw-paint-sw" role="radio" data-paint-color="${s.hex}" aria-checked="${s.hex === color}" aria-label="${esc(s.name)}" data-tip="${tipAttr(s.name)}" style="--sw:${s.hex}"></button>`).join("")}
        <input type="color" class="kgw-paint-custom" data-paint-custom value="${color}" aria-label="Custom color" data-tip="${tipAttr("Custom color", "Any color you like.")}">
      </div>
      <label class="kgw-paint-size" data-tip="${tipAttr("Size", "How wide the brush, marker and eraser are.")}"><span>Size</span><input type="range" min="${SIZE_MIN}" max="${SIZE_MAX}" step="1" value="${size}" data-paint-size aria-label="Brush size"></label>
      <div class="kgw-paint-group">
        <button type="button" class="btn-mini" data-paint-undo aria-label="Undo" data-tip="${tipAttr("Undo", "Ctrl+Z")}" disabled><span>Undo</span></button>
        <button type="button" class="btn-mini" data-paint-redo aria-label="Redo" data-tip="${tipAttr("Redo", "Ctrl+Y")}" disabled><span>Redo</span></button>
        <button type="button" class="btn-mini" data-paint-clear data-tip="${tipAttr("Clear", "Start again on fresh paper. Undo brings it back.")}">${icon("trash", 12)}<span>Clear</span></button>
      </div>
    </div>
    <div class="kgw-paint-pad" data-paint-pad><canvas class="kgw-paint-canvas" data-paint-canvas aria-label="Painting"></canvas></div>`;
  host.appendChild(root);

  const $ = <T extends HTMLElement = HTMLElement>(sel: string): T => root.querySelector<T>(sel)!;
  const pad = $("[data-paint-pad]");
  const canvas = $<HTMLCanvasElement>("[data-paint-canvas]");
  canvas.width = o.px.w;
  canvas.height = o.px.h;
  const ctx = canvas.getContext("2d", { willReadFrequently: true })!;
  /** The marker's stroke is redrawn whole on every move over this copy of the canvas, so its overlaps stay even. */
  const base = document.createElement("canvas");
  base.width = o.px.w;
  base.height = o.px.h;
  const baseCtx = base.getContext("2d")!;
  const undoBtn = $<HTMLButtonElement>("[data-paint-undo]");
  const redoBtn = $<HTMLButtonElement>("[data-paint-redo]");

  function paper(): void {
    ctx.save();
    ctx.globalAlpha = 1;
    ctx.globalCompositeOperation = "source-over";
    ctx.fillStyle = PAINT_PAPER;
    ctx.fillRect(0, 0, o.px.w, o.px.h);
    ctx.restore();
  }
  paper();

  function syncHistory(): void {
    undoBtn.disabled = undo.length === 0;
    redoBtn.disabled = redo.length === 0;
  }

  /** Snapshot the canvas before a change. */
  function checkpoint(): void {
    undo.push(ctx.getImageData(0, 0, o.px.w, o.px.h));
    if (undo.length > UNDO_MAX) undo.shift();
    redo.length = 0;
    syncHistory();
  }

  function step(from: ImageData[], to: ImageData[]): void {
    const snap = from.pop();
    if (!snap) return;
    to.push(ctx.getImageData(0, 0, o.px.w, o.px.h));
    ctx.putImageData(snap, 0, 0);
    isDirty = true;
    syncHistory();
  }

  function fit(): void {
    // 16 px leaves room for the wooden frame shadow around the canvas
    const r = fitInside(o.aspect, { w: pad.clientWidth - 16, h: pad.clientHeight - 16 });
    canvas.style.width = `${Math.floor(r.w)}px`;
    canvas.style.height = `${Math.floor(r.h)}px`;
  }
  const ro = new ResizeObserver(fit);
  ro.observe(pad);
  fit();

  function paintTool(): void {
    for (const b of root.querySelectorAll<HTMLElement>("[data-paint-tool]")) b.setAttribute("aria-checked", String(b.dataset.paintTool === tool));
    canvas.dataset.tool = tool;
  }
  function paintColor(): void {
    for (const b of root.querySelectorAll<HTMLElement>("[data-paint-color]")) b.setAttribute("aria-checked", String(b.dataset.paintColor === color));
  }
  paintTool();

  // ── drawing ──
  let drawing: { id: number; x: number; y: number; pts: number[] } | null = null;

  function toCanvas(e: PointerEvent): { x: number; y: number } {
    const r = canvas.getBoundingClientRect();
    return { x: ((e.clientX - r.left) * o.px.w) / Math.max(1, r.width), y: ((e.clientY - r.top) * o.px.h) / Math.max(1, r.height) };
  }

  function widthFor(e: PointerEvent): number {
    const w = tool === "marker" ? size * 1.6 : size;
    return e.pointerType === "pen" && e.pressure > 0 ? w * (0.3 + 1.4 * e.pressure) : w;
  }

  function dab(x: number, y: number, w: number): void {
    ctx.fillStyle = tool === "eraser" ? PAINT_PAPER : color;
    ctx.beginPath();
    ctx.arc(x, y, w / 2, 0, Math.PI * 2);
    ctx.fill();
  }

  function segment(x0: number, y0: number, x1: number, y1: number, w: number): void {
    ctx.strokeStyle = tool === "eraser" ? PAINT_PAPER : color;
    ctx.lineWidth = w;
    ctx.lineCap = "round";
    ctx.lineJoin = "round";
    ctx.beginPath();
    ctx.moveTo(x0, y0);
    ctx.lineTo(x1, y1);
    ctx.stroke();
  }

  /** The whole marker stroke over the canvas as it was when the stroke began. */
  function markerStroke(pts: readonly number[]): void {
    ctx.drawImage(base, 0, 0);
    ctx.save();
    ctx.globalAlpha = MARKER_ALPHA;
    ctx.strokeStyle = color;
    ctx.fillStyle = color;
    ctx.lineCap = "butt";
    ctx.lineJoin = "round";
    ctx.beginPath();
    // pts is x, y, w triples; the marker keeps the first width (a flat chisel tip).
    const w = pts[2] ?? size;
    ctx.lineWidth = w;
    if (pts.length <= 3) ctx.fillRect((pts[0] ?? 0) - w / 2, (pts[1] ?? 0) - w / 4, w, w / 2);
    else {
      ctx.moveTo(pts[0] ?? 0, pts[1] ?? 0);
      for (let i = 3; i + 1 < pts.length; i += 3) ctx.lineTo(pts[i]!, pts[i + 1]!);
      ctx.stroke();
    }
    ctx.restore();
  }

  function onDown(e: PointerEvent): void {
    if (e.button !== 0 || drawing) return;
    e.preventDefault();
    root.focus({ preventScroll: true });
    const p = toCanvas(e);
    if (tool === "fill") {
      const img = ctx.getImageData(0, 0, o.px.w, o.px.h);
      if (floodFill(img, p.x, p.y, hexRgb(color), FILL_TOLERANCE) > 0) {
        checkpoint();
        ctx.putImageData(img, 0, 0);
        isDirty = true;
      }
      return;
    }
    checkpoint();
    canvas.setPointerCapture(e.pointerId);
    const w = widthFor(e);
    drawing = { id: e.pointerId, x: p.x, y: p.y, pts: [p.x, p.y, w] };
    if (tool === "marker") {
      baseCtx.clearRect(0, 0, o.px.w, o.px.h);
      baseCtx.drawImage(canvas, 0, 0);
      markerStroke(drawing.pts);
    } else dab(p.x, p.y, w);
    isDirty = true;
  }

  function onMove(e: PointerEvent): void {
    if (!drawing || e.pointerId !== drawing.id) return;
    const events = typeof e.getCoalescedEvents === "function" ? e.getCoalescedEvents() : [];
    const list = events.length ? events : [e];
    for (const ev of list) {
      const p = toCanvas(ev);
      if (tool === "marker") drawing.pts.push(p.x, p.y, widthFor(ev));
      else segment(drawing.x, drawing.y, p.x, p.y, widthFor(ev));
      drawing.x = p.x;
      drawing.y = p.y;
    }
    if (tool === "marker") markerStroke(drawing.pts);
  }

  function onUp(e: PointerEvent): void {
    if (!drawing || e.pointerId !== drawing.id) return;
    drawing = null;
    if (canvas.hasPointerCapture(e.pointerId)) canvas.releasePointerCapture(e.pointerId);
  }

  canvas.addEventListener("pointerdown", onDown);
  canvas.addEventListener("pointermove", onMove);
  canvas.addEventListener("pointerup", onUp);
  canvas.addEventListener("pointercancel", onUp);

  // ── controls ──
  function clear(): void {
    checkpoint();
    paper();
    isDirty = false;
  }

  root.addEventListener("click", (e) => {
    const t = (e.target as HTMLElement).closest<HTMLElement>("button");
    if (!t || !root.contains(t)) return;
    const toolId = t.dataset.paintTool;
    if (toolId) {
      tool = TOOLS.find((x) => x.id === toolId)?.id ?? "brush";
      paintTool();
      return;
    }
    const c = t.dataset.paintColor;
    if (c) {
      color = c;
      $<HTMLInputElement>("[data-paint-custom]").value = c;
      if (tool === "eraser") { tool = "brush"; paintTool(); }
      paintColor();
      return;
    }
    if (t.hasAttribute("data-paint-undo")) step(undo, redo);
    else if (t.hasAttribute("data-paint-redo")) step(redo, undo);
    else if (t.hasAttribute("data-paint-clear")) clear();
  });

  $<HTMLInputElement>("[data-paint-custom]").addEventListener("input", (e) => {
    color = (e.target as HTMLInputElement).value;
    if (tool === "eraser") { tool = "brush"; paintTool(); }
    paintColor();
  });

  $<HTMLInputElement>("[data-paint-size]").addEventListener("input", (e) => {
    const v = Number((e.target as HTMLInputElement).value);
    size = Number.isFinite(v) ? Math.min(SIZE_MAX, Math.max(SIZE_MIN, v)) : SIZE_DEFAULT;
  });

  root.addEventListener("keydown", (e) => {
    if (!(e.ctrlKey || e.metaKey) || e.altKey) return;
    const k = e.key.toLowerCase();
    if (k === "z" && !e.shiftKey) step(undo, redo);
    else if (k === "y" || (k === "z" && e.shiftKey)) step(redo, undo);
    else return;
    e.preventDefault();
    e.stopPropagation();
  });

  return {
    toBlob() {
      const { promise, resolve } = Promise.withResolvers<Blob | null>();
      canvas.toBlob(resolve, "image/png");
      return promise;
    },
    clear,
    destroy() {
      ro.disconnect();
      drawing = null;
      undo.length = 0;
      redo.length = 0;
      root.remove();
    },
    dirty: () => isDirty,
  };
}
