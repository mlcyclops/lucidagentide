// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_frames.ts - P-WORLDS.KG5 (ADR-0711): the cabin's picture frames and digital frame, DOM half.
// While the Cabin shows, a small round + button floats over every EMPTY frame that is on screen; a filled frame shows a
// small pencil button only while the pointer is within HOVER_R px of its center. Either opens the frame dialog (a
// centered card inside the stage): Open image (pick, crop at the frame's aspect, Hang it renders the crop at the
// frame's real pixel size, JPEG 0.9 or PNG when the source had alpha), Paint (kgw_paint.ts), and for the digital frame
// a Slideshow tab (every image asset as a thumbnail; click to add or remove, drag or arrows to reorder, seconds per
// picture). A filled picture frame offers Replace and Take down. Uploads go through bridge.kgwAssetUpload; a refusal
// shows as one line in the dialog. Every async step checks a generation so a closed dialog drops late answers (an
// upload that landed is still hung).
//
// Coordinates: screenPoint() and the hover buttons are in CSS px relative to the stage's top-left corner.

import type { KgwAsset } from "../kgw_assets.ts";
import { pickFiles } from "./attach_ui.ts";
import { bridge } from "./bridge.ts";
import { esc } from "./format.ts";
import { icon } from "./icons.ts";
import { clampZoom, coverRect, fitInside, panBy, ZOOM_MAX, ZOOM_MIN, type Pan } from "./kgw_image_fit.ts";
import type { KgwStationId } from "./kgw_interact.ts";
import { FRAME_SECONDS } from "./kgw_model.ts";
import { mountPaint, type PaintPad } from "./kgw_paint.ts";
import { tipValue } from "./tip_text.ts";

export interface KgwFrameSlot { id: KgwStationId; aspect: number; px: { w: number; h: number } }

export interface KgwFramesDeps {
  stage: HTMLElement;
  slots(): readonly KgwFrameSlot[];
  /** Where a frame is on screen now (center), or null when not visible (the Grove, or behind the camera). */
  screenPoint(id: KgwStationId): { x: number; y: number } | null;
  /** The pictures hung in a frame (asset ids; the digital frame holds a playlist). */
  pictures(id: KgwStationId): readonly string[];
  /** Hang pictures (the view saves them and sends their URLs to the scene). */
  setPictures(id: KgwStationId, assetIds: string[]): void;
  /** The digital frame's seconds per picture. */
  interval(): number;
  setInterval(sec: number): void;
  /** The dialog closed (the view lets the camera go back to following the avatar). */
  onClose?(): void;
}

export type KgwFrameTab = "open" | "paint" | "slideshow";

export interface KgwFramesProbe {
  open: KgwStationId | null;
  buttons: { id: string; x: number; y: number }[];
  tab: KgwFrameTab | null;
  busy: boolean;
}

export interface KgwFrames {
  /** Repaint the hover buttons over the frames (call each frame or on a timer while the Cabin shows). */
  tick(mode: "grove" | "cabin"): void;
  /** Open the frame dialog for a frame (from its station, its hover button, or E at it). */
  open(id: KgwStationId): void;
  close(): void;
  isOpen(): boolean;
  /** Esc: closes the dialog (true), else false. */
  escape(): boolean;
  probe(): KgwFramesProbe;
}

/** How near (px) the pointer must be to a filled frame's center for its pencil button to show. */
export const HOVER_R = 60;
const IMAGE_MIME: Readonly<Record<string, string>> = { png: "image/png", jpg: "image/jpeg", jpeg: "image/jpeg", webp: "image/webp", gif: "image/gif" };
/** Sources past this are refused before decoding (the hung picture is re-encoded at the frame's size anyway). */
const SOURCE_BYTES_MAX = 40 * 1024 * 1024;
const JPEG_QUALITY = 0.9;
/** Room (px, both sides together) left around an aspect box for its wooden frame shadow. */
const FRAME_INSET = 16;
const RATIOS: readonly { a: number; label: string }[] = [
  { a: 4 / 3, label: "4:3" }, { a: 3 / 4, label: "3:4" }, { a: 16 / 9, label: "16:9" }, { a: 16 / 10, label: "16:10" },
];

const tipAttr = (title: string, desc?: string): string => esc(tipValue(title, desc));

