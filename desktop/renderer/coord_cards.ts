// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/coord_cards.ts - P-COORD.1 (ADR-0785): the pure builders of the coordinator UI (no DOM, no fetch),
// so they are unit-tested: the worker depth row inside the Settings "Subagents" card (coord_settings.ts hydrates it)
// and the fleet card's "worker of <coordinator>, depth N" badge (coord_badge.ts paints it).

import type { CoordLink, CoordSettingsView } from "./bridge.ts";
import { esc } from "./format.ts";
import { icon } from "./icons.ts";

/** The row's own words; the select carries the same text as its accessible name. */
const LABEL = "Worker agents can start their own workers up to";
const NOTE = "A worker is an agent that another agent starts for one part of the job, on its own branch. LUCID refuses a worker deeper than this, whatever the agent is told; a change applies to the next worker started.";

const levels = (n: number): string => `${n} level${n === 1 ? "" : "s"}`;

/** One option per allowed depth, the stored one selected and the default named. */
export function coordDepthOptions(v: CoordSettingsView): string {
  const out: string[] = [];
  for (let n = v.min; n <= v.max; n++) {
    out.push(`<option value="${n}"${n === v.maxDepth ? " selected" : ""}>${levels(n)}${n === v.default ? " (default)" : ""}</option>`);
  }
  return out.join("");
}

/** The worker depth row of the Subagents card (app.ts secSubagents), one `[data-coord-host]` block that
 *  coord_settings.ts swaps in place. `undefined`: still loading (a skeleton, never a guess); `null`: the engine did not
 *  answer (no picker, and what to do). When the org turned coordinator agents off (`off`, ADR-0804) the note says so
 *  instead. The label stays on one line (invariant 11); the note is a `.set-note` block. */
export function coordDepthRowHtml(v: CoordSettingsView | null | undefined, saving: boolean): string {
  const inner = v === undefined
    ? `<div class="set-skel short"></div>`
    : v === null
      ? `<div class="set-note danger">${icon("shield", 12)} The worker depth could not be loaded. Close Settings and open it again to retry.</div>`
      : `<label class="coord-depth-row"><span class="coord-depth-label">${LABEL}</span><select class="prov-key coord-depth-sel" data-coord-depth aria-label="${LABEL}"${saving ? " disabled" : ""}>${coordDepthOptions(v)}</select></label>
      ${v.off
        ? `<div class="set-note danger" data-coord-off>${icon("shield", 12)} ${esc(v.off)} Agents cannot start worker agents while it is off.</div>`
        : `<div class="set-note">${icon("info", 12)} ${NOTE}</div>`}`;
  return `<div class="coord-depth" data-coord-host>${inner}</div>`;
}

/** The fleet card badge's one line. */
export function coordBadgeText(link: CoordLink): string {
  return `worker of ${link.parentName}, depth ${link.depth}`;
}

/** The badge's tooltip. */
export function coordBadgeTip(link: CoordLink): string {
  const who = link.parent === "master" ? "the main session" : `agent ${link.parentName} (${link.parent})`;
  return `Started by ${who} for one part of its job, ${levels(link.depth)} below it. It works in its own folder on its own branch; stopping the agent that started it stops it too. Merging its branch is your decision.`;
}
