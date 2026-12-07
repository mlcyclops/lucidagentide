// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/ui.ts - overlay layer: delayed custom tooltips, the ⌘K
// command palette, and the non-modal security toast/popover.

import { $, cssZoom, el } from "./dom.ts";
import { icon } from "./icons.ts";
import { esc } from "./format.ts";
import { placePopover, popoverLayer } from "./popover_place.ts"; // P-VOICE.2 (ADR-0247): flip + height-cap math, testable
import { parseTip, tipName, tipValue } from "./tip_text.ts"; // P-TIP.1 (ADR-0599): the data-tip text format
import { rankPalette } from "./palette_rank.ts"; // P-SEARCH.1 (ADR-0746)
import { advance, CLOSE_MS, closeLife, collapsedSlots, expandedSlots, FADE_MS, fraction, overflow, startLife, TICK_MS, ticking, touch, type Life } from "./toast_stack.ts"; // P-TOAST.2: stack layout + life rules

// ───────────────────────── tooltip ─────────────────────────
// Markup: data-tip="Title|Description"  (Title optional)  data-tip-icon="shield"
// A literal '|' inside either part is written "\|" (tip_text.ts); setTip() does that for you.

/** P-TIP.1 (ADR-0599): give `el` the premium tooltip instead of a native `title`. With no `desc` the
 *  text is a one-line tip; empty text removes the tip. */
export function setTip(el: HTMLElement, title: string, desc?: string, side?: "top" | "bottom" | "right"): void {
  el.removeAttribute("title");
  const v = tipValue(title, desc);
  if (v) el.setAttribute("data-tip", v); else el.removeAttribute("data-tip");
  if (side) el.setAttribute("data-tip-side", side);
}

