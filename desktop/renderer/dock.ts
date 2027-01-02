// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/dock.ts - P-ASKLUCID.1 (ADR-0581): a generic dock window, used by Ask Lucid and the
// Agents panel (P-RAIL.AGENTS2).
//
// Ported to TypeScript from LUCID Tradepass's ui/js/dock.js (TP-010, same owner and license), which is the
// fly-out this increment was asked to bring over. Modes:
//   right     full height under the title bar, width 320..760 by a left-edge handle (reserves space)
//   bottom    full width at the bottom, height 200..70vh by a top-edge handle (reserves space)
//   floating  drag by the header, resize by 8 handles, kept inside the viewport (overlays)
//   minimized collapses to a pill on its dock edge (a flag on top of the placement mode)
// Dragging a floating dock with the pointer within 48 px of the right or bottom edge shows a snap preview
// and docks on release; pulling a docked header undocks it. It slides in from the right (right, floating)
// or from below (bottom). Esc closes, Alt+Arrow moves a floating dock, Alt+Shift+Arrow resizes. It is a
// non-modal complementary region: no focus trap. Placement persists in localStorage. Geometry is set
// through CSSOM only.
//
// The geometry helpers at the top are pure and unit-tested. `createDock` is the DOM half.

export type DockMode = "right" | "bottom" | "floating";
export const DOCK_MODES: readonly DockMode[] = ["right", "bottom", "floating"];
export const DOCK_LIMITS = { rightMin: 320, rightMax: 760, bottomMin: 200, bottomMaxRatio: 0.7, floatMinW: 320, floatMinH: 260, snap: 48, step: 16 } as const;
const ANIM_IN = 300;
const ANIM_OUT = 240;
const EASE_OUT = "cubic-bezier(.16,1,.3,1)";
const EASE_IN = "cubic-bezier(.5,0,.75,0)";
/** Below these viewport sizes a docked panel overlays instead of squeezing the page. */
const RESERVE_MIN_W = 900;
const RESERVE_MIN_H = 560;

export interface Viewport { w: number; h: number }
export interface Rect { x: number; y: number; w: number; h: number }
/** `fp`: the user moved or resized the floating rect; false = every apply() places it at `defaultFloat` from the live layout. */
export interface DockState { mode: DockMode; minimized: boolean; w: number; hb: number; fx: number; fy: number; fw: number; fh: number; fp: boolean }

const clamp = (v: number, lo: number, hi: number): number => Math.min(Math.max(v, lo), Math.max(lo, hi));
const num = (v: unknown, d: number): number => (typeof v === "number" && Number.isFinite(v) ? v : d);

/** Width of a right dock for the viewport: 320..760 and never more than the viewport minus a sliver of page. */
export function clampRight(w: unknown, vp: Viewport): number {
  const L = DOCK_LIMITS;
  return Math.round(clamp(num(w, 420), Math.min(L.rightMin, vp.w), Math.min(L.rightMax, Math.max(L.rightMin, vp.w - 120))));
}

/** Height of a bottom dock: 200..70vh. */
export function clampBottom(hb: unknown, vp: Viewport): number {
  const L = DOCK_LIMITS;
  return Math.round(clamp(num(hb, 320), Math.min(L.bottomMin, vp.h), Math.floor(vp.h * L.bottomMaxRatio)));
}

/** Floating rect kept fully inside the viewport, at least the minimum size (or the viewport if smaller). */
export function clampFloat(rect: { x?: unknown; y?: unknown; w?: unknown; h?: unknown } | null | undefined, vp: Viewport): Rect {
  const L = DOCK_LIMITS;
  const minW = Math.min(L.floatMinW, vp.w);
  const minH = Math.min(L.floatMinH, vp.h);
  const w = Math.round(clamp(num(rect?.w, 420), minW, vp.w));
  const h = Math.round(clamp(num(rect?.h, 560), minH, vp.h));
  const x = Math.round(clamp(num(rect?.x, vp.w - w - 24), 0, vp.w - w));
  const y = Math.round(clamp(num(rect?.y, Math.max(0, (vp.h - h) / 2)), 0, vp.h - h));
  return { x, y, w, h };
}

/** #781: where a floating dock opens when it has not been placed yet: right-aligned and vertically centred in
 *  `free` (the area clear of the title bar, the right rail and the composer), shrunk to fit but never below the
 *  minimum size, and always kept inside the viewport. */
export function defaultFloat(free: Rect, vp: Viewport, gap: number = 16): Rect {
  const L = DOCK_LIMITS;
  const w = Math.min(420, Math.max(L.floatMinW, free.w - 2 * gap));
  const h = Math.min(560, Math.max(L.floatMinH, free.h - 2 * gap));
  return clampFloat({ x: free.x + free.w - gap - w, y: free.y + Math.max(gap, (free.h - h) / 2), w, h }, vp);
}

/** #781 rework: the unplaced float's rect when its content needs at least `minH` px (header, welcome text and
 *  one whole suggestion row). Roomy `free` area: exactly `defaultFloat`. Too short: the float grows down to
 *  `extBottom - 8` (the top of the composer's controls, never past it), 8px under the title bar. Still too
 *  short: null, and the caller shows the dock docked right for this open. */
