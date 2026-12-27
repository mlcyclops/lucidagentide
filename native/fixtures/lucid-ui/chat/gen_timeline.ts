// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// Golden pairs for native/crates/lucid-ui/src/areas/chat/timeline_model.rs. timeline_dock.ts keeps its
// label helpers private and reads the wall clock, so this script runs the SAME Intl expressions as
// dayLabel / rowHtml / detailHeadHtml with a fixed "now". Run in the zone and locale the Rust test pins:
//   TZ=America/New_York LANG=en_US.UTF-8 bun native/fixtures/lucid-ui/chat/gen_timeline.ts
// (node 22+ with --experimental-strip-types works too.)
import { writeFileSync } from "node:fs";

const NOW = Date.parse("2026-12-21T15:00:00-05:00");

function dayLabel(ts: number): string { // timeline_dock.ts dayLabel, `new Date()` replaced by NOW
  const d = new Date(ts);
  const today = new Date(NOW); today.setHours(0, 0, 0, 0);
  const yday = new Date(today.getTime() - 86_400_000);
  if (d >= today) return "Today";
  if (d >= yday) return "Yesterday";
  return d.toLocaleDateString(undefined, { weekday: "short", month: "short", day: "numeric", year: d.getFullYear() === today.getFullYear() ? undefined : "numeric" });
}
const rowTime = (ts: number): string => new Date(ts).toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });
const when = (ts: number): string => new Date(ts).toLocaleString();

const stamps = [
  "2026-12-21T23:59:59-05:00", "2026-12-21T00:00:00-05:00", "2026-12-20T23:59:59-05:00", "2026-12-20T00:00:00-05:00",
  "2026-12-19T23:59:59-05:00", "2026-12-01T12:05:00-05:00", "2026-01-01T00:30:00-05:00", "2025-12-31T23:59:00-05:00",
  "2024-02-29T13:07:09-05:00", "2027-01-02T09:00:00-05:00",
].map(Date.parse);
const out = { now: NOW, offsetMin: -300, cases: stamps.map((ts) => ({ ts, day: dayLabel(ts), time: rowTime(ts), when: when(ts) })) };
writeFileSync(new URL("./timeline.json", import.meta.url), JSON.stringify(out, null, 1) + "\n");
