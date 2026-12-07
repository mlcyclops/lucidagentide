// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/first_run.ts - #778 (ADR-0802): first-run onboarding helpers (provider "later", Esc).

/** The uiPrefs key that remembers "I'll do it later" on Connect an AI provider. */
export const PROV_LATER_KEY = "lucid.provPromptLater";

/** Esc on a first-run modal runs its skip choice. Capture phase on `target` (window in the app) plus
 *  stopImmediatePropagation, so the same press never also reaches the tour's Esc-to-skip. While `covered()` is true
 *  (the boot cinematic sits above the modal) the press is left alone for that surface. Returns the remover; every
 *  close path calls it. */
export function firstRunEsc(run: () => void, covered: () => boolean, target: EventTarget = window): () => void {
  const onKey = (ev: Event) => {
    if ((ev as KeyboardEvent).key !== "Escape" || covered()) return;
    ev.preventDefault(); ev.stopImmediatePropagation();
    off(); run();
  };
  const off = () => target.removeEventListener("keydown", onKey, true);
  target.addEventListener("keydown", onKey, true);
  return off;
}