export function initTooltips(): void {
  const tip = $("#tip")!;
  tip.setAttribute("role", "tooltip"); // P-TIP.1: a focused trigger points at it via aria-describedby
  let timer: number | undefined;
  let cur: HTMLElement | null = null;
  // #791: the trigger last clicked. It shows no hover tip until the pointer leaves it; a re-render that
  // swapped it for a new node under the pointer hands the dismissal to that node.
  let dismissed: HTMLElement | null = null;
  let focused: HTMLElement | null = null; // the trigger whose tip a keyboard focus opened, if any
  let described: HTMLElement | null = null; // the trigger we gave aria-describedby="tip", if any

  const hide = () => {
    clearTimeout(timer);
    tip.classList.remove("show");
    cur = null;
    focused = null;
    if (described) { described.removeAttribute("aria-describedby"); described = null; }
  };

  const place = (target: HTMLElement) => {
    const { title, desc } = parseTip(target.getAttribute("data-tip") || "");
    if (!title && !desc) return;
    const ico = target.getAttribute("data-tip-icon");
    tip.innerHTML =
      (title ? `<div class="tt">${ico ? icon(ico, 14) : ""}<span>${esc(title)}</span></div>` : "") +
      `<div class="d">${esc(desc)}</div>`;
    const r = target.getBoundingClientRect();
    tip.style.left = "0px"; tip.style.top = "0px";
    tip.classList.add("show");
    const tr = tip.getBoundingClientRect();
    let side: "top" | "bottom" | "right" = "top";
    let x = r.left + r.width / 2 - tr.width / 2;
    let y = r.top - tr.height - 9;
    const forced = target.getAttribute("data-tip-side");
    if (forced === "right" || (!forced && r.left < 130 && r.width < 60)) { // explicit, or rail-style narrow target
      side = "right"; x = r.right + 9; y = r.top + r.height / 2 - tr.height / 2;
    } else if (forced === "bottom" || (!forced && y < 8)) {
      side = "bottom"; y = r.bottom + 9;
    }
    y = Math.max(8, Math.min(y, window.innerHeight - tr.height - 8));
    x = Math.max(8, Math.min(x, window.innerWidth - tr.width - 8));
    tip.dataset.side = side;
    tip.style.setProperty("--ax", `${r.left + r.width / 2 - x}px`);
    tip.style.left = `${Math.round(x)}px`;
    tip.style.top = `${Math.round(y)}px`;
  };

  document.addEventListener("mouseover", (e) => {
    const t = (e.target as HTMLElement).closest("[data-tip]") as HTMLElement | null;
    // A dismissed trigger that detached was re-rendered or removed by its own click. Hand the dismissal
    // to its replacement (same tip text) when the pointer reaches it; any other trigger tips as normal.
    if (t && dismissed && !dismissed.isConnected) {
      if (t.getAttribute("data-tip") === dismissed.getAttribute("data-tip")) { dismissed = t; return; }
      dismissed = null;
    }
    if (!t || t === cur || t === dismissed) return;
    dismissed = null;
    cur = t;
    clearTimeout(timer);
    timer = window.setTimeout(() => place(t), 340);
  });
  document.addEventListener("mouseout", (e) => {
    const t = (e.target as HTMLElement).closest("[data-tip]");
    if (t && t === dismissed && !t.contains(e.relatedTarget as Node | null)) dismissed = null;
    if (t && t === cur) hide();
  });
  // P-TIP.1 (ADR-0599): keyboard users get the same tip. It shows at once on a keyboard focus
  // (:focus-visible, so a mouse click that focuses a button does not pop it) and is announced as the
  // trigger's description; blur or Escape hides it.
  document.addEventListener("focusin", (e) => {
    const target = e.target as HTMLElement;
    const t = target.closest?.("[data-tip]") as HTMLElement | null;
    if (!t) return;
    let visible = false;
    try { visible = target.matches(":focus-visible"); } catch { /* engine without :focus-visible: stay quiet */ }
    if (!visible) return;
    hide();
    cur = t;
    focused = t;
    place(t);
    if (!t.hasAttribute("aria-describedby")) { t.setAttribute("aria-describedby", "tip"); described = t; }
  });
  document.addEventListener("focusout", (e) => {
    const t = (e.target as HTMLElement).closest?.("[data-tip]");
    if (t && t === cur) hide();
  });
  document.addEventListener("keydown", (e) => { if (e.key === "Escape" && tip.classList.contains("show")) hide(); }, true);
  // Focusing a row in a scrolled list scrolls it into view: a keyboard tip follows its trigger instead of
  // vanishing; a hover tip hides as before.
  window.addEventListener("scroll", () => {
    if (cur && cur === focused && cur.contains(document.activeElement)) place(cur); else hide();
  }, true);
  // A click means the user has moved on from reading the hint: a menu or panel is about to open under
  // the pointer, and a tooltip lingering beside (or behind) it reads as a stray card.
  document.addEventListener("pointerdown", (e) => {
    dismissed = (e.target as HTMLElement).closest?.("[data-tip]") as HTMLElement | null;
    hide();
  }, true);

  // #773: an icon-only [data-tip] control has no accessible name of its own, so screen readers say
  // just "button". Mirror the tip title into aria-label. data-tip-named holds the last value we
  // wrote, so we only ever update names we set; if the app replaced the label, it owns it now.
  const INTERACTIVE = "button,a[href],input,select,textarea,[role]:not([role=presentation]):not([role=none]),[tabindex]";
  // Count badges and hidden or aria-hidden text are not the control's name (the Security rail holds
  // a hidden "0" badge), so only visible own text counts.
  const SKIP = "[hidden],[aria-hidden=true],.badge";
  const ownText = (n: Element) => {
    const w = document.createTreeWalker(n, NodeFilter.SHOW_TEXT);
    for (let t = w.nextNode(); t; t = w.nextNode()) {
      if (!(t.nodeValue || "").trim()) continue;
      const p = t.parentElement;
      let skip = false;
      for (let e = p; e && e !== n; e = e.parentElement) if (e.matches(SKIP)) { skip = true; break; }
      if (!skip) return true;
    }
    return false;
  };
  const drop = (n: Element) => { n.removeAttribute("aria-label"); n.removeAttribute("data-tip-named"); };
  const nameIt = (n: Element) => {
    const raw = n.getAttribute("data-tip");
    const ours = n.getAttribute("data-tip-named");
    if (ours !== null) {
      if (n.getAttribute("aria-label") !== ours) { n.removeAttribute("data-tip-named"); return; }
      const v = raw ? tipName(raw) : "";
      if (!v || ownText(n)) { drop(n); return; }
      n.setAttribute("aria-label", v);
      n.setAttribute("data-tip-named", v);
      return;
    }
    if (!raw || !n.matches(INTERACTIVE)) return;
    if (n.hasAttribute("aria-label") || n.hasAttribute("aria-labelledby") || n.hasAttribute("title")) return;
    if (ownText(n) || n.querySelector("img[alt]:not([alt=''])")) return;
    const v = tipName(raw);
    if (!v) return;
    n.setAttribute("aria-label", v);
    n.setAttribute("data-tip-named", v);
  };
  const nameAll = (root: Element | Document) => {
    if (root instanceof Element && root.hasAttribute("data-tip")) nameIt(root);
    root.querySelectorAll("[data-tip]").forEach(nameIt);
  };
  nameAll(document);
  // Coalesce: collect touched nodes, process each once per frame.
  const roots = new Set<Element>(), targets = new Set<Element>();
  let raf = 0;
  const flush = () => {
    raf = 0;
    roots.forEach((n) => { if (n.isConnected) nameAll(n); });
    targets.forEach((n) => { if (n.isConnected) nameIt(n); });
    roots.clear(); targets.clear();
  };
  new MutationObserver((recs) => {
    for (const r of recs) {
      const t = r.target as Element;
      if (r.type === "attributes") targets.add(t);
      else {
        r.addedNodes.forEach((n) => { if (n instanceof Element) roots.add(n); });
        const tipped = t.closest("[data-tip]");
        if (tipped) targets.add(tipped);
      }
    }
    if (!raf && (roots.size || targets.size)) raf = requestAnimationFrame(flush);
  }).observe(document.body, { subtree: true, childList: true, attributes: true, attributeFilter: ["data-tip"] });
}

