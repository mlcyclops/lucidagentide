// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential case generator for creator_preamble: export default function cases(): Record<string, unknown[]>.
// The input domain is two booleans, so the 4 cases below are exhaustive (fewer than 10 by necessity).
import { CREATOR_MODE_PREAMBLE, creatorModePreamble } from "../../../../../desktop/creator_preamble.ts";

export default function cases(): Record<string, unknown[]> {
  const combos = [
    { creatorBuild: true, active: true },
    { creatorBuild: true, active: false },
    { creatorBuild: false, active: true },
    { creatorBuild: false, active: false },
  ];
  return {
    creatorModePreamble: combos.map((o) => ({ in: o, out: creatorModePreamble(o) })),
    CREATOR_MODE_PREAMBLE: [{ in: null, out: CREATOR_MODE_PREAMBLE }],
  };
}