export function placeFloat(free: Rect, extBottom: number, vp: Viewport, minH: number, gap: number = 16): Rect | null {
  const r = defaultFloat(free, vp, gap);
  if (r.h >= minH && r.y >= free.y && r.y + r.h <= free.y + free.h) return r;
  const y = free.y + 8;
  const room = extBottom - 8 - y;
  if (room < minH || room < DOCK_LIMITS.floatMinH) return null;
  return clampFloat({ x: r.x, y, w: r.w, h: Math.min(560, Math.max(minH, DOCK_LIMITS.floatMinH)) }, vp);
}

/** #781 rework 2: the unplaced float's rect once no `rows` entry (viewport tops/bottoms) is cut by the log's
 *  visible bottom `logBottom`. A cut row: grow h to show it whole (plus the log's bottom padding `pad`) when the
 *  float still ends at or above `maxBottom`; otherwise shrink h so the log ends just below the last whole row,
 *  never below `minH`. x, y and w never change. */
export function settleRows(r: Rect, rows: { t: number; b: number }[], logBottom: number, pad: number, maxBottom: number, minH: number): Rect {
  const cut = rows.find((s) => s.t < logBottom - 0.5 && s.b > logBottom + 0.5);
  if (!cut) return r;
  const grow = Math.ceil(cut.b + pad - logBottom);
  if (r.y + r.h + grow <= maxBottom) return { ...r, h: r.h + grow };
  const whole = rows.filter((s) => s.b <= logBottom + 0.5).reduce((m, s) => Math.max(m, s.b), -Infinity);
  const drop = whole === -Infinity ? 0 : Math.max(0, Math.floor(logBottom - (whole + pad)));
  return { ...r, h: Math.max(minH, r.h - drop) };
}

/** Sanitized state from anything (stored JSON, partial objects); unknown modes fall back to the default. */
// A blob from before `fp` counts as placed only when its rect is off master's default `clampFloat({}, vp)` by more than a few px
// (zoom rounding): master persisted that default as soon as Float was clicked, so it says nothing about the user's intent.
export function normalizeDockState(raw: unknown, vp: Viewport): DockState {
  const s = (raw && typeof raw === "object" ? raw : {}) as Record<string, unknown>;
  const mode: DockMode = DOCK_MODES.includes(s.mode as DockMode) ? (s.mode as DockMode) : "right";
  const f = clampFloat({ x: s.fx ?? undefined, y: s.fy ?? undefined, w: s.fw ?? 420, h: s.fh ?? 560 }, vp);
  const def = clampFloat({}, vp);
  const legacy = s.fp === undefined && [s.fx, s.fy, s.fw, s.fh].some((n) => typeof n === "number")
    && Math.max(Math.abs(f.x - def.x), Math.abs(f.y - def.y), Math.abs(f.w - def.w), Math.abs(f.h - def.h)) > 4;
  return { mode, minimized: s.minimized === true, w: clampRight(s.w ?? 420, vp), hb: clampBottom(s.hb ?? 320, vp), fx: f.x, fy: f.y, fw: f.w, fh: f.h, fp: s.fp === true || legacy };
}

export function parseDockState(text: string | null, vp: Viewport): DockState {
  let raw: unknown = null;
  try { raw = text ? JSON.parse(text) : null; } catch { raw = null; }
  return normalizeDockState(raw, vp);
}

export function serializeDockState(s: DockState): string {
  return JSON.stringify({ v: 1, mode: s.mode, minimized: s.minimized, w: s.w, hb: s.hb, fx: s.fx, fy: s.fy, fw: s.fw, fh: s.fh, fp: s.fp });
}

/** Snap target for a pointer at (px, py): "right", "bottom" or null; the nearer edge wins in the corner. */
export function snapZone(px: number, py: number, vp: Viewport, threshold: number = DOCK_LIMITS.snap): "right" | "bottom" | null {
  const dr = vp.w - px;
  const db = vp.h - py;
  const r = dr <= threshold;
  const b = db <= threshold;
  if (r && b) return dr <= db ? "right" : "bottom";
  if (r) return "right";
  if (b) return "bottom";
  return null;
}

/** Floating rect after dragging handle `dir` (n, s, e, w, ne, nw, se, sw) by (dx, dy), within the viewport. */
export function resizeFloat(rect: Rect, dir: string, dx: number, dy: number, vp: Viewport): Rect {
  const L = DOCK_LIMITS;
  const minW = Math.min(L.floatMinW, vp.w);
  const minH = Math.min(L.floatMinH, vp.h);
  let { x, y, w, h } = rect;
  if (dir.includes("e")) w = clamp(w + dx, minW, vp.w - x);
  if (dir.includes("w")) { const nx = clamp(x + dx, 0, x + w - minW); w += x - nx; x = nx; }
  if (dir.includes("s")) h = clamp(h + dy, minH, vp.h - y);
  if (dir.includes("n")) { const ny = clamp(y + dy, 0, y + h - minH); h += y - ny; y = ny; }
  return { x: Math.round(x), y: Math.round(y), w: Math.round(w), h: Math.round(h) };
}

/** Floating rect moved by (dx, dy) and kept inside the viewport. */
export function moveFloat(rect: Rect, dx: number, dy: number, vp: Viewport): Rect {
  return clampFloat({ x: rect.x + dx, y: rect.y + dy, w: rect.w, h: rect.h }, vp);
}

/** PURE: whether a shown dock in `mode` pushes the page aside (true) or lies over it (false). */
export function reservesSpace(mode: DockMode, shown: boolean, vp: Viewport): { right: boolean; bottom: boolean } {
  return { right: shown && mode === "right" && vp.w >= RESERVE_MIN_W, bottom: shown && mode === "bottom" && vp.h >= RESERVE_MIN_H };
}

