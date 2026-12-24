// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/collab/ask_press.ts
//
// One press, one answer, for every window that shows an agent's request (the grid card, the composer's box, the
// vitals popover, the orbit card, the Visualize pop-out, the Knowledge World and the phone page):
//   - a key that repeats while it is held never answers a request;
//   - once a request has changed under an answer, a key answers again only with a new press.
// A pointer press is never held back. The windows share the one watcher below, so the rule is the same in each.

export interface AskPress {
  /** A keydown, as the window got it. */
  down(ev: { code: string; repeat: boolean }): void;
  /** A keyup. */
  up(ev: { code: string }): void;
  /** A click: `detail` 0 is one a key made (Enter or Space on a button). */
  click(ev: { detail: number }): void;
  /** The window lost the keyboard: no key counts as down any more. */
  blur(): void;
  /** A request changed under an answer. */
  changed(): void;
  /** A key handler asks: must this keydown not answer? */
  keyHeld(): boolean;
  /** A click handler asks: must this click not answer? */
  clickHeld(): boolean;
}

/** `later` runs after the event's own default action: a button's click for Space comes with the key's release, so
 *  the release counts only after it. */
export function createAskPress(later: (f: () => void) => void = (f) => { setTimeout(f, 0); }): AskPress {
  const keys = new Set<string>();
  let repeating = false;
  let stale = false; // a key has been down since a request changed
  let byKey = false; // the click being handled was made by a key
  const rest = (): void => { if (!keys.size) { repeating = false; stale = false; } };
  return {
    down(ev) {
      if (ev.repeat) { repeating = true; return; }
      repeating = false; stale = false; // a new press
      keys.add(ev.code);
    },
    up(ev) { keys.delete(ev.code); later(rest); },
    click(ev) { byKey = ev.detail === 0; },
    blur() { keys.clear(); rest(); },
    changed() { if (keys.size) stale = true; },
    keyHeld: () => repeating || stale,
    clickHeld: () => byKey && (repeating || stale),
  };
}

/** The page's watcher. It listens first (capture, on the window), so a window's own handler reads the press it is
 *  handling. */
export const askPress: AskPress = createAskPress();

if (typeof window !== "undefined" && typeof window.addEventListener === "function") {
  window.addEventListener("keydown", (ev) => askPress.down(ev), true);
  window.addEventListener("keyup", (ev) => askPress.up(ev), true);
  window.addEventListener("click", (ev) => askPress.click(ev), true);
  window.addEventListener("blur", () => askPress.blur());
}
