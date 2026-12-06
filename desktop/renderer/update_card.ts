// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/update_card.ts - P-UPDATE.1 (ADR-0741): the in-app update card that replaced the native update
// dialog. Main sends a state (phase, fraction, estimate, the ADR-0574 choices); the card paints it in the toast
// card's look, and a choice goes back to main as its index through window.lucid.updateChoice. A null state hides it.

import { el } from "./dom.ts";
import { esc } from "./format.ts";

export type UpdateCardPhase = "download" | "verify" | "ready";

export interface UpdateCardState {
  phase: UpdateCardPhase;
  version: string;
  fraction: number;
  eta: string | null;
  detail?: string;
  choices: { label: string }[];
  /** The person asked for this check (About, menu): only then does the Ready card take focus. */
  manual?: boolean;
}

/** Blocking dialogs the card waits behind (the same set app.ts maybeSuggest waits for): it never covers their controls. */
export const BLOCKING_OVERLAY = ".modal-ov, .coach-card, .palette.show, .goal-scrim";
/** Primary controls the card never covers: Ask Lucid (z 250) in any dock mode, the composer row (#input, #send)
 *  with its tools, the rail, and the chat's scroll-down buttons while they show. The card moves clear of them
 *  all, or is held. */
const AVOID = ".ald, .ald-pill, .composer-row, #composerTools, nav.rail, .jump-down.show";
const EDGE = 18;

const PHASES: readonly [UpdateCardPhase, string][] = [["download", "Download"], ["verify", "Verify"], ["ready", "Ready"]];

/** The card's markup for one state. Pure, so the shape is checkable without a DOM. */
export function updateCardHtml(s: UpdateCardState): string {
  const pct = Math.round(Math.min(1, Math.max(0, s.fraction)) * 100);
  const title = s.phase === "ready" ? `LUCID ${s.version} is ready to install` : `Updating to LUCID ${s.version}`;
  const steps = PHASES.map(([p, label]) =>
    `<li class="upd-phase${p === s.phase ? " on" : ""}" data-phase="${p}"${p === s.phase ? ` aria-current="step"` : ""}>${label}</li>`).join("");
  const choices = s.choices.map((c, i) =>
    `<button type="button" class="btn-mini upd-choice${i === 0 ? " ok" : ""}" data-choice="${i}" title="${esc(c.label)}">${esc(c.label)}</button>`).join("");
  return `<div id="updateCard" class="upd-card toast-card" role="dialog" aria-modal="false" aria-labelledby="updTitle"${s.detail ? ` aria-describedby="updDetail"` : ""}>
    <div class="upd-body">
      <div class="upd-title" id="updTitle">${esc(title)}</div>
      <ol class="upd-phases">${steps}</ol>
      <div class="upd-bar" role="progressbar" aria-label="Update progress" aria-valuemin="0" aria-valuemax="100" aria-valuenow="${pct}"><i style="width:${pct}%"></i></div>
      <div class="upd-meta"><span>${pct}%</span>${s.eta ? `<span class="upd-eta">${esc(s.eta)}</span>` : ""}</div>
      ${s.detail ? `<p class="upd-detail" id="updDetail">${esc(s.detail)}</p>` : ""}
      ${choices ? `<div class="upd-choices">${choices}</div>` : ""}
    </div>
  </div>`;
}

/** The preload's update calls (desktop/preload.ts); absent in a plain browser, where nothing checks for updates. */
interface UpdateBridge {
  updateChoice?: (i: number) => void;
  checkForUpdates?: () => Promise<void>;
  onUpdateCard?: (cb: (s: UpdateCardState | null) => void) => void;
  onUpdateNotice?: (cb: (text: string) => void) => void;
}
export function updateBridge(): UpdateBridge | undefined {
  const w: { lucid?: UpdateBridge } = window as never; // the preload's contextBridge object, or nothing in a browser
  return w.lucid;
}

type Box = { left: number; top: number; right: number; bottom: number };
const overlaps = (a: Box, b: Box): boolean => a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom;

/** Mark the About rail button (dot plus accessible name) while the card is held for lack of room. Only on change. */
function heldFlag(on: boolean): void {
  const about = document.querySelector("#railAbout");
  if (!about || about.hasAttribute("data-upd-held") === on) return;
  about.toggleAttribute("data-upd-held", on);
  if (on) about.setAttribute("aria-label", "About, update ready");
  else about.removeAttribute("aria-label");
}

/** Say a line to screen readers through one polite live region. */
function announce(text: string): void {
  let live = document.querySelector<HTMLElement>("#updLive");
  if (!live) {
    live = el(`<div id="updLive" aria-live="polite" style="position:fixed;width:1px;height:1px;overflow:hidden;clip-path:inset(50%);white-space:nowrap"></div>`);
    document.body.append(live);
  }
  live.textContent = text;
}

/** Hold the card while a blocking dialog is up, else park it at the lowest spot, right side first, that clears
 *  every AVOID rect: beside or above each one. With no clear spot it is held too. Returns whether shown. */