/** PURE: a computed `zoom` value as a factor. Anything that is not a positive number is 1. */
export function pageZoom(computed: string | null | undefined): number {
  const z = Number.parseFloat(computed ?? "");
  return Number.isFinite(z) && z > 0 ? z : 1;
}

/** PURE: `px` viewport pixels as a length inside an element drawn at `zoom`, to a tenth of a pixel. */
export function reservedInside(px: number, zoom: number): number {
  return Math.round((px / (zoom > 0 ? zoom : 1)) * 10) / 10;
}

// ---------------- DOM ----------------

const HANDLES = ["n", "s", "e", "w", "ne", "nw", "se", "sw"] as const;
const MODE_BTNS: readonly { mode: DockMode; label: string; path: string[] }[] = [
  { mode: "right", label: "Dock right", path: ["M4.5 5.5h15v13h-15z", "M14 5.5v13"] },
  { mode: "bottom", label: "Dock bottom", path: ["M4.5 5.5h15v13h-15z", "M4.5 13.5h15"] },
  { mode: "floating", label: "Float", path: ["M8.5 8.5h11v10h-11z", "M5 15.5V5h10.5"] },
];

function svgIcon(paths: readonly string[]): SVGSVGElement {
  const NS = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(NS, "svg");
  const attrs: Record<string, string> = { class: "ic", viewBox: "0 0 24 24", width: "15", height: "15", fill: "none", stroke: "currentColor", "stroke-width": "1.6", "stroke-linecap": "round", "stroke-linejoin": "round", "aria-hidden": "true" };
  for (const [k, v] of Object.entries(attrs)) svg.setAttribute(k, v);
  for (const d of paths) { const p = document.createElementNS(NS, "path"); p.setAttribute("d", d); svg.appendChild(p); }
  return svg;
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls: string, attrs: Record<string, string> = {}): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  return e;
}

function toolBtn(label: string, paths: readonly string[], cls = ""): HTMLButtonElement {
  const b = el("button", `ald-tool ${cls}`.trim(), { type: "button", "aria-label": label, "data-tip": label }); // P-TIP.1 (ADR-0599)
  b.appendChild(svgIcon(paths));
  return b;
}

function reducedMotion(): boolean {
  try { return window.matchMedia("(prefers-reduced-motion: reduce)").matches; } catch { return false; }
}

function viewport(): Viewport {
  return { w: window.innerWidth, h: window.innerHeight };
}

export interface DockOptions {
  label?: string;
  /** localStorage key for the placement. */
  storageKey: string;
  /** Selector of the bar a right dock sits under (its bottom edge is the dock's top). */
  topBar?: string;
  /** Selector of the element whose CSS `zoom` the page content is drawn at. The dock lives in <body> at zoom
   *  1 and sizes itself in viewport pixels; the space the page gives up is a margin INSIDE that zoomed element,
   *  so it is published a second time divided by the zoom (`--ask-r-app`, `--ask-b-app`). */
  zoomOf?: string;
  /** P-ASKLUCID.SPEED1b: selector of a panel that hugs the window's right edge (the inspector rail). A right dock
   *  then flies out to its LEFT, over the page and its popups, instead of taking the window's edge and pushing
   *  that panel inward; it reserves no page space. Absent: the right dock takes the edge and reserves space.
   *  P-ASKLUCID.EDGE1: the fly-out holds only while that panel is really there. When it is hidden (a right-edge
   *  surface such as Knowledge took its place) or covered by one of `overlays`, the dock takes the window's edge
   *  and reserves space again, so the surface under it shrinks beside the dock instead of losing its right end. */
  rightOf?: string;
  /** #781: selector of a bottom region (the composer) a floating dock opens above until it is placed. */
  above?: string;
  /** #781 rework: selector(s) of the composer controls an unplaced float may grow down to but never cover. */
  clear?: string;
  /** #781 rework: the unplaced float is at least tall enough to show `row` (first match) whole inside `scroll`. */
  fit?: { scroll: string; row: string };
  /** Selector matching the full-window views that cover the `rightOf` panel while shown (Fleet Orbit, Visualize). */
  overlays?: string;
  headerStart?: Node;
  body?: Node;
  pillContent?: Node;
  /** The pill's place when another dock's pill is on the same edge: 1 sits beside slot 0 (styles.css). */
  pillSlot?: 1;
  onShow?: () => void;
  onHide?: () => void;
  onClose?: () => void;
  onModeChange?: (state: DockState) => void;
}

export interface DockHandle {
  root: HTMLElement;
  pill: HTMLButtonElement;
  open(): void;
  close(): void;
  toggle(): void;
  isOpen(): boolean;
  isVisible(): boolean;
  state(): DockState;
  setMode(mode: DockMode | "minimized"): void;
  minimize(): void;
  restore(): void;
  reload(): void;
  setUnread(on: boolean): void;
  /** Re-apply the geometry and the reserved space (call after the page's zoom changes). */
  reflow(): void;
}

type Drag =
  | { kind: "move" | "pull"; id: number; sx: number; sy: number; rect: Rect; zone: "right" | "bottom" | null }
  | { kind: "edge" | "rz"; dir: string; id: number; sx: number; sy: number; rect: Rect; w: number; hb: number };

