// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/share_dock_dom.ts - #806: the DOM half of the shared dock stacking + Escape rules.
// The pure rules (restackDocks, topDock, dockEscapes) stay in share_dock.ts, which root code and tests import
// without a DOM lib; this file wires them to the live page.

import { DOCK_ESC_OVERLAYS, dockEscapes, restackDocks } from "./share_dock.ts";

let raiseHooked = false;
/** Put a dock above every other dock. The first call also hooks one delegated pointerdown, so clicking any
 *  .share-dock (Share, Join, Fleet, Timeline) brings it to the front. */
export function raiseDock(d: HTMLElement): void {
  if (!raiseHooked) {
    raiseHooked = true;
    document.addEventListener("pointerdown", (e) => {
      const hit = e.target instanceof Element ? e.target.closest<HTMLElement>(".share-dock") : null;
      if (hit) raiseDock(hit);
    }, true);
  }
  restackDocks(document.querySelectorAll<HTMLElement>(".share-dock"), d);
}
/** Raise a dock and move focus into it (it is role="dialog"), so its Escape works straight after an open or restore
 *  from a chip, rail glyph or pill. */
export function showDock(d: HTMLElement): void {
  raiseDock(d);
  d.tabIndex = -1;
  d.focus({ preventScroll: true });
}
/** dockEscapes against the live page. */
export function liveDockEscapes(d: HTMLElement, e: KeyboardEvent): boolean {
  return dockEscapes(d, e, document.activeElement, !!document.querySelector(DOCK_ESC_OVERLAYS));
}
/** True when focus sits inside a visible dock other than `self`: a page-wide Escape handler (Share, Trainer, IDE
 *  panel) leaves that Escape to the dock, whatever order the listeners were added in. */
export function dockHoldsFocus(self?: Element): boolean {
  const a = document.activeElement;
  const d = a instanceof Element ? a.closest<HTMLElement>(".share-dock") : null;
  return !!d && d !== self && !d.hidden;
}
