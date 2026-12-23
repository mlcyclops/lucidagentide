// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/eta_backtest.ts.
// - synthetic: in = [seed, n]; out = the corpus and both estimators' scores.
import { backtest, syntheticTurns } from "../../../../desktop/eta_backtest.ts";
import { estimateTurn, typicalEstimate } from "../../../../desktop/turn_progress.ts";

export function cases(): Record<string, { in: unknown; out: unknown }[]> {
  return {
    synthetic: [[413, 400], [1, 37], [99, 0], [7, 123]].map(([seed, n]) => {
      const turns = syntheticTurns(seed!, n!);
      return { in: [seed, n], out: { turns, typical: backtest(turns, typicalEstimate), current: backtest(turns, estimateTurn) } };
    }),
  };
}