/** P-RAIL.AGENTS2 (ADR-0876): Ask Lucid and the Agents panel can be up together. The page gives way to the widest
 *  reservation of all docks, and the dock used last is on top (`ald-front`). */
const reserved = new Map<HTMLElement, { r: number; b: number; shown: boolean }>();
const widest = (k: "r" | "b"): number => Math.max(0, ...[...reserved.values()].map((v) => v[k]));
function toFront(root: HTMLElement): void {
  for (const d of document.querySelectorAll(".ald.ald-front")) if (d !== root) d.classList.remove("ald-front");
  root.classList.add("ald-front");
}

/** A minimized dock's pill keeps clear of the docks that are up: left of one on the right, above one at the bottom. */
function placePills(): void {
  for (const pill of document.querySelectorAll<HTMLElement>(".ald-pill:not([hidden])")) {
    pill.style.right = pill.style.bottom = "";
    for (const [dock, { shown }] of reserved) {
      if (!shown) continue;
      const p = pill.getBoundingClientRect(), d = dock.getBoundingClientRect();
      if (Math.min(p.right, d.right) <= Math.max(p.left, d.left) || Math.min(p.bottom, d.bottom) <= Math.max(p.top, d.top)) continue;
      if (dock.dataset.mode === "bottom") pill.style.bottom = `${Math.round(window.innerHeight - d.top + 14)}px`;
      else if (d.left > p.width + 24) { pill.style.right = `${Math.round(window.innerWidth - d.left + 14)}px`; pill.style.bottom = "22px"; }
    }
  }
}