// ───────────────────────── rich (hoverable) tooltip ─────────────────────────
// Like a tooltip, but pointer-events:auto and stays open while hovered - so it
// can hold a clickable link. Used for the "where findings are stored" → DuckDB.
export function attachRichTip(trigger: HTMLElement, html: string): void {
  let card: HTMLElement | null = null, overT = false, overC = false;
  let timer: number | undefined;
  const hide = () => {
    timer = window.setTimeout(() => {
      if (!overT && !overC && card) { const c = card; card = null; c.classList.remove("show"); setTimeout(() => c.remove(), 160); }
    }, 160);
  };
  const show = () => {
    if (card) return;
    card = el(`<div class="richtip">${html}</div>`);
    document.body.appendChild(card);
    const r = trigger.getBoundingClientRect();
    const cr = card.getBoundingClientRect();
    let x = r.left - cr.width - 10;
    if (x < 8) x = Math.min(r.right + 10, window.innerWidth - cr.width - 8);
    let y = Math.max(8, Math.min(r.top + r.height / 2 - cr.height / 2, window.innerHeight - cr.height - 8));
    card.style.left = `${Math.round(x)}px`;
    card.style.top = `${Math.round(y)}px`;
    requestAnimationFrame(() => card!.classList.add("show"));
    card.addEventListener("mouseenter", () => { overC = true; clearTimeout(timer); });
    card.addEventListener("mouseleave", () => { overC = false; hide(); });
  };
  trigger.addEventListener("mouseenter", () => { overT = true; clearTimeout(timer); show(); });
  trigger.addEventListener("mouseleave", () => { overT = false; hide(); });
}

// ───────────────────────── command palette ─────────────────────────
// P-SEARCH.1 (ADR-0746): this is also global search. It opens from the titlebar search pill, Ctrl/Cmd+K, or "/"
// when focus is not in a text field, and ranks fuzzily (palette_rank.ts). `keywords` are searched, never shown;
// `iconHtml` reuses a control's own glyph when the action mirrors an on-screen button.
export interface Action { id: string; title: string; icon: string; iconHtml?: string; hint?: string; keywords?: string; run: () => void }

