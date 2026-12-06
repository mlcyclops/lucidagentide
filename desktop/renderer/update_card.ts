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
}

const PHASES: readonly [UpdateCardPhase, string][] = [["download", "Download"], ["verify", "Verify"], ["ready", "Ready"]];

/** The card's markup for one state. Pure, so the shape is checkable without a DOM. */
export function updateCardHtml(s: UpdateCardState): string {
  const pct = Math.round(Math.min(1, Math.max(0, s.fraction)) * 100);
  const title = s.phase === "ready" ? `LUCID ${s.version} is ready to install` : `Updating to LUCID ${s.version}`;
  const steps = PHASES.map(([p, label]) =>
    `<li class="upd-phase${p === s.phase ? " on" : ""}" data-phase="${p}"${p === s.phase ? ` aria-current="step"` : ""}>${label}</li>`).join("");
  const choices = s.choices.map((c, i) =>
    `<button type="button" class="btn-mini upd-choice${i === 0 ? " ok" : ""}" data-choice="${i}" title="${esc(c.label)}">${esc(c.label)}</button>`).join("");
  return `<div id="updateCard" class="upd-card toast-card" role="dialog" aria-labelledby="updTitle">
    <div class="upd-body">
      <div class="upd-title" id="updTitle">${esc(title)}</div>
      <ol class="upd-phases">${steps}</ol>
      <div class="upd-bar" role="progressbar" aria-label="Update progress" aria-valuemin="0" aria-valuemax="100" aria-valuenow="${pct}"><i style="width:${pct}%"></i></div>
      <div class="upd-meta"><span>${pct}%</span>${s.eta ? `<span class="upd-eta">${esc(s.eta)}</span>` : ""}</div>
      ${s.detail ? `<p class="upd-detail">${esc(s.detail)}</p>` : ""}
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

/** Show, repaint or (null) hide the card. */
export function renderUpdateCard(s: UpdateCardState | null): void {
  document.querySelector("#updateCard")?.remove();
  if (!s) return;
  const card = el(updateCardHtml(s));
  card.addEventListener("click", (ev) => {
    const b = (ev.target as Element).closest<HTMLElement>("[data-choice]");
    if (!b) return;
    card.remove();
    updateBridge()?.updateChoice?.(Number(b.dataset.choice));
  });
  document.body.append(card);
  card.querySelector<HTMLElement>(".upd-choice")?.focus();
}

/** Listen for main's update states and notices ("You have the latest version"). */
export function initUpdateCard(notice: (text: string) => void): void {
  updateBridge()?.onUpdateCard?.(renderUpdateCard);
  updateBridge()?.onUpdateNotice?.(notice);
}