function ratioLabel(s: KgwFrameSlot): string {
  const r = RATIOS.find((x) => Math.abs(x.a - s.aspect) < 0.01);
  return `${r ? `${r.label}, ` : ""}${s.px.w} x ${s.px.h}`;
}

/** The image MIME of a picked file (its type, else its extension), or null when it is not PNG, JPEG, WebP or GIF. */
function imageMime(f: File): string | null {
  const t = f.type.toLowerCase();
  if (Object.values(IMAGE_MIME).includes(t)) return t;
  const ext = f.name.toLowerCase().split(".").pop() ?? "";
  return IMAGE_MIME[ext] ?? null;
}

/** Whether any pixel of the bitmap is see-through (sampled at up to 256 px on the long side). */
function hasAlpha(bmp: ImageBitmap): boolean {
  const k = Math.min(1, 256 / Math.max(bmp.width, bmp.height));
  const w = Math.max(1, Math.round(bmp.width * k)), h = Math.max(1, Math.round(bmp.height * k));
  const c = document.createElement("canvas");
  c.width = w;
  c.height = h;
  const cx = c.getContext("2d", { willReadFrequently: true });
  if (!cx) return false;
  cx.drawImage(bmp, 0, 0, w, h);
  const data = cx.getImageData(0, 0, w, h).data;
  for (let i = 3; i < data.length; i += 4) if (data[i]! < 255) return true;
  return false;
}

function canvasBlob(c: HTMLCanvasElement, type: string, quality?: number): Promise<Blob | null> {
  const { promise, resolve } = Promise.withResolvers<Blob | null>();
  c.toBlob(resolve, type, quality);
  return promise;
}

interface Crop { bmp: ImageBitmap; alpha: boolean; name: string; zoom: number; pan: Pan }

interface HoverBtn { el: HTMLButtonElement; kind: "add" | "edit" | null; shown: boolean; x: number; y: number }