/** Dialogs that own the keyboard: "/" there must not pull focus out into search (the palette, z 256, would paint over them). */
const ABOVE_PALETTE = ".modal-ov, .mkt-scrim, .goal-scrim, .figma-scrim, .coach-card.show";
/** Where "/" is typed text or belongs to a surface above the palette (Ask Lucid holding focus). */
export function slashBlocked(t: EventTarget | null, doc: Pick<Document, "querySelector"> = document): boolean {
  if (doc.querySelector(ABOVE_PALETTE)) return true;
  const el = t as (Element & { isContentEditable?: boolean }) | null;
  if (!el?.closest) return false;
  return !!el.isContentEditable || !!el.closest("input, textarea, select, [contenteditable]:not([contenteditable=\"false\"]), [role=\"textbox\"], .monaco-editor, .ald");
}

export function createPalette(getActions: () => Action[], getMore?: () => Promise<Action[]>) {
  const scrim = $("#scrim")!;
  const node = el(`<div class="palette" role="dialog" aria-label="Search LUCID">
    <div class="pal-input">${icon("search", 17)}<input type="text" name="command-search" aria-label="Search views, settings, sessions, agents and commands" placeholder="Search views, settings, sessions, agents, commands…" spellcheck="false" autocomplete="off" /></div>
    <div class="pal-list"></div>
    <div class="pal-foot" aria-hidden="true"><span><kbd>↑</kbd><kbd>↓</kbd> move</span><span><kbd>Enter</kbd> open</span><span><kbd>Esc</kbd> close</span></div></div>`);
  document.body.appendChild(node);
  const input = $("input", node) as HTMLInputElement;
  const list = $(".pal-list", node)!;
  let actions: Action[] = [];
  let filtered: Action[] = [];
  let sel = 0;
  let open = false;
  let back: HTMLElement | null = null; // a text field focus returns to on close (the composer); never a button, whose tooltip would pin
  let opened = 0; // which opening a late `getMore` answer belongs to

  const render = () => {
    filtered = rankPalette(actions, input.value);
    sel = Math.min(sel, Math.max(0, filtered.length - 1));
    list.innerHTML = filtered.length
      ? filtered.map((a, i) => `<div class="pal-item ${i === sel ? "sel" : ""}" data-i="${i}">
          ${a.iconHtml ?? icon(a.icon, 17)}<span class="t">${esc(a.title)}</span>${a.hint ? `<span class="hint">${esc(a.hint)}</span>` : ""}</div>`).join("")
      : `<div class="pal-empty">Nothing matches \u201c${esc(input.value.trim())}\u201d</div>`;
  };
  const show = () => {
    const f = document.activeElement;
    back = f instanceof HTMLElement && !node.contains(f) && (f.isContentEditable || f.matches("input, textarea")) ? f : null;
    actions = getActions(); sel = 0; input.value = "";
    render(); open = true;
    const mine = ++opened;
    // Sources that need a round trip (Fleet agents, running plugins) join the list when they answer.
    void getMore?.().then((more) => {
      if (!open || mine !== opened || !more.length) return;
      const cur = filtered[sel]?.id; // the highlighted row stays highlighted, so Enter never runs a row that slid under it
      actions = actions.concat(more); render();
      const keep = filtered.findIndex((a) => a.id === cur);
      if (keep > 0) { sel = keep; render(); }
    }).catch(() => {}); // a late source that throws adds nothing; the list already shown stays
    scrim.classList.add("show"); node.classList.add("show");
    input.focus(); // synchronous, so the keys typed right after "/" land in the field
  };
  const hide = () => {
    open = false; scrim.classList.remove("show"); node.classList.remove("show");
    if (node.contains(document.activeElement)) { input.blur(); if (back?.isConnected) back.focus({ preventScroll: true }); }
    back = null;
  };
  const exec = (i: number) => { const a = filtered[i]; if (a) { hide(); a.run(); } };

  input.addEventListener("input", () => { sel = 0; list.scrollTop = 0; render(); }); // Enter always takes the best match
  list.addEventListener("mousemove", (e) => {
    const it = (e.target as HTMLElement).closest("[data-i]") as HTMLElement | null;
    if (it) { sel = Number(it.dataset.i); for (const c of list.children) c.classList.toggle("sel", (c as HTMLElement).dataset.i === String(sel)); }
  });
  list.addEventListener("click", (e) => {
    const it = (e.target as HTMLElement).closest("[data-i]") as HTMLElement | null;
    if (it) exec(Number(it.dataset.i));
  });
  scrim.addEventListener("click", hide);
  node.addEventListener("keydown", (e) => {
    if (e.key === "ArrowDown") { e.preventDefault(); sel = Math.min(sel + 1, filtered.length - 1); render(); scrollSel(); }
    else if (e.key === "ArrowUp") { e.preventDefault(); sel = Math.max(sel - 1, 0); render(); scrollSel(); }
    else if (e.key === "Enter") { e.preventDefault(); exec(sel); }
  });
  const scrollSel = () => list.querySelector(".sel")?.scrollIntoView({ block: "nearest" });

  // Esc on an open palette closes the palette and nothing under it. Window capture, registered at boot (before the
  // Fleet Orbit or a modal adds its own Esc listener), with stopImmediatePropagation, the Ask Lucid pattern. Esc
  // typed inside Ask Lucid (z 250, above the palette) stays Ask Lucid's.
  window.addEventListener("keydown", (e) => {
    if (e.key !== "Escape" || !open || e.isComposing || (e.target as Element | null)?.closest?.(".ald")) return;
    e.preventDefault(); e.stopImmediatePropagation(); hide();
  }, true);
  // "/" is the search key everywhere except while typing, where it is a character (the composer's slash commands,
  // the IDE's monaco editor), and except under an overlay that sits above the palette: search would open under it.
  window.addEventListener("keydown", (e) => {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") { // a dialog that owns the keyboard keeps it
      if (open) { e.preventDefault(); hide(); } else if (!document.querySelector(ABOVE_PALETTE)) { e.preventDefault(); show(); }
    }
    else if (e.key === "/" && !open && !e.isComposing && !e.ctrlKey && !e.metaKey && !e.altKey
      && !slashBlocked(e.target)) { e.preventDefault(); show(); }
  });
  return { show, hide };
}

