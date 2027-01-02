// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/agents_live.ts - P-RAIL.AGENTS2 (ADR-0876): what every agent on this machine is doing now, for the Agents panel.
//
// One read for the main chat, every Fleet lane and the subagents behind each: their last steps, tools, model and how
// long they have been at it, from the transcripts omp already writes (subagent_activity.ts). Read only. Steps are
// sent for the agents and subagents the user has open; a closed row needs its last step alone.

import { countTools, parseSubagentTranscript, REAL_IO, subagentRuns, transcriptText, type SubagentIo, type SubagentRun, type SubagentStep, type ToolCounts } from "./subagent_activity.ts";

/** A subagent that has written nothing for this long while its parent is idle was cut off, not slow. */
const GONE_MS = 10 * 60_000;
/** A working agent writes this often; longer and it waits for something (a build, a model). */
export const FRESH_MS = 45_000;
/** Finished subagents stay listed this long, newest first, at most this many. */
const KEEP_MS = 24 * 3_600_000;
const KEEP_MAX = 40;

export type LiveStatus = "working" | "waiting" | "needs-you" | "idle" | "error" | "finished" | "stopped";

export interface LiveSource {
  id: string;
  name: string;
  cwd: string;
  model: string;
  busy: boolean;
  /** It asks the user something (an approval), or its process failed. */
  state?: "needs-you" | "error";
  sessionFile: string | null;
}

export interface LiveSubagent {
  name: string;
  agent: string;
  status: LiveStatus;
  model: string | null;
  tools: number;
  counts: ToolCounts;
  startedAt: number;
  endedAt: number;
  lastAt: number;
  last: SubagentStep | null;
  /** Only when this row is open. */
  assignment?: string;
  steps?: SubagentStep[];
}

export interface LiveAgent {
  id: string;
  name: string;
  cwd: string;
  model: string;
  status: LiveStatus;
  /** What the user asked for in the turn shown, and when. */
  task: string;
  turnAt: number;
  lastAt: number;
  tools: number;
  counts: ToolCounts;
  last: SubagentStep | null;
  /** The agent's newest words to the user in this turn. */
  said: string;
  steps?: SubagentStep[];
  subagents: LiveSubagent[];
  /** Finished in the last day, listed or not. */
  finished: number;
}

const NO_COUNTS: ToolCounts = { read: 0, edit: 0, run: 0, other: 0 };

/** The session's last turn: from the user's newest message on. A note from another agent does not start a turn. */
export function lastTurn(jsonl: string): { text: string; at: number } {
  const lines = jsonl.split("\n");
  for (let i = lines.length - 1; i >= 0; i--) {
    const l = lines[i]!;
    if (!l.startsWith('{"type":"message"') || !l.slice(0, 600).includes('"role":"user"') || l.includes('"attribution":"agent"')) continue;
    return { text: lines.slice(i).join("\n"), at: Date.parse(/"timestamp":"([^"]+)"/.exec(l)?.[1] ?? "") || 0 };
  }
  return { text: jsonl, at: 0 };
}

interface Turn { at: number; task: string; tools: number; counts: ToolCounts; steps: SubagentStep[]; lastAt: number }
const turns = new Map<string, { key: string; turn: Turn }>();

function readTurn(file: string | null, io: SubagentIo): Turn {
  const none: Turn = { at: 0, task: "", tools: 0, counts: NO_COUNTS, steps: [], lastAt: 0 };
  if (!file) return none;
  try {
    const size = io.size(file), lastAt = io.mtime(file), key = `${size}:${lastAt}`;
    const hit = io === REAL_IO ? turns.get(file) : undefined; // only the real disk is remembered
    if (hit?.key === key) return hit.turn;
    const t = lastTurn(transcriptText(file, size, io)), p = parseSubagentTranscript(t.text);
    const turn: Turn = { at: t.at, task: p.assignment, tools: p.tools, counts: countTools(t.text), steps: p.steps, lastAt };
    if (io === REAL_IO) { if (turns.size > 200) turns.clear(); turns.set(file, { key, turn }); }
    return turn;
  } catch { return none; } // no transcript yet, or it went away: the agent is still listed
}

/** PURE: a run's status. `parentBusy` tells a slow one from one whose parent ended without it. */
export function runStatus(r: Pick<SubagentRun, "done" | "lastAt">, parentBusy: boolean, now: number): LiveStatus {
  if (r.done) return "finished";
  const age = now - r.lastAt;
  if (age < FRESH_MS) return "working";
  return !parentBusy && age > GONE_MS ? "stopped" : "waiting";
}

/** PURE: an agent's status: what needs the user first; an idle one with live subagents, or one in `wait`, is waiting. */
export function agentStatus(s: Pick<LiveSource, "busy" | "state">, last: SubagentStep | null, live: number): LiveStatus {
  if (s.state) return s.state;
  if (s.busy) return last?.kind === "tool" && last.tool === "wait" ? "waiting" : "working";
  return live > 0 ? "waiting" : "idle";
}

/** The engine answers everything else from this same thread: no longer than this at a time. The first read of a busy
 *  day's subagents takes seconds. */
const SLICE_MS = 12;

/** Every agent with its subagents. `open` names the rows whose steps are wanted: an agent's id, or `id/subagent`. */
export async function liveAgents(sources: readonly LiveSource[], open: ReadonlySet<string>, now: number, io: SubagentIo = REAL_IO): Promise<LiveAgent[]> {
  const out: LiveAgent[] = [];
  let from = performance.now();
  const breathe = async (): Promise<void> => { if (performance.now() - from > SLICE_MS) { await new Promise((r) => setImmediate(r)); from = performance.now(); } };
  for (const s of sources) {
    const turn = readTurn(s.sessionFile, io);
    await breathe();
    const runs: { r: SubagentRun; status: LiveStatus }[] = [];
    for (const r of subagentRuns(s.sessionFile, io, now - KEEP_MS)) { runs.push({ r, status: runStatus(r, s.busy, now) }); await breathe(); }
    const live = runs.filter((x) => x.status === "working" || x.status === "waiting").sort((a, b) => a.r.startedAt - b.r.startedAt);
    const past = runs.filter((x) => x.status === "finished" || x.status === "stopped").sort((a, b) => b.r.lastAt - a.r.lastAt);
    const last = turn.steps.at(-1) ?? null;
    out.push({
      id: s.id, name: s.name, cwd: s.cwd, model: s.model, status: agentStatus(s, last, live.length),
      task: turn.task, turnAt: turn.at, lastAt: turn.lastAt, tools: turn.tools, counts: turn.counts, last,
      said: turn.steps.findLast((x) => x.kind === "text")?.label ?? "",
      ...(open.has(s.id) ? { steps: turn.steps } : {}),
      subagents: [...live, ...past.slice(0, KEEP_MAX)].map(({ r, status }) => ({
        name: r.name, agent: r.agent, status, model: r.model, tools: r.tools, counts: r.counts, startedAt: r.startedAt, endedAt: r.endedAt, lastAt: r.lastAt,
        last: r.steps.at(-1) ?? null, ...(open.has(`${s.id}/${r.name}`) ? { assignment: r.assignment, steps: r.steps } : {}),
      })),
      finished: past.length,
    });
  }
  return out;
}