function place(card: HTMLElement): boolean {
  let spot: { right?: number; left?: number; bottom: number } | undefined;
  if (!document.querySelector(BLOCKING_OVERLAY)) {
    // A held card is display:none and measures 0x0, which would place it as if it were a point (D4: it showed over
    // Send at the default spot, then jumped). Lay it out invisibly to measure; nothing paints before the end of this call.
    const wasHidden = card.hidden;
    if (wasHidden) { card.style.visibility = "hidden"; card.hidden = false; }
    const avoid = [...document.querySelectorAll<HTMLElement>(AVOID)].map((n) => n.getBoundingClientRect()).filter((r) => r.width > 0 && r.height > 0);
    const w = card.offsetWidth, h = card.offsetHeight, vw = innerWidth, vh = innerHeight;
    if (wasHidden) { card.hidden = true; card.style.visibility = ""; }
    const bottoms = [...new Set([EDGE, ...avoid.map((a) => vh - a.top + EDGE)])].sort((x, y) => x - y);
    const sides = [EDGE, ...avoid.map((a) => vw - a.left + EDGE)].map((right) => ({ right }) as { right?: number; left?: number })
      .concat([EDGE, ...avoid.map((a) => a.right + EDGE)].map((left) => ({ left })));
    const fits = (p: { right?: number; left?: number; bottom: number }): boolean => {
      const left = p.left ?? vw - p.right! - w, top = vh - p.bottom - h;
      const b = { left, top, right: left + w, bottom: top + h };
      return b.left >= 0 && b.top >= 0 && b.right <= vw && b.bottom <= vh && !avoid.some((a) => overlaps(a, b));
    };
    for (const bottom of bottoms) { spot = sides.map((x) => ({ ...x, bottom })).find(fits); if (spot) break; }
  }
  // No clear spot (Ask Lucid docked right or floating in a narrow window): hold the card like a blocking dialog
  // until there is room, and flag About in the rail so a held card is findable.
  heldFlag(!spot && !document.querySelector(BLOCKING_OVERLAY));
  if (card.hidden !== !spot) card.hidden = !spot;
  if (!spot) return false;
  const css = { right: spot.right === undefined ? "auto" : `${spot.right}px`, left: spot.left === undefined ? "auto" : `${spot.left}px`, bottom: `${spot.bottom}px` };
  for (const [k, v] of Object.entries(css)) if (card.style.getPropertyValue(k) !== v) card.style.setProperty(k, v);
  return true;
}

const editable = (n: Element | null): boolean => !!n && (n.matches("input, textarea, select") || (n as HTMLElement).isContentEditable);

let stop: (() => void) | undefined;

/** Show, repaint or (null) hide the card. A repaint keeps focus on the same choice; a new card takes focus only
 *  when the person asked for the check, so a background Ready card never catches a keystroke meant elsewhere. */
export function renderUpdateCard(s: UpdateCardState | null): void {
  const old = document.querySelector<HTMLElement>("#updateCard");
  const had = old?.contains(document.activeElement) ? (document.activeElement as HTMLElement).dataset.choice ?? "" : null;
  old?.remove();
  stop?.();
  heldFlag(false);
  if (!s) return;
  const card = el(updateCardHtml(s));
  const choose = (i: number): void => {
    stop?.();
    heldFlag(false);
    card.remove();
    updateBridge()?.updateChoice?.(i);
  };
  card.addEventListener("click", (ev) => {
    const b = (ev.target as Element).closest<HTMLElement>("[data-choice]");
    if (b) choose(Number(b.dataset.choice));
  });
  // Esc picks the last choice, the ADR-0574 Later slot (the old dialog's cancelId).
  card.addEventListener("keydown", (ev) => {
    if (ev.key !== "Escape" || !s.choices.length) return;
    ev.preventDefault();
    ev.stopPropagation();
    choose(s.choices.length - 1);
  });
  document.body.append(card);
  let focus = had !== null ? had : s.manual && s.choices.length ? "0" : null;
  if (!old && !s.manual && s.phase === "ready") announce(`Update ${s.version} ready`);
  let first = true;
  const tick = (): void => {
    const now = first;
    first = false;
    if (!place(card) || focus === null) return;
    // A held card that shows later never steals typing focus: the next Enter must not pick Install now.
    if (now || !editable(document.activeElement) || card.contains(document.activeElement)) {
      (card.querySelector<HTMLElement>(`[data-choice="${focus}"]`) ?? card.querySelector<HTMLElement>(".upd-choice"))?.focus();
    }
    focus = null;
  };
  tick();
  // Dialogs open and close, Ask Lucid docks and floats, the window resizes: the card follows, at most once a frame.
  let raf = 0;
  const soon = (): void => { if (!raf) raf = requestAnimationFrame(() => { raf = 0; tick(); }); };
  const mo = new MutationObserver((recs) => { if (recs.some((r) => !card.contains(r.target) && r.target !== card)) soon(); });
  mo.observe(document.body, { childList: true, subtree: true, attributes: true, attributeFilter: ["class", "hidden", "style"] });
  addEventListener("resize", soon);
  stop = (): void => { mo.disconnect(); removeEventListener("resize", soon); cancelAnimationFrame(raf); stop = undefined; };
}

/** Listen for main's update states and notices ("You have the latest version"). */
export function initUpdateCard(notice: (text: string) => void): void {
  updateBridge()?.onUpdateCard?.(renderUpdateCard);
  updateBridge()?.onUpdateNotice?.(notice);
}