// ───────────────────────── anchored popover ─────────────────────────
// A managed floating card anchored to an element; closes on outside-click / Esc.
// P-VOICE.2 (ADR-0247): placement is re-runnable. A card whose CONTENT arrives after it opens (the voice
// picker paints a skeleton, then the fetched voice list) grows after the first measurement, so a card
// anchored to the bottom-of-window composer would grow straight off the bottom. Callers that repaint MUST
// call `reposition()` afterwards; placePopover() also caps the height so a tall card scrolls, never clips.
// P-ASKPLUS.1 (ADR-0632): the card opens in front of the layer its anchor lives in (a menu opened from Ask
// Lucid, z 250, used to land behind the panel), and a prompt bar's menu passes `prefer: "above"`.
export function popover(anchor: HTMLElement, inner: string, onClose?: () => void, opts: { prefer?: "above" | "below" } = {}): { node: HTMLElement; close: () => void; reposition: () => void; setPlacer: (fn: () => void) => void } {
  const node = el(`<div class="popover" role="dialog">${inner}</div>`);
  const zs: number[] = [];
  for (let a = anchor.parentElement; a; a = a.parentElement) zs.push(Number.parseInt(getComputedStyle(a).zIndex, 10));
  const lift = popoverLayer(zs);
  if (lift !== null) node.style.zIndex = String(lift);
  document.body.appendChild(node);
  const reposition = (): void => {
    node.style.maxHeight = ""; // measure the NATURAL height, not the cap left by the previous pass
    const a = anchor.getBoundingClientRect();
    // Layout size, not getBoundingClientRect: the open animation scales the card (.985), and a refit during it
    // would cap the card a few pixels short and leave a stray scrollbar.
    const c = { width: node.offsetWidth, height: node.offsetHeight };
    const p = placePopover({
      anchor: { top: a.top, bottom: a.bottom, left: a.left },
      card: { width: c.width, height: c.height },
      viewport: { width: window.innerWidth, height: window.innerHeight },
      ...(opts.prefer ? { prefer: opts.prefer } : {}),
    });
    node.style.left = `${p.left}px`;
    node.style.top = `${p.top}px`;
    node.style.maxHeight = `${p.maxHeight}px`;
  };
  reposition();
  // Callers fill a popover after it opens (the model picker draws its list, a warm-up swaps in the live list, a
  // dropdown inside it expands). The first pass measured the card before that, so its max-height would cap the
  // card at its empty size and cut off whatever sits below the list (Mode and Thinking in the model picker).
  // Refit whenever a section's size changes, at most once a frame.
  // A caller that places the card itself (the Visualize game card) hands its placer over with setPlacer, so a
  // refit never puts back the anchored cap it replaced.
  let refit = 0;
  let placer = reposition;
  const grow = new ResizeObserver(() => {
    if (refit) return;
    refit = requestAnimationFrame(() => { refit = 0; if (node.isConnected) placer(); });
  });
  for (const child of node.children) grow.observe(child);
  requestAnimationFrame(() => node.classList.add("show"));
  const close = () => {
    grow.disconnect();
    if (refit) cancelAnimationFrame(refit);
    node.classList.remove("show");
    setTimeout(() => node.remove(), 160);
    document.removeEventListener("mousedown", outside, true);
    document.removeEventListener("keydown", onKey, true);
    onClose?.();
  };
  const outside = (e: MouseEvent) => { if (!node.contains(e.target as Node) && !anchor.contains(e.target as Node)) close(); };
  // preventDefault marks Escape consumed: a host that closes on Escape (the Ask Lucid dock checks
  // defaultPrevented) stays open, so one Escape closes the topmost overlay only.
  const onKey = (e: KeyboardEvent) => { if (e.key === "Escape") { e.preventDefault(); close(); } };
  setTimeout(() => { document.addEventListener("mousedown", outside, true); document.addEventListener("keydown", onKey, true); }, 0);
  return { node, close, reposition, setPlacer: (fn: () => void) => { placer = fn; } };
}

