// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// Golden pairs for native/crates/lucid-ui/src/areas/chat/stall.rs, from the real TS module.
import { pendingSummaryLine, slowPhaseLabel, slowToastCopy } from "../../../../desktop/renderer/stall_notice.ts";

const P = [
  { label: "subagent explore: map callers", elapsedMs: 12 * 60_000 },
  { label: "bash: cargo build", elapsedMs: 3 * 60_000 },
  { label: "read: a", elapsedMs: 30_000 },
  { label: "read: b", elapsedMs: 59_999 },
];
const cases: [number, number][] = [[120_000, 0], [45_000, 0], [-5, 0], [240_000, 2], [120_000, 1], [3_600_000, 4], [0, 3]];
const out = cases.map(([w, n]) => {
  const pending = n ? P.slice(0, n) : undefined;
  return { waited: w, pending: pending ?? [], phase: slowPhaseLabel(w, pending), summary: pendingSummaryLine(pending), toast: slowToastCopy(w, pending) };
});
await Bun.write(new URL("./stall.json", import.meta.url), JSON.stringify(out, null, 1) + "\n");
