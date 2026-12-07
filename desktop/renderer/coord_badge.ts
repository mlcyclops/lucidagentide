// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/coord_badge.ts - P-COORD.1 (ADR-0785): the fleet card's coordinator badge. A lane a coordinator
// started (the coord_spawn tool) carries `coord` in the fleet status; its card shows one line under the header,
// "worker of <coordinator>, depth N", so the user can tell a worker from a lane they started and see who owns it.
// fleet_grid.ts calls paintCoordBadge on every poll; the badge is created on first need and hidden when the lane
// is not (or no longer) a worker. The text is coord_cards.ts's (pure, tested).

import type { CoordLink } from "./bridge.ts";
import { coordBadgeText, coordBadgeTip } from "./coord_cards.ts";
import { setTip } from "./ui.ts";

/** Show, update or hide the badge on one lane card. Writes only what changed. */
export function paintCoordBadge(card: HTMLElement, link: CoordLink | undefined): void {
  let badge = card.querySelector<HTMLElement>("[data-coord-badge]");
  if (!link) {
    if (badge) badge.hidden = true;
    return;
  }
  if (!badge) {
    const head = card.querySelector(".fleet-card-head");
    if (!head) return;
    badge = document.createElement("div");
    badge.className = "coord-badge";
    badge.setAttribute("data-coord-badge", "");
    head.after(badge);
  }
  badge.hidden = false;
  const text = coordBadgeText(link);
  if (badge.textContent !== text) {
    badge.textContent = text;
    setTip(badge, text, coordBadgeTip(link));
  }
}
