// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Old-pages trial: what every single-page entry needs from the app's boot (`app.ts`), and nothing else.

import { DEFAULT_THEME_ID, themeAttr } from "../../../../../../desktop/renderer/theme.ts";
import { watchPerfTier } from "../../../../../../desktop/renderer/perf_tier.ts";

export const perf = watchPerfTier();

/** What the page asks of the app around it (open the store, open a graph ...). The trial only counts them. */
export const askHost = (what: string): void => { (window as unknown as { __opHostAsks?: string[] }).__opHostAsks?.push(what); };
(window as unknown as { __opHostAsks: string[] }).__opHostAsks = [];
/** The quality tier the page draws with, read by the measurement. */
(window as unknown as { __opTier: () => string }).__opTier = () => perf.tier();

export function boot(): void {
  document.documentElement.dataset.theme = themeAttr(DEFAULT_THEME_ID);
}
