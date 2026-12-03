// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_tour.ts - P-WORLDS.KG20 (ADR-0735): the Knowledge World's picture tour, a slideshow over the
// whole stage (section.kgw-tour, a dialog). The rules (which slides, their order, what is new, the first open) live in
// kgw_tour_model.ts; the pictures are real captures (desktop/scripts/capture_kgw_tour.mjs).
//
// The header: the title, the All | What's new filter (only when some slides are newer than the version seen when it
// opened), "3 of 16" and Close. The middle: the picture with Previous and Next beside it and its caption under it (the
// tag, the title, the release that introduced it, one line). Then a row of dots and a filmstrip of thumbnails; a click
// on either jumps there. Keys while open: Left and Right step, Home and End jump to either end, Esc closes, Tab and
// Shift+Tab stay inside the tour; focus returns to where it was. Reduced motion: the pictures change without sliding.
//
// Pictures load lazily: the current one and its neighbors only (lazyIndices); the filmstrip's small thumbnails load as
// they scroll into view. A picture that is missing (not captured yet, or it failed) shows a quiet placeholder with the
// slide's title, never a broken image.
//
// The window key listener is added once, when the tour is created (with the world's view, before the world's own key
// listener and any activity's), so while the tour is open it takes the keys first and no other listener sees them.

import { esc } from "./format.ts";
import { icon } from "./icons.ts";
import { tipValue } from "./tip_text.ts";
import {
  autoDecision, hasNews, lazyIndices, markSeen, newestVersion, openPlan, orderSlides, parseTourSeen, stepIndex, TOUR_SLIDES, versionLabel, visibleSlides,
  type TourFilter, type TourSeen, type TourSlide,
} from "./kgw_tour_model.ts";

export interface KgwTourDeps {
  /** The world's stage: the tour covers it. */
  stage: HTMLElement;
  /** The seen record as stored (TOUR_KEY) and a new one to keep. */
  load(): string | null;
  store(json: string): void;
  /** The Tour button's New dot. */
  dot(on: boolean): void;
  motion(): boolean;
  /** The tour opened (the world lets go of held keys and closes its menus) and closed. */
  onOpen?(): void;
  onClose?(): void;
}

export interface KgwTourProbe {
  open: boolean;
  /** This opening was the first-open rule's, not the user's. */
  auto: boolean;
  filter: TourFilter;
  /** The What's new filter is offered (some, not all, slides newer than the version seen when it opened). */
  offer: boolean;
  index: number;
  count: number;
  id: string | null;
  fresh: string[];
  /** The Tour button's New dot is on. */
  dot: boolean;
  /** The full pictures asked for since the tour opened (slide ids, in order). */
  requested: string[];
  /** The current picture: on screen, still loading, or missing (the placeholder shows). */
  picture: "shown" | "loading" | "missing" | null;
  seen: TourSeen;
  newest: string | null;
  slides: { id: string; version: string; tag: string; image: string; thumb: string }[];
}

export interface KgwTour {
  /** Open the tour (it focuses itself when it is open already). */
  open(o?: { auto?: boolean }): void;
  close(): void;
  isOpen(): boolean;
  /** Esc from the world's handler: true when the tour was open and closed. */
  escape(): boolean;
  /** Paint the New dot from the stored record (the world opened, the engine answered). */
  refresh(): void;
  /** The world drew: the first-open rule. While `blocked()` (an ask, a card, a panel) it waits and looks again; it stops
   *  once `alive()` is false (the world closed) or the record says it was seen. */
  autoOpen(blocked: () => boolean, alive: () => boolean): void;
  probe(): KgwTourProbe;
}

/** After the world's first frame, the world shows a moment before the tour opens; then how often a blocked one looks again. */
const AUTO_DELAY_MS = 1200;
const AUTO_RETRY_MS = 1000;

interface Ui {
  root: HTMLElement;
  fig: HTMLElement;
  img: HTMLImageElement;
  ph: HTMLElement;
  phTitle: HTMLElement;
  tag: HTMLElement;
  title: HTMLElement;
  ver: HTMLElement;
  line: HTMLElement;
  count: HTMLElement;
  filter: HTMLElement;
  prev: HTMLButtonElement;
  next: HTMLButtonElement;
  close: HTMLButtonElement;
  pips: HTMLElement;
  strip: HTMLElement;
}

const tip = (title: string, desc: string): string => esc(tipValue(title, desc));