export function createFrames(d: KgwFramesDeps): KgwFrames {
  // ── hover buttons ──
  const layer = document.createElement("div");
  layer.className = "kgw-frame-btns";
  d.stage.appendChild(layer);
  const btns = new Map<KgwStationId, HoverBtn>();
  /** The pointer over the stage (stage px); `on` false once it leaves. */
  const pointer = { x: 0, y: 0, on: false };

  d.stage.addEventListener("pointermove", (e) => {
    const r = d.stage.getBoundingClientRect();
    pointer.x = e.clientX - r.left;
    pointer.y = e.clientY - r.top;
    pointer.on = true;
  });
  d.stage.addEventListener("pointerleave", () => { pointer.on = false; });

  layer.addEventListener("click", (e) => {
    const b = e.target instanceof Element ? e.target.closest<HTMLElement>("[data-frame-btn]") : null;
    const id = b?.dataset.frameBtn;
    const slot = id ? d.slots().find((s) => s.id === id) : undefined;
    if (slot) open(slot.id);
  });

  function hoverBtn(id: KgwStationId): HoverBtn {
    let b = btns.get(id);
    if (!b) {
      const el = document.createElement("button");
      el.type = "button";
      el.className = "kgw-frame-btn";
      el.dataset.frameBtn = id;
      el.hidden = true;
      layer.appendChild(el);
      b = { el, kind: null, shown: false, x: Number.NaN, y: Number.NaN };
      btns.set(id, b);
    }
    return b;
  }

  function setKind(b: HoverBtn, kind: "add" | "edit", digital: boolean): void {
    b.kind = kind;
    const label = kind === "add" ? "Add a picture" : digital ? "Change the slideshow" : "Change the picture";
    b.el.classList.toggle("edit", kind === "edit");
    b.el.setAttribute("aria-label", label);
    b.el.dataset.tip = tipValue(label);
    b.el.innerHTML = icon(kind === "add" ? "plus" : "pen", 14);
  }

  function tick(mode: "grove" | "cabin"): void {
    const live = mode === "cabin" && !dlg;
    for (const s of d.slots()) {
      const b = hoverBtn(s.id);
      const p = live ? d.screenPoint(s.id) : null;
      let show = false;
      if (p) {
        const filled = d.pictures(s.id).length > 0;
        const kind = filled ? "edit" : "add";
        if (b.kind !== kind) setKind(b, kind, s.id === "digital");
        show = !filled || (pointer.on && Math.hypot(pointer.x - p.x, pointer.y - p.y) <= HOVER_R);
        if (show && (Math.abs(p.x - b.x) > 0.25 || Math.abs(p.y - b.y) > 0.25)) {
          b.x = p.x;
          b.y = p.y;
          b.el.style.transform = `translate3d(${p.x.toFixed(1)}px,${p.y.toFixed(1)}px,0) translate(-50%,-50%)`;
        }
      }
      if (show !== b.shown) {
        b.shown = show;
        b.el.hidden = !show;
      }
    }
  }

  // ── the dialog ──
  type View = "filled" | KgwFrameTab;
  interface Dialog {
    slot: KgwFrameSlot;
    digital: boolean;
    panel: HTMLElement;
    view: View;
    replacing: boolean;
    busy: boolean;
    crop: Crop | null;
    paint: PaintPad | null;
    assets: KgwAsset[] | null;
    ro: ResizeObserver;
    returnTo: HTMLElement | null;
  }
  let dlg: Dialog | null = null;
  /** Bumped on every open and close; async work compares it to drop late answers. */
  let gen = 0;
  let drag: { id: number; x: number; y: number } | null = null;
  let dragFrom: number | null = null;

  const q = <T extends HTMLElement = HTMLElement>(g: Dialog, sel: string): T => g.panel.querySelector<T>(sel)!;

  function err(g: Dialog, text: string): void {
    const p = q(g, "[data-frame-err]");
    p.textContent = text;
    p.hidden = !text;
  }

  function note(g: Dialog, text: string): void {
    const p = q(g, "[data-frame-note]");
    p.textContent = text;
    p.hidden = !text;
  }

  function tabsFor(g: Dialog): KgwFrameTab[] {
    return g.digital ? ["slideshow", "open", "paint"] : ["open", "paint"];
  }

  const TAB_LABEL: Record<KgwFrameTab, string> = { open: "Open image", paint: "Paint", slideshow: "Slideshow" };

  function render(g: Dialog): void {
    const tabs = q(g, "[data-frame-tabs]");
    tabs.hidden = g.view === "filled";
    tabs.innerHTML = tabsFor(g).map((t) => `<button type="button" class="kgw-frame-tab" role="tab" data-frame-tab="${t}" aria-selected="${g.view === t}"><span>${esc(TAB_LABEL[t])}</span></button>`).join("");
    for (const pane of g.panel.querySelectorAll<HTMLElement>("[data-pane]")) pane.hidden = pane.dataset.pane !== g.view;
    if (g.view === "paint" && !g.paint) g.paint = mountPaint(q(g, "[data-pane=paint]"), { aspect: g.slot.aspect, px: g.slot.px });
    if (g.view === "slideshow") {
      if (!g.assets) void loadAssets(g);
      paintShow(g);
    }
    if (g.view === "filled") {
      const id = d.pictures(g.slot.id)[0];
      const img = q<HTMLImageElement>(g, "[data-frame-img]");
      if (id) img.src = bridge.kgwAssetUrl(id);
    }
    paintFooter(g);
    fitBoxes(g);
    lock(g);
  }

  function paintFooter(g: Dialog): void {
    const hang = g.digital ? "Add to the slideshow" : "Hang it";
    const cancel = g.replacing ? `<button type="button" class="btn-mini" data-frame-cancel>Cancel</button>` : "";
    let acts: string;
    if (g.view === "filled") {
      acts = `<button type="button" class="btn-mini" data-frame-down data-tip="${tipAttr("Take down", "Empty the frame. The picture stays in your pictures.")}">${icon("trash", 12)}<span>Take down</span></button>
        <button type="button" class="btn-mini ok" data-frame-replace data-tip="${tipAttr("Replace", "Open another image or paint a new one.")}"><span>Replace</span></button>`;
    } else if (g.view === "slideshow") {
      acts = `<button type="button" class="btn-mini ok" data-frame-done><span>Done</span></button>`;
    } else {
      const ready = g.view === "open" ? !!g.crop : true;
      acts = `${cancel}<button type="button" class="btn-mini ok primary" data-frame-hang${ready ? "" : " disabled"} title="${esc(hang)}">${icon("check", 12)}<span>${esc(hang)}</span></button>`;
    }
    q(g, "[data-frame-acts]").innerHTML = acts;
  }

  /** Disable the controls while an upload runs (the X stays live). */
  function lock(g: Dialog): void {
    for (const el of g.panel.querySelectorAll<HTMLButtonElement | HTMLInputElement | HTMLSelectElement>(".kgw-frame-tabs button, .kgw-frame-body button, .kgw-frame-body input, .kgw-frame-body select, .kgw-frame-f button")) {
      if (g.busy) { if (!el.disabled) { el.disabled = true; el.dataset.frameLocked = "1"; } } else if (el.dataset.frameLocked) { el.disabled = false; delete el.dataset.frameLocked; }
    }
    q(g, "[data-frame-spin]").hidden = !g.busy;
    g.panel.classList.toggle("busy", g.busy);
  }

  /** Size the visible pane's aspect box to fit its area, then redraw the crop. */
  function fitBoxes(g: Dialog): void {
    const pane = g.panel.querySelector<HTMLElement>(`[data-pane="${g.view}"]`);
    const box = pane?.querySelector<HTMLElement>("[data-box]");
    const area = box?.parentElement;
    if (!box || !area) return;
    const r = fitInside(g.slot.aspect, { w: area.clientWidth - FRAME_INSET, h: area.clientHeight - FRAME_INSET });
    box.style.width = `${Math.floor(r.w)}px`;
    box.style.height = `${Math.floor(r.h)}px`;
    if (g.view === "open") {
      const c = q<HTMLCanvasElement>(g, "[data-crop-canvas]");
      const dpr = Math.min(2, window.devicePixelRatio || 1);
      c.width = Math.max(1, Math.round(Math.floor(r.w) * dpr));
      c.height = Math.max(1, Math.round(Math.floor(r.h) * dpr));
      drawCrop(g);
    }
  }

  function drawCrop(g: Dialog): void {
    const crop = g.crop;
    if (!crop) return;
    const c = q<HTMLCanvasElement>(g, "[data-crop-canvas]");
    const cx = c.getContext("2d");
    if (!cx) return;
    const r = coverRect({ w: crop.bmp.width, h: crop.bmp.height }, g.slot.aspect, crop.zoom, crop.pan);
    cx.imageSmoothingQuality = "high";
    cx.clearRect(0, 0, c.width, c.height);
    cx.drawImage(crop.bmp, r.sx, r.sy, r.sw, r.sh, 0, 0, c.width, c.height);
  }

  function showCrop(g: Dialog): void {
    const has = !!g.crop;
    q(g, "[data-crop-canvas]").hidden = !has;
    q(g, "[data-crop-empty]").hidden = has;
    q(g, "[data-crop-tools]").hidden = !has;
    if (g.crop) q<HTMLInputElement>(g, "[data-crop-zoom]").value = String(g.crop.zoom);
    paintFooter(g);
    fitBoxes(g);
  }

  async function pick(g: Dialog): Promise<void> {
    err(g, "");
    const my = gen;
    const files = await pickFiles();
    if (my !== gen) return;
    const f = files[0];
    if (!f) return;
    if (!imageMime(f)) { err(g, "That file is not a PNG, JPEG, WebP or GIF image."); return; }
    if (f.size > SOURCE_BYTES_MAX) { err(g, "That image is too big to open (over 40 MB)."); return; }
    let bmp: ImageBitmap;
    try {
      bmp = await createImageBitmap(f);
    } catch {
      if (my === gen) err(g, "That image could not be read. Try another file.");
      return;
    }
    if (my !== gen) { bmp.close(); return; }
    const alpha = imageMime(f) === "image/jpeg" ? false : hasAlpha(bmp);
    g.crop?.bmp.close();
    g.crop = { bmp, alpha, name: f.name.replace(/\.[^.]+$/, "") || "picture", zoom: ZOOM_MIN, pan: { x: 0, y: 0 } };
    showCrop(g);
  }

  async function hang(g: Dialog): Promise<void> {
    if (g.busy) return;
    err(g, "");
    const my = gen;
    let blob: Blob | null;
    let name: string;
    let origin: "upload" | "painted";
    if (g.view === "open") {
      const crop = g.crop;
      if (!crop) return;
      const c = document.createElement("canvas");
      c.width = g.slot.px.w;
      c.height = g.slot.px.h;
      const cx = c.getContext("2d");
      if (!cx) { err(g, "Could not draw the picture."); return; }
      const r = coverRect({ w: crop.bmp.width, h: crop.bmp.height }, g.slot.aspect, crop.zoom, crop.pan);
      cx.imageSmoothingQuality = "high";
      cx.drawImage(crop.bmp, r.sx, r.sy, r.sw, r.sh, 0, 0, c.width, c.height);
      g.busy = true;
      lock(g);
      blob = await canvasBlob(c, crop.alpha ? "image/png" : "image/jpeg", crop.alpha ? undefined : JPEG_QUALITY);
      name = `${crop.name}.${crop.alpha ? "png" : "jpg"}`;
      origin = "upload";
    } else if (g.view === "paint" && g.paint) {
      if (!g.paint.dirty()) { err(g, "Paint something first."); return; }
      g.busy = true;
      lock(g);
      blob = await g.paint.toBlob();
      name = "painting.png";
      origin = "painted";
    } else return;
    const res = blob
      ? await bridge.kgwAssetUpload(blob, "image", name, origin).catch(() => ({ ok: false as const, error: "Could not reach the engine. Try again." }))
      : { ok: false as const, error: "Could not make the picture." };
    if (res.ok) {
      const id = g.slot.id;
      const aid = res.data.id;
      d.setPictures(id, g.digital ? [...d.pictures(id).filter((x) => x !== aid), aid] : [aid]);
    }
    if (my !== gen || dlg !== g) return;
    g.busy = false;
    if (!res.ok) { lock(g); err(g, res.error); return; }
    if (!g.digital) { close(); return; }
    if (g.view === "paint" && g.paint) g.paint.clear();
    g.assets = null;
    g.view = "slideshow";
    render(g);
    note(g, "Added to the slideshow.");
  }

  async function loadAssets(g: Dialog): Promise<void> {
    const my = gen;
    let list: KgwAsset[];
    try {
      list = await bridge.kgwAssets("image");
    } catch {
      list = [];
      if (my === gen) err(g, "Could not load your pictures.");
    }
    if (my !== gen || dlg !== g) return;
    g.assets = list;
    if (g.view === "slideshow") { paintShow(g); lock(g); }
  }

  function setList(g: Dialog, ids: string[]): void {
    d.setPictures(g.slot.id, ids);
    paintShow(g);
    lock(g);
  }

  function paintShow(g: Dialog): void {
    const list = d.pictures(g.slot.id);
    const thumb = (id: string): string => `<img src="${esc(bridge.kgwAssetUrl(id))}" alt="" loading="lazy" decoding="async" draggable="false">`;
    const nameOf = (id: string): string => g.assets?.find((a) => a.id === id)?.name ?? "Picture";
    q(g, "[data-show-list]").innerHTML = list.length
      ? `<ol class="kgw-frame-list">${list.map((id, i) => `<li class="kgw-frame-item" draggable="true" data-show-pos="${i}" title="${esc(nameOf(id))}">
          ${thumb(id)}<b class="kgw-frame-n">${i + 1}</b>
          <span class="kgw-frame-item-acts">
            <button type="button" class="viz-panel-btn" data-show-left="${i}" aria-label="Show earlier"${i === 0 ? " disabled" : ""}>${icon("expand", 10)}</button>
            <button type="button" class="viz-panel-btn" data-show-right="${i}" aria-label="Show later"${i === list.length - 1 ? " disabled" : ""}>${icon("collapse", 10)}</button>
            <button type="button" class="viz-panel-btn" data-show-drop="${i}" aria-label="Take it out of the slideshow">${icon("close", 10)}</button>
          </span></li>`).join("")}</ol>`
      : `<p class="kgw-frame-hint">The slideshow is empty. Click pictures below to add them, or open or paint a new one.</p>`;
    const assets = g.assets;
    q(g, "[data-show-grid]").innerHTML = !assets
      ? `<p class="kgw-frame-hint">Loading your pictures.</p>`
      : assets.length
        ? `<div class="kgw-frame-grid">${assets.map((a) => {
            const at = list.indexOf(a.id);
            return `<button type="button" class="kgw-frame-thumb${at >= 0 ? " on" : ""}" data-show-asset="${esc(a.id)}" aria-pressed="${at >= 0}" aria-label="${esc(a.name)}" title="${esc(a.name)}">${thumb(a.id)}${at >= 0 ? `<b class="kgw-frame-n">${at + 1}</b>` : ""}</button>`;
          }).join("")}</div>`
        : `<p class="kgw-frame-hint">No pictures yet. Open an image or paint one, and it joins the slideshow.</p>`;
  }

  function move(g: Dialog, from: number, to: number): void {
    const list = [...d.pictures(g.slot.id)];
    if (from < 0 || from >= list.length || to < 0 || to >= list.length || from === to) return;
    const [it] = list.splice(from, 1);
    if (it === undefined) return;
    list.splice(to, 0, it);
    setList(g, list);
  }

  function intervalOptions(): string {
    const cur = d.interval();
    const opts = FRAME_SECONDS.includes(cur) ? FRAME_SECONDS : [...FRAME_SECONDS, cur].sort((a, b) => a - b);
    return opts.map((s) => `<option value="${s}"${s === cur ? " selected" : ""}>${s} seconds</option>`).join("");
  }

  function open(id: KgwStationId): void {
    if (dlg?.slot.id === id) { dlg.panel.focus({ preventScroll: true }); return; }
    const slot = d.slots().find((s) => s.id === id);
    if (!slot) return;
    if (dlg) close();
    gen++;
    const digital = id === "digital";
    const title = digital ? "Digital frame" : "Picture frame";
    const panel = document.createElement("section");
    panel.className = "kgw-frame";
    panel.tabIndex = -1;
    panel.setAttribute("role", "dialog");
    panel.setAttribute("aria-modal", "true");
    panel.setAttribute("aria-label", title);
    panel.innerHTML = `
      <header class="kgw-frame-h">
        <span class="kgw-frame-shape" style="aspect-ratio:${slot.px.w} / ${slot.px.h}" aria-hidden="true"></span>
        <b class="kgw-frame-title" title="${esc(title)}">${esc(title)}</b>
        <span class="kgw-frame-ratio">${esc(ratioLabel(slot))}</span>
        <button type="button" class="viz-panel-btn" data-frame-close aria-label="Close" data-tip="${tipAttr("Close (Esc)")}">${icon("close", 12)}</button>
      </header>
      <nav class="kgw-frame-tabs" role="tablist" aria-label="${esc(title)}" data-frame-tabs></nav>
      <div class="kgw-frame-body">
        <div class="kgw-frame-pane" data-pane="filled" hidden>
          <div class="kgw-frame-area"><div class="kgw-frame-box" data-box><img class="kgw-frame-img" data-frame-img alt="The picture in this frame"></div></div>
        </div>
        <div class="kgw-frame-pane" data-pane="open" hidden>
          <div class="kgw-frame-area">
            <div class="kgw-frame-box" data-box>
              <canvas class="kgw-frame-crop" data-crop-canvas aria-label="The crop. Drag to move the picture, scroll to zoom." hidden></canvas>
              <div class="kgw-frame-empty" data-crop-empty>
                <button type="button" class="btn-mini ok" data-frame-pick>${icon("folder", 12)}<span>Pick an image</span></button>
                <p class="kgw-frame-hint">A PNG, JPEG, WebP or GIF. It is cut to the frame's shape, and you choose the part that shows.</p>
              </div>
            </div>
          </div>
          <div class="kgw-frame-row" data-crop-tools hidden>
            <label class="kgw-frame-zoom" data-tip="${tipAttr("Zoom", "Or scroll over the picture.")}"><span>Zoom</span><input type="range" min="${ZOOM_MIN}" max="${ZOOM_MAX}" step="0.01" value="${ZOOM_MIN}" data-crop-zoom aria-label="Zoom"></label>
            <button type="button" class="btn-mini" data-crop-fit data-tip="${tipAttr("Fit", "Show as much of the picture as the frame holds.")}"><span>Fit</span></button>
            <button type="button" class="btn-mini" data-frame-pick><span>Pick another</span></button>
          </div>
        </div>
        <div class="kgw-frame-pane kgw-frame-paint" data-pane="paint" hidden></div>
        <div class="kgw-frame-pane kgw-frame-show" data-pane="slideshow" hidden>
          <label class="kgw-frame-field"><span>Seconds per picture</span><select class="kgw-frame-in" data-show-interval>${digital ? intervalOptions() : ""}</select></label>
          <b class="kgw-frame-sub">In the slideshow</b>
          <div data-show-list></div>
          <b class="kgw-frame-sub">Your pictures</b>
          <div data-show-grid></div>
        </div>
      </div>
      <p class="kgw-frame-note" data-frame-note role="status" hidden></p>
      <footer class="kgw-frame-f">
        <p class="kgw-frame-err" data-frame-err role="alert" hidden></p>
        <span class="kgw-frame-spin" data-frame-spin aria-hidden="true" hidden></span>
        <span class="kgw-frame-acts" data-frame-acts></span>
      </footer>`;
    d.stage.appendChild(panel);
    const filled = d.pictures(id).length > 0;
    const g: Dialog = {
      slot, digital, panel,
      view: digital ? "slideshow" : filled ? "filled" : "open",
      replacing: false, busy: false, crop: null, paint: null, assets: null,
      ro: new ResizeObserver(() => { if (dlg === g) fitBoxes(g); }),
      returnTo: document.activeElement instanceof HTMLElement ? document.activeElement : null,
    };
    dlg = g;
    g.ro.observe(q(g, ".kgw-frame-body"));
    wire(g);
    render(g);
    panel.focus({ preventScroll: true });
  }

  function switchTo(g: Dialog, view: View): void {
    if (g.busy || g.view === view) return;
    err(g, "");
    note(g, "");
    g.view = view;
    render(g);
  }

  function wire(g: Dialog): void {
    const { panel } = g;
    panel.addEventListener("click", (e) => {
      const t = e.target instanceof Element ? e.target : null;
      if (!t || dlg !== g) return;
      if (t.closest("[data-frame-close]")) { close(); return; }
      if (g.busy) return;
      const tab = t.closest<HTMLElement>("[data-frame-tab]")?.dataset.frameTab;
      if (tab === "open" || tab === "paint" || tab === "slideshow") { switchTo(g, tab); return; }
      if (t.closest("[data-frame-pick]")) { void pick(g); return; }
      if (t.closest("[data-crop-fit]")) {
        if (g.crop) { g.crop.zoom = ZOOM_MIN; g.crop.pan = { x: 0, y: 0 }; q<HTMLInputElement>(g, "[data-crop-zoom]").value = String(ZOOM_MIN); drawCrop(g); }
        return;
      }
      if (t.closest("[data-frame-hang]")) { void hang(g); return; }
      if (t.closest("[data-frame-replace]")) { g.replacing = true; switchTo(g, "open"); return; }
      if (t.closest("[data-frame-cancel]")) { g.replacing = false; switchTo(g, "filled"); return; }
      if (t.closest("[data-frame-down]")) { d.setPictures(g.slot.id, []); close(); return; }
      if (t.closest("[data-frame-done]")) { close(); return; }
      const asset = t.closest<HTMLElement>("[data-show-asset]")?.dataset.showAsset;
      if (asset) {
        const list = d.pictures(g.slot.id);
        setList(g, list.includes(asset) ? list.filter((x) => x !== asset) : [...list, asset]);
        return;
      }
      const left = t.closest<HTMLElement>("[data-show-left]")?.dataset.showLeft;
      if (left !== undefined) { move(g, Number(left), Number(left) - 1); return; }
      const right = t.closest<HTMLElement>("[data-show-right]")?.dataset.showRight;
      if (right !== undefined) { move(g, Number(right), Number(right) + 1); return; }
      const drop = t.closest<HTMLElement>("[data-show-drop]")?.dataset.showDrop;
      if (drop !== undefined) setList(g, d.pictures(g.slot.id).filter((_, i) => i !== Number(drop)));
    });

    panel.addEventListener("change", (e) => {
      const t = e.target;
      if (dlg !== g || g.busy) return;
      if (t instanceof HTMLSelectElement && t.matches("[data-show-interval]")) {
        const v = Number(t.value);
        if (Number.isFinite(v) && v > 0) d.setInterval(v);
      }
    });

    const zoomIn = q<HTMLInputElement>(g, "[data-crop-zoom]");
    zoomIn.addEventListener("input", () => {
      if (!g.crop || g.busy) return;
      g.crop.zoom = clampZoom(Number(zoomIn.value));
      drawCrop(g);
    });

    const crop = q<HTMLCanvasElement>(g, "[data-crop-canvas]");
    crop.addEventListener("pointerdown", (e) => {
      if (e.button !== 0 || !g.crop || g.busy) return;
      e.preventDefault();
      crop.setPointerCapture(e.pointerId);
      drag = { id: e.pointerId, x: e.clientX, y: e.clientY };
      crop.classList.add("grabbing");
    });
    crop.addEventListener("pointermove", (e) => {
      const c = g.crop;
      if (!drag || e.pointerId !== drag.id || !c) return;
      const dx = e.clientX - drag.x, dy = e.clientY - drag.y;
      drag.x = e.clientX;
      drag.y = e.clientY;
      c.pan = panBy({ w: c.bmp.width, h: c.bmp.height }, g.slot.aspect, c.zoom, c.pan, dx, dy, { w: crop.clientWidth, h: crop.clientHeight });
      drawCrop(g);
    });
    const endDrag = (e: PointerEvent): void => {
      if (!drag || e.pointerId !== drag.id) return;
      drag = null;
      crop.classList.remove("grabbing");
      if (crop.hasPointerCapture(e.pointerId)) crop.releasePointerCapture(e.pointerId);
    };
    crop.addEventListener("pointerup", endDrag);
    crop.addEventListener("pointercancel", endDrag);
    crop.addEventListener("wheel", (e) => {
      if (!g.crop || g.busy) return;
      e.preventDefault();
      g.crop.zoom = clampZoom(g.crop.zoom * Math.exp(-e.deltaY * 0.0015));
      zoomIn.value = String(g.crop.zoom);
      drawCrop(g);
    }, { passive: false });

    // reorder the playlist by dragging its items
    panel.addEventListener("dragstart", (e) => {
      const li = e.target instanceof Element ? e.target.closest<HTMLElement>("[data-show-pos]") : null;
      if (!li || g.busy) return;
      dragFrom = Number(li.dataset.showPos);
      e.dataTransfer?.setData("text/plain", String(dragFrom));
      if (e.dataTransfer) e.dataTransfer.effectAllowed = "move";
      li.classList.add("dragging");
    });
    panel.addEventListener("dragover", (e) => {
      if (dragFrom === null) return;
      const li = e.target instanceof Element ? e.target.closest<HTMLElement>("[data-show-pos]") : null;
      if (!li) return;
      e.preventDefault();
      if (e.dataTransfer) e.dataTransfer.dropEffect = "move";
    });
    panel.addEventListener("drop", (e) => {
      const li = e.target instanceof Element ? e.target.closest<HTMLElement>("[data-show-pos]") : null;
      const from = dragFrom;
      dragFrom = null;
      if (!li || from === null) return;
      e.preventDefault();
      move(g, from, Number(li.dataset.showPos));
    });
    panel.addEventListener("dragend", () => {
      dragFrom = null;
      for (const el of panel.querySelectorAll(".kgw-frame-item.dragging")) el.classList.remove("dragging");
    });

    // keys typed in the dialog stay in it; Esc goes on to the world's handler (which calls escape())
    panel.addEventListener("keydown", (e) => { if (e.key !== "Escape") e.stopPropagation(); });
  }

  function close(): void {
    const g = dlg;
    if (!g) return;
    dlg = null;
    gen++;
    drag = null;
    dragFrom = null;
    const hadFocus = g.panel.contains(document.activeElement);
    g.ro.disconnect();
    g.paint?.destroy();
    g.crop?.bmp.close();
    g.panel.remove();
    if (hadFocus && g.returnTo?.isConnected) g.returnTo.focus({ preventScroll: true });
    d.onClose?.();
  }

  return {
    tick,
    open,
    close,
    isOpen: () => dlg !== null,
    escape() {
      if (!dlg) return false;
      close();
      return true;
    },
    probe() {
      const buttons: { id: string; x: number; y: number }[] = [];
      for (const [id, b] of btns) if (b.shown) buttons.push({ id, x: b.x, y: b.y });
      return { open: dlg?.slot.id ?? null, buttons, tab: dlg && dlg.view !== "filled" ? dlg.view : null, busy: dlg?.busy ?? false };
    },
  };
}
