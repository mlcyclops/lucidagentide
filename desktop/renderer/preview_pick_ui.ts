// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/preview_pick_ui.ts - P-PICK.1 (ADR-0786): Pick element in the Preview panel.
//
// The Pick button (or Ctrl+Shift+C, Cmd+Shift+C on a Mac) arms pick mode in the visible preview frame through the
// inspect bridge. The frame reports the hovered element's box and label; this module draws the highlight over the
// frame (a layer that never takes the pointer, so the page keeps getting the hover). A click in the frame is a pick:
// the frame sends the selector, capped HTML, style subset and box, this module captures the element (the desktop
// app's capture seam; a browser build has none and says so), and a small card asks for an optional note. Attach puts
// a Markdown context item (plus the screenshot) on the main composer through its attachment tray, which stages and
// scans it fail-closed; at send it is fenced as untrusted (invariant 5). Pick stays on for more picks; Esc closes
// the card first, then stops.
//
// Everything from the frame is page-derived: it reaches the DOM through textContent and DOM properties only.

import { intersectRect, isPickShortcut, mapFrameRect, parsePickRect, parsePickResult, pickContextDoc, pickFileName, pickHoverText, pickShotName, toLayerRect, type FrameBox, type PickedElement, type PickRect, type WinRect } from "../preview_pick.ts";
import { esc } from "./format.ts";
import { isMac } from "./platform.ts";
import { tipValue } from "./tip_text.ts";
import { showToast } from "./ui.ts";

export interface PreviewPickDeps {
  button: HTMLButtonElement | null;
  /** #preview: picking stops when the panel closes. */
  panel: HTMLElement | null;
  /** #prevBody: hosts the highlight layer and the card. */
  body: HTMLElement | null;
  /** The visible lane's frame. */
  frame(): HTMLIFrameElement | null;
  /** The previewed file or URL as the panel shows it (never the frame's own address). */
  page(): string;
  /** Put away anything that sits over the frame and would take the pointer (markup tools, pan). */
  beforeStart(): void;
  /** The inspect bridge's request/answer channel (app.ts runInspectOnFrame). */
  inspect(frame: HTMLIFrameElement, id: string, command: unknown, timeoutMs: number): Promise<unknown>;
  /** Capture a window rect (CSS px) as a PNG data URL; null in a browser build, which cannot capture. */
  capture: ((rect: WinRect) => Promise<string | null>) | null;
  /** Put files on the main composer; `display` labels a file's chip. */
  attach(files: File[], display: ReadonlyMap<File, string>): Promise<void>;
}

export interface PreviewPick {
  toggle(): void;
  stop(): void;
  active(): boolean;
}

const START_MS = 1500;
/** S12: the keys that move the frame's highlight (preview_pick.ts PICK_MODE_JS reads the same from inside the frame). */
const PICK_DIRS: Readonly<Record<string, string>> = { ArrowDown: "next", ArrowUp: "prev", ArrowLeft: "parent", ArrowRight: "child" };
const NO_CAPTURE = "not captured (the browser build cannot capture the preview; the desktop app attaches one)";
const PICK_SVG = `<svg class="ic" viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M14.5 4.5H6A1.5 1.5 0 0 0 4.5 6v8.5"/><path d="M4.5 18v.5A1.5 1.5 0 0 0 6 20h.5"/><path d="M18 4.5h.5A1.5 1.5 0 0 1 20 6v.5"/><path d="M11 11l8.5 3.3-3.7 1.4-1.4 3.7z"/></svg>`;

/** The shortcut as this OS writes it. */
export function pickShortcutLabel(): string {
  return isMac() ? "\u2318\u21e7C" : "Ctrl+Shift+C";
}

/** The Pick button for the Preview header (P-PREVIEW.20 keeps the header to the actions used every minute). */
export function pickButtonHtml(): string {
  const tip = tipValue(`Pick element \u00b7 ${pickShortcutLabel()}`, "Hover the page and click an element to attach its selector, HTML, styles and a screenshot to the chat. Pick as many as you like; Esc stops.");
  // S12 (review of #868): the button names itself (its label can collapse to the icon in a narrow header).
  return `<button class="btn-mini" id="prevPick" aria-pressed="false" aria-label="Pick element" aria-keyshortcuts="${isMac() ? "Meta+Shift+C" : "Control+Shift+C"}" data-tip="${esc(tip)}">${PICK_SVG}<span class="bl">Pick</span></button>`;
}