export function createTour(d: KgwTourDeps): KgwTour {
  const slides: readonly TourSlide[] = TOUR_SLIDES;
  let ui: Ui | null = null;
  let list: TourSlide[] = [];
  let index = 0;
  let filter: TourFilter = "all";
  let fresh: string[] = [];
  let auto = false;
  let returnTo: HTMLElement | null = null;
  let autoTimer = 0;
  const requested: string[] = [];
  /** How each picture URL loaded this session (a known failure shows the placeholder at once). */
  const loaded = new Map<string, "ok" | "err">();
  /** Neighbors being fetched ahead (not asked twice). */
  const warming = new Set<string>();

  const seen = (): TourSeen => parseTourSeen(d.load());
  const paintDot = (): void => d.dot(hasNews(slides, seen()));

  function build(): Ui {
    const root = document.createElement("section");
    root.className = "kgw-tour";
    root.tabIndex = -1;
    root.setAttribute("role", "dialog");
    root.setAttribute("aria-modal", "true");
    root.setAttribute("aria-labelledby", "kgwTourTitle");
    root.innerHTML = `
      <header class="kgw-tour-h">
        <b class="kgw-tour-title" id="kgwTourTitle">Knowledge World tour</b>
        <div class="kgw-tour-filter" role="group" aria-label="Which pictures" data-joined data-tour-filter-group hidden>
          <button type="button" class="kgw-tour-chip" data-tour-filter="all" aria-pressed="false"><span>All</span></button>
          <button type="button" class="kgw-tour-chip" data-tour-filter="new" aria-pressed="false"><span>What's new</span></button>
        </div>
        <span class="kgw-tour-count" data-tour-count aria-live="polite"></span>
        <button type="button" class="viz-panel-btn kgw-tour-x" data-tour-close aria-label="Close the tour" data-tip="${tip("Close (Esc)", "Back to the world. The Tour button or the View menu opens it again.")}">${icon("close", 12)}</button>
      </header>
      <div class="kgw-tour-main">
        <button type="button" class="kgw-tour-nav kgw-tour-prev" data-tour-prev aria-label="Previous picture" data-tip="${tip("Previous", "Left arrow.")}">${icon("chevron", 20)}</button>
        <figure class="kgw-tour-fig" data-tour-fig>
          <div class="kgw-tour-frame">
            <img class="kgw-tour-img" data-tour-img alt="" decoding="async" hidden>
            <div class="kgw-tour-ph" data-tour-ph hidden>${icon("grove", 28)}<b class="kgw-tour-ph-t" data-tour-ph-title></b><span class="kgw-tour-ph-k">This picture is not here yet.</span></div>
          </div>
          <figcaption class="kgw-tour-cap">
            <div class="kgw-tour-capline"><span class="kgw-tour-tag" data-tour-tag></span><b class="kgw-tour-st" data-tour-title></b><span class="kgw-tour-ver" data-tour-ver></span></div>
            <p class="kgw-tour-line" data-tour-line></p>
          </figcaption>
        </figure>
        <button type="button" class="kgw-tour-nav" data-tour-next aria-label="Next picture" data-tip="${tip("Next", "Right arrow.")}">${icon("chevron", 20)}</button>
      </div>
      <div class="kgw-tour-pips" data-tour-pips role="group" aria-label="Pictures"></div>
      <div class="kgw-tour-strip" data-tour-strip role="group" aria-label="Every picture"></div>`;
    const q = <T extends HTMLElement = HTMLElement>(sel: string): T => root.querySelector<T>(sel)!;
    const u: Ui = {
      root, fig: q("[data-tour-fig]"), img: q<HTMLImageElement>("[data-tour-img]"), ph: q("[data-tour-ph]"), phTitle: q("[data-tour-ph-title]"),
      tag: q("[data-tour-tag]"), title: q("[data-tour-title]"), ver: q("[data-tour-ver]"), line: q("[data-tour-line]"), count: q("[data-tour-count]"),
      filter: q("[data-tour-filter-group]"), prev: q<HTMLButtonElement>("[data-tour-prev]"), next: q<HTMLButtonElement>("[data-tour-next]"),
      close: q<HTMLButtonElement>("[data-tour-close]"), pips: q("[data-tour-pips]"), strip: q("[data-tour-strip]"),
    };
    // the big picture shows once it loaded; a failure shows the placeholder (only for the slide still on screen)
    u.img.addEventListener("load", () => {
      const url = u.img.getAttribute("src");
      if (!url) return;
      loaded.set(url, "ok");
      if (ui === u && list[index]?.image === url) { u.img.hidden = false; u.ph.hidden = true; }
    });
    u.img.addEventListener("error", () => {
      const url = u.img.getAttribute("src");
      if (!url) return;
      loaded.set(url, "err");
      if (ui === u && list[index]?.image === url) { u.img.hidden = true; u.ph.hidden = false; }
    });
    // a thumbnail that fails leaves its tile's tint and name (error does not bubble: caught on the way down)
    u.strip.addEventListener("error", (e) => { if (e.target instanceof HTMLImageElement) e.target.hidden = true; }, true);
    root.addEventListener("click", (e) => {
      const t = e.target as HTMLElement;
      if (t.closest("[data-tour-close]")) { close(); return; }
      if (t.closest("[data-tour-prev]")) { go(index - 1); return; }
      if (t.closest("[data-tour-next]")) { go(index + 1); return; }
      const j = t.closest<HTMLElement>("[data-tour-go]");
      if (j) { go(Number(j.dataset.tourGo)); return; }
      const f = t.closest<HTMLElement>("[data-tour-filter]");
      if (f) setFilter(f.dataset.tourFilter === "new" ? "new" : "all");
    });
    return u;
  }

  /** Ask for a picture (the current one through the big image, a neighbor through a detached one the cache keeps). */
  function request(s: TourSlide, current: boolean): void {
    if (!requested.includes(s.id)) requested.push(s.id);
    if (current || loaded.has(s.image) || warming.has(s.image)) return;
    warming.add(s.image);
    const im = new Image();
    im.decoding = "async";
    im.onload = () => loaded.set(s.image, "ok");
    im.onerror = () => loaded.set(s.image, "err");
    im.src = s.image;
  }

  function show(i: number, dir: number): void {
    const u = ui;
    if (!u || !list.length) return;
    index = stepIndex(i, 0, list.length);
    const s = list[index]!;
    u.tag.textContent = s.tag;
    u.tag.dataset.tag = s.tag;
    u.title.textContent = s.title;
    u.title.title = s.title;
    u.ver.textContent = versionLabel(s.version);
    u.line.textContent = s.caption;
    u.line.title = s.caption;
    u.count.textContent = `${index + 1} of ${list.length}`;
    u.prev.disabled = index === 0;
    u.next.disabled = index === list.length - 1;
    u.img.alt = s.alt;
    u.phTitle.textContent = s.title;
    const known = loaded.get(s.image);
    u.ph.hidden = known !== "err";
    u.img.hidden = known !== "ok";
    if (known !== "err" && u.img.getAttribute("src") !== s.image) u.img.src = s.image;
    for (const k of lazyIndices(index, list.length)) request(list[k]!, k === index);
    if (dir && d.motion()) {
      u.fig.classList.remove("kgw-tour-in", "kgw-tour-back");
      void u.fig.offsetWidth; // restart the slide-in
      u.fig.classList.add(dir > 0 ? "kgw-tour-in" : "kgw-tour-back");
    }
    paintCurrent(u);
  }

  function go(i: number): void {
    if (!ui || !Number.isFinite(i)) return;
    const next = stepIndex(i, 0, list.length);
    if (next !== index) show(next, next - index);
  }

  function paintNav(u: Ui): void {
    u.pips.innerHTML = list.map((s, i) =>
      `<button type="button" class="kgw-tour-pip" data-tour-go="${i}" aria-label="${esc(`Picture ${i + 1}: ${s.title}`)}"></button>`).join("");
    u.strip.innerHTML = list.map((s, i) =>
      `<button type="button" class="kgw-tour-thumb" data-tour-go="${i}" data-tag="${esc(s.tag)}" aria-label="${esc(s.title)}"><span class="kgw-tour-tpic"><img alt="" loading="lazy" decoding="async" src="${esc(s.thumb)}"></span><span class="kgw-tour-tname">${esc(s.title)}</span></button>`).join("");
  }

  function paintCurrent(u: Ui): void {
    for (const box of [u.pips, u.strip]) {
      const items = box.children;
      for (let i = 0; i < items.length; i++) {
        const b = items[i] as HTMLElement, on = i === index;
        b.classList.toggle("on", on);
        if (on) b.setAttribute("aria-current", "true"); else b.removeAttribute("aria-current");
      }
    }
    // keep the current thumbnail in the strip's view (the strip scrolls; nothing else moves)
    const t = u.strip.children[index] as HTMLElement | undefined;
    if (!t) return;
    const s = u.strip;
    if (t.offsetLeft < s.scrollLeft) s.scrollLeft = t.offsetLeft - 8;
    else if (t.offsetLeft + t.offsetWidth > s.scrollLeft + s.clientWidth) s.scrollLeft = t.offsetLeft + t.offsetWidth - s.clientWidth + 8;
  }

  function paintFilter(u: Ui): void {
    const offer = fresh.length > 0;
    u.filter.hidden = !offer;
    for (const b of u.filter.querySelectorAll<HTMLElement>("[data-tour-filter]")) b.setAttribute("aria-pressed", String(b.dataset.tourFilter === filter));
  }

  function setFilter(f: TourFilter): void {
    const u = ui;
    if (!u || f === filter) return;
    const cur = list[index]?.id;
    filter = f;
    list = visibleSlides(slides, filter, fresh);
    const i = list.findIndex((s) => s.id === cur);
    index = -1;
    paintFilter(u);
    paintNav(u);
    show(i < 0 ? 0 : i, 0);
  }

  /** Tab and Shift+Tab go round the tour's own buttons. */
  function trap(e: KeyboardEvent, u: Ui): void {
    const f = [...u.root.querySelectorAll<HTMLElement>("button:not([disabled])")].filter((b) => b.getClientRects().length > 0);
    if (!f.length) return;
    const first = f[0]!, last = f[f.length - 1]!, at = document.activeElement;
    if (!(at instanceof Node) || !u.root.contains(at)) { e.preventDefault(); first.focus(); return; }
    if (e.shiftKey && at === first) { e.preventDefault(); last.focus(); }
    else if (!e.shiftKey && at === last) { e.preventDefault(); first.focus(); }
  }

  const onKey = (e: KeyboardEvent): void => {
    const u = ui;
    if (!u) return;
    e.stopImmediatePropagation(); // the world and its activities never see a key while the tour is open
    const k = e.key;
    if (k === "Escape") { e.preventDefault(); close(); return; }
    if (k === "ArrowRight" || k === "ArrowLeft") { e.preventDefault(); go(index + (k === "ArrowRight" ? 1 : -1)); return; }
    if (k === "Home" || k === "End") { e.preventDefault(); go(k === "Home" ? 0 : list.length - 1); return; }
    if (k === "Tab") trap(e, u);
  };
  window.addEventListener("keydown", onKey, true);

  function open(o: { auto?: boolean } = {}): void {
    window.clearTimeout(autoTimer);
    autoTimer = 0;
    if (ui) { ui.close.focus({ preventScroll: true }); return; }
    const before = seen();
    const plan = openPlan(slides, before);
    fresh = plan.fresh;
    filter = plan.filter;
    auto = o.auto === true;
    list = visibleSlides(slides, filter, fresh);
    requested.length = 0;
    const a = document.activeElement;
    returnTo = a instanceof HTMLElement ? a : null;
    const u = build();
    ui = u;
    d.stage.appendChild(u.root);
    paintFilter(u);
    paintNav(u);
    index = -1;
    show(Math.max(0, list.findIndex((s) => s.id === plan.start)), 0);
    d.store(JSON.stringify(markSeen(before, slides)));
    paintDot();
    d.onOpen?.();
    (u.next.disabled ? u.close : u.next).focus({ preventScroll: true });
  }

  function close(): void {
    window.clearTimeout(autoTimer);
    autoTimer = 0;
    const u = ui;
    if (!u) return;
    ui = null;
    u.root.remove();
    const back = returnTo;
    returnTo = null;
    if (back?.isConnected) back.focus({ preventScroll: true });
    d.onClose?.();
  }

  return {
    open,
    close,
    isOpen: () => ui !== null,
    escape() {
      if (!ui) return false;
      close();
      return true;
    },
    refresh: paintDot,
    autoOpen(blocked, alive) {
      window.clearTimeout(autoTimer);
      const tick = (): void => {
        autoTimer = 0;
        if (!alive() || ui) return;
        const v = autoDecision(seen(), blocked());
        if (v === "open") open({ auto: true });
        else if (v === "wait") autoTimer = window.setTimeout(tick, AUTO_RETRY_MS);
      };
      autoTimer = window.setTimeout(tick, AUTO_DELAY_MS);
    },
    probe() {
      const cur = ui ? list[index] ?? null : null;
      const st = cur ? loaded.get(cur.image) : undefined;
      return {
        open: ui !== null,
        auto,
        filter,
        offer: fresh.length > 0,
        index,
        count: list.length,
        id: cur?.id ?? null,
        fresh: [...fresh],
        dot: hasNews(slides, seen()),
        requested: [...requested],
        picture: cur ? (st === "ok" ? "shown" : st === "err" ? "missing" : "loading") : null,
        seen: seen(),
        newest: newestVersion(slides),
        slides: orderSlides(slides).map((s) => ({ id: s.id, version: s.version, tag: s.tag, image: s.image, thumb: s.thumb })),
      };
    },
  };
}