// ───────────────────────── toast / popover ─────────────────────────
export interface ToastAction { label: string; kind?: "ok" | "danger"; run?: () => void }
export type ToastTone = "ok" | "info" | "warn" | "danger";
export interface ToastOpts { title: string; desc: string; meta?: string; actions?: ToastAction[]; timeout?: number; tone?: ToastTone }

// P-TOAST.2: the toast stack. Newest on top; older toasts tuck behind it and the stack opens into a column when the
// pointer or keyboard focus is on it (toast_stack.ts holds the positions and the life rules, styles.css the look).
// A toast expires by FADING; reaching it with the pointer mid-fade keeps it until it is dismissed.

// The tone's art tile, drawn in the tone color (CSS animates it): ok = a check that draws itself, info = a dot
// orbited by a shimmer, warn = a pulsing triangle, danger = a pulsing shield. A tone omitted by the caller is ok:
// most toasts are confirmations; failure callers opt into tone:"danger", warnings into tone:"warn".
const SVG = `viewBox="0 0 36 36" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"`;
const TONE_ART: Record<ToastTone, string> = {
  ok: `<svg class="ta-ok" ${SVG}><circle class="ta-draw" cx="18" cy="18" r="11.5" stroke-width="1.4" pathLength="1"/><path class="ta-draw ta-tick" d="M12 18.6l4.3 4.2 7.9-9.2" pathLength="1"/></svg>`,
  info: `<svg class="ta-info" ${SVG}><ellipse cx="18" cy="18" rx="12" ry="6.6" stroke-width="1.2" opacity=".4"/><circle cx="18" cy="18" r="3.4" fill="currentColor" stroke="none"/></svg><span class="ta-orbit"><b></b><b></b></span><span class="ta-shine"></span>`,
  warn: `<span class="ta-halo"></span><svg class="ta-warn" ${SVG}><path d="M18 9.5 28 26.5H8z"/><path d="M18 16.5v5"/><path d="M18 24h.01"/></svg>`,
  danger: `<span class="ta-halo"></span><svg class="ta-danger" ${SVG}><g transform="translate(3.4 3.6) scale(1.2)" stroke-width="1.8"><path d="M12 3 5 5.6v5c0 4.3 3 7.6 7 9.4 4-1.8 7-5.1 7-9.4v-5z"/><path d="M12 8.6v4"/><path d="M12 15.6h.01"/></g></svg>`,
};