const rec = (v: unknown): Record<string, unknown> => (v && typeof v === "object" && !Array.isArray(v) ? v as Record<string, unknown> : {});

function part(cls: string, tag = "div"): HTMLElement {
  const n = document.createElement(tag);
  n.className = cls;
  return n;
}

/** A PNG data URL as a File for the composer's image path; null when it is not one. */
function pngFile(dataUrl: string, name: string): File | null {
  const comma = dataUrl.indexOf(",");
  if (!dataUrl.startsWith("data:image/png;base64,") || comma < 0) return null;
  try {
    const bin = atob(dataUrl.slice(comma + 1));
    return new File([Uint8Array.from(bin, (c) => c.charCodeAt(0))], name, { type: "image/png" });
  } catch { return null; }
}

/** Wire Pick element to the Preview panel. Call once, after the shell exists. */
export function mountPreviewPick(deps: PreviewPickDeps): PreviewPick {
  let on = false;
  let starting = false;
  let bound: HTMLIFrameElement | null = null;
  let card: HTMLElement | null = null;
  let seq = 0;
  let picks = 0;

  const layer = part("pick-layer");
  layer.id = "prevPickLayer";
  layer.hidden = true;
  const box = part("pick-box");
  const tag = part("pick-tag");
  box.setAttribute("aria-hidden", "true");
  tag.setAttribute("aria-hidden", "true");
  const hint = part("pick-hint");
  hint.setAttribute("role", "status");
  hint.textContent = "Click an element to pick it, or use the arrow keys and Enter. Esc stops.";
  box.hidden = true;
  tag.hidden = true;
  layer.append(box, tag, hint);
  deps.body?.appendChild(layer);

  const nextId = (): string => `pick-${Date.now().toString(36)}-${++seq}`;
  const frameBox = (f: HTMLIFrameElement): FrameBox => {
    const r = f.getBoundingClientRect();
    return { left: r.left, top: r.top, width: r.width, offsetWidth: f.offsetWidth, clientLeft: f.clientLeft, clientTop: f.clientTop };
  };
  const bodyRect = (): WinRect => {
    const r = deps.body?.getBoundingClientRect();
    return r ? { x: r.left, y: r.top, width: r.width, height: r.height } : { x: 0, y: 0, width: 0, height: 0 };
  };
  const syncButton = (): void => {
    deps.button?.classList.toggle("on", on);
    deps.button?.setAttribute("aria-pressed", String(on));
  };
  const hideHover = (): void => { box.hidden = true; tag.hidden = true; };
  /** S11 (review of #868): closing the card (Esc, Cancel, Attach, a stop) puts focus back on the Pick button when it
   *  was in the card, never on the page body. */
  const closeCard = (): void => {
    if (!card) return;
    const a = document.activeElement;
    const back = !a || a === document.body || card.contains(a);
    card.remove();
    card = null;
    if (back) deps.button?.focus();
  };
  /** A window rect in the layer's own CSS px (the browser build CSS-zooms #app), plus the layer's own size. */
  const inLayer = (r: WinRect): { rect: WinRect; width: number; height: number } => {
    const l = layer.getBoundingClientRect();
    return { rect: toLayerRect(r, { left: l.left, top: l.top, width: l.width, offsetWidth: layer.offsetWidth }), width: layer.offsetWidth, height: layer.offsetHeight };
  };

  function paintHover(rect: PickRect, label: string): void {
    if (!bound || card) return;
    const { rect: w, width, height } = inLayer(mapFrameRect(rect, frameBox(bound)));
    box.style.left = `${w.x}px`;
    box.style.top = `${w.y}px`;
    box.style.width = `${w.width}px`;
    box.style.height = `${w.height}px`;
    box.hidden = false;
    tag.textContent = pickHoverText(label, rect);
    tag.hidden = false;
    // The label sits above the box, or under it when the box touches the top edge.
    tag.style.left = `${Math.max(4, Math.min(w.x, width - tag.offsetWidth - 4))}px`;
    tag.style.top = `${w.y >= tag.offsetHeight + 6 ? w.y - tag.offsetHeight - 4 : Math.min(w.y + w.height + 4, height - tag.offsetHeight - 4)}px`;
  }

  const frameWatch = new MutationObserver(() => { if (bound?.hidden) stop(); });
  const onFrameLoad = (): void => {
    // A reload or a new page drops the frame's pick state: arm it again, or stop when the new page cannot pick.
    const f = bound;
    if (!f) return;
    closeCard();
    hideHover();
    void deps.inspect(f, nextId(), { pick: "start" }, START_MS).then((r) => { if (bound === f && rec(r).ok !== true) stop(); });
  };

  async function start(): Promise<void> {
    if (on || starting) return;
    const f = deps.frame();
    if (!f || f.hidden || !deps.page()) {
      showToast({ tone: "info", title: "Nothing to pick from", desc: "Open a local HTML file in the preview first.", timeout: 3200 });
      return;
    }
    starting = true;
    deps.beforeStart();
    const r = rec(await deps.inspect(f, nextId(), { pick: "start" }, START_MS).catch(() => null));
    starting = false;
    if (r.ok !== true) {
      showToast({ tone: "warn", title: "This page cannot be picked", desc: "Pick works on HTML files the preview serves from this computer. Remote sites, images and PDFs give no element access.", timeout: 5200 });
      return;
    }
    if (deps.frame() !== f || f.hidden || deps.panel?.hidden) { void deps.inspect(f, nextId(), { pick: "stop" }, START_MS); return; }
    on = true;
    bound = f;
    f.addEventListener("load", onFrameLoad);
    frameWatch.observe(f, { attributes: true, attributeFilter: ["hidden"] });
    hideHover();
    layer.hidden = false;
    syncButton();
  }

  function stop(): void {
    if (!on) return;
    on = false;
    const f = bound;
    bound = null;
    closeCard();
    frameWatch.disconnect();
    hideHover();
    layer.hidden = true;
    syncButton();
    if (f) {
      f.removeEventListener("load", onFrameLoad);
      void deps.inspect(f, nextId(), { pick: "stop" }, START_MS);
    }
  }

  async function attach(p: PickedElement, png: string | null, shot: string, note: string): Promise<void> {
    const n = ++picks;
    const doc = pickContextDoc(p, { page: deps.page(), note, shot: png ? `attached as an image (${pickShotName(n)})` : shot });
    const file = new File([doc], pickFileName(n), { type: "text/markdown" });
    const files = [file];
    const img = png ? pngFile(png, pickShotName(n)) : null;
    if (img) files.push(img);
    closeCard();
    await deps.attach(files, new Map([[file, p.selector]]));
    showToast({ tone: "ok", title: "Element added to the composer", desc: "It is scanned before it can be sent. Pick another, or press Esc to stop.", timeout: 2600 });
  }

  function openCard(p: PickedElement, png: string | null, shot: string, el: WinRect): void {
    closeCard();
    const c = part("pick-card");
    c.setAttribute("role", "dialog");
    c.setAttribute("aria-label", "Picked element");
    const title = part("pick-card-title");
    title.textContent = p.unique ? "Picked element" : "Picked element (selector not confirmed unique)";
    const sel = part("pick-card-sel", "code");
    sel.textContent = p.selector;
    sel.setAttribute("data-tip", tipValue(p.selector));
    let shotEl: HTMLElement;
    if (png) {
      const img = document.createElement("img");
      img.className = "pick-card-shot";
      img.alt = "Screenshot of the picked element";
      img.src = png;
      shotEl = img;
    } else {
      shotEl = part("pick-card-muted");
      shotEl.textContent = `No screenshot: ${shot.replace(/^not captured \(|\)$/g, "")}.`;
    }
    const note = document.createElement("input");
    note.className = "pick-card-note";
    note.type = "text";
    note.maxLength = 1000;
    note.spellcheck = true;
    note.placeholder = "Note for the agent (optional)";
    note.setAttribute("aria-label", "Note for the agent (optional)");
    const actions = part("pick-card-actions");
    const cancel = part("btn-mini", "button") as HTMLButtonElement;
    cancel.type = "button";
    cancel.textContent = "Cancel";
    cancel.setAttribute("data-pick-cancel", "");
    const go = part("btn-mini pick-card-go", "button") as HTMLButtonElement;
    go.type = "button";
    go.textContent = "Attach to chat";
    go.setAttribute("data-pick-attach", "");
    actions.append(cancel, go);
    c.append(title, sel, shotEl, note, actions);
    layer.appendChild(c);
    card = c;
    const run = (): void => { go.disabled = true; void attach(p, png, shot, note.value); };
    go.addEventListener("click", run);
    cancel.addEventListener("click", closeCard);
    note.addEventListener("keydown", (e) => { if (e.key === "Enter") { e.preventDefault(); run(); } });
    // S11 (review of #868): the card is a dialog, so Tab and Shift+Tab stay in it (note, Cancel, Attach).
    c.addEventListener("keydown", (e) => {
      if (e.key !== "Tab") return;
      const stops = [note, cancel, go].filter((x) => !x.disabled);
      const at = stops.indexOf(document.activeElement as HTMLInputElement | HTMLButtonElement);
      e.preventDefault();
      stops[(at + (e.shiftKey ? stops.length - 1 : 1)) % stops.length]?.focus();
    });
    // Beside the element: under it when there is room, else above it, always inside the panel.
    const { rect: r, width, height } = inLayer(el);
    const left = Math.max(8, Math.min(r.x, width - c.offsetWidth - 8));
    const below = r.y + r.height + 8;
    const above = r.y - c.offsetHeight - 8;
    const top = below + c.offsetHeight <= height - 8 ? below : above >= 8 ? above : Math.max(8, height - c.offsetHeight - 8);
    c.style.left = `${left}px`;
    c.style.top = `${top}px`;
    note.focus();
  }

  async function select(raw: unknown): Promise<void> {
    const f = bound;
    if (!f || card) return;
    const p = parsePickResult(raw);
    if (!p) {
      showToast({ tone: "warn", title: "That element could not be read", desc: "Try the element around it, or reload the preview.", timeout: 3600 });
      return;
    }
    hideHover();
    const fb = frameBox(f);
    const el = mapFrameRect(p.rect, fb);
    const visible = intersectRect(intersectRect(el, { x: fb.left, y: fb.top, width: fb.width, height: f.getBoundingClientRect().height }), bodyRect());
    let png: string | null = null;
    let shot = NO_CAPTURE;
    if (deps.capture) {
      if (visible.width < 2 || visible.height < 2) shot = "not captured (the element is outside the visible preview)";
      else {
        png = await deps.capture({ x: Math.round(visible.x), y: Math.round(visible.y), width: Math.round(visible.width), height: Math.round(visible.height) }).catch(() => null);
        if (!png) shot = "not captured (the capture failed)";
      }
    }
    if (bound !== f || card) return; // stopped, or another pick won, while capturing
    openCard(p, png, shot, el);
  }

  function toggle(): void {
    if (on) stop(); else void start();
  }

  window.addEventListener("message", (ev) => {
    if (!on || !bound || ev.source !== bound.contentWindow) return;
    const d = rec(ev.data);
    if (d.__lucid === "pick-hover") paintHover(parsePickRect(d.rect), typeof d.label === "string" ? d.label.slice(0, 80) : "");
    else if (d.__lucid === "pick-select") void select(d.detail);
    else if (d.__lucid === "pick-exit") stop();
  });
  // Capture phase, so while picking Esc closes the card, then stops picking, and reaches nothing else.
  window.addEventListener("keydown", (e) => {
    if (on && e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      if (card) closeCard(); else stop();
      return;
    }
    if (isPickShortcut(e) && deps.panel && !deps.panel.hidden) {
      e.preventDefault();
      e.stopPropagation();
      toggle();
      return;
    }
    // S12 (review of #868): with the focus outside the frame (on Pick, in the panel, or nowhere), the arrow keys move
    // the highlight in the frame and Enter picks what it shows. Typing in a field is never taken.
    const f = bound;
    if (!on || !f || card || e.ctrlKey || e.metaKey || e.altKey || !keysForPick(e.target)) return;
    const dir = Object.hasOwn(PICK_DIRS, e.key) ? PICK_DIRS[e.key] : undefined;
    if (dir) { e.preventDefault(); e.stopPropagation(); void deps.inspect(f, nextId(), { pick: "move", dir }, START_MS); }
    else if (e.key === "Enter" && !box.hidden) { e.preventDefault(); e.stopPropagation(); void deps.inspect(f, nextId(), { pick: "choose" }, START_MS); }
  }, true);
  /** Whether a key on `t` may drive the pick: the Pick button, the page body, or a non-field spot in the panel. */
  function keysForPick(t: EventTarget | null): boolean {
    if (!(t instanceof HTMLElement) || t === document.body) return true;
    if (t === deps.button) return true;
    return !!deps.panel?.contains(t) && !t.closest("input, textarea, select, [contenteditable]:not([contenteditable=\"false\"])");
  }
  if (deps.panel) new MutationObserver(() => { if (deps.panel?.hidden) stop(); }).observe(deps.panel, { attributes: true, attributeFilter: ["hidden"] });
  deps.button?.addEventListener("click", toggle);

  return { toggle, stop, active: () => on };
}
