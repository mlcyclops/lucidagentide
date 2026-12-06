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
/** Ask Lucid (z 250) in any dock mode; the card moves clear of it, or is held, never under or over it. */
const ASK_LUCID = ".ald, .ald-pill";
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

/** Mark the About rail button while the card is held for lack of room beside Ask Lucid. */
function heldFlag(on: boolean): void {
  document.querySelector("#railAbout")?.toggleAttribute("data-upd-held", on);
}

/** Hold the card while a blocking dialog is up, and park it at the first bottom corner spot clear of Ask Lucid:
 *  bottom right, left of Ask Lucid, above it, then bottom left; with no clear spot it is held too. Returns whether shown. */
function place(card: HTMLElement): boolean {
  heldFlag(false);
  card.hidden = !!document.querySelector(BLOCKING_OVERLAY);
  if (card.hidden) return false;
  const asks = [...document.querySelectorAll<HTMLElement>(ASK_LUCID)].map((n) => n.getBoundingClientRect()).filter((r) => r.width > 0 && r.height > 0);
  const w = card.offsetWidth, h = card.offsetHeight, vw = innerWidth, vh = innerHeight;
  const spots: { right?: number; left?: number; bottom: number }[] = [{ right: EDGE, bottom: EDGE }];
  for (const a of asks) {
    spots.push({ right: vw - a.left + EDGE, bottom: EDGE }, { right: EDGE, bottom: vh - a.top + EDGE }, { right: vw - a.left + EDGE, bottom: vh - a.top + EDGE });
  }
  spots.push({ left: EDGE, bottom: EDGE });
  const box = (p: (typeof spots)[number]): Box => {
    const left = p.left ?? vw - p.right! - w, top = vh - p.bottom - h;
    return { left, top, right: left + w, bottom: top + h };
  };
  const fits = (b: Box): boolean => b.left >= 0 && b.top >= 0 && b.right <= vw && b.bottom <= vh && !asks.some((a) => overlaps(a, b));
  const spot = spots.find((p) => fits(box(p)));
  // No spot clears Ask Lucid (docked right or floating in a narrow window): hold the card like a blocking dialog
  // until Ask Lucid moves, closes or the window widens, and flag About in the rail so a held card is findable.
  heldFlag(!spot);
  card.hidden = !spot;
  if (!spot) return false;
  card.style.right = spot.right === undefined ? "auto" : `${spot.right}px`;
  card.style.left = spot.left === undefined ? "" : `${spot.left}px`;
  card.style.bottom = `${spot.bottom}px`;
  return true;
}

let follow: ReturnType<typeof setInterval> | undefined;

/** Show, repaint or (null) hide the card. A repaint keeps focus on the same choice; a new card takes focus only
 *  when the person asked for the check, so a background Ready card never catches a keystroke meant elsewhere. */
export function renderUpdateCard(s: UpdateCardState | null): void {
  const old = document.querySelector<HTMLElement>("#updateCard");
  const had = old?.contains(document.activeElement) ? (document.activeElement as HTMLElement).dataset.choice ?? "" : null;
  old?.remove();
  clearInterval(follow);
  heldFlag(false);
  if (!s) return;
  const card = el(updateCardHtml(s));
  const choose = (i: number): void => {
    clearInterval(follow);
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
  const tick = (): void => {
    if (!place(card) || focus === null) return;
    (card.querySelector<HTMLElement>(`[data-choice="${focus}"]`) ?? card.querySelector<HTMLElement>(".upd-choice"))?.focus();
    focus = null;
  };
  tick();
  follow = setInterval(tick, 250); // dialogs open and close, Ask Lucid docks and floats: the card follows
}

/** Listen for main's update states and notices ("You have the latest version"). */
export function initUpdateCard(notice: (text: string) => void): void {
  updateBridge()?.onUpdateCard?.(renderUpdateCard);
  updateBridge()?.onUpdateNotice?.(notice);
}
