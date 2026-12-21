// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/timeline.ts
//
// P-FLEET.L5 (ADR-0274): ONE reviewable timeline across every conversation this machine has had -
// master chats, fleet lane sessions, and kg-ingest throwaways - ordered by time, spanning ALL
// workspaces. The finding that made this an INDEXING problem instead of a recording one: omp already
// persists every session (interactive or ACP) as a .jsonl under ~/.omp/agent/sessions/<encoded-cwd>/;
// lane histories were on disk all along, merely invisible because the sidebar filters to the master's
// cwd and nothing tied a .jsonl to the lane that produced it.
//
// The tie is the LANE-SESSION LEDGER: an append-only JSONL (~/.omp/lucid-fleet-lanes.jsonl, the P-LOC.4
// sidecar pattern) that FleetLaneManager writes through its injected recorder at every spawn and
// recovery. A session id found in the ledger renders as a LANE row with its lane name; the ledger
// survives engine restarts, so a lane stopped last week is still reviewable today.
//
// Topology per the dsh unified-query survey (ADR-0274): one query surface over one corpus, exact reads
// only in this increment; any future FTS is a derived, disposable index. The .jsonl files stay the
// truth - this module never writes to the session corpus, and reading a point reuses sessionMessages.

import { appendFileSync, existsSync, readFileSync, statSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { archiveRootFor, listAllSessions, sessionsRoot, type SessionRow } from "./sessions.ts";
import type { LaneSessionRecord } from "./fleet_lanes.ts";

/** The durable lane-session ledger. Beside the cred vault dir, not inside the session corpus. */
export const LANE_LEDGER_PATH = (): string => join(homedir(), ".omp", "lucid-fleet-lanes.jsonl");

/** Append one ledger line. Fail-quiet by contract (FleetLaneDeps.recordLaneSession): a broken ledger
 *  must never block a lane; the row is merely unlabeled on the timeline until the next good write. */
export function appendLaneLedger(rec: LaneSessionRecord, path: string = LANE_LEDGER_PATH()): void {
  try { appendFileSync(path, `${JSON.stringify(rec)}\n`); } catch { /* fail-quiet */ }
}

/** Read the ledger, tolerant of torn tails and junk lines (append-only files earn both). */
export function readLaneLedger(path: string = LANE_LEDGER_PATH()): LaneSessionRecord[] {
  if (!existsSync(path)) return [];
  const out: LaneSessionRecord[] = [];
  let text = "";
  try { text = readFileSync(path, "utf8"); } catch { return []; }
  for (const ln of text.split("\n")) {
    if (!ln.trim()) continue;
    try {
      const o: unknown = JSON.parse(ln);
      if (
        o && typeof o === "object" &&
        "sessionId" in o && typeof o.sessionId === "string" && o.sessionId &&
        "laneId" in o && typeof o.laneId === "string" &&
        "name" in o && typeof o.name === "string" &&
        "cwd" in o && typeof o.cwd === "string" &&
        "at" in o && typeof o.at === "number" &&
        // P-FLEET.L8 / P-HEALTH.1 widened this closed set. It stays a WHITELIST rather than a
        // string check so a junk or future event name is dropped instead of silently labeling a
        // session, and so the timeline's "is this a lane session" answer cannot drift.
        "event" in o && (o.event === "spawn" || o.event === "respawn" || o.event === "promote" || o.event === "demote" || o.event === "probe" || o.event === "recover" || o.event === "reattach" || o.event === "relocate")
      ) {
        out.push({
          at: o.at, laneId: o.laneId, name: o.name, cwd: o.cwd, sessionId: o.sessionId, event: o.event,
          ...("model" in o && typeof o.model === "string" ? { model: o.model } : {}),
          ...("note" in o && typeof o.note === "string" ? { note: o.note } : {}),
        });
      }
    } catch { /* torn line - skip, never throw */ }
  }
  return out;
}

/** P-AGENT.FOLDER1 (ADR-0806): an Agent's folder moved. Every session whose LATEST ledger line names a folder `map`
 *  moves gets one `relocate` line naming the new folder (append-only: the old lines stay as the lane's history), so a
 *  scheduled job's recovery (dev.ts ledgerLookup, by name and folder) and the orbit find the lane in its new folder.
 *  One append for all lines; fail-quiet like appendLaneLedger. Returns the lines written. */
export function relocateLaneLedger(map: (cwd: string) => string | null, path: string = LANE_LEDGER_PATH(), now = Date.now()): number {
  const latest = new Map<string, LaneSessionRecord>();
  const models = new Map<string, string>(); // the session's newest known model: a respawn line may not carry one
  for (const r of readLaneLedger(path)) {
    const cur = latest.get(r.sessionId);
    if (!cur || r.at >= cur.at) latest.set(r.sessionId, r);
    if (r.model) models.set(r.sessionId, r.model);
  }
  const lines: string[] = [];
  for (const r of latest.values()) {
    const cwd = map(r.cwd);
    const model = r.model ?? models.get(r.sessionId);
    if (cwd) lines.push(JSON.stringify({ at: now, laneId: r.laneId, name: r.name, cwd, sessionId: r.sessionId, event: "relocate", ...(model ? { model } : {}) } satisfies LaneSessionRecord));
  }
  if (!lines.length) return 0;
  try { appendFileSync(path, `${lines.join("\n")}\n`); } catch { return 0; }
  return lines.length;
}

/** P-SESS-SEARCH.1 (ADR-0515): session id -> the name of the lane that ran it, for the sidebar's spoke
 *  filter. The ledger is append-only, so the last line for a session carries its freshest name. The
 *  sidebar polls; the parse is cached on the ledger's mtime+size. No ledger = no known spokes. */
let ledgerNames: { path: string; key: string; names: Map<string, string> } | null = null;
export function laneSessionNames(path: string = LANE_LEDGER_PATH()): ReadonlyMap<string, string> {
  let key: string;
  try { const st = statSync(path); key = `${st.mtimeMs}:${st.size}`; } catch { return new Map(); }
  if (ledgerNames?.path === path && ledgerNames.key === key) return ledgerNames.names;
  const names = new Map<string, string>();
  for (const rec of readLaneLedger(path)) names.set(rec.sessionId, rec.name);
  ledgerNames = { path, key, names };
  return names;
}

/** Closed set. `chat` = a human-driven session (master or any full GUI instance); `lane` = a fleet
 *  worker's session (ledger-matched); `ingest` = a kg-import extractor throwaway. */
export type TimelineKind = "chat" | "lane" | "ingest";

export interface TimelineEntry {
  sessionId: string;
  kind: TimelineKind;
  title: string;
  cwd: string;
  /** The workspace label the row shows - basename(cwd), "" when the session recorded no cwd. */
  wsName: string;
  model: string;
  turns: number;
  updatedAt: number;
  /** Lane rows only: which lane produced this session, and what the user named it. */
  laneId?: string;
  laneName?: string;
  /** Lane rows only: how many ledger events (spawn + respawns) point at this session. */
  laneEvents?: number;
  /** Set ONLY when true, so every assertion about a real row keeps reading a plain entry: this
   *  session is a throwaway from the repo's own self-test or demo scripts (isSelfTestSession). */
  selfTest?: true;
}

/** `total` counts what the caller can actually page through; `selfTest` counts what was held back
 *  (or, with includeSelfTest, merely marked) across the WHOLE corpus, never just this page. */
export interface TimelinePage { entries: TimelineEntry[]; total: number; selfTest: number }

/** One listing request. `kind` restricts it to a single closed-set kind (see buildTimeline). */
export interface TimelineQuery { limit?: number; offset?: number; includeSelfTest?: boolean; kind?: TimelineKind }

/** The route's gate for `?kind=`: only the closed set passes, so a typo is refused, never widened. */
export function isTimelineKind(v: unknown): v is TimelineKind {
  return v === "chat" || v === "lane" || v === "ingest";
}

/** basename(cwd) with trailing separators trimmed - the workspace label a row shows. */
const byName = (p: string): string => p.replace(/[\\/]+$/, "").split(/[\\/]/).pop() ?? "";

/** PRIMARY rule: workspace directories only a throwaway run ever creates. `harness/scripts/demo00_omp_echo.ts`
 *  and the `demo-00` make targets mkdtemp an `omp-echo-<rand>` dir per probe, so dozens of them pile up
 *  per minute; the second pattern covers the test/smoke/fixture scaffolds beside it. Matching here is
 *  sufficient on its own because no human names a workspace this. */
const SELF_TEST_WS: readonly RegExp[] = [
  /^omp[-_]echo[-_]/i,
  /^(?:lucid|omp)[-_](?:test|selftest|smoke|demo|fixture|tmp)/i,
];

/** SECONDARY rule: the bare probe prompts those scripts send. A title NEVER condemns a session by
 *  itself - it must also be short enough to be a probe (see the turns guard in isSelfTestSession),
 *  because "ping" is a perfectly legitimate opening line for a real conversation. */
const SELF_TEST_TITLE: readonly RegExp[] = [
  /^(?:ping|go|ok|hi|hello|test|noop)$/i,
  /^turn \d+: add some context/i,
];

/** Is this row a throwaway the repo's own self-test/demo scripts produced, rather than a session a
 *  human would ever want to review? Load-bearing SAFETY PROPERTY: a real workspace name plus more
 *  than 2 turns is NEVER self-test, whatever the title says. */
export function isSelfTestSession(row: { cwd: string; wsName: string; title: string; turns: number }): boolean {
  const ws = row.wsName || byName(row.cwd);
  if (SELF_TEST_WS.some((re) => re.test(ws))) return true;
  return row.turns <= 2 && SELF_TEST_TITLE.some((re) => re.test(row.title.trim()));
}

/** PURE merge: classify every session row against the lane ledger, newest first, paged. The ledger's
 *  LATEST record per session wins (a respawn may rename nothing, but the freshest name is the honest
 *  one). Ingest classification rides the parser's own kind - the ledger never overrides it, because a
 *  lane cannot be an extractor throwaway. Self-test throwaways are held back by DEFAULT (they drown a
 *  real chronology dozens-to-the-minute); `includeSelfTest` keeps them, still marked. `kind` narrows
 *  the listing to one closed-set kind BEFORE paging, so a lane-only reader (the orbit's recoverable
 *  spokes) gets every lane row in one page instead of paging through the whole corpus to find them;
 *  `total` and `selfTest` then count within that kind. */
export function buildTimeline(sessions: SessionRow[], ledger: LaneSessionRecord[], opts: TimelineQuery = {}): TimelinePage {
  const laneBySession = new Map<string, { laneId: string; name: string; events: number; at: number }>();
  for (const rec of ledger) {
    const cur = laneBySession.get(rec.sessionId);
    if (!cur) laneBySession.set(rec.sessionId, { laneId: rec.laneId, name: rec.name, events: 1, at: rec.at });
    else { cur.events++; if (rec.at >= cur.at) { cur.laneId = rec.laneId; cur.name = rec.name; cur.at = rec.at; } }
  }
  const classified: TimelineEntry[] = sessions.map((s) => {
    const lane = laneBySession.get(s.id);
    const kind: TimelineKind = s.kind === "kg-ingest" ? "ingest" : lane ? "lane" : "chat";
    const wsName = byName(s.cwd);
    const junk = isSelfTestSession({ cwd: s.cwd, wsName, title: s.title, turns: s.turns });
    return {
      sessionId: s.id,
      kind,
      title: s.title,
      cwd: s.cwd,
      wsName,
      model: s.model,
      turns: s.turns,
      updatedAt: s.updatedAt,
      ...(lane ? { laneId: lane.laneId, laneName: lane.name, laneEvents: lane.events } : {}),
      ...(junk ? { selfTest: true as const } : {}),
    };
  });
  const all = opts.kind ? classified.filter((e) => e.kind === opts.kind) : classified;
  const selfTest = all.reduce((n, e) => n + (e.selfTest ? 1 : 0), 0);
  const entries = opts.includeSelfTest ? all : all.filter((e) => !e.selfTest);
  entries.sort((a, b) => b.updatedAt - a.updatedAt);
  const offset = Math.max(0, opts.offset ?? 0);
  const limit = Math.max(1, Math.min(500, opts.limit ?? 100));
  return { entries: entries.slice(offset, offset + limit), total: entries.length, selfTest };
}

/** The live listing dev.ts serves: corpus scan (async, index-cached, shared across concurrent and
 *  back-to-back callers) + ledger read + pure merge. */
export async function listTimeline(opts: TimelineQuery = {}, root: string = sessionsRoot(), ledgerPath?: string): Promise<TimelinePage> {
  // P-SESS-ARCHIVE.1 (ADR-0517): archived sessions stay on the timeline (and so stay recoverable as ghost
  // spokes); recovering one restores its file first (dev.ts /api/fleet/spawn).
  const [active, archived] = await Promise.all([listAllSessions(root), listAllSessions(archiveRootFor(root))]);
  return buildTimeline([...active, ...archived], readLaneLedger(ledgerPath), opts);
}
