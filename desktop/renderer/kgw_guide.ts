// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_guide.ts - P-WORLDS.KG3 (ADR-0709): the Knowledge World's guide card. A dialog at the stage's
// lower left: the guide's face chip (the avatar's initial), a title, ONE step at a time (its text as a paragraph, an
// optional note), the step's action buttons (one primary), a counter "2 of 4", Back and an X. Esc closes it when focus
// is inside; focus moves to the primary action on every step, and each step's text is handed to speak() when given.
// All text goes in escaped.
//
// P-WORLDS.KG4 (ADR-0710): a step may also carry a text field (focused instead of the primary; Enter in a single-line
// field presses the primary, Ctrl+Enter in a multiline one), a checkbox row, a wrap row of chips (a click reports
// "chip:<id>"), and a busy flag (a spinner beside the text, every button disabled, the text spoken once per step).
// Every action reports the step's field and checkbox values by their ids.

import { esc } from "./format.ts";
import { icon } from "./icons.ts";

export interface KgwGuideStep {
  id: string;
  text: string;
  actions: { id: string; label: string; primary?: boolean }[];
  note?: string;
  /** A text field under the text. */
  input?: { id: string; placeholder: string; multiline?: boolean; value?: string };
  /** A checkbox row. */
  check?: { id: string; label: string; checked: boolean };
  /** A wrap row of chip buttons; a click calls onAction(stepId, "chip:" + id, values). */
  chips?: { id: string; label: string }[];
  /** A small spinner beside the text; the actions are disabled. */
  busy?: boolean;
}

/** The step's field value under its input id and the checkbox state under its check id. */
export type KgwGuideValues = Record<string, string | boolean>;
export type KgwGuideAction = (stepId: string, actionId: string, values: KgwGuideValues) => void;

export interface KgwGuideHandle {
  show(title: string, steps: readonly KgwGuideStep[], onAction: KgwGuideAction): void;
  step(id: string): void;
  close(): void;
  isOpen(): boolean;
  current(): string | null;
}

/** A dialog card at the lower left of the Knowledge World: the guide's face chip (the avatar name), a title, ONE step at a
 *  time (text as a paragraph), its action buttons (one primary), a step counter "2 of 4", Back, and an X. Esc closes.
 *  `onClose` runs whenever the card closes (its X, Esc inside it, or close()), so the owner can stop the voice and the
 *  camera move that went with it. */
