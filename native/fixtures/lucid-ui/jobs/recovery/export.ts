// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// native/fixtures/lucid-ui/jobs/recovery/export.ts - golden fixtures for the Rust port of
// desktop/renderer/recovery_supervisor.ts. Run from the repo root:
//   bun native/fixtures/lucid-ui/jobs/recovery/export.ts  (or node --experimental-strip-types)
// Output: machine.json next to this file. `runs` replays the state machine: each run starts from
// `start` and feeds `events` ({probe} or {remedy}); `actions` is the action after start and after
// each event.

import {
  afterProbe, afterRemedy, doneText, giveUpText, incidentHeadline, incidentList, isIncidentId, isIncidentIssueUrl,
  mayStartRun, probeFrom, progressText, startRecovery, MAX_PROBES, MAX_STEPS,
  type DoneHow, type EngineProbe, type GiveUpReason, type IncidentKind, type IncidentOutcome, type RecoveryAction,
  type RecoveryTrigger, type RemedyResult,
} from "../../../../../desktop/renderer/recovery_supervisor.ts";

import { writeFileSync } from "node:fs";

const OUT = new URL("./machine.json", import.meta.url).pathname;
const j = (v: unknown): unknown => (v === undefined ? null : JSON.parse(JSON.stringify(v)));

const KINDS: IncidentKind[] = ["unclean-shutdown", "leftover-processes", "session-unrecoverable", "engine-unreachable", "agent-child-failed", "recovery-exhausted"];
const OUTCOMES: IncidentOutcome[] = ["recovered", "not-recovered", "pending"];
const HOWS: DoneHow[] = ["reattached", "resynced", "agent-recovered", "engine-restarted", "engine-ready"];
const REASONS: GiveUpReason[] = ["engine-unreachable", "engine-not-restarted", "agent-not-recovered", "turn-unreachable", "resync-failed", "out-of-time"];

const DOWN: EngineProbe = { engineReachable: false, turnRunning: null, masterDead: false, exhausted: false };
const IDLE: EngineProbe = { engineReachable: true, turnRunning: false, masterDead: false, exhausted: false };
const RUNNING: EngineProbe = { ...IDLE, turnRunning: true };
const DEAD: EngineProbe = { ...IDLE, masterDead: true };
const EXHAUSTED: EngineProbe = { ...IDLE, exhausted: true };
const UNKNOWN: EngineProbe = { ...IDLE, turnRunning: null };

type Ev = { probe: EngineProbe } | { remedy: RemedyResult };
const P = (p: EngineProbe): Ev => ({ probe: p });
const R = (r: RemedyResult): Ev => ({ remedy: r });
const rep = (n: number, e: Ev): Ev[] => Array.from({ length: n }, () => e);

const reconnecting: RecoveryTrigger = { kind: "connection", state: "reconnecting" };
const failed: RecoveryTrigger = { kind: "connection", state: "failed" };
const busy: RecoveryTrigger = { kind: "send-failed", reason: "already-running" };
const unreach: RecoveryTrigger = { kind: "send-failed", reason: "unreachable" };

const scenarios: { trigger: RecoveryTrigger; waiting: boolean; engineRestartUsed?: boolean; events: Ev[] }[] = [
  { trigger: reconnecting, waiting: true, events: rep(3, P(DOWN)) },
  { trigger: reconnecting, waiting: true, events: [P(DOWN), P(DOWN), P(RUNNING), R({ action: "reattach", ok: false }), P(DOWN), P(DOWN)] },
  { trigger: reconnecting, waiting: true, events: [...rep(3, P(DOWN)), R({ action: "restart-engine", ok: false, reason: "engine-healthy" }), ...rep(3, P(DOWN))] },
  { trigger: failed, waiting: true, engineRestartUsed: true, events: rep(3, P(DOWN)) },
  { trigger: reconnecting, waiting: true, events: [...rep(3, P(DOWN)), R({ action: "restart-engine", ok: false, reason: "rate-limited" })] },
  { trigger: reconnecting, waiting: true, events: [...rep(3, P(DOWN)), R({ action: "restart-engine", ok: false })] },
  { trigger: reconnecting, waiting: true, events: [...rep(3, P(DOWN)), R({ action: "restart-engine", ok: true })] },
  { trigger: reconnecting, waiting: true, events: [P(DEAD), R({ action: "recover-agent", ok: false }), P(DEAD)] },
  { trigger: reconnecting, waiting: true, events: [P(EXHAUSTED), R({ action: "recover-agent", ok: true }), R({ action: "resync", ok: true })] },
  { trigger: unreach, waiting: false, events: [P(DEAD), R({ action: "recover-agent", ok: true })] },
  { trigger: reconnecting, waiting: true, events: [P(RUNNING), R({ action: "reattach", ok: true })] },
  { trigger: reconnecting, waiting: true, events: [P(RUNNING), R({ action: "reattach", ok: false }), P(RUNNING), R({ action: "reattach", ok: false }), P(RUNNING)] },
  { trigger: reconnecting, waiting: true, events: [P(IDLE), R({ action: "resync", ok: true })] },
  { trigger: reconnecting, waiting: true, events: [P(IDLE), R({ action: "resync", ok: false })] },
  { trigger: reconnecting, waiting: true, events: [P(UNKNOWN)] },
  { trigger: busy, waiting: false, events: [P(IDLE), R({ action: "recover-agent", ok: false }), P(IDLE)] },
  { trigger: unreach, waiting: false, events: [P(IDLE)] },
  { trigger: reconnecting, waiting: false, events: [P(DOWN), P(DOWN), P(IDLE), ...rep(MAX_PROBES, P(DOWN))] },
  { trigger: reconnecting, waiting: true, events: rep(MAX_PROBES + 2, P(DOWN)).map((e, i) => (i % 2 ? e : P(UNKNOWN))) },
  // Step cap: reattach fails forever while unreachable probes reset.
  { trigger: reconnecting, waiting: true, engineRestartUsed: true, events: Array.from({ length: MAX_STEPS + 4 }, (_, i) => (i % 3 === 2 ? P(IDLE) : P(DOWN))) },
  { trigger: reconnecting, waiting: true, events: [P(RUNNING), R({ action: "reattach", ok: true }), P(IDLE), R({ action: "resync", ok: true })] },
];

