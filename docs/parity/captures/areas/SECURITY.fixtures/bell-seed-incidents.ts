// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Seeds incident records into <data root>/incidents for parity stills (SECURITY-209..236), using the
// product's own incident_store so the files are exactly what main/the engine would write.
// bun bell-seed-incidents.ts <dataRoot>
// Order (newest first) is what the window shows: the unclean-shutdown is the startup incident; the next three
// get notices at launch; the last three get notices after a reload (startupRecovery shows at most 3 per load).
import { recordIncident } from "../../../../../desktop/incident_store.ts";
import { join } from "node:path";

const [dataRoot] = process.argv.slice(2);
if (!dataRoot) { console.error("usage: bell-seed-incidents.ts <dataRoot>"); process.exit(2); }
const dir = join(dataRoot, "incidents");
const T = Date.parse("2026-01-15T08:00:00Z");
const base = { product: "LucidAgentIDE", version: "0.0.0-qa", platform: "linux", arch: "x64" };
const ev = (m: number, what: string) => ({ at: T + m * 60_000, what });
const list = [ // oldest first
  { kind: "engine-unreachable", outcome: "not-recovered", summary: "The window lost the engine and the restart did not bring it back.", events: [ev(50, "Status checks stopped answering."), ev(51, "Engine restart failed.")] },
  { kind: "recovery-exhausted", outcome: "not-recovered", summary: "Automatic recovery used its budget of 3 runs in 5 minutes and stopped retrying.", events: [ev(60, "Recovery run 3 of 3 failed."), ev(60, "Stopped retrying.")] },
  { kind: "agent-child-failed", outcome: "not-recovered", summary: "The agent process for the chat session exited during a turn and could not be restarted.", events: [ev(70, "Agent process exited (code 1)."), ev(70, "Restart failed.")] },
  { kind: "engine-unreachable", outcome: "recovered", summary: "The window lost the engine for 9 seconds; LUCID restarted it and reattached the chat session.", events: [ev(80, "Status checks stopped answering."), ev(80, "Engine restarted."), ev(81, "Window reattached.")] },
  { kind: "leftover-processes", outcome: "recovered", summary: "Two processes from the previous run were still running at launch; LUCID stopped them.", events: [ev(90, "Found 2 processes from the previous run."), ev(90, "Stopped both.")], processes: [{ pid: 41213, name: "bun", role: "engine", action: "stopped" }, { pid: 41290, name: "omp", role: "agent (omp)", action: "stopped" }] },
  { kind: "session-unrecoverable", outcome: "not-recovered", summary: "The previous chat session could not be resumed, so a new one was started.", events: [ev(100, "Resume of the previous session failed."), ev(100, "Started a new session.")] },
  { kind: "unclean-shutdown", outcome: "pending", summary: "The previous run did not record a clean exit.", events: [ev(110, "No clean-exit marker from the previous run.")] },
];
list.forEach((i, n) => {
  const r = (n + 1) / 10; // deterministic id suffixes, so a manifest can name each notice
  Math.random = () => r;
  const m = recordIncident({ ...base, ...i } as never, dir, T + (n + 1) * 600_000);
  console.log(m ? `${m.id} ${m.kind} ${m.outcome}` : `FAILED ${i.kind}`);
});
