// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// native/fixtures/lucid-ui/jobs/recovery/export_incidents.ts - what the engine answers for each kind of
// incident, written by the real store (desktop/incident_store.ts) and view (desktop/engine_recovery.ts), so
// the Rust window is tested on the engine's own words. Run from the repo root:
//   bun native/fixtures/lucid-ui/jobs/recovery/export_incidents.ts
// Output: incidents.json next to this file. `kinds` has the /api/incidents row and the
// /api/incidents/report markdown per kind; `settled` the /api/incidents/update answers.

import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { incidentView } from "../../../../../desktop/engine_recovery.ts";
import type { IncidentKind, IncidentOutcome } from "../../../../../desktop/incident_report.ts";
import { incidentReport, recordIncident, updateIncident, type IncidentMeta } from "../../../../../desktop/incident_store.ts";

const OUT = new URL("./incidents.json", import.meta.url).pathname;
const NOW = Date.UTC(2026, 11, 21, 10, 15);
const HOME = "/home/ada";
// Never a real credential; split so that no scanner takes this file for a leak.
const KEY = ["sk", "abcdefgh12345678"].join("-");

const KINDS: [IncidentKind, IncidentOutcome][] = [
  ["unclean-shutdown", "pending"],
  ["leftover-processes", "pending"],
  ["session-unrecoverable", "not-recovered"],
  ["engine-unreachable", "recovered"],
  ["agent-child-failed", "not-recovered"],
  ["recovery-exhausted", "not-recovered"],
];

const dir = mkdtempSync(join(tmpdir(), "lucid-incidents-"));
let n = 0;
Math.random = () => (++n % 97) / 97; // stable ids
try {
  const view = (m: IncidentMeta | null) => {
    if (!m) throw new Error("the store refused the incident");
    return { ...incidentView(m), reportPath: `/data/incidents/${m.id}.md` };
  };
  const kinds: Record<string, unknown> = {};
  let startup = "";
  for (const [i, [kind, outcome]] of KINDS.entries()) {
    const at = NOW + i * 60_000;
    const meta = recordIncident({
      kind, outcome, product: "LUCID Agent IDE", version: "2.8.2", platform: "linux", arch: "x64", home: HOME,
      summary: "LUCID tells what happened and what it did about it.",
      events: [{ at: at - 1000, what: `Checked ${HOME}/project for ada@example.com.` }],
      ...(kind === "leftover-processes" ? { processes: [{ pid: 4242, name: "bun", role: "engine", startedAt: new Date(at - 5000).toISOString(), action: "stopped" as const }] } : {}),
      logs: [{ name: "engine.log (tail)", text: `ready in ${HOME}\nauthorization: Bearer ${KEY}\n[ASKSAGE_DIAG] {"raw":"model text"}\ndone` }],
    }, dir, at);
    if (!meta) throw new Error(`the store refused ${kind}`);
    if (kind === "unclean-shutdown") startup = meta.id;
    kinds[kind] = { view: view(meta), report: incidentReport(meta.id, dir) };
  }
  const settle = (outcome: IncidentOutcome, what: string) =>
    view(updateIncident(startup, { outcome, events: [{ at: NOW + 5000, what }] }, dir, HOME));
  const settled = {
    recovered: settle("recovered", "The previous chat session was restored after launch."),
    "not-recovered": settle("not-recovered", "The previous chat session could not be restored; a new session was started."),
  };
  writeFileSync(OUT, `${JSON.stringify({ kinds, settled }, null, 1)}\n`);
  console.log(`wrote ${OUT}`);
} finally {
  rmSync(dir, { recursive: true, force: true });
}
