// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/loop_budget.ts
//
// P-GOAL.11 (ADR-0056): live per-loop SPEND accounting + a budget KILL SWITCH. loop-engineering's
// costliest failure mode is "Token Burn" — an unattended loop running full turns until the bill spikes;
// its mitigation is a "daily budget limit" / "kill switch". ADR-0049 already shows a pre-run cost
// ESTIMATE; this adds the ACTUALS and a hard ceiling that halts the loop the moment spend crosses it.
//
// PURE module (no I/O, no Date.now()), unit-tested. The backend folds each maker turn's cost into
// a running `LoopSpend`; P-COST.1 (ADR-0877): that cost is read from the transcripts (costSince in
// tools/session_metrics.ts), or is the growth of the cost omp reports, which is the SESSION's running total. Summed as
// it came, it counted every earlier turn again, and a cap stopped the loop before the money was spent. Context tokens
// (`used`) are cumulative within the persistent maker session, so they are tracked as a PEAK, never summed.

export interface LoopSpend {
  /** total dollars spent so far = sum of each finished maker turn's cost. */
  usd: number;
  /** peak context-window fill seen (informational; NOT summed — context is cumulative per session). */
  peakContextTokens: number;
  /** number of turns folded in (maker iterations that reported usage). */
  turns: number;
}

export function newLoopSpend(): LoopSpend {
  return { usd: 0, peakContextTokens: 0, turns: 0 };
}

/** What one turn cost: as read from its transcripts, else how far the session's running total grew. Without an earlier
 *  total to compare with, the whole total counts: a cap may then stop a loop early, never late. */
export function turnSpendUsd(measured: number | undefined, sessionTotal: number, before: number | null): number {
  return measured ?? Math.max(0, sessionTotal - (before ?? 0));
}

/** Fold a finished turn into the running spend: add its cost, raise the peak-context high-water
 *  mark. Non-finite / negative inputs are treated as zero (best-effort telemetry must never corrupt
 *  the total). Returns a NEW object (pure). */
export function addTurnSpend(spend: LoopSpend, turnUsd: number, turnPeakContextTokens: number): LoopSpend {
  const usd = Number.isFinite(turnUsd) && turnUsd > 0 ? turnUsd : 0;
  const ctx = Number.isFinite(turnPeakContextTokens) && turnPeakContextTokens > 0 ? turnPeakContextTokens : 0;
  return {
    usd: spend.usd + usd,
    peakContextTokens: Math.max(spend.peakContextTokens, ctx),
    turns: spend.turns + 1,
  };
}

/** The kill switch: true once a POSITIVE cap has been reached or exceeded. A non-positive cap (the
 *  default) means "no budget" and never trips — the iteration cap stays the only ceiling. */
export function overBudget(spentUsd: number, capUsd: number): boolean {
  return capUsd > 0 && spentUsd >= capUsd;
}

/** Clamp/normalize a user-entered budget cap: a finite, non-negative dollar amount (0 = no cap). */
export function normalizeBudget(capUsd: unknown): number {
  const n = Number(capUsd);
  return Number.isFinite(n) && n > 0 ? Math.round(n * 100) / 100 : 0;
}
