// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/coord_settings.ts - P-COORD.1 (ADR-0785): the worker depth row inside the Settings "Subagents" card
// (Models & providers) sets how many levels deep worker agents may nest. The engine enforces the cap (desktop/coord.ts);
// its route is UI-token only, so no agent can raise its own cap.
//
// app.ts secSubagents() paints the row through coordRowHtml() (from what this module last fetched, so a Subagents
// repaint never loses it) and calls hydrateCoordSettings() from hydrateSettings(); this module fetches the setting,
// swaps the row in place and saves a pick through one delegated listener. The markup is coord_cards.ts's (pure, tested).

import { bridge, type CoordSettingsView } from "./bridge.ts";
import { coordDepthRowHtml } from "./coord_cards.ts";
import { showToast } from "./ui.ts";

const HOST = "[data-coord-host]";

/** `undefined` until the first fetch lands, `null` when it failed. */
let last: CoordSettingsView | null | undefined = undefined;
let saving = false;
let mounted = false;

/** The row as it should look now, for app.ts's Subagents card. */
export const coordRowHtml = (): string => coordDepthRowHtml(last, saving);

function paint(): void {
  const cur = document.querySelector(`#setBody ${HOST}`);
  if (cur) cur.outerHTML = coordRowHtml();
}

/** Fetch the setting and swap the row in place (never under a save in progress). */
export async function hydrateCoordSettings(): Promise<void> {
  mount();
  const view = await bridge.coordSettings().catch(() => null);
  if (saving) return;
  last = view;
  paint();
}

async function save(depth: number): Promise<void> {
  if (saving) return;
  saving = true;
  paint();
  const r = await bridge.setCoordSettings(depth);
  saving = false;
  if (r.ok) {
    last = r.data;
    showToast({ tone: "ok", title: "Worker nesting depth saved", desc: `Workers may nest up to ${r.data.maxDepth} level${r.data.maxDepth === 1 ? "" : "s"} deep.`, timeout: 3200 });
  } else {
    showToast({ tone: "danger", title: "Worker nesting depth not saved", desc: r.error, timeout: 6000 });
  }
  paint();
}

function mount(): void {
  if (mounted) return;
  mounted = true;
  document.addEventListener("change", (ev) => {
    const t = ev.target instanceof HTMLSelectElement ? ev.target : null;
    if (!t || !t.matches("[data-coord-depth]") || !t.closest(HOST)) return;
    void save(Number(t.value));
  });
}
