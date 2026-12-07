// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/coord_settings.ts - P-COORD.1 (ADR-0785): the Settings "Coordinator workers" card (Models &
// providers, beside Subagents) sets how many levels deep coordinator workers may nest. The engine enforces the cap
// (desktop/coord.ts); its route is UI-token only, so no agent can raise its own cap.
//
// app.ts paints the skeleton (setSkel(COORD_SEC, ...)) and calls hydrateCoordSettings() from hydrateSettings(); this
// module fetches the setting, swaps the card in place keeping its open state, and saves a pick through one delegated
// listener. The markup is coord_cards.ts's (pure, tested).

import { bridge, type CoordSettingsView } from "./bridge.ts";
import { COORD_SEC, coordSectionHtml } from "./coord_cards.ts";
import { showToast } from "./ui.ts";

const section = (): HTMLElement | null => document.querySelector(`#setBody [data-sec="${COORD_SEC}"]`);

let last: CoordSettingsView | null = null;
let saving = false;
let mounted = false;

function paint(): void {
  const cur = section();
  if (cur) cur.outerHTML = coordSectionHtml(last, cur.classList.contains("open"), saving);
}

/** Fetch the setting and swap the card in place (never under a save in progress). */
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
    if (!t || !t.matches("[data-coord-depth]") || !t.closest(`[data-sec="${COORD_SEC}"]`)) return;
    void save(Number(t.value));
  });
}