export function mountGuide(host: HTMLElement, o: { name: () => string; speak?: (text: string) => void; onClose?: () => void }): KgwGuideHandle {
  const card = document.createElement("section");
  card.className = "kgw-guide";
  card.hidden = true;
  card.setAttribute("role", "dialog");
  card.setAttribute("aria-modal", "false");
  card.setAttribute("aria-labelledby", "kgw-guide-title");
  card.setAttribute("aria-describedby", "kgw-guide-text");
  host.appendChild(card);

  let title = "";
  let steps: readonly KgwGuideStep[] = [];
  let at = -1;
  let onAct: KgwGuideAction = () => {};
  let returnTo: HTMLElement | null = null;
  /** The busy step whose text was last spoken: its progress updates ("2 of 5") are not read out again. */
  let spokenBusy: string | null = null;

  const open = (): boolean => !card.hidden && at >= 0;

  function render(): void {
    const s = steps[at];
    if (!s) return;
    const name = o.name().trim() || "Guide";
    const initial = Array.from(name)[0]?.toUpperCase() ?? "G";
    const primary = s.actions.findIndex((a) => a.primary);
    const lead = primary >= 0 ? primary : 0;
    const off = s.busy ? " disabled" : "";
    const inp = s.input;
    const field = !inp ? "" : inp.multiline
      ? `<textarea class="kgw-guide-in" rows="3" data-kgw-guide-in="${esc(inp.id)}" placeholder="${esc(inp.placeholder)}" aria-label="${esc(inp.placeholder)}"${off}>${esc(inp.value ?? "")}</textarea>`
      : `<input type="text" class="kgw-guide-in" data-kgw-guide-in="${esc(inp.id)}" value="${esc(inp.value ?? "")}" placeholder="${esc(inp.placeholder)}" aria-label="${esc(inp.placeholder)}"${off}>`;
    const text = `<p class="kgw-guide-text" id="kgw-guide-text" aria-live="polite">${esc(s.text)}</p>`;
    card.innerHTML = `
      <div class="kgw-guide-h">
        <span class="kgw-guide-face" aria-hidden="true">${esc(initial)}</span>
        <div class="kgw-guide-id">
          <b id="kgw-guide-title" title="${esc(title)}">${esc(title)}</b>
          <span title="${esc(name)}">${esc(name)}</span>
        </div>
        <span class="kgw-guide-n">${at + 1} of ${steps.length}</span>
        <button type="button" class="viz-panel-btn" data-kgw-guide-close aria-label="Close the guide">${icon("close", 12)}</button>
      </div>
      ${s.busy ? `<div class="kgw-guide-busy" aria-busy="true"><span class="kgw-guide-spin" aria-hidden="true"></span>${text}</div>` : text}
      ${s.note ? `<p class="kgw-guide-note">${esc(s.note)}</p>` : ""}
      ${field}
      ${s.check ? `<label class="kgw-guide-check"><input type="checkbox" data-kgw-guide-check="${esc(s.check.id)}"${s.check.checked ? " checked" : ""}${off}><span title="${esc(s.check.label)}">${esc(s.check.label)}</span></label>` : ""}
      ${s.chips?.length ? `<div class="kgw-guide-chips">${s.chips.map((c) => `<button type="button" class="kgw-guide-chip" data-kgw-guide-chip="${esc(c.id)}" title="${esc(c.label)}"${off}><span>${esc(c.label)}</span></button>`).join("")}</div>` : ""}
      <div class="kgw-guide-acts">
        ${s.actions.map((a, i) => `<button type="button" class="btn-mini${i === lead ? " ok primary" : ""}" data-kgw-guide-act="${esc(a.id)}" title="${esc(a.label)}"${off}>${esc(a.label)}</button>`).join("")}
        ${at > 0 ? `<button type="button" class="btn-mini kgw-guide-back" data-kgw-guide-back${off}>Back</button>` : ""}
      </div>`;
    const focus = (s.busy ? null : card.querySelector<HTMLElement>("[data-kgw-guide-in]"))
      ?? (s.busy ? null : card.querySelector<HTMLElement>(".kgw-guide-acts .primary"))
      ?? (s.busy ? null : card.querySelector<HTMLElement>("[data-kgw-guide-back]"))
      ?? card.querySelector<HTMLElement>("[data-kgw-guide-close]");
    focus?.focus({ preventScroll: true });
    if (focus instanceof HTMLInputElement || focus instanceof HTMLTextAreaElement) focus.setSelectionRange(focus.value.length, focus.value.length);
    if (!(s.busy && spokenBusy === s.id)) o.speak?.(s.text);
    spokenBusy = s.busy ? s.id : null;
  }

  function values(): KgwGuideValues {
    const out: KgwGuideValues = {};
    for (const el of card.querySelectorAll<HTMLInputElement | HTMLTextAreaElement>("[data-kgw-guide-in]")) out[el.dataset.kgwGuideIn ?? ""] = el.value;
    for (const el of card.querySelectorAll<HTMLInputElement>("[data-kgw-guide-check]")) out[el.dataset.kgwGuideCheck ?? ""] = el.checked;
    return out;
  }

  function act(actionId: string): void {
    const s = steps[at];
    if (s && !s.busy) onAct(s.id, actionId, values());
  }

  function go(i: number): void {
    if (i < 0 || i >= steps.length) return;
    at = i;
    card.hidden = false;
    render();
  }

  function close(): void {
    if (card.hidden) return;
    const hadFocus = card.contains(document.activeElement);
    card.hidden = true;
    card.innerHTML = "";
    at = -1;
    steps = [];
    spokenBusy = null;
    if (hadFocus && returnTo?.isConnected) returnTo.focus({ preventScroll: true });
    returnTo = null;
    o.onClose?.();
  }

  card.addEventListener("click", (e) => {
    const t = e.target instanceof Element ? e.target : null;
    if (!t || !open()) return;
    if (t.closest("[data-kgw-guide-close]")) { close(); return; }
    if (steps[at]?.busy) return;
    if (t.closest("[data-kgw-guide-back]")) { go(at - 1); return; }
    const chip = t.closest<HTMLElement>("[data-kgw-guide-chip]");
    if (chip) { act(`chip:${chip.dataset.kgwGuideChip ?? ""}`); return; }
    const a = t.closest<HTMLElement>("[data-kgw-guide-act]");
    if (a) act(a.dataset.kgwGuideAct ?? "");
  });

  card.addEventListener("keydown", (e) => {
    if (!open()) return;
    if (e.key === "Enter" && e.target instanceof HTMLElement && e.target.matches("[data-kgw-guide-in]")) {
      const multiline = e.target instanceof HTMLTextAreaElement;
      if (multiline && !(e.ctrlKey || e.metaKey)) return;
      if (e.isComposing) return;
      e.preventDefault();
      const primary = card.querySelector<HTMLElement>(".kgw-guide-acts .primary");
      if (primary?.dataset.kgwGuideAct) act(primary.dataset.kgwGuideAct);
      return;
    }
    if (e.key !== "Escape") return;
    e.preventDefault();
    e.stopPropagation();
    close();
  });

  return {
    show(t, list, onAction) {
      if (!list.length) { close(); return; }
      if (card.hidden) {
        const a = document.activeElement;
        returnTo = a instanceof HTMLElement && !card.contains(a) ? a : null;
      }
      title = t;
      steps = list.slice();
      onAct = onAction;
      go(0);
    },
    step(id) {
      if (card.hidden) return;
      const i = steps.findIndex((s) => s.id === id);
      if (i >= 0) go(i);
    },
    close,
    isOpen: open,
    current: () => (open() ? steps[at]?.id ?? null : null),
  };
}