// P-NETSTAT.1 (ADR-0423): while the network is down, the owner of the network indicator may take a
// warn/danger toast instead of letting it pop (it lists held notices in its popover). Returning true
// means "held"; the caller gets a no-op dismiss.
let toastHold: ((o: ToastOpts) => boolean) | null = null;
export function setToastHold(fn: ((o: ToastOpts) => boolean) | null): void { toastHold = fn; }

interface Toast { node: HTMLElement; prog: HTMLElement | null; life: Life; shown: number }

const toasts: Toast[] = []; // oldest first; a toast leaves when its fade ends or its dismissal finishes
let toastHost: HTMLElement | null = null;
let expanded = false; // the stack is open: hovered or focused, so every countdown stands still
let clock: number | undefined;
let clockAt = 0;

const notClosing = (t: Toast): boolean => t.life.phase !== "closing";

/** Hovered, or keyboard focus inside. A mouse click's focus does not count (it would hold the stack open until
 *  the user clicked elsewhere); `:hover` is asked, not remembered, so a toast removed under the pointer cannot
 *  leave the stack stuck open. */
function stackEngaged(host: HTMLElement): boolean {
  const a = document.activeElement;
  return toasts.some(notClosing) && (host.matches(":hover") || (!!a && host.contains(a) && a.matches(":focus-visible")));
}

/** Place every live toast from its measured height. Only `translate`, `scale` and `opacity` change (styles.css
 *  animates them), so nothing re-lays-out while the stack opens, closes or shifts. */
function layoutToasts(): void {
  const host = toastHost;
  if (!host) return;
  const open = toasts.filter(notClosing).reverse(); // newest first
  // Computed height: the toast's own layout px, fractional, and blind to the transforms it wears.
  const heights = open.map((t) => Number.parseFloat(getComputedStyle(t.node).height) || t.node.offsetHeight);
  const room = (window.innerHeight - host.getBoundingClientRect().top - 12) / cssZoom(host);
  const slots = expanded ? expandedSlots(heights, room) : collapsedSlots(heights);
  open.forEach((t, i) => {
    const s = slots[i]!;
    const st = t.node.style;
    st.setProperty("--ty", `${s.y}px`);
    st.setProperty("--sc", String(s.scale));
    st.setProperty("--op", String(s.opacity));
    st.setProperty("--clip", `${s.clip}px`);
    st.zIndex = String(open.length - i);
    t.node.toggleAttribute("data-hidden", s.hidden);
  });
}

/** Open or close the stack to match the pointer and focus. */
function syncStack(): void {
  const host = toastHost;
  if (!host) return;
  const next = stackEngaged(host);
  if (next === expanded) return;
  expanded = next;
  host.toggleAttribute("data-expanded", next);
  layoutToasts();
}

function renderToast(t: Toast): void {
  const p = t.life.phase;
  t.node.classList.toggle("fading", p === "fading");
  t.node.classList.toggle("sticky", p === "sticky");
  t.node.classList.toggle("closing", p === "closing");
  const left = fraction(t.life);
  if (t.prog && left !== t.shown) { t.shown = left; t.prog.style.transform = `scaleX(${left})`; }
}

function removeToast(t: Toast): void {
  const i = toasts.indexOf(t);
  if (i < 0) return;
  toasts.splice(i, 1);
  t.node.remove();
  syncStack();
  layoutToasts();
  runClock();
}

function closeToast(t: Toast): void {
  if (t.life.phase === "closing" || t.life.phase === "gone") return;
  t.life = closeLife(t.life);
  renderToast(t);
  syncStack();
  layoutToasts(); // the others close the gap while this one fades in place
  runClock();
  setTimeout(() => removeToast(t), CLOSE_MS);
}