const t: Record<string, unknown[]> = {};
const add = (fn: string, args: unknown[], output: unknown) => (t[fn] ??= []).push({ args: j(args), output: j(output) });

for (const k of KINDS) for (const o of OUTCOMES) add("incident_headline", [k, o], incidentHeadline(k, o));
for (const a of [{ type: "probe", delayMs: 0 }, { type: "reattach" }, { type: "recover-agent" }, { type: "restart-engine" }, { type: "resync" }, { type: "done", how: "reattached" }, { type: "give-up", reason: "out-of-time" }] as RecoveryAction[]) {
  add("progress_text", [a], progressText(a));
}
for (const h of HOWS) add("done_text", [h], doneText(h));
for (const r of REASONS) for (const d of [undefined, "rate-limited", "spawn failed"]) add("give_up_text", [r, d ?? null], giveUpText(r, d));
for (const u of [
  "https://github.com/mlcyclops/lucidagentide/issues/new?title=%5Bincident%5D&labels=incident&body=x",
  "https://github.com/mlcyclops/lucidagentide/issues/new",
  "HTTPS://GitHub.COM/mlcyclops/lucidagentide/issues/new",
  "https://github.com:443/mlcyclops/lucidagentide/issues/new",
  "https://github.com:8443/mlcyclops/lucidagentide/issues/new",
  "http://github.com/mlcyclops/lucidagentide/issues/new",
  "https://evil.test/mlcyclops/lucidagentide/issues/new",
  "https://github.com.evil.test/mlcyclops/lucidagentide/issues/new",
  "https://user:pw@github.com/mlcyclops/lucidagentide/issues/new",
  "https://user@github.com/mlcyclops/lucidagentide/issues/new",
  "https://github.com/mlcyclops/lucidagentide/issues",
  "https://github.com/mlcyclops/lucidagentide/issues/new/",
  "https://github.com/other/repo/issues/new",
  "https://github.com/mlcyclops/lucidagentide/issues/./new",
  "https://github.com/mlcyclops/x/../lucidagentide/issues/new",
  "https://github.com/mlcyclops/lucidagentide/issues/new#frag",
  "  https://github.com/mlcyclops/lucidagentide/issues/new  ",
  "https:\\\\github.com\\mlcyclops\\lucidagentide\\issues\\new",
  "https://github.com/MLCYCLOPS/lucidagentide/issues/new",
  "https://github.com./mlcyclops/lucidagentide/issues/new",
  "javascript:alert(1)",
  "not a url",
  "",
]) add("is_incident_issue_url", [u], isIncidentIssueUrl(u));
for (const id of ["20261221T101500Z-ab12", "20261221T101500Z-AB12", "x", "../etc", "20261221T101500Z-ab1", `${"1".repeat(36)}-ab12`, `${"1".repeat(35)}-ab12`]) add("is_incident_id", [id], isIncidentId(id));
const goodInc = { id: "20261221T101500Z-ab12", kind: "agent-child-failed", outcome: "recovered", createdAt: 1, issueTitle: "t", issueBody: "b", issueUrl: "u", reportPath: "p", seen: false };
add("incident_list", [[goodInc, { ...goodInc, kind: "nope" }, { ...goodInc, id: "bad" }, { ...goodInc, seen: "no" }, null, 3]], incidentList([goodInc, { ...goodInc, kind: "nope" }, { ...goodInc, id: "bad" }, { ...goodInc, seen: "no" }, null, 3]));
add("incident_list", [{ not: "a list" }], incidentList({ not: "a list" }));
const now = 1_000_000_000;
for (const starts of [[], [now - 1], [now - 1, now - 2], [now - 1, now - 2, now - 3], [now - 300_000, now - 2, now - 3], [now - 299_999, now - 2, now - 3]]) add("may_start_run", [starts, now], mayStartRun(starts, now));
type H = { reached: boolean; data: unknown };
type S = { reached: boolean; ok: boolean; data: unknown };
const probeCases: [H, S][] = [
  [{ reached: false, data: null }, { reached: false, ok: false, data: null }],
  [{ reached: true, data: { master: { dead: true } } }, { reached: true, ok: true, data: { running: true } }],
  [{ reached: true, data: { master: { exhausted: true, dead: false } } }, { reached: true, ok: true, data: null }],
  [{ reached: false, data: null }, { reached: true, ok: false, data: null }],
  [{ reached: true, data: { master: { dead: "yes" } } }, { reached: true, ok: true, data: { running: "no" } }],
  [{ reached: true, data: null }, { reached: true, ok: true, data: { running: false } }],
];
for (const [h, s] of probeCases) add("probe_from", [h, s], probeFrom(h, s));

const runs = scenarios.map((sc) => {
  let s = startRecovery(sc.trigger, { waiting: sc.waiting, engineRestartUsed: sc.engineRestartUsed });
  const actions: unknown[] = [j(s.action)];
  for (const e of sc.events) {
    s = "probe" in e ? afterProbe(s.run, e.probe) : afterRemedy(s.run, e.remedy);
    actions.push(j(s.action));
  }
  return j({ ...sc, actions });
});

writeFileSync(OUT, `${JSON.stringify({ ...t, runs }, null, 1)}\n`);
console.log(`wrote ${OUT}`);
