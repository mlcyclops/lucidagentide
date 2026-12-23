// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { isUiPrefKey, isUiPrefValue, sanitizeUiPrefs, UI_PREF_KEYS, UI_PREF_MAX } from "../../../../../desktop/renderer/ui_pref_keys.ts";

const RAWS: unknown[] = [
  null, false, 0, "lucid.viz.v1", [], ["lucid.viz.v1"], {},
  Object.fromEntries(UI_PREF_KEYS.map((k, i) => [k, `v${i}`])),
  Object.fromEntries([...UI_PREF_KEYS].reverse().map((k, i) => [k, i % 2 ? i : `v${i}`])),
  { "lucid.viz.v1": null, "lucid.viz.cast.v1": { a: 1 }, "lucid.viz.ledger.v1": ["x"], "lucid.kgw.v1": true, "lucid.theme": "dark", "lucid.season.auto": "" },
];
const KEYS = [...UI_PREF_KEYS, "", "lucid.theme", "LUCID.VIZ.V1", "lucid.viz.v1 ", "__proto__", "constructor", "toString"];
// Sizes around the bound, as [unit, repeats] so the fixture stays small.
const SIZES: [string, number][] = [];
for (const [unit, per] of [["x", 1], ["\u20ac", 1], ["\u{1f600}", 2]] as const) {
  for (const n of [0, UI_PREF_MAX / per - 1, UI_PREF_MAX / per, UI_PREF_MAX / per + 1]) SIZES.push([unit, n]);
}

export function cases(): unknown {
  return {
    constants: { keys: UI_PREF_KEYS, max: UI_PREF_MAX },
    keys: KEYS.map((k) => [k, isUiPrefKey(k)]),
    values: SIZES.map(([unit, n]) => [unit, n, isUiPrefValue(unit.repeat(n))]),
    sanitize: RAWS.map((raw) => [raw, Object.entries(sanitizeUiPrefs(raw))]),
  };
}