/** The pointer or keyboard focus reached a toast: one that is fading comes back and stays. */
function reachToast(t: Toast): void {
  const was = t.life.phase;
  t.life = touch(t.life);
  if (t.life.phase === was) return;
  renderToast(t);
  runClock();
}

function tickToasts(): void {
  const now = performance.now();
  const dt = now - clockAt;
  clockAt = now;
  syncStack(); // backstop: a pointer that left while no frame ran
  for (const t of [...toasts]) {
    if (t.life.phase === "fading" && t.node.matches(":hover")) t.life = touch(t.life); // it faded up under a resting pointer
    t.life = advance(t.life, dt, expanded);
    if (t.life.phase === "gone") { removeToast(t); continue; }
    renderToast(t);
  }
  runClock();
}

/** The clock runs only while some toast has a countdown or a fade to finish: a toast that stays until dismissed
 *  costs nothing at rest. */
function runClock(): void {
  const need = toasts.some((t) => ticking(t.life));
  if (need && clock === undefined) { clockAt = performance.now(); clock = window.setInterval(tickToasts, TICK_MS); }
  else if (!need && clock !== undefined) { window.clearInterval(clock); clock = undefined; }
}

function wireToastHost(host: HTMLElement): HTMLElement {
  host.style.setProperty("--toast-fade", `${FADE_MS}ms`);
  host.style.setProperty("--toast-close", `${CLOSE_MS}ms`);
  host.style.setProperty("--toast-tick", `${TICK_MS}ms`);
  let frame = 0;
  const later = (): void => { if (!frame) frame = requestAnimationFrame(() => { frame = 0; syncStack(); }); };
  for (const type of ["mouseover", "mouseout", "focusin", "focusout"]) host.addEventListener(type, later);
  host.addEventListener("keydown", (e) => {
    if (e.key !== "Escape") return;
    const t = toasts.find((x) => x.node === (e.target as Element).closest(".toast"));
    if (!t) return;
    e.preventDefault(); // consumed: a host that closes on Escape stays open, so one Escape closes one overlay
    closeToast(t);
  });
  window.addEventListener("resize", layoutToasts);
  toastHost = host;
  return host;
}

export function showToast(o: ToastOpts): () => void {
  if (toastHold?.(o)) return () => {};
  const host = toastHost ?? wireToastHost($("#toasts")!);
  const tone = o.tone ?? "ok";
  const node = el(`<div class="toast ${tone}" role="${tone === "warn" || tone === "danger" ? "alert" : "status"}">
    <div class="toast-card">
      <span class="toast-art" aria-hidden="true">${TONE_ART[tone]}</span>
      <div class="toast-body">
        <div class="h">${esc(o.title)}<button type="button" aria-label="Dismiss notification">${icon("close", 14)}</button></div>
        <div class="d">${esc(o.desc)}</div>
        ${o.meta ? `<div class="meta">${esc(o.meta)}</div>` : ""}
        <div class="acts"></div>
      </div>
      ${o.timeout ? `<i class="toast-prog" aria-hidden="true"></i>` : ""}
    </div></div>`);
  const t: Toast = { node, prog: $(".toast-prog", node), life: startLife(o.timeout), shown: 1 };
  const dismiss = (): void => closeToast(t);
  const acts = $(".acts", node)!;
  for (const a of o.actions ?? []) {
    const b = el(`<button class="btn-mini ${a.kind ?? ""}">${esc(a.label)}</button>`);
    b.addEventListener("click", () => { a.run?.(); dismiss(); });
    acts.appendChild(b);
  }
  if (!o.actions?.length) acts.remove();
  ($("button", $(".h", node) as HTMLElement) as HTMLElement).addEventListener("click", dismiss);
  node.addEventListener("pointerenter", () => reachToast(t));
  node.addEventListener("focusin", (e) => { if ((e.target as Element).matches(":focus-visible")) reachToast(t); });
  host.prepend(node); // DOM order is visual order (newest first), so Tab walks the stack top to bottom
  toasts.push(t);
  for (let n = overflow(toasts.filter(notClosing).length); n > 0; n--) closeToast(toasts.find(notClosing)!); // the cap drops the oldest
  syncStack();
  layoutToasts();
  runClock();
  return dismiss;
}
