// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/coord_cards.ts - P-COORD.1 (ADR-0785): the pure builders of the coordinator UI (no DOM, no fetch),
// so they are unit-tested: the Settings "Coordinator workers" card (coord_settings.ts mounts it) and the fleet card's
// "worker of <coordinator>, depth N" badge (coord_badge.ts paints it).

import type { CoordLink, CoordSettingsView } from "./bridge.ts";
import { esc } from "./format.ts";
import { icon } from "./icons.ts";

export const COORD_SEC = "coordWorkers";
export const COORD_TITLE = "Coordinator workers";
export const COORD_SUB = "nesting depth \u00b7 worker lanes";

const NOTE = "An agent can start worker agents, each in its own git worktree on its own branch, and a worker can start workers of its own. This is how many levels deep that may go; the engine refuses a worker past it, whatever the agent is told. Stopping an agent stops its workers. Merging a worker's branch stays your decision. A change applies to the next worker started.";

const levels = (n: number): string => `${n} level${n === 1 ? "" : "s"}`;

/** One option per allowed depth, the stored one selected and the default named. */
export function coordDepthOptions(v: CoordSettingsView): string {
  const out: string[] = [];
  for (let n = v.min; n <= v.max; n++) {
    out.push(`<option value="${n}"${n === v.maxDepth ? " selected" : ""}>${levels(n)}${n === v.default ? " (default)" : ""}</option>`);
  }
  return out.join("");
}

/** The card body. The label and the option text stay on one line (invariant 11); the note is a `.set-note` block,
 *  never a flex row. */
export function coordSettingsBody(v: CoordSettingsView | null, saving: boolean): string {
  if (!v) return `<div class="set-note danger">${icon("shield", 12)} The coordinator settings could not be loaded.</div>`;
  return `<div class="coord-depth">
      <label class="coord-depth-row"><span class="coord-depth-label">Worker nesting depth</span><select class="prov-key coord-depth-sel" data-coord-depth aria-label="Worker nesting depth"${saving ? " disabled" : ""}>${coordDepthOptions(v)}</select></label>
      <div class="set-note">${icon("info", 12)} ${esc(NOTE)}</div>
    </div>`;
}

/** The whole card, in the markup of app.ts setCard(..., collapsible = true): collapsed unless `open`. */
export function coordSectionHtml(v: CoordSettingsView | null, open: boolean, saving = false): string {
  const sub = v ? `up to ${levels(v.maxDepth)}` : COORD_SUB;
  return `<div class="set-sec set-coll${open ? " open" : ""}" data-sec="${COORD_SEC}">
    <button class="set-coll-h" data-setcard="${COORD_SEC}"><span class="set-lbl">${COORD_TITLE} <span class="set-sub">${esc(sub)}</span></span><span class="set-coll-chev">${icon("chevron", 15)}</span></button>
    <div class="set-coll-body">${coordSettingsBody(v, saving)}</div></div>`;
}

/** The fleet card badge's one line. */
export function coordBadgeText(link: CoordLink): string {
  return `worker of ${link.parentName}, depth ${link.depth}`;
}

/** The badge's tooltip. */
export function coordBadgeTip(link: CoordLink): string {
  const who = link.parent === "master" ? "the main session" : `agent ${link.parentName} (${link.parent})`;
  return `Started by ${who} with the coord tools, ${levels(link.depth)} below it. It works in its own git worktree; stopping its coordinator stops it. Merging its branch is your decision.`;
}