export function createDock(opts: DockOptions): DockHandle {
  const label = opts.label ?? "Panel";
  let state = normalizeDockState(null, viewport());
  let open = false;
  let unread = false;
  let anim: Animation | null = null;

  const root = el("section", "ald", { role: "complementary", "aria-label": label, tabindex: "-1" });
  root.hidden = true;
  const frame = el("div", "ald-frame");
  const head = el("header", "ald-head");
  const start = el("div", "ald-head-start");
  if (opts.headerStart) start.appendChild(opts.headerStart);
  const tools = el("div", "ald-tools", { role: "group", "aria-label": "Dock position" });
  const modeBtns = MODE_BTNS.map((m) => {
    const b = toolBtn(m.label, m.path);
    b.dataset.mode = m.mode;
    b.addEventListener("click", () => setMode(m.mode));
    tools.appendChild(b);
    return b;
  });
  const minBtn = toolBtn("Minimize", ["M6 17.5h12"]);
  minBtn.addEventListener("click", () => minimize());
  const closeBtn = toolBtn(`Close ${label}`, ["M7 7l10 10", "M17 7 7 17"], "ald-close");
  closeBtn.addEventListener("click", () => close());
  tools.append(minBtn, closeBtn);
  head.append(start, tools);
  const body = el("div", "ald-body");
  if (opts.body) body.appendChild(opts.body);
  frame.append(head, body);
  root.appendChild(frame);

  // Edge handle for the docked modes (a keyboard-reachable separator) and 8 floating handles.
  const edge = el("div", "ald-edge", { role: "separator", tabindex: "0", "aria-label": `Resize ${label}` });
  root.appendChild(edge);
  const handles = HANDLES.map((dir) => {
    const hd = el("div", `ald-rz ald-rz-${dir}`, { "aria-hidden": "true" });
    hd.dataset.dir = dir;
    root.appendChild(hd);
    return hd;
  });

  const pill = el("button", "ald-pill", { type: "button", "aria-label": `Restore ${label}` });
  pill.hidden = true;
  if (opts.pillSlot) pill.dataset.slot = String(opts.pillSlot);
  if (opts.pillContent) pill.appendChild(opts.pillContent);
  const dot = el("span", "ald-unread", { "aria-hidden": "true" });
  dot.hidden = true;
  pill.appendChild(dot);
  pill.addEventListener("click", () => restore());

  const snap = el("div", "ald-snap", { "aria-hidden": "true" });
  snap.hidden = true;

  let mounted = false;
  /** The mode the last apply() laid out: state.mode, except an unplaced float with no room shows "right" (#781). */
  let laid: DockMode = "right";
  const ensureMounted = (): void => {
    if (mounted) return;
    mounted = true;
    document.body.append(snap, root, pill);
    window.addEventListener("resize", onResize);
    // The right panel collapses to a rail, expands, or hides: a right dock follows its left edge at once, and an
    // unplaced float (#781) re-places itself clear of it.
    const host = opts.rightOf ? document.querySelector<HTMLElement>(opts.rightOf) : null;
    if (host && typeof ResizeObserver !== "undefined") new ResizeObserver(() => { if (laid === "right" || (state.mode === "floating" && !state.fp)) apply(); }).observe(host);
    // P-RAIL.AGENTS2: in a narrow window that panel is a drawer that slides, which changes its place and not its
    // size. Measured halfway, it left a docked window standing off the edge.
    host?.addEventListener("transitionend", (e) => { if (e.target === host && open && (laid === "right" || (state.mode === "floating" && !state.fp))) apply(); });
    // #781: an unplaced float settles against live content; suggestion chips or composer thumbs arriving after
    // open resize the log or the composer, so it settles again (idempotent: same content, same rect, no loop).
    if (typeof ResizeObserver !== "undefined") {
      let queued = false;
      const ro = new ResizeObserver(() => {
        if (queued || !open || state.mode !== "floating" || state.fp || drag) return;
        queued = true;
        requestAnimationFrame(() => { queued = false; if (open && state.mode === "floating" && !state.fp && !drag) apply(); });
      });
      const sc = opts.fit ? root.querySelector<HTMLElement>(opts.fit.scroll) : null;
      const ab = opts.above ? document.querySelector<HTMLElement>(opts.above) : null;
      for (const e of [sc, ab]) if (e) ro.observe(e);
    }
    // P-ASKLUCID.EDGE1: an overlay that covers the rail opening or closing moves a right dock between the fly-out
    // and the edge. The overlays are built lazily and shown by their `hidden` attribute.
    const overlays = opts.overlays;
    if (host && overlays && typeof MutationObserver !== "undefined") {
      const hits = (n: Node): boolean => n instanceof Element && n.matches(overlays.replace(/:not\(\[hidden\]\)/g, ""));
      new MutationObserver((ms) => {
        if ((laid === "right" || (state.mode === "floating" && !state.fp)) && ms.some((m) => hits(m.target) || [...m.addedNodes, ...m.removedNodes].some(hits))) apply();
      }).observe(document.body, { childList: true, attributes: true, attributeFilter: ["hidden"], subtree: true });
    }
    reload();
  };

  const topOffset = (): number => {
    const tb = opts.topBar ? document.querySelector(opts.topBar) : null;
    const b = tb ? tb.getBoundingClientRect().bottom : 0;
    return Math.max(0, Math.round(b));
  };

  const persist = (): void => {
    try { localStorage.setItem(opts.storageKey, serializeDockState(state)); } catch { /* storage blocked */ }
  };

  /** Px a right dock keeps clear at the window's right edge: the width of the `rightOf` panel when it is shown
   *  against that edge and no overlay covers it, else 0 (then the dock takes the edge and reserves space). */
  const rightInset = (): number => {
    const host = opts.rightOf ? document.querySelector<HTMLElement>(opts.rightOf) : null;
    if (!host || host.offsetParent === null) return 0;
    if (opts.overlays && document.querySelector(opts.overlays)) return 0;
    const r = host.getBoundingClientRect();
    // Measured as if the page were not pushed: while this dock reserves the edge, the panel sits its width inward.
    const pushed = document.documentElement.classList.contains("ask-r") ? widest("r") : 0;
    return r.width > 0 && r.right + pushed >= window.innerWidth - 2 ? Math.max(0, Math.round(window.innerWidth - r.left - pushed)) : 0;
  };
  /** The viewport a right dock sizes itself in: the window minus the inset. */
  const rightViewport = (vp: Viewport): Viewport => ({ w: Math.max(0, vp.w - rightInset()), h: vp.h });

  const reserve = (): void => {
    const de = document.documentElement;
    const r = reservesSpace(laid, open && !state.minimized, viewport());
    if (r.right && rightInset() > 0) r.right = false; // a fly-out over the page, beside the right panel: nothing moves under it
    reserved.set(root, { r: r.right ? state.w : 0, b: r.bottom ? state.hb : 0, shown: open && !state.minimized });
    const right = widest("r"), bottom = widest("b");
    de.classList.toggle("ask-r", right > 0);
    de.classList.toggle("ask-b", bottom > 0);
    const zoomEl = opts.zoomOf ? document.querySelector(opts.zoomOf) : null;
    const zoom = pageZoom(zoomEl ? getComputedStyle(zoomEl).zoom : "1");
    const put = (name: string, on: boolean, px: number): void => {
      if (on) { de.style.setProperty(name, `${px}px`); de.style.setProperty(`${name}-app`, `${reservedInside(px, zoom)}px`); }
      else { de.style.removeProperty(name); de.style.removeProperty(`${name}-app`); }
    };
    put("--ask-r", right > 0, right);
    put("--ask-b", bottom > 0, bottom);
    placePills();
  };

  /** #781 rework: px the float needs to show its header, welcome text and the first whole `fit.row`, measured
   *  from the live content at the float's current width; 0 when nothing is measurable (hidden, row gone). */
  const fitHeight = (): number => {
    const sc = opts.fit ? root.querySelector<HTMLElement>(opts.fit.scroll) : null;
    const row = sc && opts.fit ? sc.querySelector<HTMLElement>(opts.fit.row) : null;
    const rr = root.getBoundingClientRect();
    if (!sc || !row || rr.height === 0) return 0;
    const s = sc.getBoundingClientRect();
    const pad = Number.parseFloat(getComputedStyle(sc).paddingBottom) || 0;
    return Math.ceil(row.getBoundingClientRect().bottom + sc.scrollTop - rr.top + (rr.bottom - s.bottom) + pad);
  };

  const apply = (): void => {
    const vp = viewport();
    state = normalizeDockState(state, vp);
    // Layout mode for this apply: an unplaced float with no room for a whole suggestion row shows docked right,
    // but state.mode stays "floating" (not persisted as a change), so a roomier window floats it again.
    let mode: DockMode = state.mode;
    const st = root.style;
    if (state.mode === "floating" && !state.fp) {
      const ab = opts.above ? document.querySelector<HTMLElement>(opts.above) : null;
      const bottom = ab && ab.offsetParent !== null ? Math.min(vp.h, Math.round(ab.getBoundingClientRect().top)) : vp.h;
      const clears = opts.clear ? [...document.querySelectorAll<HTMLElement>(opts.clear)].filter((e) => e.offsetParent !== null) : [];
      const extBottom = clears.length ? Math.min(vp.h, ...clears.map((e) => Math.round(e.getBoundingClientRect().top))) : bottom;
      const top = topOffset();
      const free = { x: 0, y: top, w: vp.w - rightInset(), h: bottom - top };
      const d = defaultFloat(free, vp);
      st.left = `${d.x}px`; st.top = `${d.y}px`; st.width = `${d.w}px`; st.height = `${d.h}px`; st.right = st.bottom = "";
      root.dataset.mode = "floating"; // measure the content as it lays out floating
      const minH = fitHeight();
      const f = placeFloat(free, Math.max(bottom, extBottom), vp, minH);
      if (f) {
        st.top = `${f.y}px`; st.height = `${f.h}px`;
        const sc = opts.fit ? root.querySelector<HTMLElement>(opts.fit.scroll) : null;
        const rows = sc && opts.fit ? [...sc.querySelectorAll<HTMLElement>(opts.fit.row)].map((e) => e.getBoundingClientRect()) : [];
        const pad = sc ? Number.parseFloat(getComputedStyle(sc).paddingBottom) || 0 : 0;
        const s = sc ? settleRows(f, rows.map((b) => ({ t: b.top, b: b.bottom })), sc.getBoundingClientRect().bottom, pad, Math.max(bottom, extBottom) - 8, minH) : f;
        state.fx = s.x; state.fy = s.y; state.fw = s.w; state.fh = s.h;
      } else mode = "right";
    }
    st.left = st.top = st.right = st.bottom = st.width = st.height = "";
    if (mode === "right") {
      st.top = `${topOffset()}px`;
      st.right = `${rightInset()}px`;
      st.bottom = "0px";
      st.width = `${clampRight(state.w, rightViewport(vp))}px`;
      edge.setAttribute("aria-orientation", "vertical");
      edge.setAttribute("aria-valuemin", String(DOCK_LIMITS.rightMin));
      edge.setAttribute("aria-valuemax", String(DOCK_LIMITS.rightMax));
      edge.setAttribute("aria-valuenow", String(state.w));
    } else if (mode === "bottom") {
      st.left = "0px";
      st.right = "0px";
      st.bottom = "0px";
      st.height = `${state.hb}px`;
      edge.setAttribute("aria-orientation", "horizontal");
      edge.setAttribute("aria-valuemin", String(DOCK_LIMITS.bottomMin));
      edge.setAttribute("aria-valuemax", String(Math.floor(vp.h * DOCK_LIMITS.bottomMaxRatio)));
      edge.setAttribute("aria-valuenow", String(state.hb));
    } else {
      st.left = `${state.fx}px`;
      st.top = `${state.fy}px`;
      st.width = `${state.fw}px`;
      st.height = `${state.fh}px`;
    }
    laid = mode;
    root.dataset.mode = mode;
    pill.dataset.edge = mode === "bottom" ? "bottom" : "right";
    edge.hidden = mode === "floating";
    for (const hd of handles) hd.hidden = mode !== "floating";
    for (const b of modeBtns) b.setAttribute("aria-pressed", String(b.dataset.mode === state.mode));
    reserve();
  };

  const animate = (target: HTMLElement, frames: Keyframe[], duration: number, easing: string): Animation | null => {
    if (reducedMotion() || typeof target.animate !== "function") return null;
    return target.animate(frames, { duration, easing, fill: "none" });
  };

  const slideFrames = (inbound: boolean): Keyframe[] => {
    const r = root.getBoundingClientRect();
    // Beside a right panel (rightOf) it flies out from that panel's edge: a short slide, not across the panel.
    const off = laid === "bottom" ? `translateY(${Math.round(r.height + 24)}px)` : laid === "right" ? `translateX(${rightInset() > 0 ? 40 : Math.round(r.width + 24)}px)` : "translateX(56px)";
    const from: Keyframe = { transform: off, opacity: 0 };
    const to: Keyframe = { transform: "translate(0, 0)", opacity: 1 };
    return inbound ? [from, to] : [to, from];
  };

  const stopAnim = (): void => {
    if (anim) { anim.onfinish = null; anim.cancel(); anim = null; }
  };

  const showPanel = (): void => {
    stopAnim();
    pill.hidden = true;
    root.hidden = false;
    toFront(root);
    apply();
    anim = animate(root, slideFrames(true), ANIM_IN, EASE_OUT);
    opts.onShow?.();
  };

  const hidePanel = (then?: () => void): void => {
    stopAnim();
    reserve();
    const a = root.hidden ? null : animate(root, slideFrames(false), ANIM_OUT, EASE_IN);
    const finish = (): void => { anim = null; root.hidden = true; then?.(); };
    opts.onHide?.();
    if (!a) { finish(); return; }
    anim = a;
    a.onfinish = finish;
  };

  const showPill = (): void => {
    pill.hidden = false;
    dot.hidden = !unread;
    placePills();
    const pre = pill.dataset.edge === "bottom" ? "translateX(-50%) " : "";
    animate(pill, [{ transform: `${pre}scale(.7)`, opacity: 0 }, { transform: `${pre}scale(1)`, opacity: 1 }], 260, "cubic-bezier(.34,1.56,.64,1)");
  };

  /** Another dock lies over this one. */
  const covered = (): boolean => {
    if (!open || root.hidden || root.classList.contains("ald-front")) return false;
    const a = root.getBoundingClientRect();
    return [...document.querySelectorAll(".ald.ald-front:not([hidden])")].some((o) => {
      const b = o.getBoundingClientRect();
      return Math.min(a.right, b.right) - Math.max(a.left, b.left) > 1 && Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > 1;
    });
  };
  root.addEventListener("pointerdown", () => toFront(root), true);
  root.addEventListener("focusin", () => toFront(root));

  function openDock(): void {
    ensureMounted();
    if (open && !state.minimized && !root.hidden) {
      if (covered()) { toFront(root); opts.onShow?.(); } // asked for again while another dock hides it
      return;
    }
    open = true;
    if (state.minimized) { apply(); root.hidden = true; reserve(); showPill(); return; }
    showPanel();
  }

  function close(): void {
    if (!open) return;
    open = false;
    pill.hidden = true;
    hidePanel(() => opts.onClose?.());
  }

  function minimize(): void {
    if (!open || state.minimized) return;
    state.minimized = true;
    persist();
    hidePanel(() => showPill());
    opts.onModeChange?.({ ...state });
  }

  function restore(): void {
    ensureMounted();
    open = true;
    state.minimized = false;
    persist();
    showPanel();
    opts.onModeChange?.({ ...state });
  }

  function setMode(mode: DockMode | "minimized"): void {
    if (mode === "minimized") { minimize(); return; }
    if (!DOCK_MODES.includes(mode)) return;
    const was = state.mode;
    state.mode = mode;
    state.minimized = false;
    persist();
    if (!open) { apply(); return; }
    stopAnim();
    pill.hidden = true;
    root.hidden = false;
    apply();
    if (was !== mode) {
      const off = mode === "bottom" ? "translateY(28px)" : "translateX(28px)";
      anim = animate(root, [{ transform: off, opacity: 0.4 }, { transform: "translate(0, 0)", opacity: 1 }], 260, EASE_OUT);
    }
    opts.onModeChange?.({ ...state });
  }

  // ---- pointer: move (floating), undock (docked), resize ----
  let drag: Drag | null = null;
  const setDragging = (on: boolean, cursor?: string): void => {
    document.body.classList.toggle("ald-dragging", on);
    if (on && cursor) document.body.style.cursor = cursor; else document.body.style.removeProperty("cursor");
  };

  const showSnap = (zone: "right" | "bottom" | null): void => {
    if (!zone) { snap.hidden = true; return; }
    const vp = viewport();
    const s = snap.style;
    s.left = s.top = s.right = s.bottom = s.width = s.height = "";
    if (zone === "right") {
      s.top = `${topOffset()}px`;
      s.right = `${rightInset()}px`;
      s.bottom = "0px";
      s.width = `${clampRight(state.w, rightViewport(vp))}px`;
    } else {
      s.left = "0px";
      s.right = "0px";
      s.bottom = "0px";
      s.height = `${clampBottom(state.hb, vp)}px`;
    }
    snap.dataset.zone = zone;
    if (snap.hidden) { snap.hidden = false; animate(snap, [{ opacity: 0 }, { opacity: 1 }], 160, EASE_OUT); }
  };

  const INTERACTIVE = "button, a, input, select, textarea, [role=menu]";
  head.addEventListener("pointerdown", (e) => {
    if (e.button !== 0 || !(e.target instanceof Element) || e.target.closest(INTERACTIVE)) return;
    const r = root.getBoundingClientRect();
    drag = { kind: laid === "floating" ? "move" : "pull", id: e.pointerId, sx: e.clientX, sy: e.clientY, rect: { x: r.left, y: r.top, w: r.width, h: r.height }, zone: null };
    head.setPointerCapture(e.pointerId);
  });
  head.addEventListener("pointermove", (e) => {
    if (!drag || drag.id !== e.pointerId || (drag.kind !== "move" && drag.kind !== "pull")) return;
    const vp = viewport();
    const dx = e.clientX - drag.sx;
    const dy = e.clientY - drag.sy;
    if (drag.kind === "pull") {
      if (Math.hypot(dx, dy) < 8) return;
      // Undock under the pointer, keeping the grab point inside the header.
      const fw = clampFloat({ w: state.fw, h: state.fh, x: 0, y: 0 }, vp);
      const gx = clamp(e.clientX - drag.rect.x, 24, fw.w - 120);
      const f = clampFloat({ x: e.clientX - gx, y: e.clientY - 18, w: fw.w, h: fw.h }, vp);
      state.mode = "floating";
      state.fp = true;
      state.fx = f.x;
      state.fy = f.y;
      apply();
      drag = { ...drag, kind: "move", sx: e.clientX, sy: e.clientY, rect: f };
      setDragging(true, "grabbing");
      return;
    }
    setDragging(true, "grabbing");
    const f = moveFloat(drag.rect, dx, dy, vp);
    state.fp = true;
    state.fx = f.x;
    state.fy = f.y;
    root.style.left = `${f.x}px`;
    root.style.top = `${f.y}px`;
    drag.zone = snapZone(e.clientX, e.clientY, vp);
    showSnap(drag.zone);
  });
  const endHeadDrag = (e: PointerEvent): void => {
    if (!drag || drag.id !== e.pointerId || (drag.kind !== "move" && drag.kind !== "pull")) return;
    const zone = drag.kind === "move" ? drag.zone : null;
    const moved = drag.kind === "move";
    drag = null;
    setDragging(false);
    showSnap(null);
    if (zone) setMode(zone);
    else if (moved) { persist(); opts.onModeChange?.({ ...state }); }
  };
  head.addEventListener("pointerup", endHeadDrag);
  head.addEventListener("pointercancel", endHeadDrag);
  head.addEventListener("dblclick", (e) => {
    if (e.target instanceof Element && e.target.closest(INTERACTIVE)) return;
    setMode(state.mode === "floating" ? "right" : "floating");
  });

  const startResize = (e: PointerEvent, kind: "edge" | "rz", dir: string): void => {
    if (e.button !== 0 || !(e.currentTarget instanceof HTMLElement)) return;
    e.preventDefault();
    const r = root.getBoundingClientRect();
    drag = { kind, dir, id: e.pointerId, sx: e.clientX, sy: e.clientY, rect: { x: r.left, y: r.top, w: r.width, h: r.height }, w: state.w, hb: state.hb };
    e.currentTarget.setPointerCapture(e.pointerId);
    const cursor = kind === "edge" ? (laid === "bottom" ? "ns-resize" : "ew-resize") : getComputedStyle(e.currentTarget).cursor;
    setDragging(true, cursor);
    root.classList.add("resizing");
  };
  const moveResize = (e: PointerEvent): void => {
    if (!drag || drag.id !== e.pointerId || (drag.kind !== "edge" && drag.kind !== "rz")) return;
    const vp = viewport();
    const dx = e.clientX - drag.sx;
    const dy = e.clientY - drag.sy;
    if (drag.kind === "edge") {
      if (laid === "right") state.w = clampRight(drag.w - dx, vp);
      else if (laid === "bottom") state.hb = clampBottom(drag.hb - dy, vp);
    } else {
      const f = resizeFloat(drag.rect, drag.dir, dx, dy, vp);
      state.fx = f.x; state.fy = f.y; state.fw = f.w; state.fh = f.h; state.fp = true;
    }
    apply();
  };
  const endResize = (e: PointerEvent): void => {
    if (!drag || drag.id !== e.pointerId || (drag.kind !== "edge" && drag.kind !== "rz")) return;
    drag = null;
    setDragging(false);
    root.classList.remove("resizing");
    persist();
    opts.onModeChange?.({ ...state });
  };
  edge.addEventListener("pointerdown", (e) => startResize(e, "edge", ""));
  edge.addEventListener("pointermove", moveResize);
  edge.addEventListener("pointerup", endResize);
  edge.addEventListener("pointercancel", endResize);
  for (const hd of handles) {
    hd.addEventListener("pointerdown", (e) => startResize(e, "rz", hd.dataset.dir ?? ""));
    hd.addEventListener("pointermove", moveResize);
    hd.addEventListener("pointerup", endResize);
    hd.addEventListener("pointercancel", endResize);
  }

  // ---- keyboard ----
  const nudge = (dx: number, dy: number, resize: boolean): boolean => {
    const vp = viewport();
    if (laid === "floating") {
      const r = { x: state.fx, y: state.fy, w: state.fw, h: state.fh };
      const f = resize ? clampFloat({ x: r.x, y: r.y, w: r.w + dx, h: r.h + dy }, vp) : moveFloat(r, dx, dy, vp);
      state.fx = f.x; state.fy = f.y; state.fw = f.w; state.fh = f.h; state.fp = true;
    } else if (resize && laid === "right") state.w = clampRight(state.w - dx, vp);
    else if (resize && laid === "bottom") state.hb = clampBottom(state.hb - dy, vp);
    else return false;
    apply();
    persist();
    return true;
  };
  const ARROWS: Record<string, readonly [number, number]> = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] };
  root.addEventListener("keydown", (e) => {
    if (e.defaultPrevented) return;
    if (e.key === "Escape" && !e.altKey && !e.ctrlKey && !e.metaKey) { e.preventDefault(); e.stopPropagation(); close(); return; }
    const a = ARROWS[e.key];
    if (a && e.altKey && !e.ctrlKey && !e.metaKey) {
      const step = DOCK_LIMITS.step;
      if (nudge(a[0] * step, a[1] * step, e.shiftKey)) e.preventDefault();
    }
  });
  edge.addEventListener("keydown", (e) => {
    const a = ARROWS[e.key];
    if (!a || e.altKey || e.ctrlKey || e.metaKey) return;
    const step = e.shiftKey ? DOCK_LIMITS.step * 3 : DOCK_LIMITS.step;
    if (nudge(a[0] * step, a[1] * step, true)) e.preventDefault();
  });

  function onResize(): void {
    if (open) apply();
  }

  function reload(): void {
    let text: string | null = null;
    try { text = localStorage.getItem(opts.storageKey); } catch { text = null; }
    state = parseDockState(text, viewport());
    if (open) {
      if (state.minimized) { root.hidden = true; apply(); showPill(); }
      else { pill.hidden = true; root.hidden = false; apply(); }
    } else apply();
  }

  return {
    root,
    pill,
    open: openDock,
    close,
    toggle: () => (open && !covered() ? close() : openDock()),
    isOpen: () => open,
    isVisible: () => open && !state.minimized && !root.hidden,
    state: () => ({ ...state }),
    setMode,
    minimize,
    restore,
    reload,
    setUnread(on) { unread = on; dot.hidden = !unread; },
    reflow() { if (open) apply(); },
  };
}
