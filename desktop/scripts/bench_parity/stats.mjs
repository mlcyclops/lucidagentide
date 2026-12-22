// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Sample summaries for the parity bench. Nearest-rank percentiles on the sorted samples.

export function percentile(sorted, p) {
  const rank = Math.max(1, Math.ceil((p / 100) * sorted.length));
  return sorted[Math.min(sorted.length, rank) - 1];
}

/** summarize([5,1,3,2,4]) -> { n:5, min:1, median:3, p95:5, max:5, p99:5 }. Throws on an empty or non-finite list. */
export function summarize(samples) {
  if (!Array.isArray(samples) || samples.length === 0) throw new Error("summarize: empty sample list");
  for (const s of samples) if (typeof s !== "number" || !Number.isFinite(s)) throw new Error("summarize: non-finite sample " + s);
  const sorted = [...samples].sort((a, b) => a - b);
  return {
    n: sorted.length,
    min: sorted[0],
    median: percentile(sorted, 50),
    p95: percentile(sorted, 95),
    max: sorted[sorted.length - 1],
    p99: percentile(sorted, 99),
  };
}

/** Frames the display missed: sum of round(interval / period) - 1 over intervals above 1.5 periods. */
export function droppedFrames(intervals, periodMs) {
  let n = 0;
  for (const x of intervals) if (x > 1.5 * periodMs) n += Math.round(x / periodMs) - 1;
  return n;
}
